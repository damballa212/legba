//! `!aiadmin traduccion activar/desactivar/estado` — the only surviving
//! `!aiadmin` subcommand. Everything else from the original RedBot cog
//! (audit/plan/ask/chat/logs/agent, setup token/url/status) is out of scope.
//!
//! Accepts both Spanish (original, still what production actually uses) and
//! English input via a single alias-normalization step, so the two languages
//! never require separate branches of logic to maintain — only the alias
//! table below grows if a new synonym is needed. Reply text stays Spanish
//! regardless of input language; that's a separate, bigger scope than "also
//! accept English commands."

use sqlx::PgPool;

use crate::core::{discord::channel_config, translation::validation::normalize_supported_lang};

const ADMIN_ONLY_MSG: &str =
    "❌ Solo un administrador del servidor puede cambiar la configuración de traducción.";
const DEFAULT_LANG_A: &str = "es";
const DEFAULT_LANG_B: &str = "ja";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subcommand {
    Activate,
    Deactivate,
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
        "desactivar" | "deactivate" => Some(Subcommand::Deactivate),
        "estado" | "status" => Some(Subcommand::Status),
        _ => None,
    }
}

/// Entry point called by the message handler for any message starting with `!aiadmin`.
/// `rest` is the text after the `!aiadmin` token (already trimmed).
pub async fn dispatch(
    pool: &PgPool,
    is_admin: bool,
    guild_id: &str,
    channel_id: &str,
    rest: &str,
) -> String {
    let mut parts = rest.split_whitespace();
    match parts.next() {
        Some(token) if normalize_root(token) => {
            handle_traduccion(pool, is_admin, guild_id, channel_id, parts).await
        }
        _ => "❓ Comando no reconocido. Usá `!aiadmin traduccion activar|desactivar|estado` \
             (o `translation activate|deactivate|status`)."
            .to_owned(),
    }
}

async fn handle_traduccion<'a>(
    pool: &PgPool,
    is_admin: bool,
    guild_id: &str,
    channel_id: &'a str,
    mut args: impl Iterator<Item = &'a str>,
) -> String {
    let Some(sub) = args.next() else {
        return "Uso: `!aiadmin traduccion activar|desactivar|estado`".to_owned();
    };
    let Some(subcommand) = normalize_subcommand(sub) else {
        return "❓ Subcomando desconocido. Usá `activar`, `desactivar` o `estado` \
                (o `activate`, `deactivate`, `status`)."
            .to_owned();
    };

    if !authorized(is_admin, subcommand) {
        return ADMIN_ONLY_MSG.to_owned();
    }
    let Some(args) = current_channel_args(channel_id, subcommand, args) else {
        return "❌ Usá el comando en el canal que querés configurar y revisá los argumentos."
            .to_owned();
    };
    match subcommand {
        Subcommand::Activate => activar(pool, guild_id, channel_id, args.into_iter()).await,
        Subcommand::Deactivate => desactivar(pool, guild_id, channel_id).await,
        Subcommand::Status => estado(pool, guild_id, channel_id).await,
    }
}

fn authorized(is_admin: bool, subcommand: Subcommand) -> bool {
    is_admin || subcommand == Subcommand::Status
}

// A mention may confirm the event channel but can never select another one.
fn current_channel_args<'a>(
    channel_id: &str,
    command: Subcommand,
    args: impl Iterator<Item = &'a str>,
) -> Option<Vec<&'a str>> {
    let mut args = args.peekable();
    if args
        .peek()
        .is_some_and(|first| *first == format!("<#{channel_id}>"))
    {
        args.next();
    }
    let rest: Vec<_> = args.collect();
    if rest.iter().any(|arg| arg.contains("<#"))
        || (command != Subcommand::Activate && !rest.is_empty())
    {
        return None;
    }
    Some(rest)
}

