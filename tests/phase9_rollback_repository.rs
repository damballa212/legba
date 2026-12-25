use legba::core::plans::{
    ActionKind, ExecutionStepStatus, Plan, PlanStatus, PlannedAction, RollbackAction, RollbackType,
    load_execution_steps, save_execution_steps, save_plan,
};
mod common;
use common::test_pool;
use uuid::Uuid;

#[tokio::test]
async fn execution_steps_round_trip_with_rollback_payloads() {
    let pool = test_pool().await;

    let action = PlannedAction::new(ActionKind::CreateCategory {
        name: format!("rollback-test-{}", Uuid::new_v4()),
        position: None,
    });
    let mut plan = Plan::new(
        format!("rollback-test-guild-{}", Uuid::new_v4()),
        Some("rollback repository smoke".to_owned()),
    )
    .with_actions(vec![action.clone()]);
    plan.status = PlanStatus::Applied;

    save_plan(&pool, &plan).await.unwrap();

    let rollback_action = RollbackAction {
        action_id: action.id,
        resource_id: "created-channel-123".to_owned(),
        rollback_type: RollbackType::DeleteChannel,
    };

    save_execution_steps(&pool, &plan, std::slice::from_ref(&rollback_action))
        .await
        .unwrap();

    let steps = load_execution_steps(&pool, plan.id).await.unwrap();

    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].plan_id, plan.id);
    assert_eq!(steps[0].action_id, action.id);
    assert_eq!(steps[0].position, 0);
    assert_eq!(steps[0].status, ExecutionStepStatus::Applied);
    assert_eq!(steps[0].resource_id.as_deref(), Some("created-channel-123"));
    assert_eq!(steps[0].rollback_action, Some(rollback_action));
}
