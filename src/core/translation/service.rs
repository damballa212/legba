use sqlx::PgPool;
use std::time::{Duration, Instant};
use tokio::time::timeout;
use tracing::{info, warn};

use crate::core::{
    config::AppConfig,
    errors::{AppError, AppResult},
    translation::{
        TranslationEvent, TranslationEventRepository, TranslationPlatform, TranslationSourceType,
        TranslationValidationStatus,
        history::{HistoryEntry, recent_history, sender_language},
        is_unambiguous_lang, normalize_supported_lang,
        prompt::build_messages_with_profile,
        providers::Providers,
        push_history, update_speaker,
        validation::ParsedTranslation,
    },
};

pub struct TranslationRequest {
    pub text: String,
    pub lang_a: String,
    pub lang_b: String,
    pub extra_langs: Vec<String>,
    pub channel_id: String,
    pub user_id: Option<String>,
    pub display_name: Option<String>,
    pub message_id: Option<String>,
    pub platform: TranslationPlatform,
    pub source_type: TranslationSourceType,
    /// Max time to wait for DB context (history+speakers). If exceeded, translate without context.
    pub db_context_timeout: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct TranslationResult {
    pub translated: String,
    pub source_lang: String,
    pub target_lang: String,
    pub model_used: String,
    pub latency_ms: u128,
}

async fn load_context(
    db: Option<&PgPool>,
    req: &TranslationRequest,
    days: u32,
) -> (Vec<HistoryEntry>, Option<String>) {
    let Some(pool) = db else {
        return (vec![], None);
    };
    let load = async {
        let history = recent_history(pool, &req.channel_id, Some(days))
            .await
            .unwrap_or_else(|_| {
                warn!("failed to load translation history");
                vec![]
            });
        let lang = if let Some(uid) = req.user_id.as_deref() {
            sender_language(pool, &req.channel_id, uid, days)
                .await
                .unwrap_or_else(|_| {
                    warn!("failed to load sender language");
                    None
                })
        } else {
            None
        };
        (history, lang)
    };
    match req.db_context_timeout {
        Some(duration) => timeout(duration, load).await.unwrap_or_else(|_| {
            warn!("translation context timed out");
            (vec![], None)
        }),
        None => load.await,
    }
}

pub async fn translate(
    config: &AppConfig,
    db: Option<&PgPool>,
    req: &TranslationRequest,
) -> AppResult<TranslationResult> {
    if !config.ai_enabled {
        return Err(AppError::Config(
            "AI features are not enabled. Set AI_ENABLED=true".to_owned(),
        ));
    }

    let (a, b, extras) = validate_langs(&req.lang_a, &req.lang_b, &req.extra_langs)?;
    let providers = Providers::resolve(config)?;
    let started_at = Instant::now();

    let db = db.filter(|_| !req.channel_id.trim().is_empty());
    let memory = db.filter(|_| config.history_enabled && config.retention_days > 0);
    let (history, sender_lang) = load_context(memory, req, config.retention_days).await;

    let profile = match db {
        Some(pool) => crate::core::profile::load(pool, &req.channel_id).await?,
        None => Default::default(),
    };
    let messages = build_messages_with_profile(
        &req.text,
        &a,
        &b,
        &extras,
        &history,
        sender_lang.as_deref(),
        &profile,
    );

    let result = providers
        .translate(&messages, &req.text, &a, &b, &extras)
        .await;

    let latency_ms = started_at.elapsed().as_millis();

    match result {
        Ok((translation, model_used)) => {
            let output =
                handle_accepted(db, config, req, &translation, &model_used, latency_ms).await;
            Ok(output)
        }
        Err(error) => {
            record_failed_event(db, req, latency_ms).await;
            Err(error)
        }
    }
}

async fn handle_accepted(
    db: Option<&PgPool>,
    config: &AppConfig,
    req: &TranslationRequest,
    translation: &ParsedTranslation,
    model_used: &str,
    latency_ms: u128,
) -> TranslationResult {
    info!(
        source = %translation.source_lang,
        target = %translation.target_lang,
        model = %model_used,
        latency_ms = latency_ms,
        platform = ?req.platform,
        source_type = ?req.source_type,
        "translation accepted"
    );

    if let Some(pool) = db {
        let event = build_event(req, TranslationValidationStatus::Accepted, latency_ms)
            .with_languages(&translation.source_lang, &translation.target_lang)
            .with_model(model_used);
        record_event(pool, &event).await;

        if config.history_enabled && config.retention_days > 0 {
            if push_history(pool, &req.channel_id, &req.text, &translation.translated)
                .await
                .is_err()
            {
                warn!("failed to save translation history");
            }
            if let Some(uid) = req.user_id.as_deref()
                && is_unambiguous_lang(&req.text)
                && update_speaker(
                    pool,
                    &req.channel_id,
                    uid,
                    &translation.source_lang,
                    config.retention_days,
                )
                .await
                .is_err()
            {
                warn!("failed to update speaker");
            }
        }
    }

    TranslationResult {
        translated: translation.translated.clone(),
        source_lang: translation.source_lang.clone(),
        target_lang: translation.target_lang.clone(),
        model_used: model_used.to_owned(),
        latency_ms,
    }
}

async fn record_failed_event(db: Option<&PgPool>, req: &TranslationRequest, latency_ms: u128) {
    warn!(
        latency_ms = latency_ms,
        platform = ?req.platform,
        source_type = ?req.source_type,
        "translation failed"
    );

    let Some(pool) = db else { return };

    let event = build_event(req, TranslationValidationStatus::Failed, latency_ms);
    record_event(pool, &event).await;
}

async fn record_event(pool: &PgPool, event: &TranslationEvent) {
    if TranslationEventRepository::new(pool.clone())
        .create(event)
        .await
        .is_err()
    {
        warn!("failed to record translation audit event");
    }
}

fn build_event(
    req: &TranslationRequest,
    status: TranslationValidationStatus,
    latency_ms: u128,
) -> TranslationEvent {
    TranslationEvent::new(
        req.platform,
        req.source_type,
        &req.channel_id,
        &req.lang_a,
        &req.lang_b,
        status,
    )
    .with_latency_ms(latency_ms.min(i32::MAX as u128) as i32)
}

pub fn validate_langs(
    lang_a: &str,
    lang_b: &str,
    extra_langs: &[String],
) -> Result<(String, String, Vec<String>), AppError> {
    let a = normalize_supported_lang(lang_a).ok_or_else(|| {
        AppError::Validation(format!(
            "invalid lang_a '{lang_a}': expected a supported ISO 639-1 code"
        ))
    })?;
    let b = normalize_supported_lang(lang_b).ok_or_else(|| {
        AppError::Validation(format!(
            "invalid lang_b '{lang_b}': expected a supported ISO 639-1 code"
        ))
    })?;
    if a == b {
        return Err(AppError::Validation("choose two distinct languages".into()));
    }
    let mut extras = Vec::new();
    for raw in extra_langs {
        let code = normalize_supported_lang(raw)
            .ok_or_else(|| AppError::Validation("unsupported additional language".into()))?;
        if code != a && code != b && !extras.contains(&code) {
            extras.push(code);
        }
    }
    Ok((a, b, extras))
}
