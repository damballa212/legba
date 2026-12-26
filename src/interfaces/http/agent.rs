use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};

use crate::{
    app::AppState,
    core::{
        agent::{
            AgentIntent, ParsedAgentDecision, decide_agent_action, validate_tool_matches_intent,
        },
        ai::{AiAnalysisRequest, AiAnalysisResponse, AnalysisType, OpenAiClient},
        audit::{AuditLogQuery, AuditLogRepository, AuditLogResponse, PaginationInfo},
        auth::discord::authorize_plan,
        errors::AppError,
        plans::{
            GenerationOptions, Plan, ValidationResult, generate_plan_from_audit,
            generate_plan_from_prompt, prepare_plan_for_confirmation_with_structure, save_plan,
            validate_plan,
        },
        safety::{AuditReport, audit_guild_structure},
    },
    interfaces::http::AppErrorResponse,
};

#[derive(Debug, Deserialize)]
pub struct AgentRequest {
    pub message: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentPayload {
    Answer {
        analysis: AiAnalysisResponse,
    },
    Audit {
        report: AuditReport,
    },
    Plan {
        plan: Plan,
        validation: ValidationResult,
    },
    Logs {
        logs: AuditLogResponse,
    },
    Clarify {
        question: String,
    },
}

#[derive(Debug, Serialize)]
pub struct AgentResponse {
    pub decision: ParsedAgentDecision,
    pub payload: AgentPayload,
}

pub async fn run_agent(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
    Json(body): Json<AgentRequest>,
) -> Result<(StatusCode, Json<AgentResponse>), AppErrorResponse> {
    let message = body.message.trim();
    if message.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "message must not be blank".to_owned(),
        )));
    }

    let structure = state
        .discord_client()?
        .get_guild_structure(&guild_id)
        .await
        .map_err(AppErrorResponse)?;

    if structure.guild_id != guild_id {
        return Err(AppError::Unauthorized("Guild mismatch".into()).into());
    }
    let decision = decide_agent_action(message, &structure, &state.config)
        .await
        .map_err(AppErrorResponse)?;

    validate_tool_matches_intent(&decision)?;
    let payload = match decision.intent {
        AgentIntent::Clarify => AgentPayload::Clarify {
            question: decision
                .response
                .clone()
                .unwrap_or_else(|| "Necesito mas detalle para ayudarte.".to_owned()),
        },
        AgentIntent::AnswerQuestion => AgentPayload::Answer {
            analysis: answer_question(&state, &guild_id, message).await?,
        },
        AgentIntent::Audit => AgentPayload::Audit {
            report: audit_guild_structure(&structure),
        },
        AgentIntent::GeneratePlan => {
            let prompt = decision
                .arguments
                .prompt
                .as_deref()
                .unwrap_or(message)
                .trim();
            let (plan, validation) = create_prompt_plan(&state, prompt, &structure).await?;
            AgentPayload::Plan { plan, validation }
        }
        AgentIntent::GenerateAuditPlan => {
            let mode = decision.arguments.mode.as_deref().unwrap_or("default");
            let (plan, validation) = create_audit_plan(&state, &guild_id, &structure, mode).await?;
            AgentPayload::Plan { plan, validation }
        }
        AgentIntent::ShowLogs => AgentPayload::Logs {
            logs: load_logs(&state, &guild_id).await?,
        },
    };

    Ok((StatusCode::OK, Json(AgentResponse { decision, payload })))
}

