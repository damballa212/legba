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
    pub display_name: String,
    pub lang: String,
}

/// Fetch the most recent conversation pairs for a channel.
/// Returns up to RECENT_PAIRS entries ordered oldest→newest.
pub async fn get_history(pool: &PgPool, channel_id: &str) -> AppResult<Vec<HistoryEntry>> {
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

/// Persist a translation pair and prune old entries beyond MAX_PAIRS.
pub async fn push_history(
    pool: &PgPool,
    channel_id: &str,
    user_msg: &str,
    bot_msg: &str,
) -> AppResult<()> {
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

/// Return known speakers for a channel (their stable/home language).
pub async fn get_speakers(pool: &PgPool, channel_id: &str) -> AppResult<Vec<Speaker>> {
    let rows = sqlx::query_as::<_, (String, Option<String>, String)>(
        "SELECT user_id, display_name, lang FROM translation_speakers WHERE channel_id = $1 ORDER BY seen_at ASC",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|(user_id, display_name, lang)| Speaker {
            user_id,
            display_name: display_name.unwrap_or_default(),
            lang,
        })
        .collect())
}

/// Record a speaker's stable/home language.
///
/// Existing speaker language is intentionally preserved: language-exchange users
/// often write or speak in the language they are practicing.
pub async fn update_speaker(
    pool: &PgPool,
    channel_id: &str,
    user_id: &str,
    display_name: &str,
    lang: &str,
) -> AppResult<()> {
    sqlx::query(
        r#"
        INSERT INTO translation_speakers (channel_id, user_id, display_name, lang, seen_at)
        VALUES ($1, $2, $3, $4, now())
        ON CONFLICT (channel_id, user_id)
        DO UPDATE SET display_name = EXCLUDED.display_name, seen_at = now()
        "#,
    )
    .bind(channel_id)
    .bind(user_id)
    .bind(display_name)
    .bind(lang)
    .execute(pool)
    .await?;

    Ok(())
}
