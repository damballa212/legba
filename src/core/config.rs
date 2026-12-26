use std::{
    collections::HashMap,
    env, fmt,
    net::{IpAddr, SocketAddr},
};
use subtle::ConstantTimeEq;

use crate::core::errors::{AppError, AppResult};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppConfig {
    pub app_host: IpAddr,
    pub app_port: u16,
    pub database_url: SecretString,
    pub discord_bot_token: Option<SecretString>,
    pub discord_gateway_enabled: bool,
    pub discord_default_lang_a: String,
    pub discord_default_lang_b: String,
    pub discord_admin_enabled: bool,
    pub api_admin_token: Option<SecretString>,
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
    /// provider. Only an explicit base URL enables transcription.
    pub whisper_api_key: Option<SecretString>,
    pub whisper_base_url: Option<String>,
    pub whisper_model: String,
    pub tts_api_key: Option<SecretString>,
    pub tts_base_url: Option<String>,
    pub tts_model: String,
    tts_voice: Option<String>,
    tts_voices: HashMap<String, String>,
    pub translation_model: String,
    pub translation_base_url: String,
    pub translation_fallback_model: Option<String>,
    pub translation_fallback_api_key: Option<SecretString>,
    pub translation_fallback_base_url: String,
    pub translation_fallback2_model: Option<String>,
    pub translation_fallback2_base_url: String,
    pub translation_fallback2_api_key: Option<SecretString>,
    pub tavily_api_key: Option<SecretString>,
    pub telegram_bot_token: Option<SecretString>,
    pub telegram_webhook_secret: Option<SecretString>,
    pub history_enabled: bool,
    pub retention_days: u32,
    pub telegram_admin_user_ids: Vec<i64>,
    pub telegram_allowed_chat_ids: Vec<i64>,
    pub telegram_default_lang_a: String,
    pub telegram_default_lang_b: String,
    pub telegram_allow_all_chats: bool,
}

impl AppConfig {
    pub fn from_env() -> AppResult<Self> {
        let config = Self::from_pairs(env::vars())?;
        config.validate_providers()?;
        Ok(config)
    }

    /// Validate only enabled services, before opening a database or network connection.
    pub fn validate_providers(&self) -> AppResult<()> {
        if !self.ai_enabled {
            return Ok(());
        }
        if self.translation_key().is_none() {
            return Err(AppError::Config(
                "AI_ENABLED requires a valid translation URL and a matching TRANSLATION_API_KEY or OPENAI_API_KEY".to_owned(),
            ));
        }
        for (name, model, url, explicit) in [
            (
                "TRANSLATION_FALLBACK",
                &self.translation_fallback_model,
                &self.translation_fallback_base_url,
                &self.translation_fallback_api_key,
            ),
            (
                "TRANSLATION_FALLBACK2",
                &self.translation_fallback2_model,
                &self.translation_fallback2_base_url,
                &self.translation_fallback2_api_key,
            ),
        ] {
            if model.is_some() && self.fallback_key(url, explicit.as_ref()).is_none() {
                return Err(AppError::Config(format!(
                    "{name}_MODEL requires a valid {name}_BASE_URL and matching credentials"
                )));
            }
        }
        if self.whisper_base_url.is_some() && self.whisper_credentials().is_none() {
            return Err(AppError::Config(
                "WHISPER_BASE_URL requires a valid URL and matching credentials".into(),
            ));
        }
        if self.tts_base_url.is_some() && self.tts_credentials().is_none() {
            return Err(AppError::Config(
                "TTS_BASE_URL requires a valid URL and matching credentials".into(),
            ));
        }
        if self.discord_admin_enabled
            && self.openai_api_key.is_some()
            && provider_url(&self.ai_base_url).is_none()
        {
            return Err(AppError::Config(
                "Invalid AI_BASE_URL for administration".into(),
            ));
        }
        Ok(())
    }

