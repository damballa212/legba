use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use legba::{
    app::{AppState, build_router},
    core::{
        config::AppConfig,
        discord::{DISCORD_API_BASE, DiscordClient},
    },
};
use tower::ServiceExt;

#[tokio::test]
async fn health_returns_service_status() {
    let state = AppState::for_tests();
    let app = build_router(state);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(value["status"], "ok");
    assert_eq!(value["service"], "legba");
}

#[test]
fn config_requires_only_database_url() {
    let err = AppConfig::from_pairs([
        ("APP_HOST", "127.0.0.1"),
        ("APP_PORT", "8080"),
        ("RUST_LOG", "info"),
    ])
    .unwrap_err();

    let message = err.to_string();
    assert!(!message.contains("API_ADMIN_TOKEN"));
    assert!(message.contains("DATABASE_URL"));
    assert!(!message.contains("DISCORD_BOT_TOKEN"));
}

#[test]
fn config_from_env_parses_server_address() {
    let config = AppConfig::from_pairs([
        ("APP_HOST", "127.0.0.1"),
        ("APP_PORT", "9090"),
        (
            "DATABASE_URL",
            "postgres://postgres:postgres@localhost:5432/legba",
        ),
        ("DISCORD_BOT_TOKEN", "test-token"),
        ("API_ADMIN_TOKEN", "admin-token"),
        ("RUST_LOG", "debug"),
    ])
    .unwrap();

    assert_eq!(config.server_addr().to_string(), "127.0.0.1:9090");
    assert_eq!(
        config.database_url.expose_secret(),
        "postgres://postgres:postgres@localhost:5432/legba"
    );
    assert_eq!(
        config.discord_bot_token.as_ref().unwrap().expose_secret(),
        "test-token"
    );
    assert_eq!(
        config.api_admin_token.as_ref().unwrap().expose_secret(),
        "admin-token"
    );
    assert_eq!(config.rust_log, "debug");
}

#[test]
fn discord_client_targets_discord_api_without_leaking_token_in_debug() {
    let client = DiscordClient::new("super-secret-token".to_owned()).unwrap();

    assert_eq!(client.base_url(), DISCORD_API_BASE);
    assert!(!format!("{client:?}").contains("super-secret-token"));
}

#[tokio::test]
async fn health_does_not_require_api_token() {
    let state = AppState::for_tests();
    let app = build_router(state);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn operator_auth_precedes_translation_body_parsing() {
    let app = build_router(AppState::for_tests());
    for (header, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some("Bearer invalid"), StatusCode::UNAUTHORIZED),
        (Some("Bearer test-admin-token"), StatusCode::BAD_REQUEST),
    ] {
        let mut request =
            Request::post("/guilds/123/translate").header("content-type", "application/json");
        if let Some(value) = header {
            request = request.header("authorization", value);
        }
        let response = app
            .clone()
            .oneshot(request.body(Body::from("{")).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
    }
}
