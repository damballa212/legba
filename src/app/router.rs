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
    let protected = Router::new()
        // Guild info & audit
        .route(
            "/guilds/{guild_id}/structure",
            get(guilds::get_guild_structure),
        )
        .route("/guilds/{guild_id}/audit", post(guilds::audit_guild))
        // Audit logs — Fase 5
        .route("/guilds/{guild_id}/audit-logs", get(audit::get_audit_logs))
        // Plans — Fase 3
        .route("/guilds/{guild_id}/plans", post(plans::create_plan))
        .route("/guilds/{guild_id}/plans/{plan_id}", get(plans::get_plan))
        .route(
            "/guilds/{guild_id}/plans/{plan_id}/dry-run",
            post(plans::dry_run),
        )
        // Plans — Fase 4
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
        // Plans — Fase 6
        .route(
            "/guilds/{guild_id}/plans/generate",
            post(plans::generate_plan),
        )
        // Plans — Ask (natural language)
        .route("/guilds/{guild_id}/plans/ask", post(plans::ask_plan))
        // AI — Fase 7
        .route(
            "/guilds/{guild_id}/ai/analyze-audit",
            post(ai::analyze_audit),
        )
        .route("/guilds/{guild_id}/agent", post(agent::run_agent))
        // Translation — Fase traducción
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
        .route_layer(from_fn_with_state(
            state.clone(),
            crate::core::auth::require_admin_api_key,
        ));

    Router::new()
        .route("/health", get(health))
        .route("/telegram/webhook", post(telegram::telegram_webhook))
        .merge(protected)
        .with_state(state)
}
