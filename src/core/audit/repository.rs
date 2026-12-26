use serde::{Serialize, de::DeserializeOwned};
use sqlx::{PgPool, Postgres, QueryBuilder};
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
        let action_str = storage_key(&log.action)?;
        let status_str = storage_key(&log.status)?;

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
        let mut sql = filtered_logs(
            "SELECT id, guild_id, actor_user_id, action, status, metadata, created_at",
            guild_id,
            query,
        )?;
        sql.push(" ORDER BY created_at DESC, id DESC LIMIT ")
            .push_bind(query.limit())
            .push(" OFFSET ")
            .push_bind(query.offset());
        let rows = sql
            .build_query_as::<AuditLogRow>()
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    /// Count matching rows before pagination.
    #[instrument(skip(self))]
    pub async fn count_by_guild(&self, guild_id: &str, query: &AuditLogQuery) -> AppResult<i64> {
        let mut sql = filtered_logs("SELECT COUNT(*)", guild_id, query)?;
        Ok(sql
            .build_query_scalar::<i64>()
            .fetch_one(&self.pool)
            .await?)
    }
}

// Unit enums use the same snake_case keys as the public JSON API.
fn storage_key(value: &impl Serialize) -> AppResult<String> {
    Ok(serde_json::from_value(serde_json::to_value(value)?)?)
}

fn read_key<T: DeserializeOwned>(key: String) -> AppResult<T> {
    if key.starts_with('"') {
        Ok(serde_json::from_str(&key)?)
    } else {
        Ok(serde_json::from_value(serde_json::Value::String(key))?)
    }
}

fn filtered_logs<'a>(
    select: &'static str,
    guild_id: &'a str,
    query: &'a AuditLogQuery,
) -> AppResult<QueryBuilder<'a, Postgres>> {
    let mut sql = QueryBuilder::new(select);
    sql.push(" FROM audit_logs WHERE guild_id = ")
        .push_bind(guild_id);
    // Older repository writes included JSON quotes. Match both forms without changing old rows.
    for (column, key) in [
        (
            "action",
            query.action.as_ref().map(storage_key).transpose()?,
        ),
        (
            "status",
            query.status.as_ref().map(storage_key).transpose()?,
        ),
    ] {
        if let Some(key) = key {
            let quoted = serde_json::to_string(&key)?;
            sql.push(" AND ")
                .push(column)
                .push(" IN (")
                .push_bind(key)
                .push(", ")
                .push_bind(quoted)
                .push(")");
        }
    }
    if let Some(actor) = &query.actor_user_id {
        sql.push(" AND actor_user_id = ").push_bind(actor);
    }
    for (field, operator, date) in [
        ("start_date", ">=", &query.start_date),
        ("end_date", "<=", &query.end_date),
    ] {
        if let Some(date) = date {
            let timestamp =
                OffsetDateTime::parse(date, &time::format_description::well_known::Rfc3339)
                    .map_err(|e| AppError::Validation(format!("invalid {field} format: {e}")))?;
            sql.push(" AND created_at ")
                .push(operator)
                .push(" ")
                .push_bind(timestamp);
        }
    }
    Ok(sql)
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
        let action: AuditAction = read_key(row.action)?;
        let status: AuditStatus = read_key(row.status)?;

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
