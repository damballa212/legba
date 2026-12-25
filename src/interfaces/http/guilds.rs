use axum::{
    Json,
    extract::{Path, State},
};
use serde::Serialize;
use serde_json::json;
use tracing::{error, info, instrument};

use super::AppErrorResponse;
use crate::{
    app::AppState,
    core::{
        audit::{AuditAction, AuditLog, AuditLogRepository, AuditStatus},
        discord::GuildStructure,
        safety::{AuditReport, audit_guild_structure},
    },
};

/// Response for guild structure endpoint
#[derive(Debug, Serialize)]
pub struct GuildStructureResponse {
    pub structure: GuildStructure,
}

/// Response for audit endpoint
#[derive(Debug, Serialize)]
pub struct AuditResponse {
    pub report: AuditReport,
}

/// GET /guilds/{guild_id}/structure
#[instrument(skip_all, name = "http.get_guild_structure")]
pub async fn get_guild_structure(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
) -> Result<Json<GuildStructureResponse>, AppErrorResponse> {
    info!("fetching guild structure");

    let structure = state
        .discord_client()?
        .get_guild_structure(&guild_id)
        .await
        .map_err(AppErrorResponse)?;

    info!(
        channels = structure.channels.len(),
        categories = structure.categories.len(),
        roles = structure.roles.len(),
        "guild structure retrieved"
    );

    // Log audit entry
    if let Some(pool) = state.db {
        let audit_log = AuditLog::new(&guild_id, AuditAction::FetchStructure, AuditStatus::Success)
            .with_metadata(json!({
                "channels_count": structure.channels.len(),
                "categories_count": structure.categories.len(),
                "roles_count": structure.roles.len(),
            }));

        let repo = AuditLogRepository::new(pool);
        if repo.create(&audit_log).await.is_err() {
            error!("failed to create audit log");
        }
    }

    Ok(Json(GuildStructureResponse { structure }))
}

/// POST /guilds/{guild_id}/audit
#[instrument(skip_all, name = "http.audit_guild")]
pub async fn audit_guild(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
) -> Result<Json<AuditResponse>, AppErrorResponse> {
    info!("auditing guild");

    let structure = state
        .discord_client()?
        .get_guild_structure(&guild_id)
        .await
        .map_err(AppErrorResponse)?;

    let report = audit_guild_structure(&structure);

    info!(
        total_findings = report.summary.total_findings,
        critical = report.summary.critical,
        high = report.summary.high,
        medium = report.summary.medium,
        low = report.summary.low,
        info = report.summary.info,
        "audit completed"
    );

    // Log audit entry
    if let Some(pool) = state.db {
        let audit_log = AuditLog::new(&guild_id, AuditAction::PerformAudit, AuditStatus::Success)
            .with_metadata(json!({
                "findings_count": report.summary.total_findings,
                "critical": report.summary.critical,
                "high": report.summary.high,
                "medium": report.summary.medium,
                "low": report.summary.low,
                "info": report.summary.info,
            }));

        let repo = AuditLogRepository::new(pool);
        if repo.create(&audit_log).await.is_err() {
            error!("failed to create audit log");
        }
    }

    Ok(Json(AuditResponse { report }))
}
