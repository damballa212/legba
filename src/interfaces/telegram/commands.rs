//! Configuration requires a permitted chat and an explicitly trusted user.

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

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Activate {
        chat_id: i64,
        lang_a: String,
        lang_b: String,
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
    rest: &str,
) -> String {
    let action = match authorize(chat_id, user_id, admins, rest) {
        Ok(action) => action,
        Err(reply) => return reply,
    };
    let Some(pool) = pool else {
        return "❌ Base de datos no configurada.".to_owned();
    };
    match action {
        Action::Status { chat_id } => estado(pool, chat_id).await,
        Action::Activate {
            chat_id,
            lang_a,
            lang_b,
        } => match chat_config::upsert(pool, chat_id, &lang_a, &lang_b).await {
            Ok(()) => format!("✅ Traducción configurada en este chat: {lang_a} ↔ {lang_b}"),
            Err(_) => "❌ No se pudo guardar la configuración de traducción.".to_owned(),
        },
    }
}

fn authorize(chat_id: i64, user_id: i64, admins: &[i64], rest: &str) -> Result<Action, String> {
    let mut args = rest.split_whitespace();
    if !args.next().is_some_and(normalize_root) {
        return Err("❓ Comando no reconocido. Usá `!aiadmin traduccion activar <idioma1> <idioma2>` o `!aiadmin traduccion estado`.".to_owned());
    }
    let Some(sub) = args.next() else {
        return Err("Uso: `!aiadmin traduccion activar <idioma1> <idioma2>` o `estado`".to_owned());
    };
    match normalize_subcommand(sub) {
        Some(Subcommand::Status) => return Ok(Action::Status { chat_id }),
        Some(Subcommand::Activate) if !admins.contains(&user_id) => {
            return Err("Solo un administrador autorizado puede cambiar los idiomas.".to_owned());
        }
        Some(Subcommand::Activate) => {}
        None => {
            return Err(
                "❓ Subcomando desconocido. Usá `activar` o `estado` (o `activate`/`status`)."
                    .to_owned(),
            );
        }
    }
    let (Some(raw_a), Some(raw_b)) = (args.next(), args.next()) else {
        return Err("Uso: `!aiadmin traduccion activar <idioma1> <idioma2>`".to_owned());
    };
    let language = |raw: &str| {
        normalize_supported_lang(raw).ok_or_else(|| format!("❌ Idioma '{raw}' no reconocido."))
    };
    Ok(Action::Activate {
        chat_id,
        lang_a: language(raw_a)?,
        lang_b: language(raw_b)?,
    })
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
                Err("Solo un administrador autorizado puede cambiar los idiomas.".to_owned())
            );
            assert_eq!(
                authorize(42, 7, admins, "translation status"),
                Ok(Action::Status { chat_id: 42 })
            );
        }
    }
}
