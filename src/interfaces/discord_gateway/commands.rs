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
    default_channel_id: &str,
    rest: &str,
) -> String {
    let mut parts = rest.split_whitespace();
    match parts.next() {
        Some(token) if normalize_root(token) => {
            handle_traduccion(pool, is_admin, guild_id, default_channel_id, parts).await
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
    default_channel_id: &'a str,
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

    match subcommand {
        Subcommand::Activate => {
            if !is_admin {
                return ADMIN_ONLY_MSG.to_owned();
            }
            activar(pool, guild_id, default_channel_id, args).await
        }
        Subcommand::Deactivate => {
            if !is_admin {
                return ADMIN_ONLY_MSG.to_owned();
            }
            desactivar(pool, default_channel_id, args).await
        }
        Subcommand::Status => estado(pool, guild_id).await,
    }
}

/// Parse a leading `<#channel_id>` mention if present, returning the resolved
/// channel id and the remaining tokens (language args).
fn take_channel_mention<'a>(
    default_channel_id: &'a str,
    mut args: impl Iterator<Item = &'a str>,
) -> (String, Vec<&'a str>) {
    let mut remaining = args.by_ref().peekable();
    if let Some(first) = remaining.peek()
        && let Some(id) = parse_channel_mention(first)
    {
        remaining.next();
        return (id, remaining.collect());
    }
    (default_channel_id.to_owned(), remaining.collect())
}

fn parse_channel_mention(token: &str) -> Option<String> {
    let inner = token.strip_prefix("<#")?.strip_suffix('>')?;
    if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()) {
        Some(inner.to_owned())
    } else {
        None
    }
}

async fn activar<'a>(
    pool: &PgPool,
    guild_id: &str,
    default_channel_id: &'a str,
    args: impl Iterator<Item = &'a str>,
) -> String {
    let (channel_id, mut rest) = take_channel_mention(default_channel_id, args);
    rest.reverse(); // so we can `pop()` from the front in original order

    let lang_a = match rest.pop() {
        Some(token) => match normalize_supported_lang(token) {
            Some(code) => code,
            None => return format!("❌ Idioma '{token}' no reconocido."),
        },
        None => DEFAULT_LANG_A.to_owned(),
    };
    let lang_b = match rest.pop() {
        Some(token) => match normalize_supported_lang(token) {
            Some(code) => code,
            None => return format!("❌ Idioma '{token}' no reconocido."),
        },
        None => DEFAULT_LANG_B.to_owned(),
    };

    let mut extra_langs = Vec::new();
    while let Some(token) = rest.pop() {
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
        &channel_id,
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

async fn desactivar<'a>(
    pool: &PgPool,
    default_channel_id: &'a str,
    args: impl Iterator<Item = &'a str>,
) -> String {
    let (channel_id, _rest) = take_channel_mention(default_channel_id, args);

    let existing = match channel_config::get(pool, &channel_id).await {
        Ok(existing) => existing,
        Err(_) => return "❌ No se pudo leer la configuración de traducción.".to_owned(),
    };

    let Some(existing) = existing else {
        return format!("ℹ️ <#{channel_id}> no tenía traducción activada.");
    };
    if !existing.translation_enabled {
        return format!("ℹ️ <#{channel_id}> ya estaba desactivado.");
    }

    match channel_config::set_enabled(pool, &channel_id, false).await {
        Ok(true) => format!("✅ Traducción desactivada en <#{channel_id}>."),
        Ok(false) => format!("ℹ️ <#{channel_id}> no tenía traducción activada."),
        Err(_) => "❌ No se pudo actualizar la configuración de traducción.".to_owned(),
    }
}

async fn estado(pool: &PgPool, guild_id: &str) -> String {
    match channel_config::list_enabled_for_guild(pool, guild_id).await {
        Ok(channels) if channels.is_empty() => {
            "ℹ️ No hay canales con traducción activa en este servidor.".to_owned()
        }
        Ok(channels) => {
            let lines: Vec<String> = channels
                .into_iter()
                .map(|c| {
                    let extras = if c.extra_langs.is_empty() {
                        String::new()
                    } else {
                        format!(" (+ {})", c.extra_langs.join(", "))
                    };
                    format!(
                        "• <#{}>: {} ↔ {}{}",
                        c.channel_id, c.lang_a, c.lang_b, extras
                    )
                })
                .collect();
            format!("**Canales con traducción activa:**\n{}", lines.join("\n"))
        }
        Err(_) => "❌ No se pudo leer la configuración de traducción.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_channel_mention() {
        assert_eq!(
            parse_channel_mention("<#123456789>"),
            Some("123456789".to_owned())
        );
    }

    #[test]
    fn rejects_non_numeric_channel_mention() {
        assert_eq!(parse_channel_mention("<#abc>"), None);
        assert_eq!(parse_channel_mention("general"), None);
        assert_eq!(parse_channel_mention("es"), None);
    }

    #[test]
    fn take_channel_mention_falls_back_to_default() {
        let (channel_id, rest) = take_channel_mention("999", vec!["es", "ja"].into_iter());
        assert_eq!(channel_id, "999");
        assert_eq!(rest, vec!["es", "ja"]);
    }

    #[test]
    fn take_channel_mention_uses_leading_mention() {
        let (channel_id, rest) =
            take_channel_mention("999", vec!["<#111>", "es", "ja"].into_iter());
        assert_eq!(channel_id, "111");
        assert_eq!(rest, vec!["es", "ja"]);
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
