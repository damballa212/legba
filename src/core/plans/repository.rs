use sqlx::{PgPool, Row};
use time::OffsetDateTime;
use tracing::{debug, instrument};
use uuid::Uuid;

use crate::core::{
    errors::{AppError, AppResult},
    plans::{Plan, PlanStatus, PlannedAction, RollbackAction},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionStepStatus {
    Applied,
    RolledBack,
    RollbackFailed,
    NotReversible,
}

impl ExecutionStepStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::RolledBack => "rolled_back",
            Self::RollbackFailed => "rollback_failed",
            Self::NotReversible => "not_reversible",
        }
    }

    fn from_str(value: &str) -> Self {
        match value {
            "rolled_back" => Self::RolledBack,
            "rollback_failed" => Self::RollbackFailed,
            "not_reversible" => Self::NotReversible,
            _ => Self::Applied,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionStep {
    pub id: Uuid,
    pub plan_id: Uuid,
    pub action_id: Uuid,
    pub position: i32,
    pub action_payload: serde_json::Value,
    pub resource_id: Option<String>,
    pub rollback_action: Option<RollbackAction>,
    pub status: ExecutionStepStatus,
    pub error_message: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// Save a plan to the database
#[instrument(skip(pool), name = "plans.save")]
pub async fn save_plan(pool: &PgPool, plan: &Plan) -> AppResult<()> {
    debug!(plan_id = %plan.id, guild_id = %plan.guild_id, "saving plan");

    let status_str = match plan.status {
        PlanStatus::Draft => "draft",
        PlanStatus::Validated => "validated",
        PlanStatus::DryRun => "dry_run",
        PlanStatus::Confirmed => "confirmed",
        PlanStatus::Applied => "applied",
        PlanStatus::RolledBack => "rolled_back",
        PlanStatus::Cancelled => "cancelled",
    };

    // Insert or update plan
    sqlx::query(
        r#"
        INSERT INTO plans (id, guild_id, description, status, created_at, updated_at)
        VALUES ($1, $2, $3, $4, $5, $6)
        ON CONFLICT (id) DO UPDATE SET
            status = EXCLUDED.status,
            updated_at = EXCLUDED.updated_at
        "#,
    )
    .bind(plan.id)
    .bind(&plan.guild_id)
    .bind(&plan.description)
    .bind(status_str)
    .bind(plan.created_at)
    .bind(plan.updated_at)
    .execute(pool)
    .await?;

    // Delete existing actions for this plan
    sqlx::query("DELETE FROM planned_actions WHERE plan_id = $1")
        .bind(plan.id)
        .execute(pool)
        .await?;

    // Insert actions
    for (position, action) in plan.actions.iter().enumerate() {
        let kind = serde_json::to_string(&action.action)?;
        let payload = serde_json::to_value(&action.action)?;

        sqlx::query(
            r#"
            INSERT INTO planned_actions (id, plan_id, position, kind, payload, dry_run_note, created_at)
            VALUES ($1, $2, $3, $4, $5, $6, now())
            "#,
        )
        .bind(action.id)
        .bind(plan.id)
        .bind(position as i32)
        .bind(kind)
        .bind(payload)
        .bind(&action.dry_run_note)
        .execute(pool)
        .await?;
    }

    debug!(plan_id = %plan.id, actions = plan.actions.len(), "plan saved");
    Ok(())
}

/// Load a plan from the database
#[instrument(skip(pool), name = "plans.load")]
pub async fn load_plan(pool: &PgPool, plan_id: Uuid) -> AppResult<Plan> {
    debug!(plan_id = %plan_id, "loading plan");

    // Load plan
    let row = sqlx::query(
        r#"
        SELECT id, guild_id, description, status, created_at, updated_at
        FROM plans
        WHERE id = $1
        "#,
    )
    .bind(plan_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::PlanNotFound(plan_id))?;

    let status_str: String = row.get("status");
    let status = match status_str.as_str() {
        "draft" => PlanStatus::Draft,
        "validated" => PlanStatus::Validated,
        "dry_run" => PlanStatus::DryRun,
        "confirmed" => PlanStatus::Confirmed,
        "applied" => PlanStatus::Applied,
        "rolled_back" => PlanStatus::RolledBack,
        "cancelled" => PlanStatus::Cancelled,
        _ => PlanStatus::Draft,
    };

    let mut plan = Plan {
        id: row.get("id"),
        guild_id: row.get("guild_id"),
        description: row.get("description"),
        status,
        actions: Vec::new(),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    };

    // Load actions
    let action_rows = sqlx::query(
        r#"
        SELECT id, payload, dry_run_note
        FROM planned_actions
        WHERE plan_id = $1
        ORDER BY position
        "#,
    )
    .bind(plan_id)
    .fetch_all(pool)
    .await?;

    for row in action_rows {
        let payload: serde_json::Value = row.get("payload");
        let action = serde_json::from_value(payload)
            .map_err(|e| AppError::Database(sqlx::Error::Decode(Box::new(e))))?;

        plan.actions.push(PlannedAction {
            id: row.get("id"),
            action,
            dry_run_note: row.get("dry_run_note"),
        });
    }

    debug!(plan_id = %plan_id, actions = plan.actions.len(), "plan loaded");
    Ok(plan)
}

/// Update plan status
#[instrument(skip(pool), name = "plans.update_status")]
pub async fn update_plan_status(pool: &PgPool, plan_id: Uuid, status: PlanStatus) -> AppResult<()> {
    debug!(plan_id = %plan_id, status = ?status, "updating plan status");

    let status_str = match status {
        PlanStatus::Draft => "draft",
        PlanStatus::Validated => "validated",
        PlanStatus::DryRun => "dry_run",
        PlanStatus::Confirmed => "confirmed",
        PlanStatus::Applied => "applied",
        PlanStatus::RolledBack => "rolled_back",
        PlanStatus::Cancelled => "cancelled",
    };

    let result = sqlx::query(
        r#"
        UPDATE plans
        SET status = $1, updated_at = $2
        WHERE id = $3
        "#,
    )
    .bind(status_str)
    .bind(OffsetDateTime::now_utc())
    .bind(plan_id)
    .execute(pool)
    .await?;

    if result.rows_affected() == 0 {
        return Err(AppError::PlanNotFound(plan_id));
    }

    debug!(plan_id = %plan_id, "plan status updated");
    Ok(())
}

/// List plans for a guild
#[instrument(skip(pool), name = "plans.list_by_guild")]
pub async fn list_plans_by_guild(pool: &PgPool, guild_id: &str) -> AppResult<Vec<Plan>> {
    debug!(guild_id, "listing plans");

    let rows = sqlx::query(
        r#"
        SELECT id, guild_id, description, status, created_at, updated_at
        FROM plans
        WHERE guild_id = $1
        ORDER BY created_at DESC
        LIMIT 50
        "#,
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await?;

    let mut plans = Vec::new();

    for row in rows {
        let status_str: String = row.get("status");
        let status = match status_str.as_str() {
            "draft" => PlanStatus::Draft,
            "validated" => PlanStatus::Validated,
            "dry_run" => PlanStatus::DryRun,
            "confirmed" => PlanStatus::Confirmed,
            "applied" => PlanStatus::Applied,
            "rolled_back" => PlanStatus::RolledBack,
            "cancelled" => PlanStatus::Cancelled,
            _ => PlanStatus::Draft,
        };

        plans.push(Plan {
            id: row.get("id"),
            guild_id: row.get("guild_id"),
            description: row.get("description"),
            status,
            actions: Vec::new(), // Don't load actions for list view
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        });
    }

    debug!(guild_id, count = plans.len(), "plans listed");
    Ok(plans)
}

/// Log plan execution to audit_logs
#[instrument(skip(pool), name = "plans.log_execution")]
pub async fn log_plan_execution(
    pool: &PgPool,
    plan_id: Uuid,
    guild_id: &str,
    actor_user_id: Option<&str>,
    success: bool,
    actions_executed: usize,
    actions_failed: usize,
) -> AppResult<()> {
    debug!(plan_id = %plan_id, success, "logging plan execution");

    let status = if success { "success" } else { "failed" };
    let metadata = serde_json::json!({
        "plan_id": plan_id,
        "actions_executed": actions_executed,
        "actions_failed": actions_failed,
    });

    sqlx::query(
        r#"
        INSERT INTO audit_logs (id, guild_id, actor_user_id, action, status, metadata, created_at)
        VALUES ($1, $2, $3, $4, $5, $6, now())
        "#,
    )
    .bind(Uuid::new_v4())
    .bind(guild_id)
    .bind(actor_user_id)
    .bind("apply_plan")
    .bind(status)
    .bind(metadata)
    .execute(pool)
    .await?;

    debug!(plan_id = %plan_id, "execution logged");
    Ok(())
}

#[instrument(skip(pool), name = "plans.save_execution_steps")]
pub async fn save_execution_steps(
    pool: &PgPool,
    plan: &Plan,
    rollback_actions: &[RollbackAction],
) -> AppResult<()> {
    debug!(
        plan_id = %plan.id,
        steps = plan.actions.len(),
        rollback_actions = rollback_actions.len(),
        "saving execution steps"
    );

    for rollback_action in rollback_actions {
        let Some((position, action)) = plan
            .actions
            .iter()
            .enumerate()
            .find(|(_, action)| action.id == rollback_action.action_id)
        else {
            return Err(AppError::Validation(format!(
                "rollback action {} does not belong to plan {}",
                rollback_action.action_id, plan.id
            )));
        };

        let rollback_payload = serde_json::to_value(rollback_action)?;

        sqlx::query(
            r#"
            INSERT INTO plan_execution_steps (
                id,
                plan_id,
                action_id,
                position,
                action_payload,
                resource_id,
                rollback_payload,
                status,
                error_message,
                created_at,
                updated_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NULL, now(), now())
            ON CONFLICT (plan_id, action_id) DO UPDATE SET
                position = EXCLUDED.position,
                action_payload = EXCLUDED.action_payload,
                resource_id = EXCLUDED.resource_id,
                rollback_payload = EXCLUDED.rollback_payload,
                status = EXCLUDED.status,
                error_message = NULL,
                updated_at = now()
            "#,
        )
        .bind(Uuid::new_v4())
        .bind(plan.id)
        .bind(action.id)
        .bind(position as i32)
        .bind(serde_json::to_value(&action.action)?)
        .bind(&rollback_action.resource_id)
        .bind(rollback_payload)
        .bind(ExecutionStepStatus::Applied.as_str())
        .execute(pool)
        .await?;
    }

    Ok(())
}

#[instrument(skip(pool), name = "plans.load_execution_steps")]
pub async fn load_execution_steps(pool: &PgPool, plan_id: Uuid) -> AppResult<Vec<ExecutionStep>> {
    debug!(plan_id = %plan_id, "loading execution steps");

    let rows = sqlx::query(
        r#"
        SELECT
            id,
            plan_id,
            action_id,
            position,
            action_payload,
            resource_id,
            rollback_payload,
            status,
            error_message,
            created_at,
            updated_at
        FROM plan_execution_steps
        WHERE plan_id = $1
        ORDER BY position
        "#,
    )
    .bind(plan_id)
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            let rollback_payload: Option<serde_json::Value> = row.get("rollback_payload");
            let rollback_action = rollback_payload
                .map(serde_json::from_value)
                .transpose()
                .map_err(|e| AppError::Database(sqlx::Error::Decode(Box::new(e))))?;
            let status: String = row.get("status");

            Ok(ExecutionStep {
                id: row.get("id"),
                plan_id: row.get("plan_id"),
                action_id: row.get("action_id"),
                position: row.get("position"),
                action_payload: row.get("action_payload"),
                resource_id: row.get("resource_id"),
                rollback_action,
                status: ExecutionStepStatus::from_str(&status),
                error_message: row.get("error_message"),
                created_at: row.get("created_at"),
                updated_at: row.get("updated_at"),
            })
        })
        .collect()
}

#[instrument(skip(pool), name = "plans.update_execution_step_status")]
pub async fn update_execution_step_status(
    pool: &PgPool,
    step_id: Uuid,
    status: ExecutionStepStatus,
    error_message: Option<&str>,
) -> AppResult<()> {
    let result = sqlx::query(
        r#"
        UPDATE plan_execution_steps
        SET status = $1, error_message = $2, updated_at = now()
        WHERE id = $3
        "#,
    )
    .bind(status.as_str())
    .bind(error_message)
    .bind(step_id)
    .execute(pool)
    .await?;

    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!(
            "execution step {step_id} not found"
        )));
    }

    Ok(())
}
