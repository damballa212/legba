use crate::core::errors::AppResult;
use sqlx::{PgPool, Row};

const MAX_PAIRS: i64 = 8;
const RECENT_PAIRS: i64 = 5;

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub user_msg: String,
    pub bot_msg: String,
}

#[derive(Debug, Clone)]
pub struct Speaker {
    pub user_id: String,
    pub lang: String,
}

/// Fetch the most recent conversation pairs for a channel.
/// Returns up to RECENT_PAIRS entries ordered oldest→newest.
pub async fn get_history(pool: &PgPool, channel_id: &str) -> AppResult<Vec<HistoryEntry>> {
    if channel_id.trim().is_empty() {
        return Ok(vec![]);
    }
    let rows = sqlx::query(
        r#"
        SELECT user_msg, bot_msg
        FROM (
            SELECT user_msg, bot_msg, id
            FROM translation_history
            WHERE channel_id = $1
            ORDER BY id DESC
            LIMIT $2
        ) sub
        ORDER BY id ASC
        "#,
    )
    .bind(channel_id)
    .bind(RECENT_PAIRS)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r| HistoryEntry {
            user_msg: r.get("user_msg"),
            bot_msg: r.get("bot_msg"),
        })
        .collect())
}

// Bound the combined UTF-8 payload of previous turns, excluding the current message.
const HISTORY_BYTES: i64 = 4096;

#[derive(Default)]
pub(super) struct Context {
    pub history: Vec<HistoryEntry>,
    pub sender_lang: Option<String>,
    pub sender_fresh: bool,
}

pub(super) async fn recent_context(
    pool: &PgPool,
    channel_id: &str,
    user_id: Option<&str>,
    days: u32,
) -> AppResult<Context> {
    // Keep the sender hint even when there are no recent messages. Refresh activity
    // at most once a minute unless a legacy display name needs to be cleared.
    let rows = sqlx::query(
        r#"
        WITH recent AS (
            SELECT id, user_msg, bot_msg
            FROM translation_history
            WHERE channel_id = $1
              AND created_at >= now() - $3::float8 * interval '1 day'
            ORDER BY id DESC
            LIMIT $4
        ), sized AS (
            SELECT *, sum(octet_length(user_msg) + octet_length(bot_msg))
                      OVER (ORDER BY id DESC) AS total_bytes
            FROM recent
        )
        SELECT h.user_msg, h.bot_msg, s.lang,
               COALESCE(s.display_name IS NULL AND s.seen_at > now() - interval '1 minute', false) AS fresh
        FROM (VALUES (1)) AS anchor(n)
        LEFT JOIN translation_speakers s
          ON s.channel_id = $1 AND s.user_id = $2
         AND s.seen_at >= now() - $3::float8 * interval '1 day'
        -- Keep complete pairs, newest first, without splitting Unicode text.
        LEFT JOIN sized h ON h.total_bytes <= $5
        ORDER BY h.id ASC
        "#,
    )
    .bind(channel_id)
    .bind(user_id.filter(|id| !id.trim().is_empty()))
    .bind(f64::from(days))
    .bind(RECENT_PAIRS)
    .bind(HISTORY_BYTES)
    .fetch_all(pool)
    .await?;

    let mut context = Context::default();
    if let Some(row) = rows.first() {
        context.sender_lang = row.try_get("lang")?;
        context.sender_fresh = row.try_get("fresh")?;
    }
    for row in rows {
        if let Some(user_msg) = row.try_get("user_msg")? {
            context.history.push(HistoryEntry {
                user_msg,
                bot_msg: row.try_get("bot_msg")?,
            });
        }
    }
    Ok(context)
}

/// Persist a translation pair and prune old entries beyond MAX_PAIRS.
pub async fn push_history(
    pool: &PgPool,
    channel_id: &str,
    user_msg: &str,
    bot_msg: &str,
) -> AppResult<()> {
    if channel_id.trim().is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO translation_history (channel_id, user_msg, bot_msg) VALUES ($1, $2, $3)",
    )
    .bind(channel_id)
    .bind(user_msg)
    .bind(bot_msg)
    .execute(pool)
    .await?;

    // Prune rows beyond MAX_PAIRS
    sqlx::query(
        r#"
        DELETE FROM translation_history
        WHERE channel_id = $1
          AND id NOT IN (
              SELECT id FROM translation_history
              WHERE channel_id = $1
              ORDER BY id DESC
              LIMIT $2
          )
        "#,
    )
    .bind(channel_id)
    .bind(MAX_PAIRS)
    .execute(pool)
    .await?;

    Ok(())
}

/// Return a bounded sample for inspection. Translation only needs the sender's language.
pub async fn get_speakers(pool: &PgPool, channel_id: &str) -> AppResult<Vec<Speaker>> {
    if channel_id.trim().is_empty() {
        return Ok(vec![]);
    }
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT user_id, lang FROM translation_speakers WHERE channel_id = $1 ORDER BY seen_at DESC LIMIT 100",
    ).bind(channel_id).fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .map(|(user_id, lang)| Speaker { user_id, lang })
        .collect())
}

pub(crate) async fn sender_language(
    pool: &PgPool,
    channel_id: &str,
    user_id: &str,
    days: u32,
) -> AppResult<Option<String>> {
    if channel_id.trim().is_empty() || user_id.trim().is_empty() {
        return Ok(None);
    }
    Ok(sqlx::query_scalar(
        "SELECT lang FROM translation_speakers
        WHERE channel_id = $1 AND user_id = $2
        AND seen_at >= now() - $3::float8 * interval '1 day' LIMIT 1",
    )
    .bind(channel_id)
    .bind(user_id)
    .bind(f64::from(days))
    .fetch_optional(pool)
    .await?)
}

/// Keep a stable language while the speaker is active.
pub async fn update_speaker(
    pool: &PgPool,
    channel_id: &str,
    user_id: &str,
    lang: &str,
    days: u32,
) -> AppResult<()> {
    if channel_id.trim().is_empty() || user_id.trim().is_empty() {
        return Ok(());
    }
    sqlx::query(
        r#"
        INSERT INTO translation_speakers (channel_id, user_id, lang, seen_at)
        VALUES ($1, $2, $3, now())
        ON CONFLICT (channel_id, user_id)
        DO UPDATE SET display_name = NULL, seen_at = now(),
            lang = CASE WHEN translation_speakers.seen_at < now() - $4::float8 * interval '1 day'
                        THEN EXCLUDED.lang ELSE translation_speakers.lang END
        "#,
    )
    .bind(channel_id)
    .bind(user_id)
    .bind(lang)
    .bind(f64::from(days))
    .execute(pool)
    .await?;
    Ok(())
}

/// Apply the same cutoff to all translation records, including legacy rows.
pub async fn purge_expired(pool: &PgPool, days: u32) -> AppResult<()> {
    let mut tx = pool.begin().await?;
    for statement in [
        "DELETE FROM translation_history WHERE created_at < now() - quip_retention_days(channel_id,$1) * interval '1 day'",
        "DELETE FROM translation_speakers WHERE seen_at < now() - quip_retention_days(channel_id,$1) * interval '1 day'",
        "DELETE FROM translation_events WHERE created_at < now() - quip_retention_days(channel_id,$1) * interval '1 day'",
    ] {
        sqlx::query(statement)
            .bind(days as i32)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}
