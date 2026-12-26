use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use time::OffsetDateTime;
use uuid::Uuid;

/// Status of an audit log entry
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditStatus {
    /// Action completed successfully
    Success,
    /// Action failed
    Failed,
    /// Action is in progress
    InProgress,
}

/// Type of action being audited
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditAction {
    /// Guild structure was fetched
    FetchStructure,
    /// Security audit was performed
    PerformAudit,
    /// Plan was created
    CreatePlan,
    /// Plan was validated
    ValidatePlan,
    /// Dry-run was executed
    DryRunPlan,
    /// Plan was confirmed
    ConfirmPlan,
    /// Plan was applied
    ApplyPlan,
    /// Plan was rolled back
    RollbackPlan,
    /// Channel was created
    CreateChannel,
    /// Channel was modified
    ModifyChannel,
    /// Channel was deleted
    DeleteChannel,
    /// Role was created
    CreateRole,
    /// Role was modified
    ModifyRole,
    /// Role was deleted
    DeleteRole,
}

impl AuditAction {
    /// Returns a human-readable label for the action
    pub fn label(&self) -> &'static str {
        match self {
            Self::FetchStructure => "Fetch Guild Structure",
            Self::PerformAudit => "Perform Security Audit",
            Self::CreatePlan => "Create Plan",
            Self::ValidatePlan => "Validate Plan",
            Self::DryRunPlan => "Dry-Run Plan",
            Self::ConfirmPlan => "Confirm Plan",
            Self::ApplyPlan => "Apply Plan",
            Self::RollbackPlan => "Rollback Plan",
            Self::CreateChannel => "Create Channel",
            Self::ModifyChannel => "Modify Channel",
            Self::DeleteChannel => "Delete Channel",
            Self::CreateRole => "Create Role",
            Self::ModifyRole => "Modify Role",
            Self::DeleteRole => "Delete Role",
        }
    }
}

/// A single audit log entry
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLog {
    pub id: Uuid,
    pub guild_id: String,
    /// User who performed the action (optional, may be system)
    pub actor_user_id: Option<String>,
    pub action: AuditAction,
    pub status: AuditStatus,
    /// Additional metadata about the action (JSON)
    pub metadata: JsonValue,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl AuditLog {
    /// Create a new audit log entry
    pub fn new(guild_id: impl Into<String>, action: AuditAction, status: AuditStatus) -> Self {
        Self {
            id: Uuid::new_v4(),
            guild_id: guild_id.into(),
            actor_user_id: None,
            action,
            status,
            metadata: JsonValue::Object(Default::default()),
            created_at: OffsetDateTime::now_utc(),
        }
    }

    /// Set the actor user ID
    pub fn with_actor(mut self, user_id: impl Into<String>) -> Self {
        self.actor_user_id = Some(user_id.into());
        self
    }

    /// Set metadata
    pub fn with_metadata(mut self, metadata: JsonValue) -> Self {
        self.metadata = metadata;
        self
    }
}

/// Query parameters for filtering audit logs
#[derive(Debug, Clone, Deserialize)]
pub struct AuditLogQuery {
    /// Filter by action type
    pub action: Option<AuditAction>,
    /// Filter by status
    pub status: Option<AuditStatus>,
    /// Filter by actor user ID
    pub actor_user_id: Option<String>,
    /// Start date (RFC3339 format)
    pub start_date: Option<String>,
    /// End date (RFC3339 format)
    pub end_date: Option<String>,
    /// Page number (1-indexed)
    #[serde(default = "default_page")]
    pub page: u32,
    /// Page size (default 50, max 100)
    #[serde(default = "default_page_size")]
    pub page_size: u32,
}

impl Default for AuditLogQuery {
    fn default() -> Self {
        Self {
            action: None,
            status: None,
            actor_user_id: None,
            start_date: None,
            end_date: None,
            page: default_page(),
            page_size: default_page_size(),
        }
    }
}

fn default_page() -> u32 {
    1
}

fn default_page_size() -> u32 {
    50
}

impl AuditLogQuery {
    /// Get the offset for pagination
    pub fn offset(&self) -> i64 {
        i64::from(self.page.saturating_sub(1)) * self.limit()
    }

    /// Get the limit for pagination (capped at 100)
    pub fn limit(&self) -> i64 {
        i64::from(self.page_size.clamp(1, 100))
    }
}

/// Response for paginated audit logs
#[derive(Debug, Clone, Serialize)]
pub struct AuditLogResponse {
    pub logs: Vec<AuditLog>,
    pub pagination: PaginationInfo,
}

/// Pagination metadata
#[derive(Debug, Clone, Serialize)]
pub struct PaginationInfo {
    pub page: u32,
    pub page_size: u32,
    pub total_count: i64,
    pub total_pages: u32,
    pub has_next: bool,
    pub has_prev: bool,
}

impl PaginationInfo {
    pub fn new(page: u32, page_size: u32, total_count: i64) -> Self {
        let page = page.max(1);
        let page_size = page_size.clamp(1, 100);
        let total_pages = ((total_count as f64) / (page_size as f64)).ceil() as u32;
        Self {
            page,
            page_size,
            total_count,
            total_pages,
            has_next: page < total_pages,
            has_prev: page > 1,
        }
    }
}
