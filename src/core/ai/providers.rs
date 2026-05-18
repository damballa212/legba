use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use tracing::{debug, info, instrument};

use crate::core::{
    ai::models::{
        AiAnalysisRequest, AiAnalysisResponse, AiProvider, AiSuggestion, AnalysisType, Priority,
        SuggestionType,
    },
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
            client: Client::new(),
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
    #[instrument(skip(self, request), fields(analysis_type = ?request.analysis_type))]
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

        debug!(model = %self.model, base_url = %self.base_url, "making AI API request");

        let url = format!("{}/chat/completions", self.base_url);
        let response = self
            .client
            .post(&url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .header("Content-Type", "application/json")
            .json(&payload)
            .send()
            .await?;

        if !response.status().is_success() {
            let status = response.status();
            let error_text = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "AI API error {}: {}",
                status, error_text
            )));
        }

        let api_response: OpenAiResponse = response.json().await?;

        let content = api_response
            .choices
            .first()
            .and_then(|c| c.message.content.clone())
            .unwrap_or_default();

        info!(
            tokens_used = api_response.usage.total_tokens,
            "received response from AI API"
        );

        // Parse the response to extract suggestions
        let suggestions = self.parse_suggestions(&content, request.analysis_type);

        Ok(AiAnalysisResponse {
            provider: AiProvider::OpenAi,
            analysis: content,
            suggestions,
            confidence: Some(0.8), // Could be calculated based on response
            tokens_used: Some(api_response.usage.total_tokens),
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

    fn parse_suggestions(&self, content: &str, _analysis_type: AnalysisType) -> Vec<AiSuggestion> {
        // Simple parsing - in production, you'd want more sophisticated parsing
        // or use structured output from the AI
        let mut suggestions = Vec::new();

        // Look for common patterns in the response
        if content.to_lowercase().contains("create") && content.to_lowercase().contains("category")
        {
            suggestions.push(AiSuggestion::new(
                SuggestionType::CreateChannel,
                "Create organization category",
                "Consider creating a category to organize channels",
                Priority::Medium,
                true,
            ));
        }

        if content.to_lowercase().contains("permission")
            && content.to_lowercase().contains("dangerous")
        {
            suggestions.push(AiSuggestion::new(
                SuggestionType::ModifyPermissions,
                "Review dangerous permissions",
                "Review and restrict dangerous permissions",
                Priority::High,
                false,
            ));
        }

        suggestions
    }
}

/// Create an AI client based on provider.
///
/// Unsupported providers return an error instead of falling back to a mock.
pub fn create_ai_client(
    provider: AiProvider,
    api_key: impl Into<String>,
) -> AppResult<Box<dyn AiClient>> {
    let api_key = api_key.into();
    if api_key.trim().is_empty() {
        return Err(AppError::Config("AI API key cannot be empty".to_owned()));
    }

    match provider {
        AiProvider::OpenAi => Ok(Box::new(OpenAiClient::new(api_key))),
        AiProvider::Claude => Err(AppError::Config(
            "Claude provider is not implemented; configure OpenAI/OpenRouter instead".to_owned(),
        )),
        AiProvider::Gemini => Err(AppError::Config(
            "Gemini provider is not implemented; configure OpenAI/OpenRouter instead".to_owned(),
        )),
    }
}

/// Trait for AI clients
#[async_trait]
pub trait AiClient: Send + Sync {
    async fn analyze(&self, request: &AiAnalysisRequest) -> AppResult<AiAnalysisResponse>;
}

#[async_trait]
impl AiClient for OpenAiClient {
    async fn analyze(&self, request: &AiAnalysisRequest) -> AppResult<AiAnalysisResponse> {
        self.analyze(request).await
    }
}

#[cfg(test)]
/// Mock AI client for unit tests only. It is intentionally unavailable in runtime builds.
pub struct MockAiClient {
    message: String,
}

#[cfg(test)]
impl MockAiClient {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

#[cfg(test)]
#[async_trait]
impl AiClient for MockAiClient {
    async fn analyze(&self, request: &AiAnalysisRequest) -> AppResult<AiAnalysisResponse> {
        Ok(AiAnalysisResponse {
            provider: AiProvider::OpenAi,
            analysis: format!(
                "{}\n\nMock analysis for: {:?}",
                self.message, request.analysis_type
            ),
            suggestions: vec![],
            confidence: Some(0.0),
            tokens_used: Some(0),
        })
    }
}

// OpenAI API response types
#[derive(Debug, Deserialize)]
struct OpenAiResponse {
    choices: Vec<Choice>,
    usage: Usage,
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
