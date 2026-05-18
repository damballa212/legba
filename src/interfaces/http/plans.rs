use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::{error, info, instrument};
use uuid::Uuid;

use crate::{
    app::AppState,
    core::{
        audit::{AuditAction, AuditLog, AuditLogRepository, AuditStatus},
        errors::AppError,
        plans::{
            ActionKind, ExecutionStepStatus, GenerationOptions, Plan, PlanStatus, PlannedAction,
            RollbackData, generate_example_plan, generate_plan_from_audit,
            generate_plan_from_prompt, load_execution_steps, load_plan,
            prepare_plan_for_confirmation_with_structure, rollback_plan, save_execution_steps,
            save_plan, update_execution_step_status, update_plan_status, validate_plan,
        },
        safety::{Severity, audit_guild_structure},
    },
    interfaces::http::guilds::AppErrorResponse,
};

// ─── Request bodies ────────────────────────────────────────────────────────

/// POST /guilds/{guild_id}/plans
#[derive(Debug, Deserialize)]
pub struct CreatePlanRequest {
    pub description: Option<String>,
    pub actions: Vec<ActionKind>,
}

// ─── Response types ─────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct CreatePlanResponse {
    pub plan: Plan,
    pub validation: crate::core::plans::ValidationResult,
}

#[derive(Debug, Serialize)]
pub struct DryRunResponse {
    pub result: crate::core::plans::DryRunResult,
}

#[derive(Debug, Serialize)]
pub struct GetPlanResponse {
    pub plan: Plan,
}

// ─── Handlers ───────────────────────────────────────────────────────────────

/// POST /guilds/{guild_id}/plans
///
/// Creates a plan from the provided actions, immediately validates it, and
/// returns both the plan and the validation result. The plan is persisted
/// to PostgreSQL immediately; no in-memory fallback is allowed.
#[instrument(skip(state), name = "http.create_plan")]
pub async fn create_plan(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
    Json(body): Json<CreatePlanRequest>,
) -> Result<(StatusCode, Json<CreatePlanResponse>), AppErrorResponse> {
    info!(guild_id = %guild_id, action_count = body.actions.len(), "creating plan");

    let actions: Vec<PlannedAction> = body.actions.into_iter().map(PlannedAction::new).collect();

    let plan = Plan::new(guild_id.clone(), body.description).with_actions(actions);
    let validation = validate_plan(&plan);
    let pool = required_pool(&state)?;

    info!(
        plan_id = %plan.id,
        valid = validation.valid,
        error_count = validation.errors.len(),
        "plan validated"
    );

    save_plan(pool, &plan).await.map_err(AppErrorResponse)?;

    // Log audit entry
    let status_for_log = if validation.valid {
        AuditStatus::Success
    } else {
        AuditStatus::Failed
    };
    log_audit(
        pool,
        &guild_id,
        AuditAction::CreatePlan,
        status_for_log,
        json!({
            "plan_id": plan.id.to_string(),
            "action_count": plan.actions.len(),
            "valid": validation.valid,
            "error_count": validation.errors.len(),
        }),
    )
    .await;

    let status = if validation.valid {
        StatusCode::CREATED
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };

    Ok((status, Json(CreatePlanResponse { plan, validation })))
}

/// GET /guilds/{guild_id}/plans/{plan_id}
#[instrument(skip(state), name = "http.get_plan")]
pub async fn get_plan(
    State(state): State<AppState>,
    Path((guild_id, plan_id)): Path<(String, Uuid)>,
) -> Result<Json<GetPlanResponse>, AppErrorResponse> {
    info!(guild_id = %guild_id, plan_id = %plan_id, "fetching plan");

    let pool = required_pool(&state)?;
    let plan = load_plan(pool, plan_id).await.map_err(AppErrorResponse)?;

    if plan.guild_id == guild_id {
        Ok(Json(GetPlanResponse { plan }))
    } else {
        Err(AppErrorResponse(AppError::NotFound(format!(
            "plan {plan_id} not found for guild {guild_id}"
        ))))
    }
}