async fn activar<'a>(
    pool: &PgPool,
    guild_id: &str,
    channel_id: &str,
    mut rest: impl Iterator<Item = &'a str>,
) -> String {
    let lang_a = match rest.next() {
        Some(token) => match normalize_supported_lang(token) {
            Some(code) => code,
            None => return format!("❌ Idioma '{token}' no reconocido."),
        },
        None => DEFAULT_LANG_A.to_owned(),
    };
    let lang_b = match rest.next() {
        Some(token) => match normalize_supported_lang(token) {
            Some(code) => code,
            None => return format!("❌ Idioma '{token}' no reconocido."),
        },
        None => DEFAULT_LANG_B.to_owned(),
    };

    let mut extra_langs = Vec::new();
    for token in rest {
        match normalize_supported_lang(token) {
            Some(code) if code != lang_a && code != lang_b && !extra_langs.contains(&code) => {
                extra_langs.push(code);
            }
            Some(_) => {} // duplicate of lang_a/lang_b/already-added extra, skip
            None => return format!("❌ Idioma '{token}' no reconocido."),
        }
    }

    match channel_config::upsert(
        pool,
        channel_id,
        guild_id,
        true,
        &lang_a,
        &lang_b,
        &extra_langs,
    )
    .await
    {
        Ok(()) => {
            let extras = if extra_langs.is_empty() {
                String::new()
            } else {
                format!(" (+ {})", extra_langs.join(", "))
            };
            format!("✅ Traducción activada en <#{channel_id}>: {lang_a} ↔ {lang_b}{extras}")
        }
        Err(_) => "❌ No se pudo guardar la configuración de traducción.".to_owned(),
    }
}

async fn desactivar(pool: &PgPool, guild_id: &str, channel_id: &str) -> String {
    let existing = match channel_config::get(pool, channel_id, guild_id).await {
        Ok(existing) => existing,
        Err(_) => return "❌ No se pudo leer la configuración de traducción.".to_owned(),
    };

    let Some(existing) = existing else {
        return format!("ℹ️ <#{channel_id}> no tenía traducción activada.");
    };
    if !existing.translation_enabled {
        return format!("ℹ️ <#{channel_id}> ya estaba desactivado.");
    }

    match channel_config::set_enabled(pool, channel_id, guild_id, false).await {
        Ok(true) => format!("✅ Traducción desactivada en <#{channel_id}>."),
        Ok(false) => format!("ℹ️ <#{channel_id}> no tenía traducción activada."),
        Err(_) => "❌ No se pudo actualizar la configuración de traducción.".to_owned(),
    }
}

async fn estado(pool: &PgPool, guild_id: &str, channel_id: &str) -> String {
    match channel_config::get(pool, channel_id, guild_id).await {
        Ok(Some(c)) if c.translation_enabled => {
            let extras = if c.extra_langs.is_empty() {
                String::new()
            } else {
                format!(" (+ {})", c.extra_langs.join(", "))
            };
            format!(
                "✅ Traducción activa en <#{channel_id}>: {} ↔ {}{extras}",
                c.lang_a, c.lang_b
            )
        }
        Ok(_) => "ℹ️ La traducción está desactivada en este canal.".to_owned(),
        Err(_) => "❌ No se pudo leer la configuración de traducción.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_admins_can_change_settings() {
        for cmd in [Subcommand::Activate, Subcommand::Deactivate] {
            assert!(!authorized(false, cmd));
            assert!(authorized(true, cmd));
        }
        assert!(authorized(false, Subcommand::Status));
    }

    #[test]
    fn commands_never_redirect_to_another_channel() {
        for cmd in [
            Subcommand::Activate,
            Subcommand::Deactivate,
            Subcommand::Status,
        ] {
            for input in ["<#111>", "<#abc>", "<#999> <#111>", "es ja <#111>"] {
                assert!(current_channel_args("999", cmd, input.split_whitespace()).is_none());
            }
            assert!(current_channel_args("999", cmd, "<#999>".split_whitespace()).is_some());
        }
        assert_eq!(
            current_channel_args(
                "999",
                Subcommand::Activate,
                "<#999> es ja".split_whitespace()
            )
            .unwrap(),
            ["es", "ja"]
        );
    }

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
        assert_eq!(
            normalize_subcommand("desactivar"),
            Some(Subcommand::Deactivate)
        );
        assert_eq!(
            normalize_subcommand("DEACTIVATE"),
            Some(Subcommand::Deactivate)
        );
        assert_eq!(normalize_subcommand("estado"), Some(Subcommand::Status));
        assert_eq!(normalize_subcommand("status"), Some(Subcommand::Status));
        assert_eq!(normalize_subcommand("borrar"), None);
    }
}
