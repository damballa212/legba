use axum::{
    Router,
    middleware::from_fn_with_state,
    routing::{get, post},
};

use crate::{
    app::AppState,
    interfaces::{
        http::{
            agent, ai, audit, chat, guilds, health::health, plans, transcribe, transcribe_live,
            translate,
        },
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
        let mut protected = translation_routes().route_layer(axum::middleware::from_fn(bound_api));
        if config.discord_admin_enabled && state.discord.is_some() {
            protected = protected.merge(discord_admin_routes());
        }
        router = router.merge(protected.route_layer(from_fn_with_state(
            state.clone(),
            crate::core::auth::require_admin_api_key,
        )));
    }
    router.with_state(state)
}

fn discord_admin_routes() -> Router<AppState> {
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
            post(transcribe_live::transcribe_live),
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