/// POST /guilds/{guild_id}/plans/{plan_id}/dry-run
///
/// Simulates the plan without touching Discord.  Returns a per-action
/// description of what *would* happen, including reversibility notes.
#[instrument(skip(state), name = "http.dry_run_plan")]
pub async fn dry_run(
    State(state): State<AppState>,
    Path((guild_id, plan_id)): Path<(String, Uuid)>,
) -> Result<Json<DryRunResponse>, AppErrorResponse> {
    info!(guild_id = %guild_id, plan_id = %plan_id, "running dry-run");

    let pool = required_pool(&state)?;
    let mut plan = load_plan(pool, plan_id).await.map_err(AppErrorResponse)?;

    if plan.guild_id != guild_id {
        return Err(AppErrorResponse(AppError::NotFound(format!(
            "plan {plan_id} not found for guild {guild_id}"
        ))));
    }

    // Refuse to dry-run an invalid plan
    let validation = validate_plan(&plan);
    if !validation.valid {
        return Err(AppErrorResponse(AppError::Validation(format!(
            "plan has {} validation error(s) — fix them before dry-run",
            validation.errors.len()
        ))));
    }

    let structure = state
        .discord
        .get_guild_structure(&guild_id)
        .await
        .map_err(AppErrorResponse)?;
    let result = prepare_plan_for_confirmation_with_structure(&mut plan, &structure);
    save_plan(pool, &plan).await.map_err(AppErrorResponse)?;

    info!(
        plan_id = %plan_id,
        total_actions = result.summary.total_actions,
        sensitive = result.summary.sensitive_actions,
        "dry-run complete"
    );

    // Log audit entry
    log_audit(
        pool,
        &guild_id,
        AuditAction::DryRunPlan,
        AuditStatus::Success,
        json!({
            "plan_id": plan_id.to_string(),
            "total_actions": result.summary.total_actions,
            "sensitive_actions": result.summary.sensitive_actions,
        }),
    )
    .await;

    Ok(Json(DryRunResponse { result }))
}

// ─── Fase 4: Confirm and Apply ─────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct ConfirmPlanResponse {
    pub plan_id: Uuid,
    pub status: String,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct ApplyPlanResponse {
    pub plan_id: Uuid,
    pub guild_id: String,
    pub success: bool,
    pub actions_executed: usize,
    pub actions_failed: usize,
    pub message: String,
    pub errors: Vec<String>,
}

/// POST /guilds/{guild_id}/plans/{plan_id}/confirm
///
/// Confirms a plan that has been dry-run, marking it ready for execution.
/// This is the human approval step before applying changes to Discord.
#[instrument(skip(state), name = "http.confirm_plan")]
pub async fn confirm_plan(
    State(state): State<AppState>,
    Path((guild_id, plan_id)): Path<(String, Uuid)>,
) -> Result<Json<ConfirmPlanResponse>, AppErrorResponse> {
    info!(guild_id = %guild_id, plan_id = %plan_id, "confirming plan");

    let pool = required_pool(&state)?;
    let mut plan = load_plan(pool, plan_id).await.map_err(AppErrorResponse)?;

    if plan.guild_id != guild_id {
        return Err(AppErrorResponse(AppError::NotFound(format!(
            "plan {plan_id} not found for guild {guild_id}"
        ))));
    }

    // Verify plan has been dry-run
    if plan.status != PlanStatus::DryRun {
        return Err(AppErrorResponse(AppError::Validation(format!(
            "plan must be dry-run before confirmation (current status: {:?})",
            plan.status
        ))));
    }

    // Update status to confirmed
    plan.status = PlanStatus::Confirmed;
    plan.updated_at = time::OffsetDateTime::now_utc();

    // Save to database
    save_plan(pool, &plan).await.map_err(AppErrorResponse)?;

    info!(plan_id = %plan_id, "plan confirmed");

    // Log audit entry
    log_audit(
        pool,
        &guild_id,
        AuditAction::ConfirmPlan,
        AuditStatus::Success,
        json!({ "plan_id": plan_id.to_string() }),
    )
    .await;

    Ok(Json(ConfirmPlanResponse {
        plan_id,
        status: "confirmed".to_owned(),
        message: "Plan confirmed and ready to apply".to_owned(),
    }))
}

