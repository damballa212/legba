use sqlx::{PgPool, Row};

use crate::core::errors::AppResult;

/// Per-chat Telegram translation language pair, set via `!aiadmin traduccion activar`.
#[derive(Debug, Clone)]
pub struct ChatConfig {
    pub chat_id: i64,
    pub lang_a: String,
    pub lang_b: String,
}

/// Fetch a chat's configured language pair, if it has ever been set.
pub async fn get(pool: &PgPool, chat_id: i64) -> AppResult<Option<ChatConfig>> {
    let row =
        sqlx::query("SELECT chat_id, lang_a, lang_b FROM telegram_chat_config WHERE chat_id = $1")
            .bind(chat_id)
            .fetch_optional(pool)
            .await?;

    Ok(row.map(|r| ChatConfig {
        chat_id: r.get("chat_id"),
        lang_a: r.get("lang_a"),
        lang_b: r.get("lang_b"),
    }))
}

/// Create or update a chat's language pair (used by `!aiadmin traduccion activar`).
pub async fn upsert(pool: &PgPool, chat_id: i64, lang_a: &str, lang_b: &str) -> AppResult<()> {
    sqlx::query(
        r#"
        INSERT INTO telegram_chat_config (chat_id, lang_a, lang_b, updated_at)
        VALUES ($1, $2, $3, now())
        ON CONFLICT (chat_id) DO UPDATE SET
            lang_a = EXCLUDED.lang_a,
            lang_b = EXCLUDED.lang_b,
            updated_at = now()
        "#,
    )
    .bind(chat_id)
    .bind(lang_a)
    .bind(lang_b)
    .execute(pool)
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_config_is_clone_and_debug() {
        let cfg = ChatConfig {
            chat_id: 123,
            lang_a: "es".to_owned(),
            lang_b: "en".to_owned(),
        };
        let cloned = cfg.clone();
        assert_eq!(cloned.chat_id, 123);
        assert!(format!("{cloned:?}").contains("en"));
    }
}
