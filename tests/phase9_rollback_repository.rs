#![cfg(feature = "discord-admin")]

use legba::core::plans::{
    ActionKind, ExecutionStepStatus, Plan, PlanStatus, PlannedAction, RollbackAction, RollbackType,
    begin_action, load_execution_steps, save_execution_steps, save_plan, transition,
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
    let mut plan = Plan::new("123", Some("rollback repository smoke".to_owned()))
        .with_actions(vec![action.clone()]);

    save_plan(&pool, &plan).await.unwrap();

    let rollback_action = RollbackAction {
        action_id: action.id,
        resource_id: "456".to_owned(),
        rollback_type: RollbackType::DeleteChannel,
    };

    for next in [
        PlanStatus::DryRun,
        PlanStatus::Confirmed,
        PlanStatus::Applying,
    ] {
        transition(&pool, &plan, next).await.unwrap();
        plan.status = next;
    }
    let history = std::slice::from_ref(&rollback_action);
    assert!(save_execution_steps(&pool, &plan, history).await.is_err());
    begin_action(&pool, &plan, &action).await.unwrap();
    let mut wrong = rollback_action.clone();
    wrong.rollback_type = RollbackType::DeleteRole;
    assert!(save_execution_steps(&pool, &plan, &[wrong]).await.is_err());
    save_execution_steps(&pool, &plan, history).await.unwrap();
    assert!(save_execution_steps(&pool, &plan, history).await.is_err());

    let steps = load_execution_steps(&pool, plan.id).await.unwrap();

    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].plan_id, plan.id);
    assert_eq!(steps[0].action_id, action.id);
    assert_eq!(steps[0].position, 0);
    assert_eq!(steps[0].status, ExecutionStepStatus::Applied);
    assert_eq!(steps[0].resource_id.as_deref(), Some("456"));
    assert_eq!(steps[0].rollback_action, Some(rollback_action));
}
