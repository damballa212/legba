//! Configuration requires a permitted chat and an explicitly trusted user.

use sqlx::PgPool;

use crate::core::{
    commands::{Locale, Subcommand},
    telegram::chat_config,
};

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Activate {
        chat_id: i64,
        lang_a: String,
        lang_b: String,
    },
    Deactivate {
        chat_id: i64,
    },
    Status {
        chat_id: i64,
    },
}

pub async fn dispatch(
    pool: Option<&PgPool>,
    chat_id: i64,
    user_id: i64,
    admins: &[i64],
    defaults: (&str, &str),
    rest: &str,
) -> String {
    let locale = Locale::from_command(rest);
    let action = match authorize(chat_id, user_id, admins, rest) {
        Ok(action) => action,
        Err(reply) => return reply,
    };
    let Some(pool) = pool else {
        return locale
            .text(
                "❌ Base de datos no configurada.",
                "❌ Database is not configured.",
            )
            .into();
    };
    match action {
        Action::Status { chat_id } => match chat_config::get(pool, chat_id).await {
            Ok(config) => status(locale, config.as_ref(), defaults),
            Err(_) => locale.read_error(),
        },
        Action::Deactivate { chat_id } => match chat_config::disable(pool, chat_id, defaults).await
        {
            Ok(()) => locale
                .text(
                    "✅ Traducción desactivada en este chat.",
                    "✅ Translation disabled in this chat.",
                )
                .into(),
            Err(_) => locale.write_error(),
        },
        Action::Activate {
            chat_id,
            lang_a,
            lang_b,
        } => match chat_config::upsert(pool, chat_id, &lang_a, &lang_b).await {
            Ok(()) => format!(
                "✅ {}: {lang_a} ↔ {lang_b}",
                locale.text(
                    "Traducción activada en este chat",
                    "Translation enabled in this chat"
                )
            ),
            Err(_) => locale.write_error(),
        },
    }
}

fn authorize(chat_id: i64, user_id: i64, admins: &[i64], rest: &str) -> Result<Action, String> {
    let locale = Locale::from_command(rest);
    let (command, mut args) = locale.parse(rest, admins.contains(&user_id))?;
    match (command, args.next(), args.next(), args.next()) {
        (Subcommand::Status, None, None, None) => Ok(Action::Status { chat_id }),
        (Subcommand::Deactivate, None, None, None) => Ok(Action::Deactivate { chat_id }),
        (Subcommand::Activate, Some(a), Some(b), None) => {
            let (lang_a, lang_b) = locale.pair(a, b)?;
            Ok(Action::Activate {
                chat_id,
                lang_a,
                lang_b,
            })
        }
        _ => Err(locale.usage()),
    }
}

fn status(
    locale: Locale,
    config: Option<&chat_config::ChatConfig>,
    (a, b): (&str, &str),
) -> String {
    match config {
        Some(cfg) => {
            let state = if cfg.translation_enabled {
                locale.text("Traducción activa", "Translation enabled")
            } else {
                locale.text("Traducción desactivada", "Translation disabled")
            };
            format!("ℹ️ {state}: {} ↔ {}", cfg.lang_a, cfg.lang_b)
        }
        None => format!(
            "ℹ️ {}: {a} ↔ {b}",
            locale.text(
                "Traducción activa por defecto",
                "Translation enabled by default"
            )
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::commands::{normalize_root, normalize_subcommand};

    #[test]
    fn disabling_requires_a_trusted_user_and_targets_only_this_chat() {
        assert_eq!(
            authorize(-42, 7, &[7], "translation deactivate"),
            Ok(Action::Deactivate { chat_id: -42 })
        );
        assert!(
            authorize(-42, 8, &[7], "traduccion desactivar")
                .unwrap_err()
                .contains("administrador")
        );
        for args in [
            "desactivar 42",
            "estado 42",
            "activar es",
            "activar es ru en",
            "activar es español",
            "activar xx ru",
        ] {
            assert!(authorize(-42, 7, &[7], &format!("traducción {args}")).is_err());
        }
    }

    #[test]
    fn status_distinguishes_defaults_and_saved_settings() {
        assert_eq!(
            status(Locale::English, None, ("es", "ru")),
            "ℹ️ Translation enabled by default: es ↔ ru"
        );
        let mut cfg = chat_config::ChatConfig {
            chat_id: 42,
            translation_enabled: false,
            lang_a: "fr".into(),
            lang_b: "de".into(),
        };
        assert_eq!(
            status(Locale::Spanish, Some(&cfg), ("es", "ru")),
            "ℹ️ Traducción desactivada: fr ↔ de"
        );
        cfg.translation_enabled = true;
        assert_eq!(
            status(Locale::English, Some(&cfg), ("es", "ru")),
            "ℹ️ Translation enabled: fr ↔ de"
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
        assert_eq!(normalize_subcommand("estado"), Some(Subcommand::Status));
        assert_eq!(normalize_subcommand("status"), Some(Subcommand::Status));
        assert_eq!(normalize_subcommand("borrar"), None);
    }

    #[test]
    fn activation_is_scoped_to_the_originating_chat() {
        for chat_id in [-42, 42] {
            assert_eq!(
                authorize(chat_id, 7, &[7], "traducción activar es Russian"),
                Ok(Action::Activate {
                    chat_id,
                    lang_a: "es".into(),
                    lang_b: "ru".into()
                })
            );
        }
    }

    #[test]
    fn members_can_read_status_but_cannot_change_languages() {
        for admins in [&[][..], &[42][..]] {
            assert_eq!(
                authorize(42, 7, admins, "translation activate es ru"),
                Err(
                    "❌ Only an authorized administrator can change translation settings."
                        .to_owned()
                )
            );
            assert_eq!(
                authorize(42, 7, admins, "translation status"),
                Ok(Action::Status { chat_id: 42 })
            );
        }
    }
}