/// POST /guilds/{guild_id}/plans/{plan_id}/apply
///
/// Executes a confirmed plan, applying all actions to Discord.
/// Logs the execution to audit_logs and updates the plan status.
#[instrument(skip(state), name = "http.apply_plan")]
pub async fn apply_plan(
    State(state): State<AppState>,
    Path((guild_id, plan_id)): Path<(String, Uuid)>,
) -> Result<Json<ApplyPlanResponse>, AppErrorResponse> {
    info!(guild_id = %guild_id, plan_id = %plan_id, "applying plan");

    let pool = required_pool(&state)?;
    let mut plan = load_plan(pool, plan_id).await.map_err(AppErrorResponse)?;

    if plan.guild_id != guild_id {
        return Err(AppErrorResponse(AppError::NotFound(format!(
            "plan {plan_id} not found for guild {guild_id}"
        ))));
    }

    // Execute plan
    let result = crate::core::plans::execute_plan(&plan, &state.discord)
        .await
        .map_err(AppErrorResponse)?;

    // Update plan status
    plan.status = if result.success {
        PlanStatus::Applied
    } else {
        PlanStatus::Cancelled
    };
    plan.updated_at = time::OffsetDateTime::now_utc();

    // Save to database
    save_plan(pool, &plan).await.map_err(AppErrorResponse)?;

    // Log execution to audit_logs
    if let Some(rollback_data) = &result.rollback_data {
        save_execution_steps(pool, &plan, &rollback_data.actions)
            .await
            .map_err(AppErrorResponse)?;
    }

    // Log execution to audit_logs
    crate::core::plans::log_plan_execution(
        pool,
        plan_id,
        &guild_id,
        None, // TODO: Add user_id from auth
        result.success,
        result.actions_executed,
        result.actions_failed,
    )
    .await
    .map_err(AppErrorResponse)?;

    let message = if result.success {
        format!(
            "Plan applied successfully. {} actions executed.",
            result.actions_executed
        )
    } else {
        format!(
            "Plan execution failed. {} actions executed, {} failed.",
            result.actions_executed, result.actions_failed
        )
    };

    info!(
        plan_id = %plan_id,
        success = result.success,
        actions_executed = result.actions_executed,
        actions_failed = result.actions_failed,
        "plan execution completed"
    );

    // Log audit entry
    let status_for_log = if result.success {
        AuditStatus::Success
    } else {
        AuditStatus::Failed
    };
    log_audit(
        pool,
        &guild_id,
        AuditAction::ApplyPlan,
        status_for_log,
        json!({
            "plan_id": plan_id.to_string(),
            "actions_executed": result.actions_executed,
            "actions_failed": result.actions_failed,
        }),
    )
    .await;

    let errors: Vec<String> = result
        .action_results
        .iter()
        .filter_map(|r| r.error_message.clone())
        .collect();

    Ok(Json(ApplyPlanResponse {
        plan_id,
        guild_id,
        success: result.success,
        actions_executed: result.actions_executed,
        actions_failed: result.actions_failed,
        message,
        errors,
    }))
}

/// POST /guilds/{guild_id}/plans/{plan_id}/rollback
///
/// Attempts to rollback a recently applied plan by reversing its actions.
/// Only works for plans that have rollback data available.
#[derive(Debug, Serialize)]
pub struct RollbackResponse {
    pub plan_id: Uuid,
    pub guild_id: String,
    pub success: bool,
    pub actions_rolled_back: usize,
    pub actions_failed: usize,
    pub message: String,
}

