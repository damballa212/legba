use serde_json::Value;
use std::time::Duration;
use tracing::warn;

use crate::core::errors::AppError;

/// Call Tavily Search API and return a short context string ready to inject
/// into an LLM prompt. Returns None if the key is missing or the call fails.
pub async fn tavily_search(api_key: &str, query: &str) -> Option<String> {
    search_at("https://api.tavily.com/search", api_key, query).await
}
async fn search_at(endpoint: &str, api_key: &str, query: &str) -> Option<String> {
    let payload = serde_json::json!({
        "api_key": api_key,
        "query": query,
        "search_depth": "basic",
        "max_results": 3,
        "include_answer": true,
    });

    let response = crate::core::transport::client()
        .post(endpoint)
        .timeout(Duration::from_secs(5))
        .header("Content-Type", "application/json")
        .json(&payload)
        .send()
        .await
        .inspect_err(|_| {
            warn!("Tavily request failed");
        })
        .ok()?;

    if !response.status().is_success() {
        let status = response.status();
        warn!(status = %status, "Tavily error");
        return None;
    }

    let raw: Value = response
        .json()
        .await
        .map_err(|e| {
            warn!("Tavily JSON parse failed");
            AppError::Discord(e.to_string())
        })
        .ok()?;

    // Prefer Tavily's own summarized answer, fall back to top snippets
    if let Some(answer) = raw["answer"].as_str().filter(|s| !s.is_empty()) {
        return Some(answer.to_owned());
    }

    let empty = vec![];
    let snippets: Vec<&str> = raw["results"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .take(3)
        .filter_map(|r| r["content"].as_str())
        .collect();

    if snippets.is_empty() {
        None
    } else {
        Some(snippets.join("\n\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};
    #[tokio::test]
    async fn unavailable_search_yields_no_context() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(503))
            .expect(1)
            .mount(&mock)
            .await;
        assert!(
            search_at(&mock.uri(), "fixture", "question")
                .await
                .is_none()
        );
    }
}
