mod common;
use legba::core::{
    config::AppConfig,
    conversation,
    discord::channel_config,
    link::{self, Menu, Target},
    preferences::mention_languages,
    telegram::chat_config,
    translation::history::purge_expired,
};
use sqlx::PgPool;
use uuid::Uuid;

fn cfg() -> AppConfig {
    AppConfig::from_pairs([
        ("DATABASE_URL", "unused"),
        ("AI_ENABLED", "true"),
        ("AI_BASE_URL", "https://example.invalid"),
        ("OPENAI_API_KEY", "fixture"),
        ("WHISPER_BASE_URL", "https://example.invalid"),
        ("TTS_BASE_URL", "https://example.invalid"),
        ("TRANSLATION_FALLBACK_MODEL", "second"),
        ("TRANSLATION_FALLBACK_BASE_URL", "https://other.invalid"),
        ("TRANSLATION_FALLBACK_API_KEY", "separate"),
    ])
    .unwrap()
}

async fn invite(db: &PgPool, platform: &str) -> String {
    let code = Uuid::new_v4().simple().to_string();
    sqlx::query(
        "INSERT INTO quip_invitations(digest,platform) VALUES(sha256(convert_to($1,'UTF8')),$2)",
    )
    .bind(&code)
    .bind(platform)
    .execute(db)
    .await
    .unwrap();
    code
}
fn button(menu: &Menu, name: &str) -> String {
    assert!(menu.rows.len() <= 5);
    for row in &menu.rows {
        assert!(!row.is_empty() && row.len() <= 5);
        for b in row {
            assert!(b.action.len() <= 64);
            assert!(b.label.chars().count() <= 80);
        }
    }
    menu.rows
        .iter()
        .flatten()
        .find(|b| b.action.ends_with(&format!(":{name}")))
        .unwrap_or_else(|| panic!("missing {name} in {}", menu.text))
        .action
        .clone()
}
fn chat() -> i64 {
    -((Uuid::new_v4().as_u128() % 1_000_000_000_000 + 1) as i64)
}

#[tokio::test]
async fn private_invites_are_expiring_single_use_platform_bound_and_require_current_admin() {
    let db = common::test_pool().await;
    let a = chat();
    let b = chat();
    let ka = format!("telegram:{a}");
    let kb = format!("telegram:{b}");
    let ta = Target::Telegram(a);
    let tb = Target::Telegram(b);
    let cfg = cfg();
    let code = invite(&db, "telegram").await;
    let other = Target::Discord {
        guild: "1".into(),
        channel: "2345".into(),
    };
    for (target, key, admin) in [(&other, "discord:1:1:2345", true), (&ta, &ka[..], false)] {
        let page = link::menu(&db, target, key, &cfg, admin, "home", Some(&code))
            .await
            .unwrap();
        assert!(page.rows.is_empty());
        assert!(!page.text.contains(&code));
        assert!(
            link::access(&db, target, key, &cfg)
                .await
                .unwrap()
                .is_none()
        );
    }
    assert!(
        link::menu(&db, &ta, &kb, &cfg, true, "home", Some(&code))
            .await
            .is_err()
    );
    let (one, two) = tokio::join!(
        link::menu(&db, &ta, &ka, &cfg, true, "home", Some(&code)),
        link::menu(&db, &tb, &kb, &cfg, true, "home", Some(&code))
    );
    assert_ne!(one.unwrap().rows.is_empty(), two.unwrap().rows.is_empty());
    let expired = invite(&db, "telegram").await;
    sqlx::query("UPDATE quip_invitations SET expires_at=now()-interval '1 minute' WHERE digest=sha256(convert_to($1,'UTF8'))")
        .bind(&expired).execute(&db).await.unwrap();
    let id = chat();
    let key = format!("telegram:{id}");
    for token in [&expired, &code] {
        let p = link::menu(
            &db,
            &Target::Telegram(id),
            &key,
            &cfg,
            true,
            "home",
            Some(token),
        )
        .await
        .unwrap();
        assert!(p.rows.is_empty());
    }
}

