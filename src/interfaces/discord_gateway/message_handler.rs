//! Port of RedBot's `ai_admin.py::on_message`: passive channel translation
//! (text and voice attachments), `@bot` mention chat, and `!aiadmin` command
//! routing. Everything unrelated to those (audit/plan/logs/agent, live voice)
//! is intentionally not ported — see the project decision note.

use serde_json::json;
use tracing::warn;
use twilight_model::{channel::Message, user::User};

use crate::{
    core::{
        chat::{answer_term, answer_with_search, lang_flag, question_term},
        discord::channel_config,
        errors::{AppError, AppResult},
        translation::{TranslationPlatform, TranslationRequest, TranslationSourceType, service},
        voice::{self, AudioInput},
    },
    interfaces::discord_gateway::GatewayRuntime,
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

        let Some(pool) = runtime.state.db.as_ref() else {
            return Ok(());
        };
        let channel = crate::core::conversation::discord(&guild_id_str, &channel_id_str);
        let Some(claim) = crate::core::delivery::claim(pool, &channel, &msg.id.to_string()).await?
        else {
            return Ok(());
        };
        // A settings command can mutate state before sending its reply.
        if !claim.begin_send().await? {
            return Ok(());
        }
        let reply = {
            let cfg = &runtime.state.config;
            match crate::core::preferences::command(
                pool,
                &channel,
                &msg.author.id.to_string(),
                is_admin,
                cfg.history_enabled.then_some(cfg.retention_days),
                rest.trim(),
            )
            .await
            {
                Some(reply) => reply,
                None => {
                    commands::dispatch(pool, is_admin, &guild_id_str, &channel_id_str, rest.trim())
                        .await
                }
            }
        };

        let sent = send_reply(runtime, &channel_id_str, &reply, Some(&msg.id.to_string())).await;
        claim.finish(sent).await?;
        return Ok(());
    }

    // `@bot <question>` bypasses translation and goes to chat.
    if let Some(bot_id) = runtime.bot_user_id()
        && (trimmed_content.contains(&format!("<@{bot_id}>"))
            || trimmed_content.contains(&format!("<@!{bot_id}>")))
    {
        handle_mention(runtime, msg, &channel_id_str, &guild_id_str).await;
        return Ok(());
    }

    let Some(pool) = runtime.state.db.as_ref() else {
        return Ok(());
    };
    let Ok(Some(config)) = channel_config::get(pool, &channel_id_str, &guild_id_str).await else {
        return Ok(()); // channel not configured, or lookup failed
    };
    if !config.translation_enabled {
        return Ok(());
    }

    if !runtime.state.config.ai_enabled
        || (is_voice_msg && runtime.state.config.whisper_credentials().is_none())
    {
        return Ok(());
    }
    let key = crate::core::conversation::discord(&guild_id_str, &channel_id_str);
    let Some(claim) = crate::core::delivery::claim(pool, &key, &msg.id.to_string()).await? else {
        return Ok(());
    };

    let display_name = msg
        .author
        .global_name
        .clone()
        .unwrap_or_else(|| msg.author.name.clone());

    if is_voice_msg {
        handle_voice_message(
            runtime,
            msg,
            &config,
            &channel_id_str,
            &display_name,
            &claim,
        )
        .await;
    } else {
        handle_text_message(
            runtime,
            msg,
            &config,
            &channel_id_str,
            &display_name,
            &claim,
        )
        .await;
    }

    Ok(())
}

fn translation_request(
    msg: &Message,
    config: &channel_config::ChannelConfig,
    display_name: &str,
    text: String,
    source_type: TranslationSourceType,
) -> TranslationRequest {
    TranslationRequest {
        text,
        lang_a: config.lang_a.clone(),
        lang_b: config.lang_b.clone(),
        extra_langs: config.extra_langs.clone(),
        channel_id: crate::core::conversation::discord(&config.guild_id, &config.channel_id),
        user_id: Some(msg.author.id.to_string()),
        display_name: Some(display_name.to_owned()),
        message_id: Some(msg.id.to_string()),
        platform: TranslationPlatform::Discord,
        source_type,
        db_context_timeout: None,
    }
}

async fn handle_text_message(
    runtime: &GatewayRuntime,
    msg: &Message,
    config: &channel_config::ChannelConfig,
    channel_id_str: &str,
    display_name: &str,
    claim: &crate::core::delivery::Claim,
) {
    let req = translation_request(
        msg,
        config,
        display_name,
        msg.content.clone(),
        TranslationSourceType::Text,
    );
    let result =
        match service::translate(&runtime.state.config, runtime.state.db.as_ref(), &req).await {
            Ok(result) if !result.translated.is_empty() => result,
            Ok(_) => {
                let _ = claim.finish(false).await;
                return;
            }
            Err(_) => {
                let _ = claim.finish(false).await;
                warn!(channel = channel_id_str, "discord text translation failed");
                return;
            }
        };

    // Reply to the source itself, even inside threads and nested replies.
    let body = format!("{} {}", lang_flag(&result.target_lang), result.translated);
    send_translation(runtime, msg, display_name, &body, claim).await;
}

