use sqlx::PgPool;
use crate::core::errors::AppResult;

const MAX_PAIRS: i64 = 8;
const RECENT_PAIRS: i64 = 5;

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub user_msg: String,
    pub bot_msg: String,
}

#[derive(Debug, Clone)]
pub struct Speaker {
    pub username: String,
    pub lang: String,
}

/// Fetch the most recent conversation pairs for a channel.
/// Returns up to RECENT_PAIRS entries ordered oldest→newest.
pub async fn get_history(pool: &PgPool, channel_id: &str) -> AppResult<Vec<HistoryEntry>> {
    let rows = sqlx::query!(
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
        channel_id,
        RECENT_PAIRS,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r| HistoryEntry {
            user_msg: r.user_msg,
            bot_msg: r.bot_msg,
        })
        .collect())
}

/// Persist a translation pair and prune old entries beyond MAX_PAIRS.
pub async fn push_history(
    pool: &PgPool,
    channel_id: &str,
    user_msg: &str,
    bot_msg: &str,
) -> AppResult<()> {
    sqlx::query!(
        "INSERT INTO translation_history (channel_id, user_msg, bot_msg) VALUES ($1, $2, $3)",
        channel_id,
        user_msg,
        bot_msg,
    )
    .execute(pool)
    .await?;

    // Prune rows beyond MAX_PAIRS
    sqlx::query!(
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
        channel_id,
        MAX_PAIRS,
    )
    .execute(pool)
    .await?;

    Ok(())
}

/// Return known speakers for a channel (who speaks what language).
pub async fn get_speakers(pool: &PgPool, channel_id: &str) -> AppResult<Vec<Speaker>> {
    let rows = sqlx::query!(
        "SELECT username, lang FROM translation_speakers WHERE channel_id = $1 ORDER BY seen_at ASC",
        channel_id,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r| Speaker {
            username: r.username,
            lang: r.lang,
        })
        .collect())
}

/// Upsert the observed language for a user in a channel.
pub async fn update_speaker(
    pool: &PgPool,
    channel_id: &str,
    username: &str,
    lang: &str,
) -> AppResult<()> {
    sqlx::query!(
        r#"
        INSERT INTO translation_speakers (channel_id, username, lang, seen_at)
        VALUES ($1, $2, $3, now())
        ON CONFLICT (channel_id, username)
        DO UPDATE SET lang = EXCLUDED.lang, seen_at = now()
        "#,
        channel_id,
        username,
        lang,
    )
    .execute(pool)
    .await?;

    Ok(())
}
