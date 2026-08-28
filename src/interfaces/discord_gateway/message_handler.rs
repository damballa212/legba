//! Port of RedBot's `ai_admin.py::on_message`: passive channel translation
//! (text and voice attachments), `@bot` mention chat, and `!aiadmin` command
//! routing. Everything unrelated to those (audit/plan/logs/agent, live voice)
//! is intentionally not ported — see the project decision note.

use reqwest::Client;
use serde_json::json;
use tracing::warn;
use twilight_model::{channel::Message, user::User};

use crate::{
    core::{
        chat::{answer_bilingual, answer_term, lang_flag, question_term},
        discord::{actions::DeleteMessageError, channel_config},
        errors::AppResult,
        translation::{TranslationPlatform, TranslationRequest, TranslationSourceType, service},
    },
    interfaces::discord_gateway::GatewayRuntime,
    interfaces::http::transcribe::{call_whisper, tts_and_post},
};

const COMMAND_PREFIX: &str = "!aiadmin";

pub async fn handle(runtime: &GatewayRuntime, msg: &Message) -> AppResult<()> {
    if msg.author.bot {
        return Ok(());
    }
    let Some(guild_id) = msg.guild_id else {
        return Ok(()); // ignore DMs
    };

    let is_voice_msg = msg.attachments.iter().any(|a| {
        a.content_type
            .as_deref()
            .is_some_and(|ct| ct.starts_with("audio/"))
    });

    let trimmed_content = msg.content.trim();
    if !is_voice_msg && trimmed_content.is_empty() {
        return Ok(());
    }

    if !runtime.claim_message(msg.id).await {
        return Ok(()); // already processed (dedup)
    }

    let guild_id_str = guild_id.to_string();
    let channel_id_str = msg.channel_id.to_string();

    // `!aiadmin ...` commands never go through translation.
    if let Some(rest) = trimmed_content.strip_prefix(COMMAND_PREFIX) {
        let member_role_ids: Vec<_> = msg
            .member
            .as_ref()
            .map(|m| m.roles.clone())
            .unwrap_or_default();
        let is_admin = runtime
            .permissions
            .is_admin(guild_id, msg.author.id, &member_role_ids);

        let pool = runtime.state.db.as_ref();
        let reply = match pool {
            Some(pool) => {
                commands::dispatch(pool, is_admin, &guild_id_str, &channel_id_str, rest.trim())
                    .await
            }
            None => "❌ Base de datos no configurada.".to_owned(),
        };

        send_reply(runtime, &channel_id_str, &reply, Some(&msg.id.to_string())).await;
        return Ok(());
    }

    // `@bot <question>` bypasses translation and goes to chat.
    if let Some(bot_id) = runtime.bot_user_id()
        && (trimmed_content.contains(&format!("<@{bot_id}>"))
            || trimmed_content.contains(&format!("<@!{bot_id}>")))
    {
        handle_mention(runtime, msg, &channel_id_str).await;
        return Ok(());
    }

    let Some(pool) = runtime.state.db.as_ref() else {
        return Ok(());
    };
    let Ok(Some(config)) = channel_config::get(pool, &channel_id_str).await else {
        return Ok(()); // channel not configured, or lookup failed
    };
    if !config.translation_enabled {
        return Ok(());
    }

    if runtime.is_on_cooldown(msg.author.id).await {
        return Ok(());
    }

    let display_name = msg
        .author
        .global_name
        .clone()
        .unwrap_or_else(|| msg.author.name.clone());

    if is_voice_msg {
        handle_voice_message(runtime, msg, &config, &channel_id_str, &display_name).await;
    } else {
        handle_text_message(runtime, msg, &config, &channel_id_str, &display_name).await;
    }

    Ok(())
}

async fn handle_text_message(
    runtime: &GatewayRuntime,
    msg: &Message,
    config: &channel_config::ChannelConfig,
    channel_id_str: &str,
    display_name: &str,
) {
    let req = TranslationRequest {
        text: msg.content.clone(),
        lang_a: config.lang_a.clone(),
        lang_b: config.lang_b.clone(),
        extra_langs: config.extra_langs.clone(),
        channel_id: channel_id_str.to_owned(),
        user_id: Some(msg.author.id.to_string()),
        display_name: Some(display_name.to_owned()),
        message_id: Some(msg.id.to_string()),
        platform: TranslationPlatform::Discord,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };

    let result =
        match service::translate(&runtime.state.config, runtime.state.db.as_ref(), &req).await {
            Ok(result) if !result.translated.is_empty() => result,
            Ok(_) => return,
            Err(error) => {
                warn!(error = %error, channel = channel_id_str, "discord text translation failed");
                return;
            }
        };

    let embed = translation_embed(
        display_name,
        avatar_url(&msg.author),
        &msg.content,
        &result.source_lang,
        &result.translated,
        &result.target_lang,
        "",
    );

    // Preserve the reply chain: if the original message was itself a reply,
    // the translated embed replies to the same target message.
    let reply_to = msg
        .reference
        .as_ref()
        .and_then(|r| r.message_id)
        .map(|id| id.to_string())
        .unwrap_or_else(|| msg.id.to_string());

    match runtime
        .state
        .discord
        .delete_message(channel_id_str, &msg.id.to_string())
        .await
    {
        Ok(()) => {
            send_embed(runtime, channel_id_str, embed, Some(&reply_to)).await;
        }
        Err(DeleteMessageError::Forbidden) => {
            // No MANAGE_MESSAGES: post the translation alongside the original.
            send_embed(runtime, channel_id_str, embed, Some(&msg.id.to_string())).await;
        }
        Err(DeleteMessageError::NotFound) => {
            // Already gone (e.g. author deleted it themselves); nothing to post.
        }
        Err(DeleteMessageError::Other(error)) => {
            warn!(error = %error, channel = channel_id_str, "failed to delete original message");
            send_embed(runtime, channel_id_str, embed, Some(&msg.id.to_string())).await;
        }
    }
}

