use legba::core::{
    chat::answer_bilingual,
    config::AppConfig,
    translation::{
        TranslationPlatform, TranslationRequest, TranslationSourceType, providers::call_model,
        service,
    },
};
use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_partial_json, header, method, path},
};

async fn isolated_server() -> MockServer {
    // Each test owns a Tokio runtime. Avoid reusing a pooled mock address
    // while the shared HTTP client still has connections to the old runtime.
    MockServer::builder().start().await
}

fn config(settings: &[(&str, &str)]) -> AppConfig {
    AppConfig::from_pairs(
        [
            ("DATABASE_URL", "unused"),
            ("DISCORD_BOT_TOKEN", "unused"),
            ("API_ADMIN_TOKEN", "unused"),
            ("AI_ENABLED", "true"),
        ]
        .into_iter()
        .chain(settings.iter().copied()),
    )
    .unwrap()
}

#[test]
fn empty_settings_inherit_and_default_ports_match() {
    let cfg = config(&[
        ("AI_BASE_URL", "https://EXAMPLE.org:443/api"),
        ("OPENAI_API_KEY", "fixture"),
        ("AI_MODEL", "chat"),
        ("TRANSLATION_API_KEY", " "),
        ("TRANSLATION_BASE_URL", " "),
        ("TRANSLATION_MODEL", ""),
        ("TRANSLATION_FALLBACK_BASE_URL", ""),
        ("TRANSLATION_FALLBACK2_BASE_URL", " "),
        ("WHISPER_BASE_URL", "https://example.org/audio"),
        ("WHISPER_MODEL", ""),
        ("TTS_BASE_URL", ""),
        ("TTS_API_KEY", " "),
        ("TTS_MODEL", ""),
    ]);
    assert_eq!(cfg.translation_model, "chat");
    assert_eq!(cfg.translation_base_url, cfg.ai_base_url);
    assert_eq!(cfg.translation_fallback_base_url, cfg.ai_base_url);
    assert_eq!(cfg.translation_fallback2_base_url, cfg.ai_base_url);
    let (key, url, model) = cfg.whisper_credentials().unwrap();
    assert!(key.ct_eq("fixture"));
    assert_eq!((url, model), ("https://example.org/audio", "whisper-1"));
    assert!(cfg.tts_credentials().is_none());
}

#[test]
fn voice_keys_stay_with_their_origins() {
    for target in [
        "http://example.org",
        "https://example.org:444",
        "https://example.org.invalid",
        "https://user@example.org",
        "invalid",
    ] {
        let cfg = config(&[
            ("TRANSLATION_BASE_URL", "https://example.org/v1"),
            ("TRANSLATION_API_KEY", "text"),
            ("WHISPER_BASE_URL", target),
            ("TTS_BASE_URL", target),
        ]);
        assert!(cfg.whisper_credentials().is_none());
        assert!(cfg.tts_credentials().is_none());
    }
    let cfg = config(&[
        ("TRANSLATION_BASE_URL", "https://example.org/v1"),
        ("TRANSLATION_API_KEY", "text"),
        ("WHISPER_BASE_URL", "https://listen.example.org"),
        ("WHISPER_API_KEY", "listen"),
        ("WHISPER_MODEL", "transcribe"),
        ("TTS_BASE_URL", "https://speak.example.org"),
        ("TTS_API_KEY", "speak"),
        ("TTS_MODEL", "speech"),
    ]);
    let (key, url, model) = cfg.whisper_credentials().unwrap();
    assert!(key.ct_eq("listen"));
    assert_eq!((url, model), ("https://listen.example.org", "transcribe"));
    let (key, url, model) = cfg.tts_credentials().unwrap();
    assert!(key.ct_eq("speak"));
    assert_eq!((url, model), ("https://speak.example.org", "speech"));
}

#[tokio::test]
async fn foreign_translation_endpoint_cannot_inherit_ai_key() {
    let target = isolated_server().await;
    let cfg = config(&[
        ("OPENAI_API_KEY", "global"),
        ("TRANSLATION_BASE_URL", &target.uri()),
    ]);
    assert!(cfg.whisper_credentials().is_none());
    assert!(cfg.tts_credentials().is_none());
    assert!(answer_bilingual(&cfg, "hello", "es", "en").await.is_err());
    assert!(target.received_requests().await.unwrap().is_empty());
}

