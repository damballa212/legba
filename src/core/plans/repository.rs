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
    Attempting,
    Uncertain,
    Applied,
    RolledBack,
    RollbackFailed,
    NotReversible,
}

impl ExecutionStepStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Attempting => "attempting",
            Self::Uncertain => "uncertain",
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
            "applied" => Self::Applied,
            "attempting" => Self::Attempting,
            _ => Self::Uncertain,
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
#[instrument(skip_all, name = "plans.save")]
pub async fn save_plan(pool: &PgPool, plan: &Plan) -> AppResult<()> {
    debug!("saving plan");

    if !matches!(plan.status, PlanStatus::Draft | PlanStatus::DryRun)
        || !super::validate_plan(plan).valid
    {
        return Err(AppError::Validation("Invalid initial plan".into()));
    }
    let status_str = status_name(plan.status);
    let mut tx = pool.begin().await?;
    // Insert only. Existing plans retain action identities and execution history.
    sqlx::query(
        r#"
        INSERT INTO plans (id, guild_id, description, status, created_at, updated_at)
        VALUES ($1, $2, $3, $4, $5, $6)

        "#,
    )
    .bind(plan.id)
    .bind(&plan.guild_id)
    .bind(&plan.description)
    .bind(status_str)
    .bind(plan.created_at)
    .bind(plan.updated_at)
    .execute(&mut *tx)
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
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    debug!(actions = plan.actions.len(), "plan saved");
    Ok(())
}

/// Load a plan from the database
#[instrument(skip_all, name = "plans.load")]
pub async fn load_plan(pool: &PgPool, plan_id: Uuid) -> AppResult<Plan> {
    debug!("loading plan");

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
        "applying" => PlanStatus::Applying,
        "rolling_back" => PlanStatus::RollingBack,
        "applied" => PlanStatus::Applied,
        "rolled_back" => PlanStatus::RolledBack,
        "cancelled" => PlanStatus::Cancelled,
        _ => PlanStatus::Reconciliation,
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

    debug!(actions = plan.actions.len(), "plan loaded");
    Ok(plan)
}

fn status_name(status: PlanStatus) -> &'static str {
    use PlanStatus::*;
    match status {
        Draft => "draft",
        Validated => "validated",
        DryRun => "dry_run",
        Confirmed => "confirmed",
        Applying => "applying",
        Applied => "applied",
        RollingBack => "rolling_back",
        RolledBack => "rolled_back",
        Cancelled => "cancelled",
        Reconciliation => "reconciliation",
    }
}

