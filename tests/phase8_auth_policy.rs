use discord_ai_admin::core::auth::{
    ActorContext, ActorKind, BackendOperation, DiscordRole, authorize_operation,
};

#[test]
fn member_cannot_use_backend_operations() {
    let actor = ActorContext::discord_user("user-1", [DiscordRole::Member]);

    let result = authorize_operation(&actor, BackendOperation::RunAudit);

    assert!(result.is_err());
}

#[test]
fn staff_can_read_and_audit_but_cannot_apply_plans() {
    let actor = ActorContext::discord_user("staff-1", [DiscordRole::Staff]);

    assert!(authorize_operation(&actor, BackendOperation::GetServerStructure).is_ok());
    assert!(authorize_operation(&actor, BackendOperation::RunAudit).is_ok());
    assert!(authorize_operation(&actor, BackendOperation::ApplyConfirmedPlan).is_err());
}

#[test]
fn admin_can_manage_plan_lifecycle() {
    let actor = ActorContext::discord_user("admin-1", [DiscordRole::Admin]);

    assert!(authorize_operation(&actor, BackendOperation::CreatePlan).is_ok());
    assert!(authorize_operation(&actor, BackendOperation::DryRunPlan).is_ok());
    assert!(authorize_operation(&actor, BackendOperation::ConfirmPlan).is_ok());
    assert!(authorize_operation(&actor, BackendOperation::ApplyConfirmedPlan).is_ok());
}

#[test]
fn owner_can_perform_every_operation() {
    let actor = ActorContext::discord_user("owner-1", [DiscordRole::Owner]);

    for operation in BackendOperation::ALL {
        assert!(authorize_operation(&actor, operation).is_ok());
    }
}

#[test]
fn system_api_token_can_perform_every_operation() {
    let actor = ActorContext::system_api();

    assert_eq!(actor.kind, ActorKind::SystemApi);
    for operation in BackendOperation::ALL {
        assert!(authorize_operation(&actor, operation).is_ok());
    }
}

#[test]
fn mcp_actor_can_propose_but_not_apply() {
    let actor = ActorContext::mcp("claude-code");

    assert!(authorize_operation(&actor, BackendOperation::GetServerStructure).is_ok());
    assert!(authorize_operation(&actor, BackendOperation::RunAudit).is_ok());
    assert!(authorize_operation(&actor, BackendOperation::CreatePlan).is_ok());
    assert!(authorize_operation(&actor, BackendOperation::DryRunPlan).is_ok());
    assert!(authorize_operation(&actor, BackendOperation::ApplyConfirmedPlan).is_err());
}
