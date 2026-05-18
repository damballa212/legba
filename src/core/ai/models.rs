use serde::{Deserialize, Serialize};

/// AI provider type
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiProvider {
    OpenAi,
    Claude,
    Gemini,
}

/// Request for AI analysis
#[derive(Debug, Clone, Serialize)]
pub struct AiAnalysisRequest {
    /// The audit report or context to analyze
    pub context: String,
    /// What kind of analysis to perform
    pub analysis_type: AnalysisType,
    /// Maximum tokens for response
    pub max_tokens: Option<u32>,
    /// Temperature for generation (0.0 - 2.0)
    pub temperature: Option<f32>,
}

/// Type of AI analysis to perform
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisType {
    /// Analyze audit findings and suggest actions
    AuditAnalysis,
    /// Validate a plan for safety and correctness
    PlanValidation,
    /// Generate explanations for findings
    ExplainFindings,
    /// Suggest improvements to a plan
    SuggestImprovements,
}

/// Response from AI analysis
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiAnalysisResponse {
    /// The AI provider that generated this response
    pub provider: AiProvider,
    /// Main analysis text
    pub analysis: String,
    /// Structured suggestions (if applicable)
    pub suggestions: Vec<AiSuggestion>,
    /// Confidence score (0.0 - 1.0)
    pub confidence: Option<f32>,
    /// Tokens used in the request
    pub tokens_used: Option<u32>,
}

/// A single AI suggestion
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiSuggestion {
    /// Type of suggestion
    pub suggestion_type: SuggestionType,
    /// Title of the suggestion
    pub title: String,
    /// Detailed description
    pub description: String,
    /// Priority level
    pub priority: Priority,
    /// Whether this is a safe change
    pub is_safe: bool,
}

/// Type of AI suggestion
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionType {
    CreateChannel,
    ModifyChannel,
    DeleteChannel,
    CreateRole,
    ModifyRole,
    DeleteRole,
    ModifyPermissions,
    Reorganize,
    Other,
}

/// Priority level for suggestions
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Critical,
    High,
    Medium,
    Low,
}

impl AiAnalysisRequest {
    pub fn new(context: impl Into<String>, analysis_type: AnalysisType) -> Self {
        Self {
            context: context.into(),
            analysis_type,
            max_tokens: Some(1000),
            temperature: Some(0.7),
        }
    }

    pub fn with_max_tokens(mut self, tokens: u32) -> Self {
        self.max_tokens = Some(tokens);
        self
    }

    pub fn with_temperature(mut self, temp: f32) -> Self {
        self.temperature = Some(temp);
        self
    }
}

impl AiSuggestion {
    pub fn new(
        suggestion_type: SuggestionType,
        title: impl Into<String>,
        description: impl Into<String>,
        priority: Priority,
        is_safe: bool,
    ) -> Self {
        Self {
            suggestion_type,
            title: title.into(),
            description: description.into(),
            priority,
            is_safe,
        }
    }
}
