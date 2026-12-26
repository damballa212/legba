use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use tracing::{debug, info, instrument};

use crate::core::{
    ai::models::{AiAnalysisRequest, AiAnalysisResponse, AiProvider, AnalysisType},
    errors::{AppError, AppResult},
};

/// OpenAI API client (compatible with OpenRouter)
pub struct OpenAiClient {
    client: Client,
    api_key: String,
    model: String,
    base_url: String,
}

impl OpenAiClient {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            client: crate::core::transport::client().clone(),
            api_key: api_key.into(),
            model: "openai/gpt-4o-mini".to_string(),
            base_url: "https://openrouter.ai/api/v1".to_string(),
        }
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    /// Analyze audit findings with AI
    #[instrument(skip_all)]
    pub async fn analyze(&self, request: &AiAnalysisRequest) -> AppResult<AiAnalysisResponse> {
        info!("sending request to AI API");

        let system_prompt = self.build_system_prompt(request.analysis_type);
        let user_prompt = self.build_user_prompt(request);

        let payload = json!({
            "model": self.model,
            "messages": [
                {
                    "role": "system",
                    "content": system_prompt
                },
                {
                    "role": "user",
                    "content": user_prompt
                }
            ],
            "max_tokens": request.max_tokens.unwrap_or(1000),
            "temperature": request.temperature.unwrap_or(0.7),
        });

        debug!("making AI API request");

        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let response = self
            .client
            .post(&url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .header("Content-Type", "application/json")
            .json(&payload)
            .send()
            .await?;

        let api_response: OpenAiResponse = crate::core::transport::provider_json(response).await?;
        let content = api_response
            .choices
            .into_iter()
            .next()
            .and_then(|choice| choice.message.content)
            .filter(|message| !message.trim().is_empty())
            .ok_or_else(|| AppError::Discord("Empty AI analysis".into()))?;
        let tokens_used = api_response.usage.map(|usage| usage.total_tokens);
        info!(?tokens_used, "received response from AI API");

        // Free-form text is neither an actionable suggestion nor a confidence estimate.
        Ok(AiAnalysisResponse {
            provider: AiProvider::OpenAi,
            analysis: content,
            suggestions: Vec::new(),
            confidence: None,
            tokens_used,
        })
    }

    fn build_system_prompt(&self, analysis_type: AnalysisType) -> String {
        match analysis_type {
            AnalysisType::AuditAnalysis => {
                "Eres un experto en administración y seguridad de servidores Discord. \
                 Analiza los findings de auditoría proporcionados y sugiere acciones concretas \
                 para mejorar la seguridad y organización del servidor. \
                 Sé directo, práctico y conciso. Responde SIEMPRE en español."
                    .to_string()
            }
            AnalysisType::PlanValidation => {
                "Eres un experto en gestión de servidores Discord. Revisa el plan proporcionado \
                 y valida que las acciones sean seguras, correctas y logren los objetivos. \
                 Señala problemas o riesgos potenciales. Responde SIEMPRE en español."
                    .to_string()
            }
            AnalysisType::ExplainFindings => {
                "Eres un educador en seguridad de servidores Discord. Explica los findings \
                 de seguridad en términos claros y simples. Ayuda al usuario a entender \
                 por qué cada finding importa y qué riesgos presenta. Responde SIEMPRE en español."
                    .to_string()
            }
            AnalysisType::SuggestImprovements => {
                "Eres un experto en optimización de servidores Discord. Revisa el plan \
                 y sugiere mejoras o acciones adicionales que puedan mejorar la organización \
                 y seguridad del servidor. Responde SIEMPRE en español."
                    .to_string()
            }
        }
    }

    fn build_user_prompt(&self, request: &AiAnalysisRequest) -> String {
        format!(
            "Context:\n{}\n\nPlease provide your analysis.",
            request.context
        )
    }
}

// OpenAI API response types
#[derive(Debug, Deserialize)]
struct OpenAiResponse {
    choices: Vec<Choice>,
    usage: Option<Usage>,
}

#[derive(Debug, Deserialize)]
struct Choice {
    message: Message,
}

#[derive(Debug, Deserialize)]
struct Message {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Usage {
    total_tokens: u32,
}
