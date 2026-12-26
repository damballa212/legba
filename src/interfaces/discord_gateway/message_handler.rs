//! Translate channel messages, handle bilingual mentions and dispatch Quip commands.

use serde_json::json;
use tracing::warn;
use twilight_model::{channel::Message, user::User};

use crate::{
    core::{
        chat::{answer_term, answer_with_search, lang_flag, question_term},
        discord::channel_config,
        errors::{AppError, AppResult},
        link::{self, Target},
        translation::{TranslationPlatform, TranslationRequest, TranslationSourceType, service},
        voice::{self, AudioInput},
    },
    interfaces::discord_gateway::GatewayRuntime,
};

pub(super) fn first_audio(msg: &Message) -> Option<(&str, &str)> {
    msg.attachments.iter().find_map(|attachment| {
        let mime = attachment.content_type.as_deref()?;
        mime.starts_with("audio/")
            .then_some((attachment.url.as_str(), mime))
    })
}

pub async fn handle(runtime: &GatewayRuntime, msg: &Message) -> AppResult<()> {
    if msg.author.bot {
        return Ok(());
    }
    let Some(guild_id) = msg.guild_id else {
        return Ok(()); // ignore DMs
    };

    let trimmed_content = msg.content.trim();
    let cfg = &runtime.state.config;
    let audio = first_audio(msg).filter(|_| cfg.whisper_credentials().is_some());
    if audio.is_none() && trimmed_content.is_empty() {
        return Ok(());
    }

    let guild_id_str = guild_id.to_string();
    let channel_id_str = msg.channel_id.to_string();

    let Some(pool) = runtime.state.db.as_ref() else {
        return Ok(());
    };
    let channel = crate::core::conversation::discord(&guild_id_str, &channel_id_str);
    let target = Target::Discord {
        guild: guild_id_str.clone(),
        channel: channel_id_str.clone(),
    };
    // Check the current link before commands, mentions, history or provider calls.
    let Some(effective) = link::access(pool, &target, &channel, cfg).await? else {
        return Ok(());
    };
    let cfg = &effective;
    let audio = audio.filter(|_| cfg.whisper_credentials().is_some());

    // `!quip ...` commands never go through translation.
    if let Some(rest) = crate::core::commands::command_body(trimmed_content) {
        let member_role_ids: Vec<_> = msg
            .member
            .as_ref()
            .map(|m| m.roles.clone())
            .unwrap_or_default();
        let is_admin = runtime
            .permissions
            .is_admin(guild_id, msg.author.id, &member_role_ids);

        let Some(claim) = crate::core::delivery::claim(pool, &channel, &msg.id.to_string()).await?
        else {
            return Ok(());
        };
        // A settings command can mutate state before sending its reply.
        if !claim.begin_send().await? {
            return Ok(());
        }
        let reply = match crate::core::preferences::command(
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
        return handle_mention(runtime, cfg, msg, &channel_id_str, &guild_id_str).await;
    }

    if audio.is_none() && trimmed_content.is_empty() {
        return Ok(());
    }
    let Some(config) = channel_config::get(pool, &channel_id_str, &guild_id_str)
        .await
        .inspect_err(|_| warn!("discord channel lookup failed"))?
    else {
        return Ok(());
    };
    if !config.translation_enabled || !cfg.ai_enabled {
        return Ok(());
    }
    let Some(claim) = crate::core::delivery::claim(pool, &channel, &msg.id.to_string()).await?
    else {
        return Ok(());
    };

    let display_name = msg
        .author
        .global_name
        .clone()
        .unwrap_or_else(|| msg.author.name.clone());

    let text = if trimmed_content.is_empty() {
        None
    } else {
        let req = translation_request(
            msg,
            &config,
            &display_name,
            msg.content.clone(),
            TranslationSourceType::Text,
        );
        Some(service::translate(cfg, Some(pool), &req).await)
    };
    let speech = if let Some((url, mime)) = audio {
        Some(
            voice::transcribe_and_translate(
                cfg,
                Some(pool),
                AudioInput::DiscordAttachment(url),
                mime,
                |text, source| translation_request(msg, &config, &display_name, text, source),
            )
            .await,
        )
    } else {
        None
    };

    // Release only when neither part produced a reply. A partial send is uncertain.
    let (body, spoken) = translation_body(text, speech);
    if body.is_empty() {
        return claim.finish(false).await;
    }
    if send_written_reply(runtime, msg, &display_name, &body, &claim).await?
        && let Some(result) = spoken
        && cfg.discord_bot_token.is_some()
        && cfg.tts_credentials().is_some()
        && voice::post_discord_reply(cfg, &result, &channel_id_str, Some(&msg.id.to_string()))
            .await
            .is_err()
    {
        warn!("TTS voice reply failed");
    }
    Ok(())
}

fn translation_body(
    text: Option<AppResult<service::TranslationResult>>,
    speech: Option<AppResult<(String, service::TranslationResult)>>,
) -> (String, Option<service::TranslationResult>) {
    let mut parts = Vec::new();
    if let Some(result) = text {
        match result {
            Ok(r) if !r.translated.trim().is_empty() => {
                parts.push(format!("{} {}", lang_flag(&r.target_lang), r.translated));
            }
            _ => warn!("discord text translation failed"),
        }
    }
    let spoken = speech.and_then(|result| {
        let Ok((transcript, r)) = result else {
            warn!("discord voice translation failed");
            return None;
        };
        parts.push(format!(
            "🎙️ {} {transcript}\n\n{} {}",
            lang_flag(&r.source_lang),
            lang_flag(&r.target_lang),
            r.translated
        ));
        Some(r)
    });
    (parts.join("\n\n"), spoken)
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

async fn handle_mention(
    runtime: &GatewayRuntime,
    cfg: &crate::core::config::AppConfig,
    msg: &Message,
    channel_id_str: &str,
    guild_id: &str,
) -> AppResult<()> {
    let question = strip_mentions(&msg.content);
    if question.trim().is_empty() {
        return Ok(());
    }

    let Some(pool) = runtime.state.db.as_ref() else {
        return Ok(());
    };
    let key = crate::core::conversation::discord(guild_id, channel_id_str);
    let Some((lang_a, lang_b, search)) = crate::core::preferences::mention_languages(
        pool,
        &key,
        Some((guild_id, channel_id_str)),
        None,
    )
    .await
    .inspect_err(|_| warn!("discord mention settings lookup failed"))?
    else {
        return Ok(());
    };
    let Some(claim) = crate::core::delivery::claim(pool, &key, &msg.id.to_string()).await? else {
        return Ok(());
    };
    let response = match answer_with_search(cfg, &question, &lang_a, &lang_b, search).await {
        Ok(response) => response,
        Err(_) => {
            warn!("discord mention chat failed");
            return claim.finish(false).await;
        }
    };

    let display_name = msg
        .author
        .global_name
        .clone()
        .unwrap_or_else(|| msg.author.name.clone());
    let embed = match mention_reply(&lang_a, &lang_b, &response, &display_name) {
        MentionReply::Compact(embed) => embed,
        MentionReply::Multipart(body) => {
            send_written_reply(runtime, msg, &display_name, &body, &claim).await?;
            return Ok(());
        }
    };
    if !claim.begin_send().await? {
        return Ok(());
    }
    let sent = send_embed(runtime, msg, embed).await.is_ok();
    if !sent {
        warn!(channel = channel_id_str, "failed to send mention reply");
    }
    claim.finish(sent).await
}

enum MentionReply {
    Compact(serde_json::Value),
    Multipart(String),
}

fn mention_reply(
    lang_a: &str,
    lang_b: &str,
    response: &crate::core::chat::ChatResponse,
    display_name: &str,
) -> MentionReply {
    let flag_a = lang_flag(lang_a);
    let flag_b = lang_flag(lang_b);
    let question_label = format!("❓ {} · {}", question_term(lang_a), question_term(lang_b));
    let answer_label = format!("💬 {} · {}", answer_term(lang_a), answer_term(lang_b));

    let bilingual = |a: &str, b: &str| format!("{flag_a} {a}\n{flag_b} {b}");
    let questions = bilingual(&response.question_a, &response.question_b);
    let answers = bilingual(&response.answer_a, &response.answer_b);
    if questions.encode_utf16().count() > 1024 || answers.encode_utf16().count() > 1024 {
        return MentionReply::Multipart(format!(
            "{answer_label}\n{answers}\n\n{question_label}\n{questions}"
        ));
    }

    MentionReply::Compact(json!({
        "color": 0x5865F2,
        "fields": [
            {
                "name": limited(&question_label, 256),
                "value": questions,
                "inline": false,
            },
            {
                "name": limited(&answer_label, 256),
                "value": answers,
                "inline": false,
            },
        ],
        "footer": { "text": limited(&format!("🤖 IA · {display_name}"), 2048) },
    }))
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

async fn send_written_reply(
    runtime: &GatewayRuntime,
    msg: &Message,
    display_name: &str,
    body: &str,
    claim: &crate::core::delivery::Claim,
) -> AppResult<bool> {
    if !claim.begin_send().await? {
        return Ok(false);
    }
    let mut author = json!({ "name": limited(display_name, 256) });
    if let Some(icon) = avatar_url(&msg.author) {
        author["icon_url"] = json!(icon);
    }
    let result = deliver_parts(body, author, |embed| send_embed(runtime, msg, embed)).await;
    if result.is_err() {
        warn!(channel = %msg.channel_id, "failed to send written reply");
    }
    claim.finish(result.is_ok()).await?;
    Ok(result.is_ok())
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

    fn mixed_message() -> Message {
        let attachment = |id: &str, mime: &str| {
            json!({
                "id": id, "filename": "sample", "content_type": mime, "size": 8,
                "url": format!("https://example.invalid/{id}"),
                "proxy_url": "https://example.invalid/proxy"
            })
        };
        serde_json::from_value(json!({
            "id": "100", "channel_id": "101", "guild_id": "102", "type": 0,
            "author": {"id": "103", "username": "Test", "discriminator": "0001",
                       "avatar": null, "bot": false},
            "content": "caption", "timestamp": "2025-01-01T00:00:00.000000+00:00",
            "edited_timestamp": null, "tts": false, "pinned": false,
            "mention_everyone": false, "mentions": [], "mention_roles": [],
            "embeds": [], "components": [], "attachments": [
                attachment("1", "image/png"),
                attachment("2", "audio/ogg"),
                attachment("3", "audio/wav")
            ]
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn caption_without_stt_retries_lookup_on_redelivery() {
        let pool = sqlx::PgPool::connect_lazy("postgres://localhost/unused").unwrap();
        pool.close().await;
        let mut state = crate::app::AppState::for_tests();
        state.db = Some(pool);
        state.config.ai_enabled = true;
        assert!(state.config.whisper_credentials().is_none());
        let runtime = GatewayRuntime::new(state);
        let mut msg = mixed_message();
        assert_eq!(
            first_audio(&msg),
            Some(("https://example.invalid/2", "audio/ogg"))
        );
        for _ in 0..2 {
            assert!(handle(&runtime, &msg).await.is_err());
        }
        msg.content.clear();
        assert!(handle(&runtime, &msg).await.is_ok());
    }

    mod common {
        use crate as legba;
        include!("../../../tests/common/mod.rs");
    }

    #[tokio::test]
    async fn even_enabled_legacy_channels_need_a_link_before_work_or_changes() {
        use twilight_model::id::Id;
        let pool = common::test_pool().await;
        let provider = wiremock::MockServer::start().await;
        let config = crate::core::config::AppConfig::from_pairs([
            ("DATABASE_URL", "unused"),
            ("AI_ENABLED", "true"),
            ("TRANSLATION_API_KEY", "fixture"),
            ("TRANSLATION_BASE_URL", &provider.uri()),
        ])
        .unwrap();
        let state = crate::app::AppState::new(config, pool.clone(), None).unwrap();
        assert!(state.discord.is_none());
        let runtime = GatewayRuntime::new(state);
        *runtime.bot_user_id.write().unwrap() = Some(Id::new(200));
        let mut msg = mixed_message();
        msg.channel_id = Id::new(uuid::Uuid::new_v4().as_u64_pair().0);
        let channel = msg.channel_id.to_string();
        let guild = msg.guild_id.unwrap();
        runtime.permissions.set_guild(guild, msg.author.id, &[]);
        let guild = guild.to_string();
        let key = crate::core::conversation::discord(&guild, &channel);
        channel_config::upsert(&pool, &channel, &guild, true, "es", "en", &[])
            .await
            .unwrap();
        sqlx::query("INSERT INTO conversation_assistant(channel_id,assistant,mentions) VALUES ($1,true,true)")
            .bind(&key).execute(&pool).await.unwrap();
        for (id, text) in [
            (1, "Hello there!"),
            (2, "<@200> Hello?"),
            (3, "!quip translation deactivate"),
        ] {
            msg.id = Id::new(id);
            msg.content = text.into();
            handle(&runtime, &msg).await.unwrap();
        }
        assert!(provider.received_requests().await.unwrap().is_empty());
        assert!(
            channel_config::get(&pool, &channel, &guild)
                .await
                .unwrap()
                .unwrap()
                .translation_enabled
        );
        let target = Target::Discord {
            guild: guild.clone(),
            channel: channel.clone(),
        };
        link::allow_fixture(&pool, &target).await;
        handle(&runtime, &msg).await.unwrap();
        assert!(
            !channel_config::get(&pool, &channel, &guild)
                .await
                .unwrap()
                .unwrap()
                .translation_enabled
        );
        for (id, text) in [(4, "<@200> Hello?"), (5, "Hello there!")] {
            msg.id = Id::new(id);
            msg.content = text.into();
            handle(&runtime, &msg).await.unwrap();
        }
        assert!(provider.received_requests().await.unwrap().is_empty());
    }

    fn translated(text: &str) -> service::TranslationResult {
        service::TranslationResult {
            translated: text.into(),
            source_lang: "es".into(),
            target_lang: "en".into(),
            model_used: String::new(),
            latency_ms: 0,
        }
    }

    #[test]
    fn mixed_reply_keeps_caption_first_and_speaks_only_the_audio_translation() {
        let (body, spoken) = translation_body(
            Some(Ok(translated("caption"))),
            Some(Ok(("original".into(), translated("speech")))),
        );
        let lines: Vec<_> = body.split("\n\n").collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].ends_with("caption"));
        assert!(lines[1].ends_with("original"));
        assert!(lines[2].ends_with("speech"));
        assert_eq!(spoken.unwrap().translated, "speech");
    }

    #[test]
    fn missing_or_failed_audio_preserves_caption_and_skips_speech() {
        for audio in [None, Some(Err(AppError::Discord("audio failed".into())))] {
            let (body, spoken) = translation_body(Some(Ok(translated("caption"))), audio);
            assert_eq!(body, format!("{} caption", lang_flag("en")));
            assert!(spoken.is_none());
        }
        let (body, spoken) = translation_body(
            Some(Ok(translated(" "))),
            Some(Err(AppError::Discord("audio failed".into()))),
        );
        assert!(body.is_empty() && spoken.is_none());
    }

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
        let long = "😀".repeat(250);
        let response = crate::core::chat::ChatResponse {
            question_a: long.clone(),
            question_b: long.clone(),
            answer_a: long.clone(),
            answer_b: long.clone(),
            model_used: String::new(),
        };
        let MentionReply::Compact(embed) = mention_reply("es", "ja", &response, &"😀".repeat(3000))
        else {
            panic!("expected compact reply")
        };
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

    #[tokio::test]
    async fn long_mentions_keep_complete_answers_and_questions() {
        let response = crate::core::chat::ChatResponse {
            question_a: "first question".repeat(400),
            question_b: "second question".repeat(400),
            answer_a: "😀".repeat(3010),
            answer_b: "second answer".repeat(200),
            model_used: String::new(),
        };
        let MentionReply::Multipart(body) = mention_reply("es", "ja", &response, "Demo") else {
            panic!("expected split reply")
        };
        let mut received = String::new();
        deliver_parts(&body, json!({}), |embed| {
            received.push_str(embed["description"].as_str().unwrap());
            std::future::ready(Ok(()))
        })
        .await
        .unwrap();
        assert_eq!(received, body);
        for text in [
            &response.answer_a,
            &response.answer_b,
            &response.question_a,
            &response.question_b,
        ] {
            assert!(received.contains(text));
        }
        assert!(
            received.find(&response.answer_b).unwrap()
                < received.find(&response.question_a).unwrap()
        );
    }
}
