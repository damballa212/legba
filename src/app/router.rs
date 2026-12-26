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
        #[cfg(feature = "discord-admin")]
        let protected = if config.discord_admin_enabled && state.discord.is_some() {
            protected.merge(discord_admin_routes().route_layer(from_fn_with_state(
                state.clone(),
                crate::core::auth::discord::require_owner,
            )))
        } else {
            protected
        };
        router = router.merge(protected.route_layer(from_fn_with_state(
            state.clone(),
            crate::core::auth::require_admin_api_key,
        )));
    }
    router.with_state(state)
}

#[cfg(feature = "discord-admin")]
fn discord_admin_routes() -> Router<AppState> {
    use crate::interfaces::http::{agent, ai, audit, guilds, plans};
    Router::new()
        .route(
            "/guilds/{guild_id}/structure",
            get(guilds::get_guild_structure),
        )
        .route("/guilds/{guild_id}/audit", post(guilds::audit_guild))
        .route("/guilds/{guild_id}/audit-logs", get(audit::get_audit_logs))
        .route("/guilds/{guild_id}/plans", post(plans::create_plan))
        .route("/guilds/{guild_id}/plans/{plan_id}", get(plans::get_plan))
        .route(
            "/guilds/{guild_id}/plans/{plan_id}/dry-run",
            post(plans::dry_run),
        )
        .route(
            "/guilds/{guild_id}/plans/{plan_id}/confirm",
            post(plans::confirm_plan),
        )
        .route(
            "/guilds/{guild_id}/plans/{plan_id}/apply",
            post(plans::apply_plan),
        )
        .route(
            "/guilds/{guild_id}/plans/{plan_id}/rollback",
            post(plans::rollback),
        )
        .route(
            "/guilds/{guild_id}/plans/generate",
            post(plans::generate_plan),
        )
        // Plans — Ask (natural language)
        .route("/guilds/{guild_id}/plans/ask", post(plans::ask_plan))
        .route(
            "/guilds/{guild_id}/ai/analyze-audit",
            post(ai::analyze_audit),
        )
        .route(
            "/guilds/{guild_id}/transcribe-and-post",
            post(transcribe::transcribe).layer(axum::middleware::from_fn(bound_api)),
        )
        .route("/guilds/{guild_id}/agent", post(agent::run_agent))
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

    #[cfg(feature = "discord-admin")]
    #[tokio::test]
    async fn api_auth_precedes_discord_path_extraction() {
        // Invalid UTF-8 would fail the Path extractor if the inner layer ran first.
        let request = Request::get("/guilds/%FF/structure")
            .body(Body::empty())
            .unwrap();
        let response = build_router(AppState::for_tests())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[cfg(feature = "discord-admin")]
    #[tokio::test]
    async fn api_key_alone_cannot_access_admin_handlers() {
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
                .body(Body::empty())
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
    }

    #[tokio::test]
    async fn disabled_admin_routes_are_absent() {
        let mut state = AppState::for_tests();
        state.config.discord_admin_enabled = false;
        let request = Request::get("/guilds/1/structure")
            .body(Body::empty())
            .unwrap();
        let response = build_router(state).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
