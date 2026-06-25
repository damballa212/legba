use serde_json::json;
use sqlx::PgPool;
use std::time::{Duration, Instant};
use tokio::time::timeout;
use tracing::{info, warn};

use crate::core::{
    config::AppConfig,
    errors::{AppError, AppResult},
    translation::{
        ModelSlot, TranslationEvent, TranslationEventRepository, TranslationPlatform,
        TranslationSourceType, TranslationValidationStatus, call_translation_with_fallback,
        get_history, get_speakers, is_unambiguous_lang, normalize_supported_lang,
        prompt::build_messages, push_history, update_speaker, validation::ParsedTranslation,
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

struct ResolvedKeys {
    primary: String,
    fallback: String,
    fallback2: String,
}

fn resolve_api_keys(config: &AppConfig) -> Result<ResolvedKeys, AppError> {
    let primary = config
        .translation_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .ok_or_else(|| AppError::Config("No API key configured for translation".to_owned()))?
        .expose_secret()
        .to_owned();

    let fallback = config
        .translation_fallback_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| primary.clone());

    let fallback2 = config
        .translation_fallback2_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| primary.clone());

    Ok(ResolvedKeys {
        primary,
        fallback,
        fallback2,
    })
}

use crate::core::translation::history::{HistoryEntry, Speaker};

async fn load_context(
    db: Option<&PgPool>,
    channel_id: &str,
    ctx_timeout: Option<Duration>,
) -> (Vec<HistoryEntry>, Vec<Speaker>) {
    let Some(pool) = db else {
        return (vec![], vec![]);
    };

    let load = async {
        let h = get_history(pool, channel_id).await.unwrap_or_else(|e| {
            warn!(error = %e, channel_id = %channel_id, "failed to load translation history");
            vec![]
        });
        let s = get_speakers(pool, channel_id).await.unwrap_or_else(|e| {
            warn!(error = %e, channel_id = %channel_id, "failed to load translation speakers");
            vec![]
        });
        (h, s)
    };

    match ctx_timeout {
        Some(dur) => match timeout(dur, load).await {
            Ok(ctx) => ctx,
            Err(_) => {
                warn!(
                    channel_id = %channel_id,
                    timeout_ms = dur.as_millis(),
                    "timed out loading translation context; translating without history"
                );
                (vec![], vec![])
            }
        },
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

    let keys = resolve_api_keys(config)?;
    let started_at = Instant::now();

    let (history, speakers) = load_context(db, &req.channel_id, req.db_context_timeout).await;

    let messages = build_messages(
        &req.text,
        &req.lang_a,
        &req.lang_b,
        &req.extra_langs,
        &history,
        &speakers,
        req.user_id.as_deref(),
        req.display_name.as_deref(),
    );

    let fallback2 = config
        .translation_fallback2_model
        .as_deref()
        .map(|m| ModelSlot {
            model: m,
            base_url: &config.translation_fallback2_base_url,
            api_key: &keys.fallback2,
        });

    let result = call_translation_with_fallback(
        &config.translation_model,
        config.translation_fallback_model.as_deref(),
        &config.translation_base_url,
        &keys.primary,
        &config.translation_fallback_base_url,
        &keys.fallback,
        fallback2.as_ref(),
        &messages,
        &req.text,
        &req.lang_a,
        &req.lang_b,
    )
    .await;

    let latency_ms = started_at.elapsed().as_millis();

    match result {
        Ok((translation, model_used)) => {
            let output = handle_accepted(db, req, &translation, &model_used, latency_ms).await;
            Ok(output)
        }
        Err(error) => {
            record_failed_event(db, req, &error, latency_ms).await;
            Err(error)
        }
    }
}

async fn handle_accepted(
    db: Option<&PgPool>,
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
        channel_id = %req.channel_id,
        "translation accepted"
    );

    if let Some(pool) = db {
        let event = build_event(req, TranslationValidationStatus::Accepted, latency_ms)
            .with_output(&translation.translated)
            .with_languages(
                &translation.source_lang,
                &translation.target_lang,
                translation.source_lang.as_str(),
            )
            .with_model(model_used)
            .with_fallback_chain(json!([{"model": model_used, "status": "accepted"}]));

        let pool = pool.clone();
        let channel_id = req.channel_id.clone();
        let text = req.text.clone();
        let translated = translation.translated.clone();
        let source_lang = translation.source_lang.clone();
        let sender_user_id = req.user_id.clone();
        let sender_display_name = req.display_name.clone().unwrap_or_default();
        let text_is_unambiguous = is_unambiguous_lang(&req.text);

        tokio::spawn(async move {
            if let Err(e) = TranslationEventRepository::new(pool.clone())
                .create(&event)
                .await
            {
                warn!(error = %e, "failed to record audit event");
            }
            if let Err(e) = push_history(&pool, &channel_id, &text, &translated).await {
                warn!(error = %e, "failed to save translation history");
            }
            if text_is_unambiguous
                && let Some(uid) = sender_user_id
                && let Err(e) =
                    update_speaker(&pool, &channel_id, &uid, &sender_display_name, &source_lang)
                        .await
            {
                warn!(error = %e, "failed to update speaker");
            }
        });
    }

    TranslationResult {
        translated: translation.translated.clone(),
        source_lang: translation.source_lang.clone(),
        target_lang: translation.target_lang.clone(),
        model_used: model_used.to_owned(),
        latency_ms,
    }
}

async fn record_failed_event(
    db: Option<&PgPool>,
    req: &TranslationRequest,
    error: &AppError,
    latency_ms: u128,
) {
    warn!(
        error = %error,
        latency_ms = latency_ms,
        platform = ?req.platform,
        source_type = ?req.source_type,
        channel_id = %req.channel_id,
        "translation failed"
    );

    let Some(pool) = db else { return };

    let event = build_event(req, TranslationValidationStatus::Failed, latency_ms)
        .with_validation_error(format!("{error}"));

    if let Err(e) = TranslationEventRepository::new(pool.clone())
        .create(&event)
        .await
    {
        warn!(error = %e, "failed to record failed audit event");
    }
}

fn build_event(
    req: &TranslationRequest,
    status: TranslationValidationStatus,
    latency_ms: u128,
) -> TranslationEvent {
    let mut event = TranslationEvent::new(
        req.platform,
        req.source_type,
        &req.channel_id,
        &req.text,
        &req.lang_a,
        &req.lang_b,
        status,
    )
    .with_latency_ms(latency_ms.min(i32::MAX as u128) as i32);

    if let Some(ref msg_id) = req.message_id {
        event = event.with_message(msg_id);
    }
    if let Some(ref uid) = req.user_id {
        let name = req.display_name.as_deref().unwrap_or("");
        event = event.with_user(uid, name);
    }

    event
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
    let extras: Vec<String> = extra_langs
        .iter()
        .filter_map(|l| normalize_supported_lang(l))
        .filter(|l| l != &a && l != &b)
        .collect();
    Ok((a, b, extras))
}