async fn handle_voice_message(
    runtime: &GatewayRuntime,
    msg: &Message,
    config: &channel_config::ChannelConfig,
    channel_id_str: &str,
    display_name: &str,
) {
    let Some(attachment) = msg.attachments.iter().find(|a| {
        a.content_type
            .as_deref()
            .is_some_and(|ct| ct.starts_with("audio/"))
    }) else {
        return;
    };

    let Some((whisper_api_key, whisper_base_url, whisper_model)) =
        runtime.state.config.whisper_credentials()
    else {
        warn!("no API key configured for voice transcription");
        return;
    };
    let whisper_api_key = whisper_api_key.expose_secret().to_owned();
    let whisper_base_url = whisper_base_url.to_owned();
    let whisper_model = whisper_model.to_owned();

    let audio_bytes = match Client::new().get(&attachment.url).send().await {
        Ok(resp) => match resp.bytes().await {
            Ok(bytes) if !bytes.is_empty() => bytes,
            _ => return,
        },
        Err(error) => {
            warn!(error = %error, "failed to download voice attachment");
            return;
        }
    };

    let mime_type = attachment.content_type.as_deref().unwrap_or("audio/ogg");
    let transcript = match call_whisper(
        &whisper_api_key,
        &whisper_base_url,
        &whisper_model,
        &audio_bytes,
        mime_type,
        None,
    )
    .await
    {
        Ok(t) if !t.is_empty() => t,
        Ok(_) => return,
        Err(error) => {
            warn!(error = %error, "whisper transcription failed");
            return;
        }
    };

    let req = TranslationRequest {
        text: transcript.clone(),
        lang_a: config.lang_a.clone(),
        lang_b: config.lang_b.clone(),
        extra_langs: config.extra_langs.clone(),
        channel_id: channel_id_str.to_owned(),
        user_id: Some(msg.author.id.to_string()),
        display_name: Some(display_name.to_owned()),
        message_id: Some(msg.id.to_string()),
        platform: TranslationPlatform::Discord,
        source_type: TranslationSourceType::Voice,
        db_context_timeout: None,
    };

    let result =
        match service::translate(&runtime.state.config, runtime.state.db.as_ref(), &req).await {
            Ok(result) if !result.translated.is_empty() => result,
            Ok(_) => return,
            Err(error) => {
                warn!(error = %error, channel = channel_id_str, "discord voice translation failed");
                return;
            }
        };

    let embed = translation_embed(
        display_name,
        avatar_url(&msg.author),
        &transcript,
        &result.source_lang,
        &result.translated,
        &result.target_lang,
        "🎙️ ",
    );
    send_embed(runtime, channel_id_str, embed, Some(&msg.id.to_string())).await;

    // Best-effort: also post a synthesized voice reply, matching the existing
    // /guilds/{id}/transcribe HTTP behavior. Failure here doesn't affect the
    // text reply already sent above. TTS stays on the translation provider
    // (not the dedicated whisper one) — no OpenAI-compatible /audio/speech
    // equivalent is configured for the fallback provider yet.
    let Some(tts_api_key) = runtime
        .state
        .config
        .translation_api_key
        .as_ref()
        .or(runtime.state.config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
    else {
        return;
    };
    let bot_token = runtime
        .state
        .config
        .discord_bot_token
        .expose_secret()
        .to_owned();
    let base_url = runtime.state.config.translation_base_url.clone();
    let translated = result.translated.clone();
    let target_lang = result.target_lang.clone();
    let channel_id = channel_id_str.to_owned();
    let message_id = msg.id.to_string();
    tokio::spawn(async move {
        if let Err(error) = tts_and_post(
            &tts_api_key,
            &base_url,
            &bot_token,
            &translated,
            &target_lang,
            &channel_id,
            Some(&message_id),
        )
        .await
        {
            warn!(error = %error, channel = %channel_id, "TTS voice reply failed");
        }
    });
}

async fn handle_mention(runtime: &GatewayRuntime, msg: &Message, channel_id_str: &str) {
    let question = strip_mentions(&msg.content);
    if question.trim().is_empty() {
        return;
    }

    // Use the channel's configured languages if translation is set up there,
    // otherwise fall back to the same defaults RedBot used.
    let (lang_a, lang_b) = match runtime.state.db.as_ref() {
        Some(pool) => match channel_config::get(pool, channel_id_str).await {
            Ok(Some(c)) if c.translation_enabled => (c.lang_a, c.lang_b),
            _ => ("es".to_owned(), "ja".to_owned()),
        },
        None => ("es".to_owned(), "ja".to_owned()),
    };

    let response = match answer_bilingual(&runtime.state.config, &question, &lang_a, &lang_b).await
    {
        Ok(response) => response,
        Err(error) => {
            warn!(error = %error, "discord mention chat failed");
            return;
        }
    };

    let display_name = msg
        .author
        .global_name
        .clone()
        .unwrap_or_else(|| msg.author.name.clone());
    let embed = mention_embed(&lang_a, &lang_b, &response, &display_name);
    send_embed(runtime, channel_id_str, embed, Some(&msg.id.to_string())).await;
}

/// Two-field embed matching RedBot's `_handle_mention`: a "❓ Question" field
/// with the question in both languages, a "💬 Answer" field with the answer
/// in both languages, and a footer crediting who asked.
fn mention_embed(
    lang_a: &str,
    lang_b: &str,
    response: &crate::core::chat::ChatResponse,
    display_name: &str,
) -> serde_json::Value {
    let flag_a = lang_flag(lang_a);
    let flag_b = lang_flag(lang_b);
    let question_label = format!("❓ {} · {}", question_term(lang_a), question_term(lang_b));
    let answer_label = format!("💬 {} · {}", answer_term(lang_a), answer_term(lang_b));

    json!({
        "color": 0x5865F2,
        "fields": [
            {
                "name": question_label,
                "value": format!("{flag_a} {}\n{flag_b} {}", response.question_a, response.question_b),
                "inline": false,
            },
            {
                "name": answer_label,
                "value": format!("{flag_a} {}\n{flag_b} {}", response.answer_a, response.answer_b),
                "inline": false,
            },
        ],
        "footer": { "text": format!("🤖 IA · {display_name}") },
    })
}

fn strip_mentions(content: &str) -> String {
    let mut result = String::with_capacity(content.len());
    let mut chars = content.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let mut token = String::from("<");
            for next in chars.by_ref() {
                token.push(next);
                if next == '>' {
                    break;
                }
            }
            if !(token.starts_with("<@") && token.ends_with('>')) {
                result.push_str(&token);
            }
        } else {
            result.push(c);
        }
    }
    result.trim().to_owned()
}

