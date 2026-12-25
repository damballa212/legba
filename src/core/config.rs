use std::{collections::HashMap, env, fmt, net::SocketAddr};
use subtle::ConstantTimeEq;

use crate::core::errors::{AppError, AppResult};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppConfig {
    pub app_host: String,
    pub app_port: u16,
    pub database_url: SecretString,
    pub discord_bot_token: SecretString,
    /// Whether to connect the native Discord Gateway client (message listener,
    /// translation, `!aiadmin` commands). Defaults to true; set to false to run
    /// only the HTTP surface (e.g. local dev without a Discord connection).
    pub discord_gateway_enabled: bool,
    pub api_admin_token: SecretString,
    pub rust_log: String,
    pub openai_api_key: Option<SecretString>,
    pub ai_enabled: bool,
    pub ai_model: String,
    pub ai_base_url: String,
    /// Optional dedicated API key for translation (e.g. Gemini direct).
    /// Can inherit the AI key only on the same origin.
    pub translation_api_key: Option<SecretString>,
    /// Optional dedicated provider for audio transcription (e.g. Groq's
    /// Whisper-compatible endpoint), independent from the text translation
    /// provider. Falls back to translation_api_key/translation_base_url when
    /// unset, so existing deployments keep working without change.
    pub whisper_api_key: Option<SecretString>,
    pub whisper_base_url: Option<String>,
    pub whisper_model: String,
    pub tts_api_key: Option<SecretString>,
    pub tts_base_url: Option<String>,
    pub tts_model: String,
    pub translation_model: String,
    pub translation_base_url: String,
    pub translation_fallback_model: Option<String>,
    pub translation_fallback_api_key: Option<SecretString>,
    pub translation_fallback_base_url: String,
    pub translation_fallback2_model: Option<String>,
    pub translation_fallback2_base_url: String,
    pub translation_fallback2_api_key: Option<SecretString>,
    /// OpenRouter model to use for audio transcription when Gemini rate-limits.
    /// Defaults to "google/gemini-2.5-flash-preview-05-20" if not set.
    pub transcription_fallback_model: String,
    pub tavily_api_key: Option<SecretString>,
    pub telegram_bot_token: Option<SecretString>,
    pub telegram_webhook_secret: Option<SecretString>,
    pub history_enabled: bool,
    pub retention_days: u32,
    pub telegram_admin_user_ids: Vec<i64>,
    pub telegram_allowed_chat_ids: Vec<i64>,
    pub telegram_allow_all_chats: bool,
}

impl AppConfig {
    pub fn from_env() -> AppResult<Self> {
        Self::from_pairs(env::vars())
    }

    pub fn from_pairs<I, K, V>(pairs: I) -> AppResult<Self>
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let values: HashMap<String, String> = pairs
            .into_iter()
            .map(|(key, value)| (key.into(), value.into()))
            .collect();

        let app_host = values
            .get("APP_HOST")
            .cloned()
            .unwrap_or_else(|| "0.0.0.0".to_owned());
        // Support Railway's injected PORT env var as fallback
        let app_port = values
            .get("APP_PORT")
            .or_else(|| values.get("PORT"))
            .map(|value| {
                value
                    .parse::<u16>()
                    .map_err(|_| AppError::Config("APP_PORT must be a valid TCP port".to_owned()))
            })
            .transpose()?
            .unwrap_or(8080);
        let database_url = SecretString::new(required(&values, "DATABASE_URL")?);
        let discord_bot_token = SecretString::new(required(&values, "DISCORD_BOT_TOKEN")?);
        let discord_gateway_enabled = values
            .get("DISCORD_GATEWAY_ENABLED")
            .map(|v| v.to_lowercase() == "true")
            .unwrap_or(true);
        let api_admin_token = SecretString::new(required(&values, "API_ADMIN_TOKEN")?);
        let rust_log = values
            .get("RUST_LOG")
            .cloned()
            .unwrap_or_else(|| "info".to_owned());

