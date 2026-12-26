//! PostgreSQL fences a whole run. Never retry an ambiguous Discord write.
//! Individual intentions and reverse actions survive process interruption.
use super::{
    ExecutionResult, ExecutionStepStatus, Plan, PlanStatus, RollbackData, RollbackExecutionResult,
    begin_action, execute_plan, load_execution_steps, rollback_plan, save_execution_steps,
    transition, update_execution_step_status,
};
use crate::core::{
    discord::DiscordClient,
    errors::{AppError, AppResult},
};
use sqlx::PgPool;

pub async fn apply(
    pool: &PgPool,
    plan: &Plan,
    discord: &DiscordClient,
) -> AppResult<ExecutionResult> {
    if !super::validate_plan(plan).valid || plan.status != PlanStatus::Confirmed {
        return Err(AppError::PlanNotConfirmed(plan.id));
    }
    transition(pool, plan, PlanStatus::Applying).await?;
    let mut running = plan.clone();
    running.status = PlanStatus::Applying;
    let mut result = ExecutionResult {
        plan_id: plan.id,
        guild_id: plan.guild_id.clone(),
        success: true,
        actions_executed: 0,
        actions_failed: 0,
        action_results: vec![],
        rollback_data: None,
    };
    for action in &plan.actions {
        begin_action(pool, plan, action).await?;
        let single = Plan {
            actions: vec![action.clone()],
            ..plan.clone()
        };
        let attempt = execute_plan(&single, discord).await;
        if let Ok(mut step) = attempt {
            result.action_results.append(&mut step.action_results);
            if step.success
                && let Some(data) = step.rollback_data
                && data.actions.len() == 1
                && data.actions[0].action_id == action.id
            {
                save_execution_steps(pool, plan, &data.actions).await?;
                result.actions_executed += 1;
                continue;
            }
        }
        result.success = false;
        result.actions_failed = 1;
        sqlx::query("UPDATE plan_execution_steps SET status='uncertain',updated_at=now() WHERE plan_id=$1 AND action_id=$2 AND status='attempting'")
            .bind(plan.id).bind(action.id).execute(pool).await?;
        break;
    }
    transition(
        pool,
        &running,
        if result.success {
            PlanStatus::Applied
        } else {
            PlanStatus::Reconciliation
        },
    )
    .await?;
    Ok(result)
}

pub async fn rollback(
    pool: &PgPool,
    plan: &Plan,
    discord: &DiscordClient,
) -> AppResult<RollbackExecutionResult> {
    if plan.status != PlanStatus::Applied || !super::validate_plan(plan).valid {
        return Err(AppError::Validation("Invalid rollback plan".into()));
    }
    let steps = load_execution_steps(pool, plan.id).await?;
    if steps.is_empty()
        || steps.len() != plan.actions.len()
        || !steps
            .iter()
            .zip(&plan.actions)
            .enumerate()
            .all(|(i, (s, a))| {
                s.status == ExecutionStepStatus::Applied
                    && s.position == i as i32
                    && s.action_id == a.id
                    && serde_json::to_value(&a.action).as_ref().ok() == Some(&s.action_payload)
                    && s.rollback_action.as_ref().is_some_and(|r| {
                        r.matches_action(a) && Some(&r.resource_id) == s.resource_id.as_ref()
                    })
            })
    {
        return Err(AppError::Validation("Incomplete rollback history".into()));
    }
    transition(pool, plan, PlanStatus::RollingBack).await?;
    let mut running = plan.clone();
    running.status = PlanStatus::RollingBack;
    let mut result = RollbackExecutionResult {
        plan_id: plan.id,
        success: true,
        actions_rolled_back: 0,
        actions_failed: 0,
        action_results: vec![],
    };
    for step in steps.into_iter().rev() {
        let data = RollbackData {
            plan_id: plan.id,
            actions: step.rollback_action.into_iter().collect(),
        };
        update_execution_step_status(pool, step.id, ExecutionStepStatus::Uncertain, None).await?;
        let outcome = rollback_plan(&plan.guild_id, &data, discord).await;
        if let Ok(mut response) = outcome {
            result.action_results.append(&mut response.action_results);
            if response.success && response.actions_rolled_back == 1 {
                update_execution_step_status(pool, step.id, ExecutionStepStatus::RolledBack, None)
                    .await?;
                result.actions_rolled_back += 1;
                continue;
            }
        }
        update_execution_step_status(
            pool,
            step.id,
            ExecutionStepStatus::RollbackFailed,
            Some("Review Discord state before recovery"),
        )
        .await?;
        result.actions_failed = 1;
        result.success = false;
        break;
    }
    transition(
        pool,
        &running,
        if result.success {
            PlanStatus::RolledBack
        } else {
            PlanStatus::Reconciliation
        },
    )
    .await?;
    Ok(result)
}
