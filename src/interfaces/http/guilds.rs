use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use serde_json::json;
use tracing::{error, info, instrument};

use crate::{
    app::AppState,
    core::{
        audit::{AuditAction, AuditLog, AuditLogRepository, AuditStatus},
        discord::GuildStructure,
        errors::AppError,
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

/// Error response
#[derive(Debug, Serialize)]
pub struct ErrorResponse {
    pub error: String,
    pub message: String,
}

/// GET /guilds/{guild_id}/structure
#[instrument(skip(state), name = "http.get_guild_structure")]
pub async fn get_guild_structure(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
) -> Result<Json<GuildStructureResponse>, AppErrorResponse> {
    info!(guild_id = %guild_id, "fetching guild structure");

    let structure = state
        .discord
        .get_guild_structure(&guild_id)
        .await
        .map_err(AppErrorResponse)?;

    info!(
        guild_id = %guild_id,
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
        if let Err(e) = repo.create(&audit_log).await {
            error!(error = %e, "failed to create audit log");
        }
    }

    Ok(Json(GuildStructureResponse { structure }))
}

/// POST /guilds/{guild_id}/audit
#[instrument(skip(state), name = "http.audit_guild")]
pub async fn audit_guild(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
) -> Result<Json<AuditResponse>, AppErrorResponse> {
    info!(guild_id = %guild_id, "auditing guild");

    let structure = state
        .discord
        .get_guild_structure(&guild_id)
        .await
        .map_err(AppErrorResponse)?;

    let report = audit_guild_structure(&structure);

    info!(
        guild_id = %guild_id,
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
        if let Err(e) = repo.create(&audit_log).await {
            error!(error = %e, "failed to create audit log");
        }
    }

    Ok(Json(AuditResponse { report }))
}

/// Wrapper for AppError to implement IntoResponse
pub struct AppErrorResponse(pub AppError);

impl From<AppError> for AppErrorResponse {
    fn from(error: AppError) -> Self {
        Self(error)
    }
}

impl IntoResponse for AppErrorResponse {
    fn into_response(self) -> Response {
        let (status, error_type, message) = match &self.0 {
            AppError::Config(msg) => (StatusCode::INTERNAL_SERVER_ERROR, "config", msg.clone()),
            AppError::Database(err) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "database",
                err.to_string(),
            ),
            AppError::Migration(err) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "migration",
                err.to_string(),
            ),
            AppError::HttpClient(err) => (StatusCode::BAD_GATEWAY, "http_client", err.to_string()),
            AppError::Discord(msg) => (StatusCode::BAD_GATEWAY, "discord_api", msg.clone()),
            AppError::Io(err) => (StatusCode::INTERNAL_SERVER_ERROR, "io", err.to_string()),
            AppError::NotFound(msg) => (StatusCode::NOT_FOUND, "not_found", msg.clone()),
            AppError::Validation(msg) => {
                (StatusCode::UNPROCESSABLE_ENTITY, "validation", msg.clone())
            }
            AppError::Unauthorized(msg) => (StatusCode::UNAUTHORIZED, "unauthorized", msg.clone()),
            AppError::PlanNotConfirmed(id) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "plan_not_confirmed",
                format!("Plan {} is not confirmed", id),
            ),
            AppError::PlanNotFound(id) => (
                StatusCode::NOT_FOUND,
                "plan_not_found",
                format!("Plan {} not found", id),
            ),
            AppError::Json(err) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "json_error",
                err.to_string(),
            ),
        };

        error!(
            error_type = error_type,
            message = %message,
            "request failed"
        );

        let body = Json(ErrorResponse {
            error: error_type.to_owned(),
            message,
        });

        (status, body).into_response()
    }
}
