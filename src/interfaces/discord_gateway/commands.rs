//! Translation commands always target the channel that received the message.

use crate::core::{
    commands::{Locale, Subcommand},
    discord::channel_config,
};
use sqlx::PgPool;

const DEFAULT_LANG_A: &str = "es";
const DEFAULT_LANG_B: &str = "ja";

/// Entry point called by the message handler for any message starting with `!aiadmin`.
/// `rest` is the text after the `!aiadmin` token (already trimmed).
pub async fn dispatch(
    pool: &PgPool,
    is_admin: bool,
    guild_id: &str,
    channel_id: &str,
    rest: &str,
) -> String {
    let locale = Locale::from_command(rest);
    let (command, args) = match locale.parse(rest, is_admin) {
        Ok(parsed) => parsed,
        Err(reply) => return reply,
    };
    let Some(args) = current_channel_args(channel_id, command, args) else {
        return locale
            .text(
                "❌ Revisá los argumentos y usá solo el canal actual.",
                "❌ Check the arguments and use only the current channel.",
            )
            .into();
    };
    match command {
        Subcommand::Activate => {
            let (a, b, extras) = match languages(locale, &args) {
                Ok(languages) => languages,
                Err(reply) => return reply,
            };
            match channel_config::upsert(pool, channel_id, guild_id, true, &a, &b, &extras).await {
                Ok(()) => enabled(locale, channel_id, &a, &b, &extras),
                Err(_) => locale.write_error(),
            }
        }
        Subcommand::Deactivate => {
            match channel_config::set_enabled(pool, channel_id, guild_id, false).await {
                Ok(true) => format!(
                    "✅ {} <#{channel_id}>.",
                    locale.text("Traducción desactivada en", "Translation disabled in")
                ),
                Ok(false) => disabled(locale),
                Err(_) => locale.write_error(),
            }
        }
        Subcommand::Status => match channel_config::get(pool, channel_id, guild_id).await {
            Ok(Some(c)) if c.translation_enabled => {
                enabled(locale, channel_id, &c.lang_a, &c.lang_b, &c.extra_langs)
            }
            Ok(_) => disabled(locale),
            Err(_) => locale.read_error(),
        },
    }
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

fn languages(locale: Locale, args: &[&str]) -> Result<(String, String, Vec<String>), String> {
    let (a, b, rest) = match args {
        [] => (DEFAULT_LANG_A, DEFAULT_LANG_B, &[][..]),
        [a, b, rest @ ..] => (*a, *b, rest),
        _ => return Err(locale.usage()),
    };
    let (a, b) = locale.pair(a, b)?;
    let mut extras = Vec::new();
    for token in rest {
        let code = locale.language(token)?;
        if code != a && code != b && !extras.contains(&code) {
            extras.push(code);
        }
    }
    Ok((a, b, extras))
}

fn enabled(locale: Locale, channel_id: &str, a: &str, b: &str, extras: &[String]) -> String {
    let state = locale.text("Traducción activa en", "Translation enabled in");
    let mut reply = format!("✅ {state} <#{channel_id}>: {a} ↔ {b}");
    if !extras.is_empty() {
        reply.push_str(&format!(" (+ {})", extras.join(", ")));
    }
    reply
}

fn disabled(locale: Locale) -> String {
    locale
        .text(
            "ℹ️ La traducción está desactivada en este canal.",
            "ℹ️ Translation is disabled in this channel.",
        )
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::commands::{authorized, normalize_root, normalize_subcommand};

    #[test]
    fn activation_defaults_only_when_both_languages_are_omitted() {
        assert_eq!(
            languages(Locale::English, &[]),
            Ok(("es".into(), "ja".into(), vec![]))
        );
        assert!(languages(Locale::Spanish, &["es"]).is_err());
        assert_eq!(
            languages(Locale::English, &["es", "ja", "Russian", "ru", "Spanish"]),
            Ok(("es".into(), "ja".into(), vec!["ru".into()]))
        );
        assert!(languages(Locale::English, &["es", "ja", "zz"]).is_err());
    }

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
