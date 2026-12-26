//! Shared connection pool for requests with per-request authentication.
//! Discord uses its own client with a fixed Authorization header.
use reqwest::{Client, redirect::Policy};
use std::{sync::LazyLock, time::Duration};

pub fn client() -> &'static Client {
    static HTTP: LazyLock<Client> = LazyLock::new(|| {
        Client::builder()
            .retry(reqwest::retry::never())
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(15))
            .pool_idle_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(8)
            .build()
            .expect("HTTP client initialization failed")
    });
    &HTTP
}

use crate::core::errors::{AppError, AppResult};

pub const PROVIDER_RESPONSE_BYTES: usize = 512 * 1024;

/// Bound both declared and streamed bytes before JSON parsing or decoding.
pub async fn read_bounded(mut res: reqwest::Response, limit: usize) -> AppResult<Vec<u8>> {
    let invalid = || AppError::Discord("Invalid or oversized upstream response".into());
    if !res.status().is_success() || res.content_length().is_some_and(|n| n > limit as u64) {
        return Err(invalid());
    }
    let mut result = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.without_url())? {
        if chunk.len() > limit - result.len() {
            return Err(invalid());
        }
        result.extend_from_slice(&chunk);
    }
    if result.is_empty() {
        return Err(invalid());
    }
    Ok(result)
}

pub async fn provider_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> AppResult<T> {
    let bytes = read_bounded(response, PROVIDER_RESPONSE_BYTES).await?;
    serde_json::from_slice(&bytes).map_err(|_| AppError::Discord("Invalid provider JSON".into()))
}
