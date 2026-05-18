use sqlx::PgPool;
use time::OffsetDateTime;
use tracing::instrument;

use crate::core::{
    audit::models::{AuditAction, AuditLog, AuditLogQuery, AuditStatus},
    errors::{AppError, AppResult},
};

/// Repository for audit log operations
pub struct AuditLogRepository {
    pool: PgPool,
}

impl AuditLogRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Create a new audit log entry
    #[instrument(skip(self, log), fields(log_id = %log.id, guild_id = %log.guild_id, action = ?log.action))]
    pub async fn create(&self, log: &AuditLog) -> AppResult<()> {
        let action_str = serde_json::to_string(&log.action)?;
        let status_str = serde_json::to_string(&log.status)?;

        sqlx::query(
            r#"
            INSERT INTO guilds (id, name, updated_at)
            VALUES ($1, $2, now())
            ON CONFLICT (id) DO UPDATE SET updated_at = now()
            "#,
        )
        .bind(&log.guild_id)
        .bind(&log.guild_id)
        .execute(&self.pool)
        .await?;

        sqlx::query(
            r#"
            INSERT INTO audit_logs (id, guild_id, actor_user_id, action, status, metadata, created_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            "#,
        )
        .bind(log.id)
        .bind(&log.guild_id)
        .bind(&log.actor_user_id)
        .bind(action_str)
        .bind(status_str)
        .bind(&log.metadata)
        .bind(log.created_at)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    /// Get audit logs for a guild with filters and pagination
    #[instrument(skip(self))]
    pub async fn get_by_guild(
        &self,
        guild_id: &str,
        query: &AuditLogQuery,
    ) -> AppResult<Vec<AuditLog>> {
        let mut sql = String::from(
            r#"
            SELECT id, guild_id, actor_user_id, action, status, metadata, created_at
            FROM audit_logs
            WHERE guild_id = $1
            "#,
        );

        let mut param_count = 1;

        // Add action filter
        if query.action.is_some() {
            param_count += 1;
            sql.push_str(&format!(" AND action = ${}", param_count));
        }

        // Add status filter
        if query.status.is_some() {
            param_count += 1;
            sql.push_str(&format!(" AND status = ${}", param_count));
        }

        // Add actor filter
        if query.actor_user_id.is_some() {
            param_count += 1;
            sql.push_str(&format!(" AND actor_user_id = ${}", param_count));
        }

        // Add date range filters
        if query.start_date.is_some() {
            param_count += 1;
            sql.push_str(&format!(" AND created_at >= ${}", param_count));
        }

        if query.end_date.is_some() {
            param_count += 1;
            sql.push_str(&format!(" AND created_at <= ${}", param_count));
        }

        // Add ordering and pagination
        sql.push_str(" ORDER BY created_at DESC");
        param_count += 1;
        sql.push_str(&format!(" LIMIT ${}", param_count));
        param_count += 1;
        sql.push_str(&format!(" OFFSET ${}", param_count));

        // Build query
        let mut query_builder = sqlx::query_as::<_, AuditLogRow>(&sql).bind(guild_id);

        // Bind action filter
        if let Some(action) = &query.action {
            let action_str = serde_json::to_string(action)?;
            query_builder = query_builder.bind(action_str);
        }

        // Bind status filter
        if let Some(status) = &query.status {
            let status_str = serde_json::to_string(status)?;
            query_builder = query_builder.bind(status_str);
        }

        // Bind actor filter
        if let Some(actor) = &query.actor_user_id {
            query_builder = query_builder.bind(actor);
        }

        // Bind date filters
        if let Some(start_date) = &query.start_date {
            let start = OffsetDateTime::parse(
                start_date,
                &time::format_description::well_known::Rfc3339,
            )
            .map_err(|e| AppError::Validation(format!("invalid start_date format: {}", e)))?;
            query_builder = query_builder.bind(start);
        }

        if let Some(end_date) = &query.end_date {
            let end =
                OffsetDateTime::parse(end_date, &time::format_description::well_known::Rfc3339)
                    .map_err(|e| AppError::Validation(format!("invalid end_date format: {}", e)))?;
            query_builder = query_builder.bind(end);
        }

        // Bind pagination
        query_builder = query_builder.bind(query.limit()).bind(query.offset());

        let rows = query_builder.fetch_all(&self.pool).await?;

        rows.into_iter().map(|row| row.try_into()).collect()
    }

    /// Count total audit logs for a guild with filters
    #[instrument(skip(self))]
    pub async fn count_by_guild(&self, guild_id: &str, query: &AuditLogQuery) -> AppResult<i64> {
        let mut sql = String::from(
            r#"
            SELECT COUNT(*) as count
            FROM audit_logs
            WHERE guild_id = $1
            "#,
        );

        let mut param_count = 1;

        // Add action filter
        if query.action.is_some() {
            param_count += 1;
            sql.push_str(&format!(" AND action = ${}", param_count));
        }

        // Add status filter
        if query.status.is_some() {
            param_count += 1;
            sql.push_str(&format!(" AND status = ${}", param_count));
        }

        // Add actor filter
        if query.actor_user_id.is_some() {
            param_count += 1;
            sql.push_str(&format!(" AND actor_user_id = ${}", param_count));
        }

        // Add date range filters
        if query.start_date.is_some() {
            param_count += 1;
            sql.push_str(&format!(" AND created_at >= ${}", param_count));
        }

        if query.end_date.is_some() {
            param_count += 1;
            sql.push_str(&format!(" AND created_at <= ${}", param_count));
        }

        // Build query
        let mut query_builder = sqlx::query_scalar::<_, i64>(&sql).bind(guild_id);

        // Bind action filter
        if let Some(action) = &query.action {
            let action_str = serde_json::to_string(action)?;
            query_builder = query_builder.bind(action_str);
        }

        // Bind status filter
        if let Some(status) = &query.status {
            let status_str = serde_json::to_string(status)?;
            query_builder = query_builder.bind(status_str);
        }

        // Bind actor filter
        if let Some(actor) = &query.actor_user_id {
            query_builder = query_builder.bind(actor);
        }

        // Bind date filters
        if let Some(start_date) = &query.start_date {
            let start = OffsetDateTime::parse(
                start_date,
                &time::format_description::well_known::Rfc3339,
            )
            .map_err(|e| AppError::Validation(format!("invalid start_date format: {}", e)))?;
            query_builder = query_builder.bind(start);
        }

        if let Some(end_date) = &query.end_date {
            let end =
                OffsetDateTime::parse(end_date, &time::format_description::well_known::Rfc3339)
                    .map_err(|e| AppError::Validation(format!("invalid end_date format: {}", e)))?;
            query_builder = query_builder.bind(end);
        }

        let count = query_builder.fetch_one(&self.pool).await?;

        Ok(count)
    }
}

/// Database row for audit logs
#[derive(sqlx::FromRow)]
struct AuditLogRow {
    id: uuid::Uuid,
    guild_id: String,
    actor_user_id: Option<String>,
    action: String,
    status: String,
    metadata: serde_json::Value,
    created_at: OffsetDateTime,
}

impl TryFrom<AuditLogRow> for AuditLog {
    type Error = AppError;

    fn try_from(row: AuditLogRow) -> Result<Self, Self::Error> {
        let action: AuditAction = serde_json::from_str(&row.action)?;
        let status: AuditStatus = serde_json::from_str(&row.status)?;

        Ok(AuditLog {
            id: row.id,
            guild_id: row.guild_id,
            actor_user_id: row.actor_user_id,
            action,
            status,
            metadata: row.metadata,
            created_at: row.created_at,
        })
    }
}
