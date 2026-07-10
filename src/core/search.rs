use reqwest::Client;
use serde_json::Value;
use std::time::Duration;
use tracing::warn;

use crate::core::errors::AppError;

/// Call Tavily Search API and return a short context string ready to inject
/// into an LLM prompt. Returns None if the key is missing or the call fails.
pub async fn tavily_search(api_key: &str, query: &str) -> Option<String> {
    let payload = serde_json::json!({
        "api_key": api_key,
        "query": query,
        "search_depth": "basic",
        "max_results": 3,
        "include_answer": true,
    });

    let response = Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .ok()?
        .post("https://api.tavily.com/search")
        .header("Content-Type", "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            warn!(error = %e, "Tavily request failed");
            e
        })
        .ok()?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        warn!(status = %status, body = %body, "Tavily error");
        return None;
    }

    let raw: Value = response
        .json()
        .await
        .map_err(|e| {
            warn!(error = %e, "Tavily JSON parse failed");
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
