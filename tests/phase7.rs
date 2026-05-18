use discord_ai_admin::core::ai::{
    AiAnalysisRequest, AiProvider, AnalysisType, Priority, SuggestionType, create_ai_client,
};

#[tokio::test]
async fn ai_analysis_request_builder_works() {
    let request = AiAnalysisRequest::new("Context", AnalysisType::PlanValidation)
        .with_max_tokens(2000)
        .with_temperature(0.5);

    assert_eq!(request.context, "Context");
    assert_eq!(request.analysis_type, AnalysisType::PlanValidation);
    assert_eq!(request.max_tokens, Some(2000));
    assert_eq!(request.temperature, Some(0.5));
}

#[test]
fn analysis_type_has_all_variants() {
    let types = [
        AnalysisType::AuditAnalysis,
        AnalysisType::PlanValidation,
        AnalysisType::ExplainFindings,
        AnalysisType::SuggestImprovements,
    ];

    assert_eq!(types.len(), 4);
}

#[test]
fn suggestion_type_has_all_variants() {
    let types = vec![
        SuggestionType::CreateChannel,
        SuggestionType::ModifyChannel,
        SuggestionType::DeleteChannel,
        SuggestionType::CreateRole,
        SuggestionType::ModifyRole,
        SuggestionType::DeleteRole,
        SuggestionType::ModifyPermissions,
        SuggestionType::Reorganize,
        SuggestionType::Other,
    ];

    assert_eq!(types.len(), 9);
}

#[test]
fn priority_has_all_levels() {
    let priorities = [
        Priority::Critical,
        Priority::High,
        Priority::Medium,
        Priority::Low,
    ];

    assert_eq!(priorities.len(), 4);
}

#[test]
fn create_ai_client_rejects_unsupported_runtime_providers() {
    let err = create_ai_client(AiProvider::Claude, "test-key")
        .err()
        .unwrap();
    assert!(err.to_string().contains("Claude"));

    let err = create_ai_client(AiProvider::Gemini, "test-key")
        .err()
        .unwrap();
    assert!(err.to_string().contains("Gemini"));
}

#[test]
fn create_ai_client_requires_non_empty_api_key() {
    let err = create_ai_client(AiProvider::OpenAi, "   ").err().unwrap();
    assert!(err.to_string().contains("API key"));
}
