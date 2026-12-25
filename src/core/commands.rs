//! Shared command vocabulary. Each adapter authorizes the action on its own resource.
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