async fn answer_question(
    state: &AppState,
    guild_id: &str,
    question: &str,
) -> Result<AiAnalysisResponse, AppErrorResponse> {
    if !state.config.ai_enabled {
        return Err(AppErrorResponse(AppError::Config(
            "AI features are not enabled. Set AI_ENABLED=true in .env".to_string(),
        )));
    }

    let api_key = state
        .config
        .openai_api_key
        .as_ref()
        .ok_or_else(|| AppError::Config("OPENAI_API_KEY not configured in .env".to_string()))?
        .expose_secret();

    let structure = state
        .discord_client()?
        .get_guild_structure(guild_id)
        .await
        .map_err(AppErrorResponse)?;
    let report = audit_guild_structure(&structure);
    let context = format!(
        "User question: {question}\n\nDiscord Server Audit Report for Guild {guild_id}\n\
         Total Findings: {}\nCritical: {}\nHigh: {}\nMedium: {}\nLow: {}\nInfo: {}\n\n{}",
        report.summary.total_findings,
        report.summary.critical,
        report.summary.high,
        report.summary.medium,
        report.summary.low,
        report.summary.info,
        report
            .findings
            .iter()
            .map(|f| format!("- [{:?}] {}: {}", f.severity, f.title, f.description))
            .collect::<Vec<_>>()
            .join("\n")
    );

    let request = AiAnalysisRequest::new(context, AnalysisType::AuditAnalysis)
        .with_max_tokens(800)
        .with_temperature(0.7);
    OpenAiClient::new(api_key)
        .with_model(&state.config.ai_model)
        .with_base_url(&state.config.ai_base_url)
        .analyze(&request)
        .await
        .map_err(AppErrorResponse)
}

async fn create_prompt_plan(
    state: &AppState,
    prompt: &str,
    structure: &crate::core::discord::GuildStructure,
) -> Result<(Plan, ValidationResult), AppErrorResponse> {
    let mut plan = generate_plan_from_prompt(prompt, structure, &state.config)
        .await
        .map_err(AppErrorResponse)?;
    if plan.guild_id != structure.guild_id {
        return Err(AppError::Unauthorized("Plan guild mismatch".into()).into());
    }
    let validation = validate_plan(&plan);
    if validation.valid {
        authorize_plan(state.discord_client()?, &plan).await?;
        prepare_plan_for_confirmation_with_structure(&mut plan, structure);
    }

    let pool = state
        .db
        .as_ref()
        .ok_or_else(|| AppErrorResponse(AppError::Config("database not configured".to_owned())))?;
    save_plan(pool, &plan).await.map_err(AppErrorResponse)?;

    Ok((plan, validation))
}

async fn create_audit_plan(
    state: &AppState,
    guild_id: &str,
    structure: &crate::core::discord::GuildStructure,
    mode: &str,
) -> Result<(Plan, ValidationResult), AppErrorResponse> {
    let options = match mode {
        "conservative" => GenerationOptions::conservative(),
        "aggressive" => GenerationOptions::aggressive(),
        "critical_only" => GenerationOptions::critical_only(),
        _ => GenerationOptions::default(),
    };

    let report = audit_guild_structure(structure);
    let mut plan = generate_plan_from_audit(guild_id, &report, options, Some(structure));
    if plan.guild_id != structure.guild_id {
        return Err(AppError::Unauthorized("Plan guild mismatch".into()).into());
    }
    let validation = validate_plan(&plan);
    if validation.valid {
        authorize_plan(state.discord_client()?, &plan).await?;
        prepare_plan_for_confirmation_with_structure(&mut plan, structure);
    }
    let pool = state
        .db
        .as_ref()
        .ok_or_else(|| AppErrorResponse(AppError::Config("database not configured".to_owned())))?;
    save_plan(pool, &plan).await.map_err(AppErrorResponse)?;
    Ok((plan, validation))
}

async fn load_logs(state: &AppState, guild_id: &str) -> Result<AuditLogResponse, AppErrorResponse> {
    let pool = state
        .db
        .as_ref()
        .ok_or_else(|| AppErrorResponse(AppError::Config("database not configured".to_owned())))?;
    let repo = AuditLogRepository::new(pool.clone());
    let query = AuditLogQuery::default();
    let (logs, total_count) = tokio::try_join!(
        repo.get_by_guild(guild_id, &query),
        repo.count_by_guild(guild_id, &query)
    )
    .map_err(AppErrorResponse)?;
    let pagination = PaginationInfo::new(query.page, query.page_size, total_count);
    Ok(AuditLogResponse { logs, pagination })
}