#[instrument(skip(state), name = "http.rollback_plan")]
pub async fn rollback(
    State(state): State<AppState>,
    Path((guild_id, plan_id)): Path<(String, Uuid)>,
) -> Result<Json<RollbackResponse>, AppErrorResponse> {
    info!(guild_id = %guild_id, plan_id = %plan_id, "rollback requested");

    let pool = required_pool(&state)?;
    let plan = load_plan(pool, plan_id).await.map_err(AppErrorResponse)?;

    if plan.guild_id != guild_id {
        return Err(AppErrorResponse(AppError::NotFound(format!(
            "plan {plan_id} not found for guild {guild_id}"
        ))));
    }

    if plan.status != PlanStatus::Applied {
        return Err(AppErrorResponse(AppError::Validation(format!(
            "plan must be applied before rollback (current status: {:?})",
            plan.status
        ))));
    }

    let steps = load_execution_steps(pool, plan_id)
        .await
        .map_err(AppErrorResponse)?;
    let rollback_actions = steps
        .iter()
        .filter_map(|step| {
            (step.status == ExecutionStepStatus::Applied)
                .then(|| step.rollback_action.clone())
                .flatten()
        })
        .collect::<Vec<_>>();

    if rollback_actions.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "no rollback data available for this plan".to_owned(),
        )));
    }

    let rollback_data = RollbackData {
        plan_id,
        actions: rollback_actions,
    };
    let result = rollback_plan(&guild_id, &rollback_data, &state.discord)
        .await
        .map_err(AppErrorResponse)?;

    for action_result in &result.action_results {
        if let Some(step) = steps
            .iter()
            .find(|step| step.action_id == action_result.action_id)
        {
            let status = if action_result.success {
                ExecutionStepStatus::RolledBack
            } else {
                ExecutionStepStatus::RollbackFailed
            };
            update_execution_step_status(
                pool,
                step.id,
                status,
                action_result.error_message.as_deref(),
            )
            .await
            .map_err(AppErrorResponse)?;
        }
    }

    if result.success {
        update_plan_status(pool, plan.id, PlanStatus::RolledBack)
            .await
            .map_err(AppErrorResponse)?;
    }

    let status_for_log = if result.success {
        AuditStatus::Success
    } else {
        AuditStatus::Failed
    };
    log_audit(
        pool,
        &guild_id,
        AuditAction::RollbackPlan,
        status_for_log,
        json!({
            "plan_id": plan_id.to_string(),
            "actions_rolled_back": result.actions_rolled_back,
            "actions_failed": result.actions_failed,
        }),
    )
    .await;

    let message = if result.success {
        format!(
            "Plan rolled back successfully. {} actions rolled back.",
            result.actions_rolled_back
        )
    } else {
        format!(
            "Plan rollback completed with failures. {} actions rolled back, {} failed.",
            result.actions_rolled_back, result.actions_failed
        )
    };

    Ok(Json(RollbackResponse {
        plan_id,
        guild_id,
        success: result.success,
        actions_rolled_back: result.actions_rolled_back,
        actions_failed: result.actions_failed,
        message,
    }))
}

// ─── Fase 6: Generate Plan ─────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct GeneratePlanRequest {
    /// Minimum severity level to include (optional, default: "low")
    pub min_severity: Option<String>,
    /// Generation mode: "conservative", "aggressive", "critical_only", or "default"
    pub mode: Option<String>,
    /// Whether to run audit first (default: true)
    #[serde(default = "default_run_audit")]
    pub run_audit: bool,
}

fn default_run_audit() -> bool {
    true
}

#[derive(Debug, Serialize)]
pub struct GeneratePlanResponse {
    pub plan: Plan,
    pub validation: crate::core::plans::ValidationResult,
    pub audit_summary: Option<AuditSummary>,
}

#[derive(Debug, Serialize)]
pub struct AuditSummary {
    pub total_findings: usize,
    pub critical: usize,
    pub high: usize,
    pub medium: usize,
    pub low: usize,
    pub info: usize,
}

/// POST /guilds/{guild_id}/plans/generate
///
/// Generates a plan automatically from an audit report.
/// Can optionally run a fresh audit or use provided options.
#[instrument(skip(state), name = "http.generate_plan")]
pub async fn generate_plan(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
    Json(body): Json<GeneratePlanRequest>,
) -> Result<(StatusCode, Json<GeneratePlanResponse>), AppErrorResponse> {
    info!(
        guild_id = %guild_id,
        run_audit = body.run_audit,
        mode = ?body.mode,
        "generating plan from audit"
    );

    // Determine generation options
    let options = match body.mode.as_deref() {
        Some("conservative") => GenerationOptions::conservative(),
        Some("aggressive") => GenerationOptions::aggressive(),
        Some("critical_only") => GenerationOptions::critical_only(),
        _ => {
            let mut opts = GenerationOptions::default();
            // Apply min_severity if provided
            if let Some(severity_str) = &body.min_severity {
                opts.min_severity = parse_severity(severity_str)?;
            }
            opts
        }
    };

    // Run audit if requested
    let (plan, audit_summary) = if body.run_audit {
        // Fetch guild structure
        let structure = state
            .discord
            .get_guild_structure(&guild_id)
            .await
            .map_err(AppErrorResponse)?;

        // Run audit
        let report = audit_guild_structure(&structure);

        let summary = AuditSummary {
            total_findings: report.summary.total_findings,
            critical: report.summary.critical,
            high: report.summary.high,
            medium: report.summary.medium,
            low: report.summary.low,
            info: report.summary.info,
        };

        // Generate plan from audit (pass structure for permission lookups and category IDs)
        let plan = generate_plan_from_audit(&guild_id, &report, options, Some(&structure));

        (plan, Some(summary))
    } else {
        // Generate example plan
        let plan = generate_example_plan(&guild_id);
        (plan, None)
    };

    // Validate the generated plan
    let validation = validate_plan(&plan);

    info!(
        plan_id = %plan.id,
        actions = plan.actions.len(),
        valid = validation.valid,
        "plan generated"
    );

    let pool = required_pool(&state)?;
    save_plan(pool, &plan).await.map_err(AppErrorResponse)?;

    // Log audit entry
    let status_for_log = if validation.valid {
        AuditStatus::Success
    } else {
        AuditStatus::Failed
    };
    let mut metadata = json!({
        "plan_id": plan.id.to_string(),
        "actions_generated": plan.actions.len(),
        "valid": validation.valid,
        "mode": body.mode.unwrap_or_else(|| "default".to_string()),
    });

    if let Some(ref summary) = audit_summary {
        metadata["audit_summary"] = json!(summary);
    }

    log_audit(
        pool,
        &guild_id,
        AuditAction::CreatePlan,
        status_for_log,
        metadata,
    )
    .await;

    let status = if validation.valid {
        StatusCode::CREATED
    } else {
        StatusCode::OK // Return 200 even if invalid, client can check validation
    };

    Ok((
        status,
        Json(GeneratePlanResponse {
            plan,
            validation,
            audit_summary,
        }),
    ))
}