#[tokio::test]
async fn telegram_buttons_update_live_voice_privacy_engine_and_topic_scope() {
    let db = common::test_pool().await;
    let id = chat();
    let key = format!("telegram:{id}:topic:42");
    let sibling = format!("telegram:{id}:topic:43");
    let t = Target::Telegram(id);
    let cfg = cfg();
    let code = invite(&db, "telegram").await;
    let mut page = link::menu(&db, &t, &key, &cfg, true, "home", Some(&code))
        .await
        .unwrap();
    macro_rules! tap {
        ($name:expr) => {{
            let action = button(&page, $name);
            link::menu(&db, &t, &key, &cfg, true, &action, None)
                .await
                .unwrap()
        }};
    }
    let initial = link::access(&db, &t, &key, &cfg).await.unwrap().unwrap();
    assert!(!initial.history_enabled && initial.whisper_credentials().is_none());
    for action in ["languages", "first:fr", "confirm:fr:en"] {
        page = tap!(action);
    }
    assert!(chat_config::get(&db, id).await.unwrap().is_none());
    page = tap!("pair:fr:en");
    let pair = chat_config::get(&db, id).await.unwrap().unwrap();
    assert!(pair.translation_enabled);
    assert_eq!((pair.lang_a.as_str(), pair.lang_b.as_str()), ("fr", "en"));
    for action in [
        "audio",
        "stt:on",
        "audio",
        "tts:on",
        "audio",
        "voice:onyx",
        "privacy",
        "history:on",
        "privacy",
        "days:1",
        "models",
        "engine:second",
        "assistant",
        "assistant:on",
    ] {
        page = tap!(action);
    }
    let live = link::access(&db, &t, &key, &cfg).await.unwrap().unwrap();
    assert!(live.history_enabled);
    assert_eq!(live.retention_days, 1);
    assert_eq!(live.tts_voice_for("en"), "onyx");
    assert_eq!(live.translation_model, "second");
    assert_eq!(live.translation_base_url, "https://other.invalid");
    assert!(live.whisper_credentials().unwrap().0.ct_eq("fixture"));
    assert!(live.tts_credentials().unwrap().0.ct_eq("fixture"));
    let tg = Some(id);
    assert!(
        mention_languages(&db, &key, None, tg)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        mention_languages(&db, &sibling, None, tg)
            .await
            .unwrap()
            .is_none()
    );
    sqlx::query("INSERT INTO translation_history(channel_id,user_msg,bot_msg,created_at) VALUES ($1,'a','b',now()-interval '2 days')")
        .bind(&sibling).execute(&db).await.unwrap();
    purge_expired(&db, 7).await.unwrap();
    assert!(
        legba::core::translation::get_history(&db, &sibling)
            .await
            .unwrap()
            .is_empty()
    );
    let stale = button(&page, "pause");
    page = tap!("pause");
    assert!(
        mention_languages(&db, &key, None, tg)
            .await
            .unwrap()
            .is_none()
    );
    page = tap!("unlink");
    assert!(tap!("remove").rows.is_empty());
    assert!(link::access(&db, &t, &key, &cfg).await.unwrap().is_none());
    let new_code = invite(&db, "telegram").await;
    link::menu(&db, &t, &key, &cfg, true, "home", Some(&new_code))
        .await
        .unwrap();
    assert!(
        link::menu(&db, &t, &key, &cfg, true, &stale, None)
            .await
            .unwrap()
            .rows
            .is_empty()
    );
}

#[tokio::test]
async fn existing_discord_settings_alone_do_not_grant_access() {
    let db = common::test_pool().await;
    let channel = Uuid::new_v4().to_string();
    let key = conversation::discord("3", &channel);
    let t = Target::Discord {
        guild: "3".into(),
        channel: channel.clone(),
    };
    channel_config::upsert(&db, &channel, "3", true, "es", "pt", &[])
        .await
        .unwrap();
    let cfg = cfg();
    assert!(link::access(&db, &t, &key, &cfg).await.unwrap().is_none());
    let code = invite(&db, "discord").await;
    let page = link::menu(&db, &t, &key, &cfg, true, "home", Some(&code))
        .await
        .unwrap();
    let resume = button(&page, "resume");
    let check = || channel_config::get(&db, &channel, "3");
    assert!(!check().await.unwrap().unwrap().translation_enabled);
    link::menu(&db, &t, &key, &cfg, false, &resume, None)
        .await
        .unwrap();
    assert!(!check().await.unwrap().unwrap().translation_enabled);
    link::menu(&db, &t, &key, &cfg, true, &resume, None)
        .await
        .unwrap();
    assert!(check().await.unwrap().unwrap().translation_enabled);
}
