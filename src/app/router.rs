use axum::{
    Router,
    middleware::from_fn_with_state,
    routing::{get, post},
};

use crate::{
    app::AppState,
    interfaces::{
        http::{chat, health::health, transcribe, transcribe_live, translate},
        telegram,
    },
};

pub fn build_router(state: AppState) -> Router {
    let mut router = Router::new().route("/health", get(health));
    let config = &state.config;
    if config.telegram_bot_token.is_some() && config.telegram_webhook_secret.is_some() {
        router = router.route("/telegram/webhook", post(telegram::telegram_webhook));
    }
    if config
        .api_admin_token
        .as_ref()
        .is_some_and(|token| !token.expose_secret().trim().is_empty())
    {
        let protected = translation_routes().route_layer(axum::middleware::from_fn(bound_api));
        router = router.merge(protected.route_layer(from_fn_with_state(
            state.clone(),
            crate::core::auth::require_admin_api_key,
        )));
    }
    router.with_state(state)
}

fn translation_routes() -> Router<AppState> {
    Router::new()
        .route("/guilds/{guild_id}/translate", post(translate::translate))
        .route("/guilds/{guild_id}/chat", post(chat::chat))
        .route(
            "/guilds/{guild_id}/transcribe",
            post(transcribe::transcribe),
        )
        .route(
            "/guilds/{guild_id}/transcribe-live",
            post(transcribe_live::transcribe_live).layer(axum::extract::DefaultBodyLimit::max(
                crate::core::audio::MAX_BASE64_BYTES + 64 * 1024,
            )),
        )
}

async fn bound_api(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    static CAP: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
    let Ok(_slot) = CAP.try_acquire() else {
        return axum::http::StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn removed_server_management_routes_return_404_even_with_credentials() {
        let router = build_router(AppState::for_tests());
        for (method, path) in [
            ("GET", "structure"),
            ("GET", "audit-logs"),
            ("POST", "audit"),
            ("POST", "transcribe-and-post"),
            ("POST", "plans"),
            ("GET", "plans/invalid"),
            ("POST", "plans/invalid/dry-run"),
            ("POST", "plans/invalid/confirm"),
            ("POST", "plans/invalid/apply"),
            ("POST", "plans/invalid/rollback"),
            ("POST", "plans/generate"),
            ("POST", "plans/ask"),
            ("POST", "ai/analyze-audit"),
            ("POST", "agent"),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(format!("/guilds/1/{path}"))
                .header("x-api-key", "test-admin-token")
                .header("x-discord-access-token", "fixture")
                .body(Body::empty())
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }
}
