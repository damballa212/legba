pub mod discord;
use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, header::AUTHORIZATION},
    middleware::Next,
    response::Response,
};

use crate::{
    app::AppState,
    core::errors::{AppError, AppResult},
    interfaces::http::AppErrorResponse,
};

const X_API_KEY: &str = "x-api-key";

pub async fn require_admin_api_key(
    State(state): State<AppState>,
    request: Request<Body>,
    next: Next,
) -> Result<Response, AppErrorResponse> {
    let token = state
        .config
        .api_admin_token
        .as_ref()
        .ok_or_else(|| AppError::Unauthorized("API access disabled".to_owned()))?;
    verify_admin_headers(request.headers(), token.expose_secret())?;
    Ok(next.run(request).await)
}

pub fn verify_admin_headers(headers: &HeaderMap, expected_token: &str) -> AppResult<()> {
    if expected_token.trim().is_empty() {
        return Err(AppError::Unauthorized("API access disabled".to_owned()));
    }
    let bearer = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));

    let api_key = headers.get(X_API_KEY).and_then(|value| value.to_str().ok());

    let matches = bearer
        .map(|b| constant_time_eq(b, expected_token))
        .unwrap_or(false)
        || api_key
            .map(|k| constant_time_eq(k, expected_token))
            .unwrap_or(false);

    if matches {
        Ok(())
    } else {
        Err(AppError::Unauthorized(
            "missing or invalid admin API token".to_owned(),
        ))
    }
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq;
    let a = a.as_bytes();
    let b = b.as_bytes();
    a.len() == b.len() && a.ct_eq(b).into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorKind {
    DiscordUser,
    McpClient,
    SystemApi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscordRole {
    Member,
    Staff,
    Admin,
    Owner,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorContext {
    pub kind: ActorKind,
    pub actor_id: String,
    pub discord_roles: Vec<DiscordRole>,
}

impl ActorContext {
    pub fn discord_user(
        actor_id: impl Into<String>,
        roles: impl IntoIterator<Item = DiscordRole>,
    ) -> Self {
        Self {
            kind: ActorKind::DiscordUser,
            actor_id: actor_id.into(),
            discord_roles: roles.into_iter().collect(),
        }
    }

    pub fn mcp(actor_id: impl Into<String>) -> Self {
        Self {
            kind: ActorKind::McpClient,
            actor_id: actor_id.into(),
            discord_roles: Vec::new(),
        }
    }

    pub fn system_api() -> Self {
        Self {
            kind: ActorKind::SystemApi,
            actor_id: "system-api".to_owned(),
            discord_roles: vec![DiscordRole::Owner],
        }
    }

    fn highest_role(&self) -> Option<DiscordRole> {
        if self.discord_roles.contains(&DiscordRole::Owner) {
            Some(DiscordRole::Owner)
        } else if self.discord_roles.contains(&DiscordRole::Admin) {
            Some(DiscordRole::Admin)
        } else if self.discord_roles.contains(&DiscordRole::Staff) {
            Some(DiscordRole::Staff)
        } else if self.discord_roles.contains(&DiscordRole::Member) {
            Some(DiscordRole::Member)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendOperation {
    GetServerStructure,
    RunAudit,
    ViewAuditLogs,
    AnalyzeAudit,
    CreatePlan,
    DryRunPlan,
    ConfirmPlan,
    ApplyConfirmedPlan,
    RollbackPlan,
}

impl BackendOperation {
    pub const ALL: [Self; 9] = [
        Self::GetServerStructure,
        Self::RunAudit,
        Self::ViewAuditLogs,
        Self::AnalyzeAudit,
        Self::CreatePlan,
        Self::DryRunPlan,
        Self::ConfirmPlan,
        Self::ApplyConfirmedPlan,
        Self::RollbackPlan,
    ];
}

pub fn authorize_operation(actor: &ActorContext, operation: BackendOperation) -> AppResult<()> {
    let allowed = match actor.kind {
        ActorKind::SystemApi => true,
        ActorKind::McpClient => matches!(
            operation,
            BackendOperation::GetServerStructure
                | BackendOperation::RunAudit
                | BackendOperation::ViewAuditLogs
                | BackendOperation::AnalyzeAudit
                | BackendOperation::CreatePlan
                | BackendOperation::DryRunPlan
        ),
        ActorKind::DiscordUser => match actor.highest_role() {
            Some(DiscordRole::Owner | DiscordRole::Admin) => true,
            Some(DiscordRole::Staff) => matches!(
                operation,
                BackendOperation::GetServerStructure
                    | BackendOperation::RunAudit
                    | BackendOperation::ViewAuditLogs
                    | BackendOperation::AnalyzeAudit
                    | BackendOperation::DryRunPlan
            ),
            Some(DiscordRole::Member) | None => false,
        },
    };

    if allowed {
        Ok(())
    } else {
        Err(AppError::Unauthorized(format!(
            "actor {} is not allowed to perform {:?}",
            actor.actor_id, operation
        )))
    }
}