fn required_pool(state: &AppState) -> Result<&sqlx::PgPool, AppErrorResponse> {
    state
        .db
        .as_ref()
        .ok_or_else(|| AppErrorResponse(AppError::Config("database not configured".to_owned())))
}

async fn log_audit(
    pool: &sqlx::PgPool,
    guild_id: &str,
    action: AuditAction,
    status: AuditStatus,
    metadata: serde_json::Value,
) {
    let audit_log = AuditLog::new(guild_id, action, status).with_metadata(metadata);
    let repo = AuditLogRepository::new(pool.clone());
    if let Err(e) = repo.create(&audit_log).await {
        error!(error = %e, "failed to create audit log");
    }
}

// ─── Ask Plan (natural language) ──────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct AskPlanRequest {
    pub prompt: String,
}

#[derive(Debug, Serialize)]
pub struct AskPlanResponse {
    pub plan: Plan,
    pub validation: crate::core::plans::ValidationResult,
}

/// POST /guilds/{guild_id}/plans/ask
///
/// Converts a natural language request into a plan using the AI.
#[instrument(skip(state), name = "http.ask_plan")]
pub async fn ask_plan(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
    Json(body): Json<AskPlanRequest>,
) -> Result<(StatusCode, Json<AskPlanResponse>), AppErrorResponse> {
    if body.prompt.trim().is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "prompt must not be blank".to_owned(),
        )));
    }

    info!(guild_id = %guild_id, prompt = %body.prompt, "generating plan from prompt");

    let structure = state
        .discord
        .get_guild_structure(&guild_id)
        .await
        .map_err(AppErrorResponse)?;

    let mut plan = generate_plan_from_prompt(&body.prompt, &structure, &state.config)
        .await
        .map_err(AppErrorResponse)?;

    let validation = validate_plan(&plan);

    if validation.valid {
        prepare_plan_for_confirmation_with_structure(&mut plan, &structure);
    }

    let pool = required_pool(&state)?;
    save_plan(pool, &plan).await.map_err(AppErrorResponse)?;

    log_audit(
        pool,
        &guild_id,
        AuditAction::CreatePlan,
        if validation.valid {
            AuditStatus::Success
        } else {
            AuditStatus::Failed
        },
        json!({
            "plan_id": plan.id.to_string(),
            "prompt": body.prompt,
            "actions_generated": plan.actions.len(),
            "valid": validation.valid,
            "source": "ask",
        }),
    )
    .await;

    let status = if validation.valid {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(AskPlanResponse { plan, validation })))
}

/// Parse severity string to Severity enum
fn parse_severity(s: &str) -> Result<Severity, AppErrorResponse> {
    match s.to_lowercase().as_str() {
        "critical" => Ok(Severity::Critical),
        "high" => Ok(Severity::High),
        "medium" => Ok(Severity::Medium),
        "low" => Ok(Severity::Low),
        "info" => Ok(Severity::Info),
        _ => Err(AppErrorResponse(AppError::Validation(format!(
            "invalid severity: {}. Must be one of: critical, high, medium, low, info",
            s
        )))),
    }
}
