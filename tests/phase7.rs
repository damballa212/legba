#![cfg(feature = "discord-admin")]

use legba::core::ai::{AiAnalysisRequest, AnalysisType, OpenAiClient, Priority, SuggestionType};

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

async fn analyze_response(
    body: String,
) -> Result<legba::core::ai::AiAnalysisResponse, legba::core::errors::AppError> {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
    let server = MockServer::start().await;
    Mock::given(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .expect(1)
        .mount(&server)
        .await;
    OpenAiClient::new("fixture")
        .with_base_url(server.uri())
        .analyze(&AiAnalysisRequest::new("test", AnalysisType::AuditAnalysis))
        .await
}

#[tokio::test]
async fn free_text_never_invents_suggestions_confidence_or_usage() {
    let result = analyze_response(
        r#"{"choices":[{"message":{"content":"Do not create a category"}}]}"#.into(),
    )
    .await
    .unwrap();
    assert_eq!(result.analysis, "Do not create a category");
    assert!(result.suggestions.is_empty());
    assert_eq!(result.confidence, None);
    assert_eq!(result.tokens_used, None);
}

#[tokio::test]
async fn analysis_rejects_empty_or_oversized_data() {
    for body in [
        r#"{"choices":[]}"#.into(),
        serde_json::json!({"choices":[{"message":{"content":"a".repeat(512*1024)}}]}).to_string(),
    ] {
        assert!(analyze_response(body).await.is_err());
    }
}