        // AI configuration (optional)
        let setting = |name: &str| {
            values
                .get(name)
                .map(|v| v.trim())
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        let openai_api_key = setting("OPENAI_API_KEY").map(SecretString::new);
        let ai_enabled = values
            .get("AI_ENABLED")
            .map(|v| v.to_lowercase() == "true")
            .unwrap_or(false);
        let ai_model = setting("AI_MODEL").unwrap_or_else(|| "openai/gpt-4o-mini".to_owned());
        let ai_base_url =
            setting("AI_BASE_URL").unwrap_or_else(|| "https://openrouter.ai/api/v1".to_owned());

        let translation_api_key = setting("TRANSLATION_API_KEY").map(SecretString::new);
        let translation_model = setting("TRANSLATION_MODEL").unwrap_or_else(|| ai_model.clone());
        let translation_base_url =
            setting("TRANSLATION_BASE_URL").unwrap_or_else(|| ai_base_url.clone());
        let whisper_api_key = setting("WHISPER_API_KEY").map(SecretString::new);
        let whisper_base_url = setting("WHISPER_BASE_URL");
        let whisper_model = setting("WHISPER_MODEL").unwrap_or_else(|| "whisper-1".to_owned());
        let translation_fallback_model = setting("TRANSLATION_FALLBACK_MODEL");
        let translation_fallback_api_key =
            setting("TRANSLATION_FALLBACK_API_KEY").map(SecretString::new);
        let translation_fallback_base_url =
            setting("TRANSLATION_FALLBACK_BASE_URL").unwrap_or_else(|| ai_base_url.clone());
        let translation_fallback2_model = setting("TRANSLATION_FALLBACK2_MODEL");
        let translation_fallback2_base_url =
            setting("TRANSLATION_FALLBACK2_BASE_URL").unwrap_or_else(|| ai_base_url.clone());
        let translation_fallback2_api_key =
            setting("TRANSLATION_FALLBACK2_API_KEY").map(SecretString::new);
        let transcription_fallback_model = setting("TRANSCRIPTION_FALLBACK_MODEL")
            .unwrap_or_else(|| "google/gemini-2.5-flash-preview-05-20".to_owned());
        let tavily_api_key = values
            .get("TAVILY_API_KEY")
            .filter(|v| !v.trim().is_empty())
            .map(|v| SecretString::new(v.clone()));
        let telegram_bot_token = values
            .get("TELEGRAM_BOT_TOKEN")
            .filter(|v| !v.trim().is_empty())
            .map(|v| SecretString::new(v.clone()));
        let telegram_webhook_secret = values
            .get("TELEGRAM_WEBHOOK_SECRET")
            .filter(|v| !v.trim().is_empty())
            .map(|v| SecretString::new(v.clone()));
        let telegram_allow_all_chats = values
            .get("TELEGRAM_ALLOW_ALL_CHATS")
            .map(|v| v.to_lowercase() == "true")
            .unwrap_or(false);
        let telegram_allowed_chat_ids = values
            .get("TELEGRAM_ALLOWED_CHAT_IDS")
            .map(|raw| parse_chat_ids(raw))
            .transpose()?
            .unwrap_or_default();

        let history_enabled = match values
            .get("HISTORY_ENABLED")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("true") => true,
            Some("false" | "") | None => false,
            _ => return Err(AppError::Config("invalid HISTORY_ENABLED".to_owned())),
        };
        let retention_days = values
            .get("RETENTION_DAYS")
            .map(|v| v.trim())
            .unwrap_or("7")
            .parse::<u32>()
            .ok()
            .filter(|d| (1..=365).contains(d))
            .ok_or_else(|| {
                AppError::Config("RETENTION_DAYS must be between 1 and 365".to_owned())
            })?;
        let telegram_admin_user_ids = values
            .get("TELEGRAM_ADMIN_USER_IDS")
            .map(|raw| parse_chat_ids(raw))
            .transpose()
            .map_err(|_| AppError::Config("invalid TELEGRAM_ADMIN_USER_IDS".to_owned()))?
            .unwrap_or_default();

