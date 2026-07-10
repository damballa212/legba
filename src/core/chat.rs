use serde::Serialize;
use serde_json::Value;
use std::time::Instant;
use time::OffsetDateTime;
use tracing::info;

use crate::core::{
    config::AppConfig,
    errors::AppError,
    errors::AppResult,
    search::tavily_search,
    translation::{ModelSlot, call_with_fallback},
};

#[derive(Debug, Serialize)]
pub struct ChatResponse {
    pub question_a: String,
    pub question_b: String,
    pub answer_a: String,
    pub answer_b: String,
    pub model_used: String,
}

fn lang_label(code: &str) -> &str {
    match code {
        "es" => "Spanish",
        "ja" => "Japanese",
        "ru" => "Russian",
        "en" => "English",
        "pt" => "Portuguese",
        "fr" => "French",
        "de" => "German",
        "zh" => "Chinese",
        "ko" => "Korean",
        _ => code,
    }
}

/// Flag emoji per language code, matching RedBot's `_LANG_FLAGS` exactly
/// (including using 🇧🇷 for Portuguese, not 🇵🇹 — RedBot's choice, not a typo).
/// Shared by Discord and Telegram so both platforms render identically.
pub fn lang_flag(code: &str) -> &'static str {
    match code {
        "es" => "🇪🇸",
        "ja" => "🇯🇵",
        "ru" => "🇷🇺",
        "ky" => "🇰🇬",
        "en" => "🇺🇸",
        "pt" => "🇧🇷",
        "fr" => "🇫🇷",
        "de" => "🇩🇪",
        "zh" => "🇨🇳",
        "ko" => "🇰🇷",
        _ => "🌐",
    }
}

/// Localized "Question" label per language, matching RedBot's `_LANG_TERMS`.
pub fn question_term(code: &str) -> &'static str {
    match code {
        "es" => "Pregunta",
        "ja" => "質問",
        "ru" => "Вопрос",
        "ky" => "Суроо",
        "en" => "Question",
        "pt" => "Pergunta",
        "fr" => "Question",
        "de" => "Frage",
        "zh" => "问题",
        "ko" => "질문",
        _ => "Question",
    }
}

/// Localized "Answer" label per language, matching RedBot's `_LANG_TERMS`.
pub fn answer_term(code: &str) -> &'static str {
    match code {
        "es" => "Respuesta",
        "ja" => "回答",
        "ru" => "Ответ",
        "ky" => "Жооп",
        "en" => "Answer",
        "pt" => "Resposta",
        "fr" => "Réponse",
        "de" => "Antwort",
        "zh" => "回答",
        "ko" => "답변",
        _ => "Answer",
    }
}

/// Answer a question in both channel languages (lang_a and lang_b).
///
/// Shared by the `POST /guilds/{guild_id}/chat` HTTP endpoint and the Discord
/// gateway's `@bot <question>` mention handler, so both surfaces stay identical.
pub async fn answer_bilingual(
    config: &AppConfig,
    question: &str,
    lang_a: &str,
    lang_b: &str,
) -> AppResult<ChatResponse> {
    if !config.ai_enabled {
        return Err(AppError::Config(
            "AI features are not enabled. Set AI_ENABLED=true".to_owned(),
        ));
    }

    let api_key = config
        .translation_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .ok_or_else(|| AppError::Config("No API key configured".to_owned()))?
        .expose_secret()
        .to_owned();

    let fallback_api_key = config
        .translation_fallback_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());

    let question = question.trim().to_owned();
    if question.is_empty() {
        return Err(AppError::Validation(
            "question must not be empty".to_owned(),
        ));
    }

    let la = lang_label(lang_a);
    let lb = lang_label(lang_b);
    let a_code = lang_a.to_lowercase();
    let b_code = lang_b.to_lowercase();

    // Optional web search context
    let search_context = if let Some(key) = config.tavily_api_key.as_ref() {
        tavily_search(key.expose_secret(), &question).await
    } else {
        None
    };

    let search_note = match &search_context {
        Some(ctx) => format!(
            "\n\nCurrent web search results for this question (use these as your primary source):\n{ctx}"
        ),
        None => String::new(),
    };

    let now = OffsetDateTime::now_utc();
    let current_time_note = format!(
        "\n\nCurrent date and time: {:04}-{:02}-{:02} {:02}:{:02} UTC. Use this as the \
         authoritative \"now\" for any time-related question (e.g. what time is it in a \
         given timezone) — compute it from this, do not guess.",
        now.year(),
        now.month() as u8,
        now.day(),
        now.hour(),
        now.minute(),
    );

    let system = format!(
        "You are a helpful assistant chatting with members who speak \
         Venezuelan {la} and {lb} (some with Kansai dialect). \
         Answer the user's question concisely AND provide the question in both languages. \
         Keep answers brief and natural — this is chat, not an essay.{current_time_note}{search_note} \
         Respond with ONLY valid JSON, no text outside it: \
         {{\"{}\":\"answer in {la}\",\"{}\":\"answer in {lb}\",\
           \"q_{}\":\"question in {la}\",\"q_{}\":\"question in {lb}\"}}",
        a_code, b_code, a_code, b_code,
    );

    let messages: Vec<Value> = vec![
        serde_json::json!({"role": "system", "content": system}),
        serde_json::json!({"role": "user", "content": question}),
    ];

    let started_at = Instant::now();

    let fb2_api_key = config
        .translation_fallback2_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());
    let fallback2 = config
        .translation_fallback2_model
        .as_deref()
        .map(|m| ModelSlot {
            model: m,
            base_url: &config.translation_fallback2_base_url,
            api_key: &fb2_api_key,
        });

    let (raw, model_used) = call_with_fallback(
        &config.translation_model,
        config.translation_fallback_model.as_deref(),
        &config.translation_base_url,
        &api_key,
        &config.ai_base_url,
        &fallback_api_key,
        fallback2.as_ref(),
        &messages,
    )
    .await?;

    info!(
        model = %model_used,
        latency_ms = started_at.elapsed().as_millis(),
        "chat complete"
    );

    let parsed: Value = serde_json::from_str(raw.trim())
        .map_err(|_| AppError::Discord("Chat model returned invalid JSON response".to_owned()))?;

    let answer_a = parsed
        .get(&a_code)
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Discord(format!("Chat response missing '{a_code}' field")))?
        .trim()
        .to_owned();

    let answer_b = parsed
        .get(&b_code)
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Discord(format!("Chat response missing '{b_code}' field")))?
        .trim()
        .to_owned();

    let question_a = parsed
        .get(format!("q_{a_code}"))
        .and_then(Value::as_str)
        .unwrap_or(question.as_str())
        .trim()
        .to_owned();

    let question_b = parsed
        .get(format!("q_{b_code}"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();

    Ok(ChatResponse {
        question_a,
        question_b,
        answer_a,
        answer_b,
        model_used,
    })
}