/// Compare and set the persisted state before scheduling any external effect.
pub async fn transition(pool: &PgPool, plan: &Plan, to: PlanStatus) -> AppResult<()> {
    use PlanStatus::*;
    if to != Reconciliation && !super::validate_plan(plan).valid {
        return Err(AppError::Validation("Invalid plan".into()));
    }
    if !matches!(
        (plan.status, to),
        (Draft | Validated, DryRun)
            | (DryRun, Confirmed)
            | (Confirmed, Applying)
            | (Applying, Applied | Reconciliation)
            | (Applied, RollingBack)
            | (RollingBack, RolledBack | Reconciliation)
    ) {
        return Err(AppError::Validation("Invalid plan transition".into()));
    }
    let mut tx = pool.begin().await?;
    let changed = sqlx::query(
        "UPDATE plans SET status=$1,updated_at=now() WHERE id=$2 AND guild_id=$3 AND status=$4",
    )
    .bind(status_name(to))
    .bind(plan.id)
    .bind(&plan.guild_id)
    .bind(status_name(plan.status))
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() != 1 {
        return Err(AppError::Validation("Stale plan state".into()));
    }
    if to != Reconciliation {
        let stored = sqlx::query(
            "SELECT id, position, payload FROM planned_actions WHERE plan_id=$1 ORDER BY position FOR UPDATE",
        )
        .bind(plan.id)
        .fetch_all(&mut *tx)
        .await?;
        if stored.len() != plan.actions.len() {
            return Err(AppError::Validation("Plan action count changed".into()));
        }
        for (position, (row, action)) in stored.iter().zip(&plan.actions).enumerate() {
            let payload = serde_json::to_value(&action.action)?;
            if row.get::<i32, _>("position") != position as i32
                || row.get::<Uuid, _>("id") != action.id
                || row.get::<serde_json::Value, _>("payload") != payload
            {
                return Err(AppError::Validation("Plan actions changed".into()));
            }
        }
    }
    if let Applied | RollingBack | RolledBack = to {
        let expected = if to == RolledBack {
            "rolled_back"
        } else {
            "applied"
        };
        let complete: i64 = sqlx::query_scalar(
            r#"
            SELECT count(*) FROM plan_execution_steps s
            JOIN planned_actions a ON a.plan_id=s.plan_id AND a.id=s.action_id
            WHERE s.plan_id=$1 AND s.status=$2 AND s.position=a.position
                AND s.action_payload=a.payload AND s.rollback_payload IS NOT NULL
                AND s.resource_id IS NOT NULL
            "#,
        )
        .bind(plan.id)
        .bind(expected)
        .fetch_one(&mut *tx)
        .await?;
        if complete != plan.actions.len() as i64 {
            return Err(AppError::Validation("Incomplete execution history".into()));
        }
    }
    if to == DryRun {
        for action in &plan.actions {
            let updated=sqlx::query("UPDATE planned_actions SET dry_run_note=$1 WHERE plan_id=$2 AND id=$3 AND payload=$4")
                .bind(&action.dry_run_note).bind(plan.id).bind(action.id).bind(serde_json::to_value(&action.action)?).execute(&mut *tx).await?;
            if updated.rows_affected() != 1 {
                return Err(AppError::Validation("Plan changed during preview".into()));
            }
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Persist the intention before sending a request. An interrupted call must be reconciled.
pub async fn begin_action(pool: &PgPool, plan: &Plan, action: &PlannedAction) -> AppResult<()> {
    let inserted=sqlx::query("INSERT INTO plan_execution_steps(id,plan_id,action_id,position,action_payload,status)
        SELECT $1,a.plan_id,a.id,a.position,a.payload,'attempting' FROM planned_actions a JOIN plans p ON p.id=a.plan_id
        WHERE p.id=$2 AND a.id=$3 AND p.guild_id=$4 AND a.payload=$5 AND p.status='applying' ON CONFLICT DO NOTHING")
        .bind(Uuid::new_v4()).bind(plan.id).bind(action.id).bind(&plan.guild_id).bind(serde_json::to_value(&action.action)?).execute(pool).await?;
    if inserted.rows_affected() != 1 {
        return Err(AppError::Validation("Action is not claimable".into()));
    }
    Ok(())
}

#[instrument(skip_all, name = "plans.save_execution_steps")]
pub async fn save_execution_steps(
    pool: &PgPool,
    plan: &Plan,
    rollback_actions: &[RollbackAction],
) -> AppResult<()> {
    debug!(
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

        if !rollback_action.matches_action(action) {
            return Err(AppError::Validation("Mismatched rollback action".into()));
        }
        let rollback_payload = serde_json::to_value(rollback_action)?;

        let written = sqlx::query(
            r#"
            UPDATE plan_execution_steps AS step
            SET resource_id = $5, rollback_payload = $6, status = 'applied',
                error_message = NULL, updated_at = now()
            FROM plans AS p
            WHERE step.plan_id = $1 AND step.action_id = $2 AND step.position = $3
                AND step.action_payload = $4 AND step.status = 'attempting'
                AND p.id = step.plan_id AND p.guild_id = $7 AND p.status = 'applying'
            "#,
        )
        .bind(plan.id)
        .bind(action.id)
        .bind(position as i32)
        .bind(serde_json::to_value(&action.action)?)
        .bind(&rollback_action.resource_id)
        .bind(rollback_payload)
        .bind(&plan.guild_id)
        .execute(pool)
        .await?;
        if written.rows_affected() != 1 {
            return Err(AppError::Validation(
                "Cannot overwrite an execution step".into(),
            ));
        }
    }

    Ok(())
}

#[instrument(skip_all, name = "plans.load_execution_steps")]
pub async fn load_execution_steps(pool: &PgPool, plan_id: Uuid) -> AppResult<Vec<ExecutionStep>> {
    debug!("loading execution steps");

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

#[instrument(skip_all, name = "plans.update_execution_step_status")]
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
          AND ((status = 'applied' AND $1 = 'uncertain')
            OR (status = 'uncertain' AND $1 IN ('rolled_back', 'rollback_failed')))
          AND EXISTS (SELECT 1 FROM plans p WHERE p.id = plan_execution_steps.plan_id
                      AND p.status = 'rolling_back')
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
