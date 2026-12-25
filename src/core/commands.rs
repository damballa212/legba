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
            "Uso: `!aiadmin traduccion activar <idioma1> <idioma2>`, `desactivar` o `estado`.",
            "Usage: `!aiadmin translation activate <language1> <language2>`, `deactivate` or `status`.",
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