    pub fn tts_voice_for(&self, lang: &str) -> &str {
        self.tts_voices
            .get(lang)
            .map(String::as_str)
            .or(self.tts_voice.as_deref())
            .unwrap_or(match lang {
                "ja" => "nova",
                "ru" | "ky" => "onyx",
                _ => "alloy",
            })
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

        let setting = |name: &str| {
            values
                .get(name)
                .map(|v| v.trim())
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        let flag = |name: &str, default: bool| match values.get(name) {
            None => Ok(default),
            Some(v) if v.trim().eq_ignore_ascii_case("true") => Ok(true),
            Some(v) if v.trim().eq_ignore_ascii_case("false") => Ok(false),
            _ => Err(AppError::Config(format!("{name} must be true or false"))),
        };
        let host = values.get("APP_HOST").map_or("127.0.0.1", |v| v.trim());
        let app_host = match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
            Some(ipv6) => ipv6.parse().map(IpAddr::V6),
            None => host.parse::<IpAddr>(),
        }
        .map_err(|_| AppError::Config("APP_HOST must be an IPv4 or IPv6 address".to_owned()))?;
        let port_key = if values.contains_key("APP_PORT") {
            "APP_PORT"
        } else {
            "PORT"
        };
        let app_port = values
            .get(port_key)
            .map_or("8080", |v| v.trim())
            .parse::<u16>()
            .map_err(|_| AppError::Config(format!("{port_key} must be a valid TCP port")))?;
        let database_url = setting("DATABASE_URL")
            .map(SecretString::new)
            .ok_or_else(|| AppError::Config("missing required config: DATABASE_URL".to_owned()))?;
        let rust_log = setting("RUST_LOG").unwrap_or_else(|| "info".to_owned());
        let discord_bot_token = setting("DISCORD_BOT_TOKEN").map(SecretString::new);
        let discord_gateway_enabled = flag("DISCORD_GATEWAY_ENABLED", discord_bot_token.is_some())?;
        let discord_admin_enabled = flag("DISCORD_ADMIN_ENABLED", false)?;
        let api_admin_token = setting("API_ADMIN_TOKEN").map(SecretString::new);
        if discord_gateway_enabled && discord_bot_token.is_none() {
            return Err(AppError::Config(
                "DISCORD_GATEWAY_ENABLED requires DISCORD_BOT_TOKEN".to_owned(),
            ));
        }
        if discord_admin_enabled && !cfg!(feature = "discord-admin") {
            return Err(AppError::Config(
                "DISCORD_ADMIN_ENABLED requires a build with --features discord-admin".into(),
            ));
        }
        if discord_admin_enabled && (discord_bot_token.is_none() || api_admin_token.is_none()) {
            return Err(AppError::Config(
                "DISCORD_ADMIN_ENABLED requires DISCORD_BOT_TOKEN and API_ADMIN_TOKEN".to_owned(),
            ));
        }

        let openai_api_key = setting("OPENAI_API_KEY").map(SecretString::new);
        let ai_enabled = flag("AI_ENABLED", false)?;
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
        let tavily_api_key = setting("TAVILY_API_KEY").map(SecretString::new);
        let telegram_bot_token = setting("TELEGRAM_BOT_TOKEN").map(SecretString::new);
        let telegram_webhook_secret = setting("TELEGRAM_WEBHOOK_SECRET").map(SecretString::new);
        if telegram_bot_token.is_some() != telegram_webhook_secret.is_some() {
            return Err(AppError::Config(
                "Set TELEGRAM_BOT_TOKEN and TELEGRAM_WEBHOOK_SECRET together".to_owned(),
            ));
        }
        let defaults = |platform: &str, second: &str| {
            let a = format!("{platform}_DEFAULT_LANG_A");
            let b = format!("{platform}_DEFAULT_LANG_B");
            crate::core::translation::service::validate_langs(
                setting(&a).as_deref().unwrap_or("es"),
                setting(&b).as_deref().unwrap_or(second),
                &[],
            )
            .map(|(a, b, _)| (a, b))
            .map_err(|_| {
                AppError::Config(format!("{a} and {b} must be distinct supported languages"))
            })
        };
        let (discord_default_lang_a, discord_default_lang_b) = defaults("DISCORD", "ja")?;
        let (telegram_default_lang_a, telegram_default_lang_b) = defaults("TELEGRAM", "ru")?;
        let mut tts_voices = HashMap::new();
        if let Some(raw) = setting("TTS_VOICES") {
            let invalid = || {
                AppError::Config(
                    "TTS_VOICES requires unique language=voice pairs separated by commas".into(),
                )
            };
            for item in raw.split(',') {
                let (code, voice) = item.split_once('=').ok_or_else(invalid)?;
                let code =
                    crate::core::translation::normalize_supported_lang(code).ok_or_else(invalid)?;
                let voice = voice.trim();
                if voice.is_empty()
                    || voice.contains('=')
                    || tts_voices.insert(code, voice.into()).is_some()
                {
                    return Err(invalid());
                }
            }
        }
        let telegram_allow_all_chats = flag("TELEGRAM_ALLOW_ALL_CHATS", false)?;
        let telegram_allowed_chat_ids = values
            .get("TELEGRAM_ALLOWED_CHAT_IDS")
            .map(|raw| parse_chat_ids(raw))
            .transpose()?
            .unwrap_or_default();

        let history_enabled = flag("HISTORY_ENABLED", false)?;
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
            discord_default_lang_a,
            discord_default_lang_b,
            tts_voice: setting("TTS_VOICE"),
            tts_voices,
            discord_admin_enabled,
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
            tavily_api_key,
            telegram_bot_token,
            telegram_webhook_secret,
            telegram_allowed_chat_ids,
            telegram_default_lang_a,
            telegram_default_lang_b,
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
        SocketAddr::new(self.app_host, self.app_port)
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
            part.parse::<i64>()
                .map_err(|_| AppError::Config("invalid TELEGRAM_ALLOWED_CHAT_IDS".to_owned()))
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
