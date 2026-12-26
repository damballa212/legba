//! Shared translation commands. Adapters supply the local administrator check.

use crate::core::translation::validation::normalize_supported_lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Subcommand {
    Activate,
    Deactivate,
    Status,
}

pub(crate) fn normalize_root(token: &str) -> bool {
    matches!(
        token.to_lowercase().as_str(),
        "traduccion" | "traducción" | "translation"
    )
}

pub(crate) fn normalize_subcommand(token: &str) -> Option<Subcommand> {
    match token.to_lowercase().as_str() {
        "activar" | "activate" => Some(Subcommand::Activate),
        "desactivar" | "deactivate" => Some(Subcommand::Deactivate),
        "estado" | "status" => Some(Subcommand::Status),
        _ => None,
    }
}

pub(crate) fn authorized(is_admin: bool, command: Subcommand) -> bool {
    is_admin || command == Subcommand::Status
}

#[derive(Clone, Copy)]
pub(crate) enum Locale {
    Spanish,
    English,
}

impl Locale {
    // The root determines the reply language even for mixed aliases and errors.
    pub(crate) fn from_command(rest: &str) -> Self {
        if rest
            .split_whitespace()
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("translation"))
        {
            Self::English
        } else {
            Self::Spanish
        }
    }

    pub(crate) fn text(self, spanish: &'static str, english: &'static str) -> &'static str {
        match self {
            Self::Spanish => spanish,
            Self::English => english,
        }
    }

    pub(crate) fn usage(self) -> String {
        self.text(
            "Uso: `!quip traduccion activar <idioma1> <idioma2>`, `desactivar` o `estado`.",
            "Usage: `!quip translation activate <language1> <language2>`, `deactivate` or `status`.",
        ).into()
    }

    pub(crate) fn parse(
        self,
        rest: &str,
        is_admin: bool,
    ) -> Result<(Subcommand, std::str::SplitWhitespace<'_>), String> {
        let mut args = rest.split_whitespace();
        if !args.next().is_some_and(normalize_root) {
            return Err(self.usage());
        }
        let command = args
            .next()
            .and_then(normalize_subcommand)
            .ok_or_else(|| self.usage())?;
        if !authorized(is_admin, command) {
            return Err(self.text(
                "❌ Solo un administrador autorizado puede cambiar la configuración de traducción.",
                "❌ Only an authorized administrator can change translation settings.",
            ).into());
        }
        Ok((command, args))
    }

    pub(crate) fn language(self, raw: &str) -> Result<String, String> {
        normalize_supported_lang(raw).ok_or_else(|| {
            self.text("❌ Idioma no reconocido.", "❌ Unsupported language.")
                .into()
        })
    }

    pub(crate) fn pair(self, a: &str, b: &str) -> Result<(String, String), String> {
        let (a, b) = (self.language(a)?, self.language(b)?);
        if a == b {
            return Err(self
                .text(
                    "❌ Elegí dos idiomas distintos.",
                    "❌ Choose two different languages.",
                )
                .into());
        }
        Ok((a, b))
    }

    pub(crate) fn read_error(self) -> String {
        self.text(
            "❌ No se pudo leer la configuración de traducción.",
            "❌ Could not read translation settings.",
        )
        .into()
    }

    pub(crate) fn write_error(self) -> String {
        self.text(
            "❌ No se pudo guardar la configuración de traducción.",
            "❌ Could not save translation settings.",
        )
        .into()
    }
}

/// Match a complete command token, preserving !aiadmin during the name transition.
pub(crate) fn command_body(input: &str) -> Option<&str> {
    let input = input.trim();
    let (prefix, rest) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
    (prefix.eq_ignore_ascii_case("!quip") || prefix.eq_ignore_ascii_case("!aiadmin"))
        .then(|| rest.trim())
}

pub(crate) fn help(rest: &str) -> Option<&'static str> {
    match rest.trim().to_ascii_lowercase().as_str() {
        "" | "help" => Some(
            "Quip · Translation help\n/setup · Link and configure Quip\n!quip translation status\n!quip language · !quip language forget\nAdmins can use !quip translation activate es en or !quip translation deactivate. Use !quip profile for tone and !quip mentions status for assistant settings.",
        ),
        "ayuda" => Some(
            "Quip · Ayuda de traducción\n/setup · Vincular y configurar Quip\n!quip traduccion estado\n!quip idioma · !quip idioma olvidar\nLos administradores pueden usar !quip traduccion activar es en o !quip traduccion desactivar. Usa !quip perfil para el tono y !quip menciones estado para los ajustes del asistente.",
        ),
        _ => None,
    }
}

#[cfg(test)]
mod quip_tests {
    use super::*;
    #[test]
    fn prefixes_and_help_work_in_both_languages() {
        for prefix in ["!quip", "!QUIP", "!aiadmin"] {
            assert!(
                help(command_body(&format!("{prefix}  ayuda")).unwrap())
                    .unwrap()
                    .contains("Ayuda")
            );
            assert!(
                help(command_body(&format!("{prefix} help")).unwrap())
                    .unwrap()
                    .contains("Translation")
            );
        }
        assert!(command_body("!quipper").is_none());
        assert!(command_body("example !quip").is_none());
    }
}
