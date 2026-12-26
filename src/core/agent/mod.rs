use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::{debug, info, instrument};

use crate::core::{
    config::AppConfig,
    discord::GuildStructure,
    errors::{AppError, AppResult},
};

const ACTION_CONFIDENCE_THRESHOLD: f32 = 0.70;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentIntent {
    AnswerQuestion,
    Audit,
    GeneratePlan,
    GenerateAuditPlan,
    ShowLogs,
    Clarify,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTool {
    #[serde(rename = "ai.analyze_audit")]
    AiAnalyzeAudit,
    #[serde(rename = "guild.audit")]
    GuildAudit,
    #[serde(rename = "plans.ask")]
    PlansAsk,
    #[serde(rename = "plans.generate")]
    PlansGenerate,
    #[serde(rename = "audit.logs")]
    AuditLogs,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentArguments {
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParsedAgentDecision {
    pub intent: AgentIntent,
    pub confidence: f32,
    pub tool: Option<AgentTool>,
    #[serde(default)]
    pub arguments: AgentArguments,
    pub response: Option<String>,
}

pub fn parse_agent_decision(content: &str) -> AppResult<ParsedAgentDecision> {
    let decision: ParsedAgentDecision = serde_json::from_str(content)
        .map_err(|_| AppError::Validation("invalid agent decision JSON".to_owned()))?;

    if !decision.confidence.is_finite() || !(0.0..=1.0).contains(&decision.confidence) {
        return Err(AppError::Validation(
            "agent decision confidence must be between 0 and 1".to_owned(),
        ));
    }

    if decision.intent != AgentIntent::Clarify && decision.confidence < ACTION_CONFIDENCE_THRESHOLD
    {
        return Err(AppError::Validation(format!(
            "agent decision confidence {:.2} is below action threshold {:.2}",
            decision.confidence, ACTION_CONFIDENCE_THRESHOLD
        )));
    }

    validate_tool_matches_intent(&decision)?;
    Ok(decision)
}

pub(crate) fn validate_tool_matches_intent(decision: &ParsedAgentDecision) -> AppResult<()> {
    let expected = match decision.intent {
        AgentIntent::AnswerQuestion => Some(AgentTool::AiAnalyzeAudit),
        AgentIntent::Audit => Some(AgentTool::GuildAudit),
        AgentIntent::GeneratePlan => Some(AgentTool::PlansAsk),
        AgentIntent::GenerateAuditPlan => Some(AgentTool::PlansGenerate),
        AgentIntent::ShowLogs => Some(AgentTool::AuditLogs),
        AgentIntent::Clarify => None,
    };

    if decision.tool != expected {
        return Err(AppError::Validation(format!(
            "agent decision tool {:?} does not match intent {:?}",
            decision.tool, decision.intent
        )));
    }

    Ok(())
}

#[instrument(skip_all)]
pub async fn decide_agent_action(
    message: &str,
    structure: &GuildStructure,
    config: &AppConfig,
) -> AppResult<ParsedAgentDecision> {
    if !config.ai_enabled {
        return Err(AppError::Config(
            "AI is disabled. Set AI_ENABLED=true in config.".to_owned(),
        ));
    }

    let api_key = config
        .openai_api_key
        .as_ref()
        .ok_or_else(|| AppError::Config("OPENAI_API_KEY not configured".to_owned()))?
        .expose_secret()
        .to_owned();

    let payload = json!({
        "model": config.ai_model,
        "messages": [
            {"role": "system", "content": build_agent_system_prompt(structure)},
            {"role": "user", "content": message}
        ],
        "max_tokens": 900,
        "temperature": 0.0,
        "response_format": {"type": "json_object"}
    });

    let url = format!("{}/chat/completions", config.ai_base_url);
    debug!("calling agent router model");

    let response = crate::core::transport::client()
        .post(&url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .json(&payload)
        .send()
        .await?;

    if !response.status().is_success() {
        let status = response.status();
        return Err(AppError::Discord(format!("AI agent router error {status}")));
    }

    let raw: Value = response.json().await?;
    let content = raw["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| AppError::Discord("empty agent router response".to_owned()))?;

    let decision = parse_agent_decision(content)?;
    info!("agent decision parsed");
    Ok(decision)
}

fn build_agent_system_prompt(structure: &GuildStructure) -> String {
    let categories = structure
        .categories
        .iter()
        .map(|c| format!("- {} ({})", c.name, c.id))
        .collect::<Vec<_>>()
        .join("\n");
    let channels = structure
        .channels
        .iter()
        .map(|c| format!("- {} ({})", c.name, c.id))
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        r#"Eres el router de herramientas de AI Admin para un servidor Discord.
Tu unica tarea es elegir UNA herramienta y devolver JSON estricto.
No ejecutes acciones ni expliques fuera del JSON.

Servidor: {guild_name} ({guild_id})

Categorias:
{categories}

Canales:
{channels}

Intenciones validas:
- answer_question: preguntas, diagnostico, explicaciones. tool="ai.analyze_audit". arguments.question debe ser el mensaje del usuario.
- audit: auditar/revisar estado del servidor. tool="guild.audit".
- generate_plan: solicitudes de cambio especificas en lenguaje natural. tool="plans.ask". arguments.prompt debe ser el mensaje del usuario.
- generate_audit_plan: generar plan desde auditoria/modo. tool="plans.generate". arguments.mode puede ser "default", "conservative", "aggressive", "critical_only".
- show_logs: pedir ultimos logs/historial. tool="audit.logs".
- clarify: si no estas seguro o falta informacion. tool=null y response debe tener una pregunta breve en espanol.

Reglas:
- Si el usuario pide cambiar, crear, mover, renombrar, quitar permisos, organizar o arreglar el servidor, usa generate_plan.
- Si pide "audita", "revisa seguridad" o "estado", usa audit salvo que sea claramente una pregunta explicativa.
- Si pregunta "esta bien...?", "por que...?", "que opinas...?", usa answer_question.
- Acciones sensibles nunca se aplican aqui; generate_plan solo crea plan + dry-run para confirmacion humana.
- Usa confidence 0.0..1.0. Para acciones, usa confidence >= 0.70 o clarify.
- Devuelve SOLO:
{{
  "intent": "answer_question|audit|generate_plan|generate_audit_plan|show_logs|clarify",
  "confidence": 0.0,
  "tool": "ai.analyze_audit|guild.audit|plans.ask|plans.generate|audit.logs|null",
  "arguments": {{"prompt": null, "question": null, "mode": null}},
  "response": null
}}"#,
        guild_name = structure.guild_name,
        guild_id = structure.guild_id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_incompatible_tools_even_for_typed_decisions() {
        let mut decision = ParsedAgentDecision {
            intent: AgentIntent::Audit,
            confidence: 1.0,
            tool: Some(AgentTool::PlansAsk),
            arguments: AgentArguments::default(),
            response: None,
        };
        assert!(validate_tool_matches_intent(&decision).is_err());
        decision.intent = AgentIntent::Clarify;
        assert!(validate_tool_matches_intent(&decision).is_err());
        decision.tool = None;
        assert!(validate_tool_matches_intent(&decision).is_ok());
    }

    #[test]
    fn rejects_unexpected_arguments_without_echoing_input() {
        let error = parse_agent_decision(r#"{"intent":"audit","confidence":1,"tool":"guild.audit","arguments":{"guild_id":"sample"}}"#).unwrap_err();
        assert!(!error.to_string().contains("sample"));
    }
}
