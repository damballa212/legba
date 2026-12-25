use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::core::{errors::AppResult, translation::audit::db::TranslationEventRow};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationPlatform {
    Discord,
    Telegram,
    Api,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationSourceType {
    Text,
    Voice,
    LiveVoice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationValidationStatus {
    Accepted,
    Rejected,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslationEvent {
    pub id: Uuid,
    pub platform: TranslationPlatform,
    pub source_type: TranslationSourceType,
    pub channel_id: String,
    pub lang_a: String,
    pub lang_b: String,
    pub source_lang: Option<String>,
    pub target_lang: Option<String>,
    pub model_used: Option<String>,
    pub validation_status: TranslationValidationStatus,
    pub latency_ms: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl TranslationEvent {
    pub fn new(
        platform: TranslationPlatform,
        source_type: TranslationSourceType,
        channel_id: impl Into<String>,
        lang_a: impl Into<String>,
        lang_b: impl Into<String>,
        validation_status: TranslationValidationStatus,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            platform,
            source_type,
            channel_id: channel_id.into(),
            lang_a: lang_a.into(),
            lang_b: lang_b.into(),
            source_lang: None,
            target_lang: None,
            model_used: None,
            validation_status,
            latency_ms: None,
            created_at: OffsetDateTime::now_utc(),
        }
    }

    pub fn with_languages(
        mut self,
        source_lang: impl Into<String>,
        target_lang: impl Into<String>,
    ) -> Self {
        self.source_lang = Some(source_lang.into());
        self.target_lang = Some(target_lang.into());
        self
    }

    pub fn with_model(mut self, model_used: impl Into<String>) -> Self {
        self.model_used = Some(model_used.into());
        self
    }

    pub fn with_latency_ms(mut self, latency_ms: i32) -> Self {
        self.latency_ms = Some(latency_ms.max(0));
        self
    }
}

#[derive(Clone)]
pub struct TranslationEventRepository {
    pool: PgPool,
}

impl TranslationEventRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, event: &TranslationEvent) -> AppResult<()> {
        if event.channel_id.trim().is_empty() {
            return Ok(());
        }
        let platform = serde_json::to_value(event.platform)?
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let source_type = serde_json::to_value(event.source_type)?
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let validation_status = serde_json::to_value(event.validation_status)?
            .as_str()
            .unwrap_or_default()
            .to_owned();

        sqlx::query(
            r#"
            INSERT INTO translation_events (
                id,
                platform,
                source_type,
                channel_id,
                lang_a,
                lang_b,
                source_lang,
                target_lang,
                model_used,
                validation_status,
                latency_ms,
                created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
            "#,
        )
        .bind(event.id)
        .bind(platform)
        .bind(source_type)
        .bind(&event.channel_id)
        .bind(&event.lang_a)
        .bind(&event.lang_b)
        .bind(&event.source_lang)
        .bind(&event.target_lang)
        .bind(&event.model_used)
        .bind(validation_status)
        .bind(event.latency_ms)
        .bind(event.created_at)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    pub async fn recent_for_channel(
        &self,
        channel_id: &str,
        limit: i64,
    ) -> AppResult<Vec<TranslationEvent>> {
        if channel_id.trim().is_empty() {
            return Ok(vec![]);
        }
        let rows = sqlx::query_as::<_, TranslationEventRow>(
            r#"
            SELECT
                id,
                platform,
                source_type,
                channel_id,
                lang_a,
                lang_b,
                source_lang,
                target_lang,
                model_used,
                validation_status,
                latency_ms,
                created_at
            FROM translation_events
            WHERE channel_id = $1
            ORDER BY created_at DESC
            LIMIT $2
            "#,
        )
        .bind(channel_id)
        .bind(limit.clamp(1, 100))
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(TryInto::try_into).collect()
    }
}

mod db {
    use time::OffsetDateTime;
    use uuid::Uuid;

    #[derive(sqlx::FromRow)]
    pub(super) struct TranslationEventRow {
        pub id: Uuid,
        pub platform: String,
        pub source_type: String,
        pub channel_id: String,
        pub lang_a: String,
        pub lang_b: String,
        pub source_lang: Option<String>,
        pub target_lang: Option<String>,
        pub model_used: Option<String>,
        pub validation_status: String,
        pub latency_ms: Option<i32>,
        pub created_at: OffsetDateTime,
    }
}

impl TryFrom<TranslationEventRow> for TranslationEvent {
    type Error = crate::core::errors::AppError;

    fn try_from(row: TranslationEventRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: row.id,
            platform: serde_json::from_value(json!(row.platform))?,
            source_type: serde_json::from_value(json!(row.source_type))?,
            channel_id: row.channel_id,
            lang_a: row.lang_a,
            lang_b: row.lang_b,
            source_lang: row.source_lang,
            target_lang: row.target_lang,
            model_used: row.model_used,
            validation_status: serde_json::from_value(json!(row.validation_status))?,
            latency_ms: row.latency_ms,
            created_at: row.created_at,
        })
    }
}