async fn handle_voice_message(
    runtime: &GatewayRuntime,
    msg: &Message,
    config: &channel_config::ChannelConfig,
    channel_id_str: &str,
    display_name: &str,
    claim: &crate::core::delivery::Claim,
) {
    if !runtime.state.config.ai_enabled {
        return;
    }
    let Some(attachment) = msg.attachments.iter().find(|a| {
        a.content_type
            .as_deref()
            .is_some_and(|ct| ct.starts_with("audio/"))
    }) else {
        return;
    };

    let mime_type = attachment.content_type.as_deref().unwrap_or("audio/ogg");
    let Ok((transcript, result)) = voice::transcribe_and_translate(
        &runtime.state.config,
        runtime.state.db.as_ref(),
        AudioInput::DiscordAttachment(&attachment.url),
        mime_type,
        |text, source| translation_request(msg, config, display_name, text, source),
    )
    .await
    else {
        let _ = claim.finish(false).await;
        warn!(channel = channel_id_str, "discord voice translation failed");
        return;
    };

    let body = format!(
        "🎙️ {} {transcript}\n\n{} {}",
        lang_flag(&result.source_lang),
        lang_flag(&result.target_lang),
        result.translated
    );
    if !send_translation(runtime, msg, display_name, &body, claim).await {
        return;
    }

    // Speech is optional and never replaces the transcript.
    let config = &runtime.state.config;
    if config.discord_bot_token.is_none() || config.tts_credentials().is_none() {
        return;
    }
    if voice::post_discord_reply(config, &result, channel_id_str, Some(&msg.id.to_string()))
        .await
        .is_err()
    {
        warn!("TTS voice reply failed");
    }
}

