use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

/// Status of a plan lifecycle
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    /// Plan created, not yet validated
    Draft,
    /// Plan validated and ready for dry-run
    Validated,
    /// Dry-run completed, awaiting confirmation
    DryRun,
    /// Plan confirmed by a human, ready to apply
    Confirmed,
    Applying,
    RollingBack,
    Reconciliation,
    /// Plan applied successfully
    Applied,
    /// Applied plan was rolled back
    RolledBack,
    /// Plan was rejected or cancelled
    Cancelled,
}

/// A discrete action within a plan
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActionKind {
    /// Create a new category
    CreateCategory {
        name: String,
        /// Optional position (Discord sorts by position)
        position: Option<i32>,
    },
    /// Create a text channel inside a category
    CreateTextChannel {
        name: String,
        /// Category channel ID where it will live
        category_id: String,
        /// Optional topic / description
        topic: Option<String>,
        position: Option<i32>,
    },
    /// Create a voice channel inside a category
    CreateVoiceChannel {
        name: String,
        category_id: String,
        position: Option<i32>,
    },
    /// Rename an existing channel
    RenameChannel {
        channel_id: String,
        /// Original name — stored for dry-run diff and rollback
        old_name: String,
        new_name: String,
    },
    /// Move a channel to a different category
    MoveChannel {
        channel_id: String,
        channel_name: String,
        old_category_id: Option<String>,
        new_category_id: String,
        new_category_name: String,
    },
    /// Create a new role
    CreateRole {
        name: String,
        /// Permission bits as u64 — 0 means no extra permissions
        permissions: u64,
        color: u32,
        hoist: bool,
        mentionable: bool,
    },
    /// Update the topic of a text channel
    UpdateTopic {
        channel_id: String,
        old_topic: Option<String>,
        new_topic: String,
    },
    /// Modify a role's permission bits
    ModifyRolePermissions {
        role_id: String,
        role_name: String,
        old_permissions: u64,
        new_permissions: u64,
    },
    /// Set permission overwrites on a specific channel for a role or member
    SetChannelPermissions {
        channel_id: String,
        channel_name: String,
        /// Role or user ID receiving the overwrite
        overwrite_id: String,
        /// Human-readable name for display (e.g. "@everyone")
        overwrite_name: String,
        /// 0 = role, 1 = member
        overwrite_type: u8,
        /// Permission bits to explicitly allow
        allow: u64,
        /// Permission bits to explicitly deny
        deny: u64,
    },
}

impl ActionKind {
    /// Human-readable label for logging / dry-run output
    pub fn label(&self) -> String {
        match self {
            Self::CreateCategory { name, .. } => format!("Crear categoría «{name}»"),
            Self::CreateTextChannel { name, .. } => format!("Crear canal de texto #{name}"),
            Self::CreateVoiceChannel { name, .. } => format!("Crear canal de voz «{name}»"),
            Self::RenameChannel {
                old_name, new_name, ..
            } => format!("Renombrar #{old_name} a #{new_name}"),
            Self::MoveChannel {
                channel_name,
                new_category_name,
                ..
            } => {
                format!("Mover #{channel_name} a «{new_category_name}»")
            }
            Self::CreateRole { name, .. } => format!("Crear rol «{name}»"),
            Self::UpdateTopic { .. } => "Actualizar descripción de canal".to_owned(),
            Self::ModifyRolePermissions {
                role_name,
                old_permissions,
                new_permissions,
                ..
            } => format!(
                "Modificar permisos de «{role_name}»: {old_permissions} a {new_permissions}"
            ),
            Self::SetChannelPermissions {
                channel_name,
                overwrite_name,
                allow,
                deny,
                ..
            } => format!(
                "Permisos en #{channel_name} para {overwrite_name}: allow={allow} deny={deny}"
            ),
        }
    }

    /// Whether this action is considered sensitive (requires human confirmation)
    pub fn is_sensitive(&self) -> bool {
        match self {
            Self::CreateRole { permissions, .. } => *permissions != 0,
            Self::ModifyRolePermissions { .. } => true,
            Self::SetChannelPermissions { .. } => true,
            _ => false,
        }
    }
}

/// A single step inside a plan
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedAction {
    pub id: Uuid,
    pub action: ActionKind,
    /// Set during dry-run to explain what would happen
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dry_run_note: Option<String>,
}

impl PlannedAction {
    pub fn new(action: ActionKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            action,
            dry_run_note: None,
        }
    }

    pub fn with_dry_run_note(mut self, note: impl Into<String>) -> Self {
        self.dry_run_note = Some(note.into());
        self
    }
}

/// A complete plan for a guild
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub id: Uuid,
    pub guild_id: String,
    /// Optional human description of what this plan does
    pub description: Option<String>,
    pub status: PlanStatus,
    pub actions: Vec<PlannedAction>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl Plan {
    pub fn new(guild_id: impl Into<String>, description: Option<String>) -> Self {
        let now = OffsetDateTime::now_utc();
        Self {
            id: Uuid::new_v4(),
            guild_id: guild_id.into(),
            description,
            status: PlanStatus::Draft,
            actions: Vec::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn with_actions(mut self, actions: Vec<PlannedAction>) -> Self {
        self.actions = actions;
        self
    }

    /// Returns true when the plan has at least one action
    pub fn is_non_empty(&self) -> bool {
        !self.actions.is_empty()
    }

    /// True if any action in the plan is marked sensitive
    pub fn has_sensitive_actions(&self) -> bool {
        self.actions.iter().any(|a| a.action.is_sensitive())
    }
}

/// Result of a dry-run — per-action simulation output
#[derive(Debug, Clone, Serialize)]
pub struct DryRunResult {
    pub plan_id: Uuid,
    pub guild_id: String,
    pub description: Option<String>,
    pub actions: Vec<DryRunAction>,
    pub summary: DryRunSummary,
    pub has_sensitive_actions: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DryRunAction {
    pub id: Uuid,
    pub label: String,
    pub kind: String,
    pub note: String,
    pub is_sensitive: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DryRunSummary {
    pub total_actions: usize,
    pub sensitive_actions: usize,
}

/// Validation error for a plan or action
#[derive(Debug, Clone, Serialize)]
pub struct ValidationError {
    pub action_id: Option<Uuid>,
    pub field: String,
    pub message: String,
}

/// Result of plan validation
#[derive(Debug, Clone, Serialize)]
pub struct ValidationResult {
    pub valid: bool,
    pub errors: Vec<ValidationError>,
}

impl ValidationResult {
    pub fn ok() -> Self {
        Self {
            valid: true,
            errors: Vec::new(),
        }
    }

    pub fn with_errors(errors: Vec<ValidationError>) -> Self {
        Self {
            valid: errors.is_empty(),
            errors,
        }
    }
}
