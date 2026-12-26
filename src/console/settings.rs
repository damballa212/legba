use super::{Failure, Result, store::Settings};
use crate::core::config::{AppConfig, provider_url};
use serde_json::{Value, json};

const KEYS: &[&str] = &[
    "DATABASE_URL",
    "DISCORD_BOT_TOKEN",
    "TELEGRAM_BOT_TOKEN",
    "DISCORD_GATEWAY_ENABLED",
    "AI_ENABLED",
    "AI_BASE_URL",
    "AI_MODEL",
    "OPENAI_API_KEY",
    "RETENTION_DAYS",
    "TRANSLATION_BASE_URL",
    "TRANSLATION_MODEL",
    "TRANSLATION_API_KEY",
    "TRANSLATION_REASONING_EFFORT",
    "TRANSLATION_FALLBACK_MODEL",
    "TRANSLATION_FALLBACK_BASE_URL",
    "TRANSLATION_FALLBACK_API_KEY",
    "TRANSLATION_FALLBACK2_MODEL",
    "TRANSLATION_FALLBACK2_BASE_URL",
    "TRANSLATION_FALLBACK2_API_KEY",
    "WHISPER_API_KEY",
    "WHISPER_BASE_URL",
    "WHISPER_MODEL",
    "TTS_API_KEY",
    "TTS_MODEL",
    "TTS_BASE_URL",
    "TTS_VOICE",
    "TTS_VOICES",
    "TAVILY_API_KEY",
];
const OPERATOR_ONLY: &[&str] = &[
    "API_ADMIN_TOKEN",
    "TELEGRAM_WEBHOOK_SECRET",
    "APP_HOST",
    "APP_PORT",
    "PORT",
    "RUST_LOG",
    "HISTORY_ENABLED",
    "POSTGRES_PASSWORD",
];
const ROUTES: &[(&str, &str)] = &[
    ("AI_BASE_URL", "OPENAI_API_KEY"),
    ("TRANSLATION_BASE_URL", "TRANSLATION_API_KEY"),
    (
        "TRANSLATION_FALLBACK_BASE_URL",
        "TRANSLATION_FALLBACK_API_KEY",
    ),
    (
        "TRANSLATION_FALLBACK2_BASE_URL",
        "TRANSLATION_FALLBACK2_API_KEY",
    ),
    ("WHISPER_BASE_URL", "WHISPER_API_KEY"),
    ("TTS_BASE_URL", "TTS_API_KEY"),
];
pub fn allowed(values: Settings) -> Settings {
    values
        .into_iter()
        .filter(|(k, v)| {
            (KEYS.contains(&k.as_str()) || OPERATOR_ONLY.contains(&k.as_str()))
                && !v.trim().is_empty()
        })
        .collect()
}
pub fn read(store: &super::store::Store) -> Result<Settings> {
    let mut map = allowed(std::env::vars().collect());
    let managed = store.load()?;
    // Empty entries deliberately disable an inherited setting.
    for (key, value) in managed {
        if value.is_empty() {
            map.remove(&key);
        } else {
            map.insert(key, value);
        }
    }
    Ok(map)
}
pub fn visible(settings: &Settings) -> Value {
    let mut values = serde_json::Map::new();
    for k in KEYS {
        if let Some(v) = settings.get(*k) {
            let secret = k.ends_with("_TOKEN") || k.ends_with("_KEY") || *k == "DATABASE_URL";
            if secret {
                values.insert(k.to_string(), json!(true));
            } else if !k.ends_with("_URL") || provider_url(v).is_some() {
                values.insert(k.to_string(), json!(v));
            }
        }
    }
    values.insert(
        "webhook".into(),
        json!(settings.contains_key("TELEGRAM_WEBHOOK_SECRET")),
    );
    let mut view = Value::Object(values);
    if let Ok(cfg) = parse(settings) {
        view["effective_model"] = json!(cfg.translation_model);
        view["effective_key"] = json!(cfg.translation_key().is_some());
        view["stt"] = json!(cfg.whisper_credentials().is_some());
        view["tts"] = json!(cfg.tts_credentials().is_some());
        view["AI_ENABLED"] = json!(cfg.ai_enabled.to_string());
        view["RETENTION_DAYS"] = json!(cfg.retention_days.to_string());
    }
    view
}
pub fn parse(map: &Settings) -> Result<AppConfig> {
    let config = AppConfig::from_pairs(map.clone())
        .map_err(|_| Failure::Input("Revisa PostgreSQL, credenciales, modelos y retención."))?;
    config.validate_providers().map_err(|_| {
        Failure::Input("Cada proveedor activo necesita una URL y una clave válida para su origen.")
    })?;
    Ok(config)
}
pub fn patch(old: &Settings, fields: &Settings) -> Result<Settings> {
    let mut next = old.clone();
    for (k, v) in fields {
        if !KEYS.contains(&k.as_str()) || v.len() > 4096 || v.chars().any(char::is_control) {
            return Err(Failure::Input("Campo no permitido o demasiado largo."));
        }
        let value = v.trim();
        if k == "DATABASE_URL" {
            if old.contains_key(k) {
                return Err(Failure::Input(
                    "La base existente solo se puede cambiar desde el servidor.",
                ));
            }
            let db = reqwest::Url::parse(value)
                .map_err(|_| Failure::Input("URL de PostgreSQL inválida."))?;
            if !matches!(db.scheme(), "postgres" | "postgresql")
                || !db.has_host()
                || db.path().len() < 2
                || db.query_pairs().any(|(k, _)| {
                    !matches!(k.as_ref(), "sslmode" | "pgbouncer" | "channel_binding")
                })
            {
                return Err(Failure::Input(
                    "Se necesita una URL de PostgreSQL con servidor y nombre de base.",
                ));
            }
        }
        if value.is_empty() {
            next.remove(k);
        } else {
            next.insert(k.clone(), value.into());
        }
    }
    for (endpoint, key) in ROUTES {
        if fields.contains_key(*endpoint)
            && let Some(raw) = next.get(*endpoint)
            && !provider_url(raw).is_some_and(|u| u.scheme() == "https")
        {
            return Err(Failure::Input(
                "Usa HTTPS sin credenciales, parámetros ni fragmentos.",
            ));
        }
        // A model can inherit a base URL. Check the resolved target as well as explicit changes.
        let target = |map: &Settings| {
            map.get(*endpoint)
                .or_else(|| {
                    endpoint
                        .starts_with("TRANSLATION")
                        .then(|| map.get("AI_BASE_URL"))
                        .flatten()
                })
                .cloned()
        };
        if next.contains_key(*key)
            && old.contains_key(*key)
            && target(old) != target(&next)
            && !fields.contains_key(*key)
        {
            return Err(Failure::Input(
                "Al cambiar un destino vuelve a introducir su clave o elimínala.",
            ));
        }
    }
    if let Some(token) = next.get("TELEGRAM_BOT_TOKEN")
        && !token.split_once(':').is_some_and(|(id, t)| {
            !id.is_empty()
                && id.bytes().all(|x| x.is_ascii_digit())
                && !t.is_empty()
                && t.bytes()
                    .all(|x| x.is_ascii_alphanumeric() || b"_-".contains(&x))
        })
    {
        return Err(Failure::Input("Formato de token de Telegram inválido."));
    }
    if next.get("DISCORD_BOT_TOKEN").is_some_and(|v| {
        !v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    }) {
        return Err(Failure::Input("Formato de token de Discord inválido."));
    }
    let cfg = parse(&next)?;
    if cfg.ai_enabled
        && !next.contains_key("TRANSLATION_MODEL")
        && !next.contains_key("AI_MODEL")
        && (fields.contains_key("AI_ENABLED")
            || fields.contains_key("TRANSLATION_MODEL")
            || fields.contains_key("AI_MODEL"))
    {
        return Err(Failure::Input(
            "Elige un modelo antes de activar las traducciones.",
        ));
    }
    Ok(next)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panel_uses_the_workers_model_and_preserves_inherited_credentials() {
        let base = Settings::from([
            ("DATABASE_URL".into(), "postgres://host/private".into()),
            ("AI_MODEL".into(), "base".into()),
            ("OPENAI_API_KEY".into(), "private-sentinel".into()),
            ("AI_ENABLED".into(), "true".into()),
        ]);
        let dedicated = patch(
            &base,
            &Settings::from([("TRANSLATION_MODEL".into(), "chosen".into())]),
        )
        .unwrap();
        let view = visible(&dedicated);
        assert_eq!(view["effective_model"], "chosen");
        assert_eq!(view["effective_key"], true);
        assert!(!view.to_string().contains("private"));
        let edited = patch(
            &dedicated,
            &Settings::from([("TRANSLATION_REASONING_EFFORT".into(), "none".into())]),
        )
        .unwrap();
        assert_eq!(edited["OPENAI_API_KEY"], base["OPENAI_API_KEY"]);
        assert_eq!(visible(&edited)["effective_model"], "chosen");
        assert_eq!(visible(&base)["effective_model"], "base");
        assert!(patch(&base, &Settings::from([("AI_MODEL".into(), String::new())])).is_err());
    }
    #[test]
    fn secrets_are_write_only_and_cannot_follow_a_changed_destination() {
        let old = Settings::from([
            ("DATABASE_URL".into(), "postgres://host/private".into()),
            ("AI_BASE_URL".into(), "https://first.invalid".into()),
            ("OPENAI_API_KEY".into(), "private-sentinel".into()),
        ]);
        assert!(!visible(&old).to_string().contains("private"));
        for (k, v) in [
            ("APP_HOST", "0.0.0.0"),
            ("AI_BASE_URL", "https://second.invalid"),
            ("DATABASE_URL", "postgres://other/db"),
            ("WHISPER_BASE_URL", "http://other"),
            ("RUST_LOG", "debug"),
        ] {
            assert!(patch(&old, &Settings::from([(k.into(), v.into())])).is_err());
        }
    }
}