async fn expect_call(
    server: &MockServer,
    model: &str,
    auth: &'static str,
    response: ResponseTemplate,
) {
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(header("authorization", auth))
        .and(body_partial_json(json!({"model":model})))
        .respond_with(response)
        .expect(1)
        .mount(server)
        .await;
}

fn success(content: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"choices":[{"message":{"content":content}}]}))
}

#[tokio::test]
async fn gpt_six_uses_supported_reasoning_without_sampling_parameters() {
    let server = isolated_server().await;
    for (model, requested, effort) in [
        ("gpt-6.3-astra", "none", "low"),
        ("gpt-6.2-sol", "none", "low"),
        ("gpt-6.2-sol", "medium", "medium"),
        ("gpt-6-luna", "none", "none"),
        ("openai/gpt-6.3-astra", "none", "low"),
    ] {
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .and(body_partial_json(
                json!({"model":model,"reasoning_effort":effort,"max_completion_tokens":2000}),
            ))
            .and(|r: &wiremock::Request| {
                let body: serde_json::Value = r.body_json().unwrap();
                body.get("temperature").is_none()
                    && body.get("max_tokens").is_none()
                    && body["response_format"]["type"] == "json_schema"
            })
            .respond_with(success(r#"{"translated":"Hola","source_lang":"en"}"#))
            .expect(1)
            .mount(&server)
            .await;
        let cfg = config(&[
            ("AI_BASE_URL", &server.uri()),
            ("OPENAI_API_KEY", "fixture"),
            ("TRANSLATION_MODEL", model),
            ("TRANSLATION_REASONING_EFFORT", requested),
        ]);
        let req = TranslationRequest {
            text: "Hello".into(),
            lang_a: "es".into(),
            lang_b: "en".into(),
            extra_langs: vec![],
            channel_id: String::new(),
            user_id: None,
            display_name: None,
            message_id: None,
            platform: TranslationPlatform::Api,
            source_type: TranslationSourceType::Text,
            db_context_timeout: None,
        };
        assert_eq!(
            service::translate(&cfg, None, &req)
                .await
                .unwrap()
                .model_used,
            model
        );
    }
}

#[tokio::test]
async fn medium_is_sent_for_primary_bilingual_answers() {
    let server = isolated_server().await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(body_partial_json(
            json!({"model":"gpt-6.2-sol","reasoning_effort":"medium"}),
        ))
        .respond_with(success(r#"{"es":"hola","en":"hello"}"#))
        .expect(1)
        .mount(&server)
        .await;
    let cfg = config(&[
        ("AI_BASE_URL", &server.uri()),
        ("OPENAI_API_KEY", "fixture"),
        ("TRANSLATION_MODEL", "gpt-6.2-sol"),
        ("TRANSLATION_REASONING_EFFORT", "medium"),
    ]);
    assert_eq!(
        answer_bilingual(&cfg, "hello", "es", "en")
            .await
            .unwrap()
            .model_used,
        "gpt-6.2-sol"
    );
}

#[tokio::test]
async fn effort_override_only_affects_primary_reasoning_translations() {
    let server = isolated_server().await;
    let uri = server.uri();
    for (model, effort, response) in [
        ("gpt-5", "none", ResponseTemplate::new(503)),
        (
            "o3",
            "low",
            success(r#"{"translated":"Hola","source_lang":"en"}"#),
        ),
        ("gpt-5", "low", success(r#"{"es":"hola","en":"hello"}"#)),
    ] {
        Mock::given(method("POST"))
            .and(body_partial_json(
                json!({"model":model,"reasoning_effort":effort}),
            ))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
    }
    let cfg = config(&[
        ("AI_BASE_URL", &uri),
        ("OPENAI_API_KEY", "fixture"),
        ("TRANSLATION_MODEL", "gpt-5"),
        ("TRANSLATION_REASONING_EFFORT", "none"),
        ("TRANSLATION_FALLBACK_MODEL", "o3"),
    ]);
    let req = TranslationRequest {
        text: "Hello".into(),
        lang_a: "es".into(),
        lang_b: "en".into(),
        extra_langs: vec![],
        channel_id: String::new(),
        user_id: None,
        display_name: None,
        message_id: None,
        platform: TranslationPlatform::Api,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };
    assert_eq!(
        service::translate(&cfg, None, &req)
            .await
            .unwrap()
            .model_used,
        "o3"
    );
    assert_eq!(
        answer_bilingual(&cfg, "hello", "es", "en")
            .await
            .unwrap()
            .model_used,
        "gpt-5"
    );
}

#[test]
fn invalid_effort_is_rejected_at_startup() {
    assert!(
        AppConfig::from_pairs([
            ("DATABASE_URL", "unused"),
            ("TRANSLATION_REASONING_EFFORT", "unsupported"),
        ])
        .is_err()
    );
}

#[tokio::test]
async fn chat_uses_the_configured_fallback_and_keeps_gemini_prefix_on_proxy() {
    let ai = isolated_server().await;
    let primary = isolated_server().await;
    let fallback = isolated_server().await;
    expect_call(
        &primary,
        "gemini-proxy",
        "Bearer text",
        ResponseTemplate::new(503),
    )
    .await;
    expect_call(
        &fallback,
        "backup",
        "Bearer backup",
        success(r#"{"es":"hola","en":"hello"}"#),
    )
    .await;
    let cfg = config(&[
        ("AI_BASE_URL", &ai.uri()),
        ("OPENAI_API_KEY", "global"),
        ("TRANSLATION_BASE_URL", &primary.uri()),
        ("TRANSLATION_API_KEY", "text"),
        ("TRANSLATION_MODEL", "gemini-proxy"),
        ("TRANSLATION_FALLBACK_MODEL", "backup"),
        ("TRANSLATION_FALLBACK_API_KEY", "backup"),
        ("TRANSLATION_FALLBACK_BASE_URL", &fallback.uri()),
    ]);
    assert!(cfg.tts_credentials().is_none());
    assert!(cfg.whisper_credentials().is_none());
    let reply = answer_bilingual(&cfg, "hello", "es", "en").await.unwrap();
    assert_eq!(reply.model_used, "backup");
    assert!(ai.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn translation_skips_unsafe_fallback_and_reuses_ai_key_on_its_origin() {
    let primary = isolated_server().await;
    let skipped = isolated_server().await;
    let ai = isolated_server().await;
    expect_call(&primary, "first", "Bearer text", ResponseTemplate::new(500)).await;
    expect_call(
        &ai,
        "last",
        "Bearer global",
        success(r#"{"translated":"Hola mundo","source_lang":"ru"}"#),
    )
    .await;
    let cfg = config(&[
        ("AI_BASE_URL", &ai.uri()),
        ("OPENAI_API_KEY", "global"),
        ("TRANSLATION_BASE_URL", &primary.uri()),
        ("TRANSLATION_MODEL", "first"),
        ("TRANSLATION_API_KEY", "text"),
        ("TRANSLATION_FALLBACK_MODEL", "skip"),
        ("TRANSLATION_FALLBACK_BASE_URL", &skipped.uri()),
        ("TRANSLATION_FALLBACK2_MODEL", "last"),
        ("TRANSLATION_FALLBACK2_BASE_URL", " "),
    ]);
    let req = TranslationRequest {
        text: "Привет мир".into(),
        lang_a: "ru".into(),
        lang_b: "es".into(),
        extra_langs: vec![],
        channel_id: String::new(),
        user_id: None,
        display_name: None,
        message_id: None,
        platform: TranslationPlatform::Api,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };
    let result = service::translate(&cfg, None, &req).await.unwrap();
    assert_eq!(result.model_used, "last");
    assert!(skipped.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn provider_errors_hide_body_and_url_and_do_not_follow_redirects() {
    let server = isolated_server().await;
    let other = isolated_server().await;
    for response in [
        ResponseTemplate::new(307).insert_header("location", other.uri().as_str()),
        ResponseTemplate::new(403).set_body_string("private-body"),
        ResponseTemplate::new(200).set_body_string("private-body"),
    ] {
        server.reset().await;
        expect_call(&server, "test", "Bearer fixture", response).await;
        let error = call_model("test", &server.uri(), "fixture", &[])
            .await
            .unwrap_err();
        let detail = format!("{error:?}");
        for marker in ["private-body", "fixture", "http://"] {
            assert!(!detail.contains(marker));
        }
    }
    assert!(other.received_requests().await.unwrap().is_empty());
}

fn chat_config(primary: &str, backup: &str) -> AppConfig {
    config(&[
        ("TRANSLATION_BASE_URL", primary),
        ("TRANSLATION_MODEL", "primary"),
        ("TRANSLATION_API_KEY", "text"),
        ("TRANSLATION_FALLBACK_BASE_URL", backup),
        ("TRANSLATION_FALLBACK_MODEL", "backup"),
        ("TRANSLATION_FALLBACK_API_KEY", "backup"),
    ])
}

const ANSWERS: &str = r#"{"es":"hola","en":"hello"}"#;

#[tokio::test]
async fn chat_recovers_from_connection_failure() {
    // Reserve a local port without listening so the connection is refused.
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let unavailable = format!("http://{}", socket.local_addr().unwrap());
    let backup = isolated_server().await;
    expect_call(&backup, "backup", "Bearer backup", success(ANSWERS)).await;
    let cfg = chat_config(&unavailable, &backup.uri());
    let reply = answer_bilingual(&cfg, "hello", "es", "en").await.unwrap();
    assert_eq!(reply.model_used, "backup");
}

#[tokio::test]
async fn rate_limit_recovery_stops_before_backup() {
    let primary = isolated_server().await;
    let backup = isolated_server().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&primary)
        .await;
    expect_call(&primary, "primary", "Bearer text", success(ANSWERS)).await;
    let cfg = chat_config(&primary.uri(), &backup.uri());
    let reply = answer_bilingual(&cfg, "hello", "es", "en").await.unwrap();
    assert_eq!(reply.model_used, "primary");
    assert_eq!(primary.received_requests().await.unwrap().len(), 2);
    assert!(backup.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn persistent_rate_limit_has_a_bounded_retry() {
    let primary = isolated_server().await;
    let backup = isolated_server().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429))
        .expect(2)
        .mount(&primary)
        .await;
    expect_call(&backup, "backup", "Bearer backup", success(ANSWERS)).await;
    let cfg = chat_config(&primary.uri(), &backup.uri());
    let reply = answer_bilingual(&cfg, "hello", "es", "en").await.unwrap();
    assert_eq!(reply.model_used, "backup");
}

#[tokio::test]
async fn invalid_chat_answers_switch_models_without_replay() {
    for content in [
        "invalid",
        r#"{"es":"hola","fr":"bonjour"}"#,
        r#"{"es":" ","en":"hello"}"#,
    ] {
        let primary = isolated_server().await;
        let backup = isolated_server().await;
        expect_call(&primary, "primary", "Bearer text", success(content)).await;
        expect_call(&backup, "backup", "Bearer backup", success(ANSWERS)).await;
        let cfg = chat_config(&primary.uri(), &backup.uri());
        let reply = answer_bilingual(&cfg, "hello", "es", "en").await.unwrap();
        assert_eq!(reply.model_used, "backup");
        assert_eq!(reply.answer_a, "hola");
    }
}

#[tokio::test]
async fn invalid_translation_skips_duplicate_slot_and_recovers() {
    use legba::core::translation::{ModelSlot, call_translation_with_fallback};
    let server = isolated_server().await;
    let url = server.uri();
    expect_call(
        &server,
        "primary",
        "Bearer text",
        success(r#"{"translated":"Hola mundo"}"#),
    )
    .await;
    expect_call(
        &server,
        "backup",
        "Bearer backup",
        success(r#"{"translated":"Hola mundo","source_lang":"ru"}"#),
    )
    .await;
    let last = ModelSlot {
        model: "backup",
        base_url: &url,
        api_key: "backup",
    };
    let (result, model) = call_translation_with_fallback(
        "primary",
        Some("primary"),
        &url,
        "text",
        &format!("{url}/"),
        "text",
        Some(&last),
        &[],
        "Привет мир",
        "ru",
        "es",
    )
    .await
    .unwrap();
    assert_eq!(model, "backup");
    assert_eq!(result.translated, "Hola mundo");
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn long_retry_after_switches_provider_without_replaying() {
    let primary = isolated_server().await;
    let backup = isolated_server().await;
    expect_call(
        &primary,
        "primary",
        "Bearer text",
        ResponseTemplate::new(429).insert_header("retry-after", "60"),
    )
    .await;
    expect_call(&backup, "backup", "Bearer backup", success(ANSWERS)).await;
    let cfg = chat_config(&primary.uri(), &backup.uri());
    let reply = answer_bilingual(&cfg, "hello", "es", "en").await.unwrap();
    assert_eq!(reply.model_used, "backup");
}
