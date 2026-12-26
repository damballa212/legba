use axum::{
    Router,
    body::Body,
    http::{HeaderMap, HeaderValue, Request, StatusCode},
};
use legba::{
    app::{AppState, build_router},
    core::{auth::verify_admin_headers, config::AppConfig, errors::AppResult},
};
use tower::ServiceExt;

const DISCORD: (&str, &str) = ("DISCORD_BOT_TOKEN", "discord");
const API: (&str, &str) = ("API_ADMIN_TOKEN", "api");
const ADMIN: (&str, &str) = ("DISCORD_ADMIN_ENABLED", "true");
const TELEGRAM: (&str, &str) = ("TELEGRAM_BOT_TOKEN", "telegram");
const SECRET: (&str, &str) = ("TELEGRAM_WEBHOOK_SECRET", "webhook");

fn config(settings: &[(&str, &str)]) -> AppResult<AppConfig> {
    AppConfig::from_pairs(
        std::iter::once(("DATABASE_URL", "unused")).chain(settings.iter().copied()),
    )
}

#[test]
fn blank_optional_tokens_are_absent() {
    let cfg = config(&[
        (DISCORD.0, " "),
        (API.0, ""),
        (TELEGRAM.0, ""),
        (SECRET.0, " "),
    ])
    .unwrap();
    assert!(!cfg.discord_gateway_enabled);
    assert!(cfg.discord_bot_token.is_none());
    assert!(cfg.api_admin_token.is_none());
    assert!(cfg.telegram_bot_token.is_none());
    assert!(cfg.telegram_webhook_secret.is_none());
    assert!(config(&[("DATABASE_URL", " ")]).is_err());
}

#[test]
fn flags_require_boolean_values() {
    for name in [
        "DISCORD_GATEWAY_ENABLED",
        "DISCORD_ADMIN_ENABLED",
        "AI_ENABLED",
        "HISTORY_ENABLED",
        "TELEGRAM_ALLOW_ALL_CHATS",
    ] {
        for value in ["", " ", "1", "yes", "flase"] {
            let error = config(&[DISCORD, API, (name, value)]).unwrap_err();
            assert!(error.to_string().contains(name));
        }
    }
}

#[test]
fn invalid_bind_settings_fail_before_startup() {
    for pair in [
        ("APP_HOST", ""),
        ("APP_HOST", "localhost:80"),
        ("APP_HOST", "invalid"),
        ("APP_PORT", ""),
        ("PORT", "65536"),
    ] {
        assert!(config(&[pair]).is_err());
    }
    let cfg = config(&[("APP_HOST", "::1"), ("PORT", "9000")]).unwrap();
    assert_eq!(cfg.server_addr().to_string(), "[::1]:9000");
    assert_eq!(
        config(&[("APP_HOST", "[::1]")]).unwrap().app_host,
        cfg.app_host
    );
    assert_eq!(
        config(&[("APP_PORT", "8081"), ("PORT", "9000")])
            .unwrap()
            .app_port,
        8081
    );
}

#[test]
fn partial_integrations_are_rejected() {
    for settings in [
        vec![TELEGRAM],
        vec![SECRET],
        vec![TELEGRAM, (SECRET.0, " ")],
        vec![SECRET, (TELEGRAM.0, "")],
        vec![ADMIN, API],
        vec![ADMIN, DISCORD],
        vec![("DISCORD_GATEWAY_ENABLED", "true")],
    ] {
        assert!(config(&settings).is_err());
    }
}

#[test]
fn empty_tokens_never_authenticate() {
    for expected in ["", " "] {
        let mut headers = HeaderMap::new();
        headers.insert("x-api-key", HeaderValue::from_static(expected));
        assert!(verify_admin_headers(&headers, expected).is_err());
        headers.clear();
        headers.insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {expected}")).unwrap(),
        );
        assert!(verify_admin_headers(&headers, expected).is_err());
    }
}