fn avatar_url(user: &User) -> Option<String> {
    let hash = user.avatar?;
    let ext = if hash.is_animated() { "gif" } else { "png" };
    Some(format!(
        "https://cdn.discordapp.com/avatars/{}/{hash}.{ext}",
        user.id
    ))
}

#[allow(clippy::too_many_arguments)]
fn translation_embed(
    author_name: &str,
    author_icon_url: Option<String>,
    original: &str,
    source_lang: &str,
    translated: &str,
    target_lang: &str,
    prefix: &str,
) -> serde_json::Value {
    let mut author = json!({ "name": author_name });
    if let Some(icon) = author_icon_url {
        author["icon_url"] = json!(icon);
    }
    json!({
        "description": format!(
            "{prefix}{} {original}\n\n{} {translated}",
            lang_flag(source_lang),
            lang_flag(target_lang),
        ),
        "author": author,
        "color": 0x5865F2,
    })
}

async fn send_embed(
    runtime: &GatewayRuntime,
    channel_id: &str,
    embed: serde_json::Value,
    reply_to: Option<&str>,
) {
    if let Err(error) = runtime
        .state
        .discord
        .create_message(channel_id, None, &[embed], reply_to)
        .await
    {
        warn!(error = %error, channel = channel_id, "failed to send translated message");
    }
}

async fn send_reply(
    runtime: &GatewayRuntime,
    channel_id: &str,
    content: &str,
    reply_to: Option<&str>,
) {
    if let Err(error) = runtime
        .state
        .discord
        .create_message(channel_id, Some(content), &[], reply_to)
        .await
    {
        warn!(error = %error, channel = channel_id, "failed to send command reply");
    }
}

use super::commands;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_only_user_mentions() {
        assert_eq!(
            strip_mentions("<@123> hola <#456> mundo"),
            "hola <#456> mundo"
        );
        assert_eq!(strip_mentions("<@!123> hola"), "hola");
        assert_eq!(strip_mentions("sin mencion"), "sin mencion");
    }

    #[test]
    fn lang_flag_has_entries_for_all_supported_langs() {
        for code in ["es", "ja", "ru", "ky", "en", "pt", "fr", "de", "zh", "ko"] {
            assert_ne!(lang_flag(code), "🌐");
        }
    }
}
