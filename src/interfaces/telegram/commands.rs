//! `!aiadmin traduccion activar <idioma1> <idioma2>|estado` for Telegram —
//! sets or shows a chat's language pair. Mirrors the Discord `!aiadmin`
//! command surface for muscle-memory, but skips Discord's admin-role gate:
//! access here is already restricted by `TELEGRAM_ALLOWED_CHAT_IDS`, so
//! anyone in an allowed chat can reconfigure it — same trust model as the
//! pre-existing hardcoded es/ru pair it replaces.

use sqlx::PgPool;

use crate::core::{telegram::chat_config, translation::validation::normalize_supported_lang};

pub const DEFAULT_LANG_A: &str = "es";
pub const DEFAULT_LANG_B: &str = "ru";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subcommand {
    Activate,
    Status,
}

fn normalize_root(token: &str) -> bool {
    matches!(
        token.to_lowercase().as_str(),
        "traduccion" | "traducción" | "translation"
    )
}

fn normalize_subcommand(token: &str) -> Option<Subcommand> {
    match token.to_lowercase().as_str() {
        "activar" | "activate" => Some(Subcommand::Activate),
        "estado" | "status" => Some(Subcommand::Status),
        _ => None,
    }
}

/// Entry point called for any Telegram text starting with `!aiadmin`.
/// `rest` is the text after the `!aiadmin` token (already trimmed).
pub async fn dispatch(pool: &PgPool, chat_id: i64, rest: &str) -> String {
    let mut parts = rest.split_whitespace();
    match parts.next() {
        Some(token) if normalize_root(token) => handle_traduccion(pool, chat_id, parts).await,
        _ => "❓ Comando no reconocido. Usá `!aiadmin traduccion activar <idioma1> <idioma2>` \
             o `!aiadmin traduccion estado`."
            .to_owned(),
    }
}

async fn handle_traduccion<'a>(
    pool: &PgPool,
    chat_id: i64,
    mut args: impl Iterator<Item = &'a str>,
) -> String {
    let Some(sub) = args.next() else {
        return "Uso: `!aiadmin traduccion activar <idioma1> <idioma2>` o `estado`".to_owned();
    };
    let Some(subcommand) = normalize_subcommand(sub) else {
        return "❓ Subcomando desconocido. Usá `activar` o `estado` (o `activate`/`status`)."
            .to_owned();
    };

    match subcommand {
        Subcommand::Activate => activar(pool, chat_id, args).await,
        Subcommand::Status => estado(pool, chat_id).await,
    }
}

async fn activar<'a>(
    pool: &PgPool,
    chat_id: i64,
    mut args: impl Iterator<Item = &'a str>,
) -> String {
    let Some(raw_a) = args.next() else {
        return "Uso: `!aiadmin traduccion activar <idioma1> <idioma2>`".to_owned();
    };
    let Some(raw_b) = args.next() else {
        return "Uso: `!aiadmin traduccion activar <idioma1> <idioma2>`".to_owned();
    };

    let Some(lang_a) = normalize_supported_lang(raw_a) else {
        return format!("❌ Idioma '{raw_a}' no reconocido.");
    };
    let Some(lang_b) = normalize_supported_lang(raw_b) else {
        return format!("❌ Idioma '{raw_b}' no reconocido.");
    };

    match chat_config::upsert(pool, chat_id, &lang_a, &lang_b).await {
        Ok(()) => format!("✅ Traducción configurada en este chat: {lang_a} ↔ {lang_b}"),
        Err(_) => "❌ No se pudo guardar la configuración de traducción.".to_owned(),
    }
}

async fn estado(pool: &PgPool, chat_id: i64) -> String {
    match chat_config::get(pool, chat_id).await {
        Ok(Some(cfg)) => format!("ℹ️ Este chat traduce: {} ↔ {}", cfg.lang_a, cfg.lang_b),
        Ok(None) => format!(
            "ℹ️ Este chat no tiene configuración propia, usa el par por defecto: \
             {DEFAULT_LANG_A} ↔ {DEFAULT_LANG_B}"
        ),
        Err(_) => "❌ No se pudo leer la configuración de traducción.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_root_accepts_spanish_and_english() {
        assert!(normalize_root("traduccion"));
        assert!(normalize_root("traducción"));
        assert!(normalize_root("TRANSLATION"));
        assert!(!normalize_root("traducciones"));
    }

    #[test]
    fn normalize_subcommand_accepts_spanish_and_english() {
        assert_eq!(normalize_subcommand("activar"), Some(Subcommand::Activate));
        assert_eq!(normalize_subcommand("Activate"), Some(Subcommand::Activate));
        assert_eq!(normalize_subcommand("estado"), Some(Subcommand::Status));
        assert_eq!(normalize_subcommand("status"), Some(Subcommand::Status));
        assert_eq!(normalize_subcommand("borrar"), None);
    }
}