async fn handle_mention(
    runtime: &GatewayRuntime,
    msg: &Message,
    channel_id_str: &str,
    guild_id: &str,
) {
    let question = strip_mentions(&msg.content);
    if question.trim().is_empty() {
        return;
    }

    let Some(pool) = runtime.state.db.as_ref() else {
        return;
    };
    let key = crate::core::conversation::discord(guild_id, channel_id_str);
    let Ok(Some((lang_a, lang_b, search))) = crate::core::preferences::mention_languages(
        pool,
        &key,
        Some((guild_id, channel_id_str)),
        None,
    )
    .await
    else {
        return;
    };
    let Ok(Some(claim)) = crate::core::delivery::claim(pool, &key, &msg.id.to_string()).await
    else {
        return;
    };
    let response = match answer_with_search(
        &runtime.state.config,
        &question,
        &lang_a,
        &lang_b,
        search,
    )
    .await
    {
        Ok(response) => response,
        Err(_) => {
            let _ = claim.finish(false).await;
            warn!("discord mention chat failed");
            return;
        }
    };

    let display_name = msg
        .author
        .global_name
        .clone()
        .unwrap_or_else(|| msg.author.name.clone());
    let embed = mention_embed(&lang_a, &lang_b, &response, &display_name);
    if !matches!(claim.begin_send().await, Ok(true)) {
        return;
    }
    let sent = send_embed(runtime, msg, embed).await.is_ok();
    if claim.finish(sent).await.is_err() {
        warn!("could not record mention delivery");
    }
    if !sent {
        warn!(channel = channel_id_str, "failed to send mention reply");
    }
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

    // Two 511-unit lines plus a newline fit in one 1024-unit field.
    let bilingual = |a: &str, b: &str| {
        format!(
            "{}\n{}",
            limited(&format!("{flag_a} {a}"), 511),
            limited(&format!("{flag_b} {b}"), 511)
        )
    };

    json!({
        "color": 0x5865F2,
        "fields": [
            {
                "name": limited(&question_label, 256),
                "value": bilingual(&response.question_a, &response.question_b),
                "inline": false,
            },
            {
                "name": limited(&answer_label, 256),
                "value": bilingual(&response.answer_a, &response.answer_b),
                "inline": false,
            },
        ],
        "footer": { "text": limited(&format!("🤖 IA · {display_name}"), 2048) },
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

// Discord measures text limits in UTF-16 code units. Split only between scalars.
fn prefix(text: &str, limit: usize) -> &str {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > limit {
            return &text[..index];
        }
    }
    text
}

fn limited(text: &str, limit: usize) -> String {
    if prefix(text, limit).len() == text.len() {
        text.to_owned()
    } else {
        format!("{}…", prefix(text, limit - 1))
    }
}

// One embed per reply keeps description + author below the 6000-unit total.
async fn deliver_parts<F: Future<Output = AppResult<()>>>(
    mut body: &str,
    author: serde_json::Value,
    mut post: impl FnMut(serde_json::Value) -> F,
) -> AppResult<()> {
    while !body.is_empty() {
        let part = prefix(body, 4096);
        if !part.trim().is_empty() {
            post(json!({"description": part, "author": author, "color": 0x5865F2})).await?;
        }
        body = &body[part.len()..];
    }
    Ok(())
}

async fn send_translation(
    runtime: &GatewayRuntime,
    msg: &Message,
    display_name: &str,
    body: &str,
    claim: &crate::core::delivery::Claim,
) -> bool {
    if !matches!(claim.begin_send().await, Ok(true)) {
        return false;
    }
    let mut author = json!({ "name": limited(display_name, 256) });
    if let Some(icon) = avatar_url(&msg.author) {
        author["icon_url"] = json!(icon);
    }
    let result = deliver_parts(body, author, |embed| send_embed(runtime, msg, embed)).await;
    if claim.finish(result.is_ok()).await.is_err() {
        warn!("could not record delivery");
    }
    if result.is_err() {
        warn!(channel = %msg.channel_id, "failed to send translation reply");
    }
    result.is_ok()
}

async fn send_embed(
    runtime: &GatewayRuntime,
    msg: &Message,
    embed: serde_json::Value,
) -> AppResult<()> {
    runtime
        .state
        .discord
        .as_ref()
        .ok_or_else(|| AppError::Config("Discord client unavailable".into()))?
        .create_message(
            &msg.channel_id.to_string(),
            None,
            &[embed],
            Some(&msg.id.to_string()),
        )
        .await?;
    Ok(())
}

async fn send_reply(
    runtime: &GatewayRuntime,
    channel_id: &str,
    content: &str,
    reply_to: Option<&str>,
) -> bool {
    let Some(discord) = runtime.state.discord.as_ref() else {
        return false;
    };
    if discord
        .create_message(channel_id, Some(&limited(content, 2000)), &[], reply_to)
        .await
        .is_err()
    {
        warn!(channel = channel_id, "failed to send command reply");
        return false;
    }
    true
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

    #[test]
    fn limits_count_surrogate_pairs_and_reserve_the_ellipsis() {
        for limit in [256, 1024, 2000, 2048, 4096] {
            let exact = "🎙".repeat(limit / 2);
            assert_eq!(limited(&exact, limit), exact);
            let over = format!("{exact}x");
            let clipped = limited(&over, limit);
            assert!(clipped.ends_with('…'));
            assert!(clipped.encode_utf16().count() <= limit);
        }
    }

    #[tokio::test]
    async fn long_replies_preserve_every_scalar_across_parts() {
        let body = format!("{}{}", "a".repeat(4095), "🎙".repeat(3000));
        let mut parts = Vec::new();
        deliver_parts(&body, json!({"name":"Alice"}), |embed| {
            let part = embed["description"].as_str().unwrap();
            assert!(part.encode_utf16().count() <= 4096);
            parts.push(part.to_owned());
            std::future::ready(Ok(()))
        })
        .await
        .unwrap();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts.concat(), body);
    }

    #[tokio::test]
    async fn delivery_stops_on_failure_without_retrying_or_sending_later_parts() {
        for fail_at in [1, 2] {
            let mut attempts = 0;
            let result = deliver_parts(&"a".repeat(9000), json!({"name":"Alice"}), |_| {
                attempts += 1;
                std::future::ready(if attempts == fail_at {
                    Err(crate::core::errors::AppError::Discord("send failed".into()))
                } else {
                    Ok(())
                })
            })
            .await;
            assert!(result.is_err());
            assert_eq!(attempts, fail_at);
        }
    }

    #[test]
    fn mention_fields_keep_both_languages_within_embed_limits() {
        let long = "😀".repeat(3000);
        let response = crate::core::chat::ChatResponse {
            question_a: long.clone(),
            question_b: long.clone(),
            answer_a: long.clone(),
            answer_b: long.clone(),
            model_used: String::new(),
        };
        let embed = mention_embed("es", "ja", &response, &long);
        let mut total = embed["footer"]["text"]
            .as_str()
            .unwrap()
            .encode_utf16()
            .count();
        assert!(total <= 2048);
        for field in embed["fields"].as_array().unwrap() {
            let value = field["value"].as_str().unwrap();
            assert!(value.contains("🇪🇸") && value.contains("🇯🇵"));
            assert!(value.encode_utf16().count() <= 1024);
            total += value.encode_utf16().count()
                + field["name"].as_str().unwrap().encode_utf16().count();
        }
        assert!(total <= 6000);
    }
}
