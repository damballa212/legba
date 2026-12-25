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
    let target = MockServer::start().await;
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
async fn chat_uses_the_configured_fallback_and_keeps_gemini_prefix_on_proxy() {
    let ai = MockServer::start().await;
    let primary = MockServer::start().await;
    let fallback = MockServer::start().await;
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
    let primary = MockServer::start().await;
    let skipped = MockServer::start().await;
    let ai = MockServer::start().await;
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
    let server = MockServer::start().await;
    let other = MockServer::start().await;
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
