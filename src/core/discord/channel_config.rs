use sqlx::{PgPool, Row};

use crate::core::errors::AppResult;

/// Per-channel Discord translation settings, replacing RedBot's Config JSON store.
#[derive(Debug, Clone)]
pub struct ChannelConfig {
    pub channel_id: String,
    pub guild_id: String,
    pub translation_enabled: bool,
    pub lang_a: String,
    pub lang_b: String,
    pub extra_langs: Vec<String>,
}

/// Fetch a channel's translation config, if it has ever been configured.
pub async fn get(
    pool: &PgPool,
    channel_id: &str,
    guild_id: &str,
) -> AppResult<Option<ChannelConfig>> {
    let row = sqlx::query(
        r#"
        SELECT channel_id, guild_id, translation_enabled, lang_a, lang_b, extra_langs
        FROM discord_channel_config
        WHERE channel_id = $1 AND guild_id = $2
        "#,
    )
    .bind(channel_id)
    .bind(guild_id)
    .fetch_optional(pool)
    .await?;

    Ok(row.map(|r| ChannelConfig {
        channel_id: r.get("channel_id"),
        guild_id: r.get("guild_id"),
        translation_enabled: r.get("translation_enabled"),
        lang_a: r.get("lang_a"),
        lang_b: r.get("lang_b"),
        extra_langs: r.get("extra_langs"),
    }))
}

/// Create or update a channel's translation config (used by `!aiadmin traduccion activar`).
#[allow(clippy::too_many_arguments)]
pub async fn upsert(
    pool: &PgPool,
    channel_id: &str,
    guild_id: &str,
    translation_enabled: bool,
    lang_a: &str,
    lang_b: &str,
    extra_langs: &[String],
) -> AppResult<()> {
    let result = sqlx::query(
        r#"
        INSERT INTO discord_channel_config
            (channel_id, guild_id, translation_enabled, lang_a, lang_b, extra_langs, updated_at)
        VALUES ($1, $2, $3, $4, $5, $6, now())
        ON CONFLICT (channel_id) DO UPDATE SET
            translation_enabled = EXCLUDED.translation_enabled,
            lang_a = EXCLUDED.lang_a,
            lang_b = EXCLUDED.lang_b,
            extra_langs = EXCLUDED.extra_langs,
            updated_at = now()
        WHERE discord_channel_config.guild_id = EXCLUDED.guild_id
        "#,
    )
    .bind(channel_id)
    .bind(guild_id)
    .bind(translation_enabled)
    .bind(lang_a)
    .bind(lang_b)
    .bind(extra_langs)
    .execute(pool)
    .await?;

    require_write(result.rows_affected())
}

// A conflicting channel owned by another guild must never be reassigned.
fn require_write(rows: u64) -> AppResult<()> {
    if rows != 1 {
        return Err(crate::core::errors::AppError::Validation(
            "Channel configuration was not saved".into(),
        ));
    }
    Ok(())
}

/// Toggle translation on/off for a channel that has already been configured
/// (used by `!aiadmin traduccion desactivar`, and re-activation without changing languages).
pub async fn set_enabled(
    pool: &PgPool,
    channel_id: &str,
    guild_id: &str,
    enabled: bool,
) -> AppResult<bool> {
    let result = sqlx::query(
        "UPDATE discord_channel_config SET translation_enabled = $3, updated_at = now() WHERE channel_id = $1 AND guild_id = $2",
    )
    .bind(channel_id)
    .bind(guild_id)
    .bind(enabled)
    .execute(pool)
    .await?;

    Ok(result.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_conflict_is_not_a_successful_write() {
        assert!(require_write(0).is_err());
        assert!(require_write(1).is_ok());
    }

    #[test]
    fn channel_config_is_clone_and_debug() {
        let cfg = ChannelConfig {
            channel_id: "1".to_owned(),
            guild_id: "2".to_owned(),
            translation_enabled: true,
            lang_a: "es".to_owned(),
            lang_b: "ja".to_owned(),
            extra_langs: vec!["ru".to_owned()],
        };
        let cloned = cfg.clone();
        assert_eq!(cloned.channel_id, "1");
        assert!(format!("{cloned:?}").contains("es"));
    }
}
