use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
use tracing::instrument;

use crate::{
    app::AppState,
    core::{
        audit::{AuditLogQuery, AuditLogRepository, AuditLogResponse, PaginationInfo},
        errors::AppError,
    },
};

/// Get audit logs for a guild
#[instrument(skip(state))]
pub async fn get_audit_logs(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
    Query(query): Query<AuditLogQuery>,
) -> Result<Json<AuditLogResponse>, AppErrorResponse> {
    let pool = state
        .db
        .ok_or_else(|| AppError::Config("Database not configured".to_string()))?;
    let repo = AuditLogRepository::new(pool);

    // Get logs and count in parallel
    let (logs, total_count) = tokio::try_join!(
        repo.get_by_guild(&guild_id, &query),
        repo.count_by_guild(&guild_id, &query)
    )?;

    let pagination = PaginationInfo::new(query.page, query.page_size, total_count);

    Ok(Json(AuditLogResponse { logs, pagination }))
}

/// Response wrapper for errors
pub struct AppErrorResponse(AppError);

impl From<AppError> for AppErrorResponse {
    fn from(err: AppError) -> Self {
        Self(err)
    }
}

impl IntoResponse for AppErrorResponse {
    fn into_response(self) -> Response {
        let (status, error_type, message) = match self.0 {
            AppError::Config(msg) => (StatusCode::INTERNAL_SERVER_ERROR, "config", msg),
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
            AppError::Discord(msg) => (StatusCode::BAD_GATEWAY, "discord_api", msg),
            AppError::Io(err) => (StatusCode::INTERNAL_SERVER_ERROR, "io", err.to_string()),
            AppError::Validation(msg) => (StatusCode::BAD_REQUEST, "validation", msg),
            AppError::Unauthorized(msg) => (StatusCode::UNAUTHORIZED, "unauthorized", msg),
            AppError::PlanNotFound(id) => (
                StatusCode::NOT_FOUND,
                "plan_not_found",
                format!("Plan {} not found", id),
            ),
            AppError::PlanNotConfirmed(id) => (
                StatusCode::BAD_REQUEST,
                "plan_not_confirmed",
                format!("Plan {} must be confirmed before applying", id),
            ),
            AppError::Json(err) => (StatusCode::INTERNAL_SERVER_ERROR, "json", err.to_string()),
            AppError::NotFound(msg) => (StatusCode::NOT_FOUND, "not_found", msg),
        };

        let body = Json(json!({
            "error": error_type,
            "message": message,
        }));

        (status, body).into_response()
    }
}
