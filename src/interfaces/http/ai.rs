use axum::{
    Json,
    extract::{Path, State},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::{error, info, instrument};

use super::AppErrorResponse;
use crate::{
    app::AppState,
    core::{
        ai::{AiAnalysisRequest, AiAnalysisResponse, AnalysisType, OpenAiClient},
        audit::{AuditAction, AuditLog, AuditLogRepository, AuditStatus},
        errors::AppError,
        safety::audit_guild_structure,
    },
};

/// Request body for AI analysis
#[derive(Debug, Deserialize)]
pub struct AnalyzeAuditRequest {
    /// Type of analysis to perform
    pub analysis_type: Option<String>,
    /// Maximum tokens for response
    pub max_tokens: Option<u32>,
    /// Temperature for generation (0.0 - 2.0)
    pub temperature: Option<f32>,
    /// Optional free-form question from the user
    pub question: Option<String>,
}

/// Response for AI analysis
#[derive(Debug, Serialize)]
pub struct AnalyzeAuditResponse {
    pub analysis: AiAnalysisResponse,
    pub audit_summary: AuditSummary,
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

/// POST /guilds/{guild_id}/ai/analyze-audit
///
/// Analyzes audit findings using AI and provides intelligent suggestions
#[instrument(skip_all, name = "http.ai_analyze_audit")]
pub async fn analyze_audit(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
    Json(body): Json<AnalyzeAuditRequest>,
) -> Result<Json<AnalyzeAuditResponse>, AppErrorResponse> {
    info!("analyzing audit with AI");

    // Check if AI is enabled
    if !state.config.ai_enabled {
        return Err(AppErrorResponse(AppError::Config(
            "AI features are not enabled. Set AI_ENABLED=true in .env".to_string(),
        )));
    }

    // Check if API key is configured
    let api_key = state
        .config
        .openai_api_key
        .as_ref()
        .ok_or_else(|| AppError::Config("OPENAI_API_KEY not configured in .env".to_string()))?
        .expose_secret();

    // Fetch guild structure and run audit
    let structure = state
        .discord_client()?
        .get_guild_structure(&guild_id)
        .await
        .map_err(AppErrorResponse)?;

    let report = audit_guild_structure(&structure);

    let summary = AuditSummary {
        total_findings: report.summary.total_findings,
        critical: report.summary.critical,
        high: report.summary.high,
        medium: report.summary.medium,
        low: report.summary.low,
        info: report.summary.info,
    };

    // Build context for AI
    let context = format!(
        "Discord Server Audit Report for Guild {}\n\n\
         Total Findings: {}\n\
         - Critical: {}\n\
         - High: {}\n\
         - Medium: {}\n\
         - Low: {}\n\
         - Info: {}\n\n\
         Findings:\n{}",
        guild_id,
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

    // Parse analysis type
    let analysis_type = match body.analysis_type.as_deref() {
        Some("audit_analysis") | None => AnalysisType::AuditAnalysis,
        Some("explain_findings") => AnalysisType::ExplainFindings,
        Some("suggest_improvements") => AnalysisType::SuggestImprovements,
        Some(other) => {
            return Err(AppErrorResponse(AppError::Validation(format!(
                "invalid analysis_type: {}. Must be one of: audit_analysis, explain_findings, suggest_improvements",
                other
            ))));
        }
    };

    // Prepend user question if provided
    let context = if let Some(q) = &body.question {
        format!("User question: {q}\n\n{context}")
    } else {
        context
    };

    // Create AI request
    let mut ai_request = AiAnalysisRequest::new(context, analysis_type);
    if let Some(max_tokens) = body.max_tokens {
        ai_request = ai_request.with_max_tokens(max_tokens);
    }
    if let Some(temperature) = body.temperature {
        ai_request = ai_request.with_temperature(temperature);
    }

    // Call AI
    let client = OpenAiClient::new(api_key)
        .with_model(&state.config.ai_model)
        .with_base_url(&state.config.ai_base_url);
    let analysis = client
        .analyze(&ai_request)
        .await
        .map_err(AppErrorResponse)?;

    info!(tokens_used = ?analysis.tokens_used, suggestions = analysis.suggestions.len(), "AI analysis complete");

    // Log audit entry
    if let Some(pool) = state.db.as_ref() {
        let audit_log = AuditLog::new(&guild_id, AuditAction::PerformAudit, AuditStatus::Success)
            .with_metadata(json!({
                "ai_analysis": true,
                "analysis_type": format!("{:?}", analysis_type),
                "tokens_used": analysis.tokens_used,
                "suggestions_count": analysis.suggestions.len(),
            }));

        let repo = AuditLogRepository::new(pool.clone());
        if repo.create(&audit_log).await.is_err() {
            error!("failed to create audit log");
        }
    }

    Ok(Json(AnalyzeAuditResponse {
        analysis,
        audit_summary: summary,
    }))
}