async fn post(app: &Router, path: &str) -> StatusCode {
    app.clone()
        .oneshot(
            Request::post(path)
                .header("content-type", "application/json")
                .body(Body::from(r#"{"update_id":1}"#))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn bot_modes_keep_http_routes_independent() {
    for discord in [false, true] {
        for telegram in [false, true] {
            let mut settings = Vec::new();
            if discord {
                settings.push(DISCORD);
            }
            if telegram {
                settings.extend([TELEGRAM, SECRET]);
            }
            let cfg = config(&settings).unwrap();
            assert_eq!(cfg.discord_gateway_enabled, discord);
            let state = AppState::for_tests_with_config(cfg).unwrap();
            assert_eq!(state.discord_client().is_ok(), discord);
            let app = build_router(state);
            assert_eq!(
                post(&app, "/telegram/webhook").await,
                if telegram {
                    StatusCode::UNAUTHORIZED
                } else {
                    StatusCode::NOT_FOUND
                }
            );
            assert_eq!(
                post(&app, "/guilds/1/translate").await,
                StatusCode::NOT_FOUND
            );
            assert_eq!(post(&app, "/guilds/1/plans").await, StatusCode::NOT_FOUND);
        }
    }
}

#[tokio::test]
async fn api_token_enables_translation_and_discord_admin_requires_opt_in() {
    for settings in [
        vec![API],
        vec![API, DISCORD],
        vec![API, DISCORD, ADMIN, ("DISCORD_GATEWAY_ENABLED", "false")],
    ] {
        let admin = settings.contains(&ADMIN);
        if admin && !cfg!(feature = "discord-admin") {
            assert!(
                config(&settings)
                    .unwrap_err()
                    .to_string()
                    .contains("--features discord-admin")
            );
            continue;
        }
        let cfg = config(&settings).unwrap();
        if admin {
            assert!(!cfg.discord_gateway_enabled);
        }
        let app = build_router(AppState::for_tests_with_config(cfg).unwrap());
        for route in ["translate", "chat", "transcribe", "transcribe-live"] {
            assert_eq!(
                post(&app, &format!("/guilds/1/{route}")).await,
                StatusCode::UNAUTHORIZED
            );
        }
        assert_eq!(
            post(&app, "/guilds/1/plans").await,
            if admin {
                StatusCode::UNAUTHORIZED
            } else {
                StatusCode::NOT_FOUND
            }
        );
    }
}

#[test]
fn example_defaults_to_http_only() {
    let cfg = AppConfig::from_pairs(
        include_str!("../.env.example")
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .filter_map(|line| line.split_once('=')),
    )
    .unwrap();
    assert!(!cfg.discord_gateway_enabled);
    assert!(!cfg.discord_admin_enabled);
    assert!(cfg.discord_bot_token.is_none());
    assert!(cfg.telegram_bot_token.is_none());
    assert!(cfg.api_admin_token.is_none());
    assert!(!cfg.ai_enabled);
}

#[test]
fn telegram_defaults_are_validated_and_normalized() {
    for b in ["ES", "zz"] {
        assert!(config(&[("TELEGRAM_DEFAULT_LANG_B", b)]).is_err());
    }
    let cfg = config(&[("TELEGRAM_DEFAULT_LANG_B", "EN")]).unwrap();
    assert_eq!(cfg.telegram_default_lang_a, "es");
    assert_eq!(cfg.telegram_default_lang_b, "en");
}

#[tokio::test]
async fn live_body_limit_accounts_for_base64_only_on_live_route() {
    let cfg = config(&[API]).unwrap();
    let app = build_router(AppState::for_tests_with_config(cfg).unwrap());
    use legba::core::audio::MAX_BASE64_BYTES;
    for (path, size, expected) in [
        (
            "transcribe-live",
            MAX_BASE64_BYTES,
            StatusCode::INTERNAL_SERVER_ERROR,
        ), // AI disabled
        (
            "transcribe-live",
            MAX_BASE64_BYTES + 65536,
            StatusCode::PAYLOAD_TOO_LARGE,
        ),
        ("translate", 3 * 1024 * 1024, StatusCode::PAYLOAD_TOO_LARGE),
        ("transcribe-and-post", 1, StatusCode::NOT_FOUND),
    ] {
        let body = format!(
            r#"{{"audio_b64":"{}","mime_type":"audio/ogg","lang_a":"es","lang_b":"en"}}"#,
            "A".repeat(size)
        );
        let request = Request::post(format!("/guilds/1/{path}"))
            .header("content-type", "application/json")
            .header("x-api-key", "api")
            .body(Body::from(body))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            expected,
            "{path}"
        );
    }
}

#[test]
fn platform_language_defaults_and_speech_override_are_independent() {
    let cfg = config(&[
        ("DISCORD_DEFAULT_LANG_A", "EN"),
        ("DISCORD_DEFAULT_LANG_B", "de"),
        ("TTS_VOICE", "custom"),
        ("TTS_VOICES", "ja=demo, en=alternate"),
    ])
    .unwrap();
    assert_eq!(
        (&*cfg.discord_default_lang_a, &*cfg.discord_default_lang_b),
        ("en", "de")
    );
    assert_eq!(&cfg.telegram_default_lang_a, "es");
    assert_eq!(cfg.tts_voice_for("ja"), "demo");
    assert_eq!(cfg.tts_voice_for("en"), "alternate");
    assert_eq!(cfg.tts_voice_for("ru"), "custom");
    assert_eq!(config(&[]).unwrap().tts_voice_for("ru"), "onyx");
    for field in [
        ("DISCORD_DEFAULT_LANG_B", "es"),
        ("TTS_VOICES", "invalid"),
        ("TTS_VOICES", "ja=x,JA=y"),
        ("TTS_VOICES", "en="),
    ] {
        assert!(config(&[field]).is_err());
    }
    assert!(config(&[]).unwrap().server_addr().ip().is_loopback());
}

#[test]
fn invalid_provider_settings_stop_the_real_binary_before_database_access() {
    let sandbox = std::env::temp_dir().join(format!("quip-startup-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&sandbox).unwrap();
    std::fs::write(sandbox.join(".env"), "").unwrap();
    for (key, target) in [
        ("WHISPER_BASE_URL", "invalid"),
        ("TTS_BASE_URL", "https://other.invalid"),
        ("TRANSLATION_FALLBACK_BASE_URL", "https://other.invalid"),
        ("TRANSLATION_FALLBACK2_BASE_URL", "invalid"),
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_legba"))
            .current_dir(&sandbox)
            .env_clear()
            .env("DATABASE_URL", "invalid")
            .env("AI_ENABLED", "true")
            .env("TRANSLATION_BASE_URL", "https://primary.invalid")
            .env("TRANSLATION_API_KEY", "fixture")
            .env("TRANSLATION_FALLBACK_MODEL", "one")
            .env("TRANSLATION_FALLBACK_BASE_URL", "https://primary.invalid")
            .env("TRANSLATION_FALLBACK2_MODEL", "two")
            .env("TRANSLATION_FALLBACK2_BASE_URL", "https://primary.invalid")
            .env(key, target)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(key), "{key}");
        assert!(!stderr.contains("fixture"));
    }
    std::fs::remove_file(sandbox.join(".env")).unwrap();
    std::fs::remove_dir(sandbox).unwrap();
}

#[tokio::test]
async fn oversized_operator_text_is_rejected_before_provider_access() {
    let app = build_router(AppState::for_tests_with_config(config(&[API]).unwrap()).unwrap());
    for (path, field) in [("translate", "text"), ("chat", "question")] {
        let payload = serde_json::json!({(field):"🙂".repeat(4097),"lang_a":"es","lang_b":"en"});
        let request = Request::post(format!("/guilds/1/{path}"))
            .header("content-type", "application/json")
            .header("x-api-key", "api")
            .body(Body::from(payload.to_string()))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
}
