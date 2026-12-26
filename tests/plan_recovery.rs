mod common;
use legba::core::plans::{
    ActionKind, ExecutionStepStatus, Plan, PlanStatus, PlannedAction, begin_action,
    load_execution_steps, load_plan, save_plan, transition,
};

#[tokio::test]
async fn a_restarted_worker_cannot_replay_an_interrupted_request() {
    let db = common::test_pool().await;
    let action = PlannedAction::new(ActionKind::CreateCategory {
        name: "sample".into(),
        position: None,
    });
    let mut plan = Plan::new("123", None).with_actions(vec![action.clone()]);
    save_plan(&db, &plan).await.unwrap();
    assert!(transition(&db, &plan, PlanStatus::Applying).await.is_err());
    for next in [
        PlanStatus::DryRun,
        PlanStatus::Confirmed,
        PlanStatus::Applying,
    ] {
        transition(&db, &plan, next).await.unwrap();
        plan.status = next;
    }
    begin_action(&db, &plan, &action).await.unwrap();
    db.close().await;
    let db = common::test_pool().await;
    let recovered = load_plan(&db, plan.id).await.unwrap();
    assert_eq!(recovered.status, PlanStatus::Applying);
    assert!(begin_action(&db, &recovered, &action).await.is_err());
    assert!(save_plan(&db, &recovered).await.is_err());
    assert_eq!(
        load_execution_steps(&db, plan.id).await.unwrap()[0].status,
        ExecutionStepStatus::Attempting
    );
    transition(&db, &recovered, PlanStatus::Reconciliation)
        .await
        .unwrap();
    let review = load_plan(&db, plan.id).await.unwrap();
    assert_eq!(review.status, PlanStatus::Reconciliation);
    assert_eq!(review.actions[0].id, action.id);
    assert!(
        transition(&db, &review, PlanStatus::Applying)
            .await
            .is_err()
    );
}