        Ok(Self {
            history_enabled,
            retention_days,
            telegram_admin_user_ids,
            app_host,
            app_port,
            database_url,
            discord_bot_token,
            discord_gateway_enabled,
            api_admin_token,
            rust_log,
            openai_api_key,
            ai_enabled,
            ai_model,
            ai_base_url,
            translation_api_key,
            whisper_api_key,
            whisper_base_url,
            whisper_model,
            tts_api_key: setting("TTS_API_KEY").map(SecretString::new),
            tts_base_url: setting("TTS_BASE_URL"),
            tts_model: setting("TTS_MODEL").unwrap_or_else(|| "tts-1".to_owned()),
            translation_model,
            translation_base_url,
            translation_fallback_model,
            translation_fallback_api_key,
            translation_fallback_base_url,
            translation_fallback2_model,
            translation_fallback2_base_url,
            translation_fallback2_api_key,
            transcription_fallback_model,
            tavily_api_key,
            telegram_bot_token,
            telegram_webhook_secret,
            telegram_allowed_chat_ids,
            telegram_allow_all_chats,
        })
    }

    pub(crate) fn translation_key(&self) -> Option<&SecretString> {
        provider_key(
            &self.translation_base_url,
            self.translation_api_key.as_ref(),
            [(&self.ai_base_url, self.openai_api_key.as_ref())],
        )
    }

    pub(crate) fn fallback_key<'a>(
        &'a self,
        url: &str,
        explicit: Option<&'a SecretString>,
    ) -> Option<&'a SecretString> {
        provider_key(
            url,
            explicit,
            [
                (&self.ai_base_url, self.openai_api_key.as_ref()),
                (&self.translation_base_url, self.translation_key()),
            ],
        )
    }

    fn voice_credentials<'a>(
        &'a self,
        url: Option<&'a str>,
        key: Option<&'a SecretString>,
        model: &'a str,
    ) -> Option<(&'a SecretString, &'a str, &'a str)> {
        // Text configuration alone must never opt a conversation into voice processing.
        let url = url?;
        let key = provider_key(
            url,
            key,
            [(&self.translation_base_url, self.translation_key())],
        )?;
        Some((key, url, model))
    }

    pub fn whisper_credentials(&self) -> Option<(&SecretString, &str, &str)> {
        self.voice_credentials(
            self.whisper_base_url.as_deref(),
            self.whisper_api_key.as_ref(),
            &self.whisper_model,
        )
    }

    pub fn tts_credentials(&self) -> Option<(&SecretString, &str, &str)> {
        self.voice_credentials(
            self.tts_base_url.as_deref(),
            self.tts_api_key.as_ref(),
            &self.tts_model,
        )
    }

    pub fn server_addr(&self) -> SocketAddr {
        format!("{}:{}", self.app_host, self.app_port)
            .parse()
            .expect("AppConfig validation guarantees a valid socket address")
    }
}

pub(crate) fn provider_url(raw: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

// Paths may differ, but scheme, host and effective port must all match.
fn provider_key<'a, const N: usize>(
    target: &str,
    explicit: Option<&'a SecretString>,
    inherited: [(&str, Option<&'a SecretString>); N],
) -> Option<&'a SecretString> {
    let origin = provider_url(target)?.origin();
    explicit.or_else(|| {
        inherited.into_iter().find_map(|(source, key)| {
            let key = key?;
            (provider_url(source)?.origin() == origin).then_some(key)
        })
    })
}

fn parse_chat_ids(raw: &str) -> AppResult<Vec<i64>> {
    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.parse::<i64>().map_err(|_| {
                AppError::Config(format!(
                    "TELEGRAM_ALLOWED_CHAT_IDS contains invalid chat id: {part}"
                ))
            })
        })
        .collect()
}

#[derive(Clone, Eq, PartialEq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl SecretString {
    pub fn ct_eq(&self, other: &str) -> bool {
        let a = self.0.as_bytes();
        let b = other.as_bytes();
        a.len() == b.len() && a.ct_eq(b).into()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString(REDACTED)")
    }
}

fn required(values: &HashMap<String, String>, key: &str) -> AppResult<String> {
    values
        .get(key)
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .ok_or_else(|| missing_config(values, key))
}

fn missing_config(values: &HashMap<String, String>, missing_key: &str) -> AppError {
    let mut missing = vec![missing_key.to_owned()];
    for key in ["API_ADMIN_TOKEN", "DATABASE_URL", "DISCORD_BOT_TOKEN"] {
        if key != missing_key
            && values
                .get(key)
                .filter(|value| !value.trim().is_empty())
                .is_none()
        {
            missing.push(key.to_owned());
        }
    }
    missing.sort();
    missing.dedup();

    AppError::Config(format!("missing required config: {}", missing.join(", ")))
}
