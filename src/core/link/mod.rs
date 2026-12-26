//! An invitation authorizes a destination. It never confers platform privileges.
mod menu;
mod operator;
pub use menu::{Button, Menu, menu};
pub use operator::operator;
pub(crate) use operator::{invite, set_mode};

use crate::core::{
    config::AppConfig,
    conversation,
    errors::{AppError, AppResult},
    telegram,
};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum Target {
    Telegram(i64),
    Discord { guild: String, channel: String },
}

impl Target {
    fn scope(&self) -> String {
        match self {
            Self::Telegram(id) => telegram::telegram_context_id(*id),
            Self::Discord { guild, channel } => conversation::discord(guild, channel),
        }
    }
    fn platform(&self) -> &'static str {
        match self {
            Self::Telegram(_) => "telegram",
            Self::Discord { .. } => "discord",
        }
    }
    fn check(&self, key: &str) -> AppResult<()> {
        let valid = match self {
            Self::Telegram(id) => *id != 0 && telegram::context_belongs_to_chat(key, *id),
            Self::Discord { guild, channel } => {
                !guild.is_empty() && !channel.is_empty() && self.scope() == key
            }
        };
        if !valid {
            return Err(AppError::Validation("Conversation mismatch".into()));
        }
        Ok(())
    }

    // Only setup writes to an unconfigured destination. A new link starts paused.
    async fn set_pair(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        pair: Option<(&str, &str)>,
        enabled: bool,
    ) -> AppResult<()> {
        let rows = match (self, pair) {
            (Self::Telegram(id),Some((a,b)))=>sqlx::query(
                "INSERT INTO telegram_chat_config(chat_id,lang_a,lang_b,translation_enabled)
                 VALUES($1,$2,$3,$4) ON CONFLICT(chat_id)
                 DO UPDATE SET lang_a=$2,lang_b=$3,translation_enabled=$4,updated_at=now()")
                .bind(id).bind(a).bind(b).bind(enabled).execute(&mut **tx).await?,
            (Self::Discord{guild,channel},Some((a,b)))=>sqlx::query(
                "INSERT INTO discord_channel_config(channel_id,guild_id,
                   lang_a,lang_b,translation_enabled)
                 VALUES($1,$2,$3,$4,$5) ON CONFLICT(channel_id)
                 DO UPDATE SET lang_a=$3,lang_b=$4,translation_enabled=$5,extra_langs='{}',updated_at=now()
                 WHERE discord_channel_config.guild_id=$2")
                .bind(channel).bind(guild).bind(a).bind(b).bind(enabled).execute(&mut **tx).await?,
            (Self::Telegram(id),None)=>sqlx::query("UPDATE telegram_chat_config
                 SET translation_enabled=$2,updated_at=now()
                 WHERE chat_id=$1")
                .bind(id).bind(enabled).execute(&mut **tx).await?,
            (Self::Discord{guild,channel},None)=>sqlx::query("UPDATE discord_channel_config
                 SET translation_enabled=$3,updated_at=now()
                 WHERE channel_id=$1
                 AND guild_id=$2")
                .bind(channel).bind(guild).bind(enabled).execute(&mut **tx).await?,
        };
        if rows.rows_affected() == 0 && (pair.is_some() || enabled) {
            return Err(AppError::Validation("Choose languages first".into()));
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct Link {
    generation: Uuid,
    transcription: bool,
    speech: bool,
    history: bool,
    days: Option<i32>,
    voice: Option<String>,
    engine: String,
}

impl Link {
    fn apply(self, base: &AppConfig) -> AppConfig {
        let mut config = base.clone();
        config.history_enabled = self.history;
        if let Some(days) = self.days {
            config.retention_days = config.retention_days.min(days as u32);
        }
        if !self.transcription {
            config.whisper_base_url = None;
        }
        if !self.speech {
            config.tts_base_url = None;
        }
        if let Some(voice) = self.voice {
            config.override_voice(voice);
        }
        config.select_engine(&self.engine);
        config
    }
}

/// Resolve every job against the current grant, including pre-existing queues.
pub async fn access(
    pool: &PgPool,
    target: &Target,
    key: &str,
    base: &AppConfig,
) -> AppResult<Option<AppConfig>> {
    target.check(key)?;
    let link = sqlx::query_as::<_, Link>("SELECT * FROM quip_links WHERE scope=$1")
        .bind(target.scope())
        .fetch_optional(pool)
        .await?;
    Ok(link.map(|row| row.apply(base)))
}

#[cfg(test)]
pub(crate) async fn allow_fixture(pool: &PgPool, target: &Target) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO quip_links(scope,public_join,history,transcription,speech) VALUES($1,false,true,true,true)
                 ON CONFLICT DO NOTHING")
        .bind(target.scope()).execute(&mut *tx).await.unwrap();
    target
        .set_pair(&mut tx, Some(("es", "ru")), true)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}
