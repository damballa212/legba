//! Durable duplicate suppression for written replies. See docs/delivery.md.
use crate::core::errors::{AppError, AppResult};
use sqlx::PgPool;
use uuid::Uuid;

pub struct Claim {
    pool: PgPool,
    id: Uuid,
}

/// Pass the platform-scoped conversation key and the inbound message ID.
pub async fn claim(pool: &PgPool, channel: &str, message_id: &str) -> AppResult<Option<Claim>> {
    if channel.trim().is_empty()
        || message_id.trim().is_empty()
        || channel.len() > 256
        || message_id.len() > 128
    {
        return Err(AppError::Validation("invalid delivery key".into()));
    }

    // Replacing the token fences off a slow worker, even after purge and reinsertion.
    let id = Uuid::new_v4();
    let result = sqlx::query(
        "INSERT INTO message_delivery (channel_id, message_id, claim_id, status)
         VALUES ($1, $2, $3, 'processing')
         ON CONFLICT (channel_id, message_id) DO UPDATE
         SET claim_id = EXCLUDED.claim_id, updated_at = clock_timestamp()
         WHERE message_delivery.status = 'processing'
           AND message_delivery.updated_at <= clock_timestamp() - interval '5 minutes'",
    )
    .bind(channel)
    .bind(message_id)
    .bind(id)
    .execute(pool)
    .await?;
    Ok((result.rows_affected() == 1).then(|| Claim {
        pool: pool.clone(),
        id,
    }))
}

impl Claim {
    /// Send only on Ok(true). Persist uncertainty before crossing the network.
    pub async fn begin_send(&self) -> AppResult<bool> {
        let result = sqlx::query(
            "UPDATE message_delivery SET status = 'uncertain', updated_at = clock_timestamp()
             WHERE claim_id = $1 AND status = 'processing'",
        )
        .bind(self.id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// Before begin_send, false releases unused work. After it, false preserves uncertainty.
    pub async fn finish(&self, delivered: bool) -> AppResult<()> {
        let sql = if delivered {
            "UPDATE message_delivery SET status = 'delivered', updated_at = clock_timestamp()
             WHERE claim_id = $1 AND status = 'uncertain'"
        } else {
            "DELETE FROM message_delivery WHERE claim_id = $1 AND status = 'processing'"
        };
        sqlx::query(sql).bind(self.id).execute(&self.pool).await?;
        Ok(())
    }
}

/// Use the same retention window as conversation history.
pub async fn purge(pool: &PgPool, days: u32) -> AppResult<()> {
    if !(1..=365).contains(&days) {
        return Err(AppError::Validation(
            "delivery retention must be 1 to 365 days".into(),
        ));
    }
    sqlx::query(
        "DELETE FROM message_delivery
         WHERE updated_at <= statement_timestamp() - quip_retention_days(channel_id,$1) * interval '24 hours'",
    )
    .bind(days as i32)
    .execute(pool)
    .await?;
    Ok(())
}
