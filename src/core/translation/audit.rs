use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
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
    pub message_id: Option<String>,
    pub user_id: Option<String>,
    pub display_name: Option<String>,
    pub input_text: String,
    pub output_text: Option<String>,
    pub lang_a: String,
    pub lang_b: String,
    pub source_lang: Option<String>,
    pub target_lang: Option<String>,
    pub home_lang: Option<String>,
    pub model_used: Option<String>,
    pub fallback_chain: JsonValue,
    pub validation_status: TranslationValidationStatus,
    pub validation_error: Option<String>,
    pub latency_ms: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl TranslationEvent {
    pub fn new(
        platform: TranslationPlatform,
        source_type: TranslationSourceType,
        channel_id: impl Into<String>,
        input_text: impl Into<String>,
        lang_a: impl Into<String>,
        lang_b: impl Into<String>,
        validation_status: TranslationValidationStatus,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            platform,
            source_type,
            channel_id: channel_id.into(),
            message_id: None,
            user_id: None,
            display_name: None,
            input_text: input_text.into(),
            output_text: None,
            lang_a: lang_a.into(),
            lang_b: lang_b.into(),
            source_lang: None,
            target_lang: None,
            home_lang: None,
            model_used: None,
            fallback_chain: json!([]),
            validation_status,
            validation_error: None,
            latency_ms: None,
            created_at: OffsetDateTime::now_utc(),
        }
    }

    pub fn with_message(mut self, message_id: impl Into<String>) -> Self {
        self.message_id = Some(message_id.into());
        self
    }

    pub fn with_user(
        mut self,
        user_id: impl Into<String>,
        display_name: impl Into<String>,
    ) -> Self {
        self.user_id = Some(user_id.into());
        self.display_name = Some(display_name.into());
        self
    }

    pub fn with_output(mut self, output_text: impl Into<String>) -> Self {
        self.output_text = Some(output_text.into());
        self
    }

    pub fn with_languages(
        mut self,
        source_lang: impl Into<String>,
        target_lang: impl Into<String>,
        home_lang: impl Into<String>,
    ) -> Self {
        self.source_lang = Some(source_lang.into());
        self.target_lang = Some(target_lang.into());
        self.home_lang = Some(home_lang.into());
        self
    }

    pub fn with_model(mut self, model_used: impl Into<String>) -> Self {
        self.model_used = Some(model_used.into());
        self
    }

    pub fn with_fallback_chain(mut self, fallback_chain: JsonValue) -> Self {
        self.fallback_chain = fallback_chain;
        self
    }

    pub fn with_validation_error(mut self, validation_error: impl Into<String>) -> Self {
        self.validation_error = Some(validation_error.into());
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
                message_id,
                user_id,
                display_name,
                input_text,
                output_text,
                lang_a,
                lang_b,
                source_lang,
                target_lang,
                home_lang,
                model_used,
                fallback_chain,
                validation_status,
                validation_error,
                latency_ms,
                created_at
            )
            VALUES (
                $1, $2, $3, $4, $5,
                $6, $7, $8, $9, $10,
                $11, $12, $13, $14, $15,
                $16, $17, $18, $19, $20
            )
            "#,
        )
        .bind(event.id)
        .bind(platform)
        .bind(source_type)
        .bind(&event.channel_id)
        .bind(&event.message_id)
        .bind(&event.user_id)
        .bind(&event.display_name)
        .bind(&event.input_text)
        .bind(&event.output_text)
        .bind(&event.lang_a)
        .bind(&event.lang_b)
        .bind(&event.source_lang)
        .bind(&event.target_lang)
        .bind(&event.home_lang)
        .bind(&event.model_used)
        .bind(&event.fallback_chain)
        .bind(validation_status)
        .bind(&event.validation_error)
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
        let rows = sqlx::query_as::<_, TranslationEventRow>(
            r#"
            SELECT
                id,
                platform,
                source_type,
                channel_id,
                message_id,
                user_id,
                display_name,
                input_text,
                output_text,
                lang_a,
                lang_b,
                source_lang,
                target_lang,
                home_lang,
                model_used,
                fallback_chain,
                validation_status,
                validation_error,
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
    use serde_json::Value as JsonValue;
    use time::OffsetDateTime;
    use uuid::Uuid;

    #[derive(sqlx::FromRow)]
    pub(super) struct TranslationEventRow {
        pub id: Uuid,
        pub platform: String,
        pub source_type: String,
        pub channel_id: String,
        pub message_id: Option<String>,
        pub user_id: Option<String>,
        pub display_name: Option<String>,
        pub input_text: String,
        pub output_text: Option<String>,
        pub lang_a: String,
        pub lang_b: String,
        pub source_lang: Option<String>,
        pub target_lang: Option<String>,
        pub home_lang: Option<String>,
        pub model_used: Option<String>,
        pub fallback_chain: JsonValue,
        pub validation_status: String,
        pub validation_error: Option<String>,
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
            message_id: row.message_id,
            user_id: row.user_id,
            display_name: row.display_name,
            input_text: row.input_text,
            output_text: row.output_text,
            lang_a: row.lang_a,
            lang_b: row.lang_b,
            source_lang: row.source_lang,
            target_lang: row.target_lang,
            home_lang: row.home_lang,
            model_used: row.model_used,
            fallback_chain: row.fallback_chain,
            validation_status: serde_json::from_value(json!(row.validation_status))?,
            validation_error: row.validation_error,
            latency_ms: row.latency_ms,
            created_at: row.created_at,
        })
    }
}
