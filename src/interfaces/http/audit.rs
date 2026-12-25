use axum::{
    Json,
    extract::{Path, Query, State},
};
use tracing::instrument;

use crate::{
    app::AppState,
    core::{
        audit::{AuditLogQuery, AuditLogRepository, AuditLogResponse, PaginationInfo},
        errors::AppError,
    },
};

// Audit has historically returned 400 for validation errors.
pub type AppErrorResponse = super::AppErrorResponse<true>;

/// Get audit logs for a guild
#[instrument(skip_all)]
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
