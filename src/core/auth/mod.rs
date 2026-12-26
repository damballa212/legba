#[cfg(feature = "discord-admin")]
pub mod discord;
use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, header::AUTHORIZATION},
    middleware::Next,
    response::Response,
};

use crate::{
    app::AppState,
    core::errors::{AppError, AppResult},
    interfaces::http::AppErrorResponse,
};

const X_API_KEY: &str = "x-api-key";

pub async fn require_admin_api_key(
    State(state): State<AppState>,
    request: Request<Body>,
    next: Next,
) -> Result<Response, AppErrorResponse> {
    let token = state
        .config
        .api_admin_token
        .as_ref()
        .ok_or_else(|| AppError::Unauthorized("API access disabled".to_owned()))?;
    verify_admin_headers(request.headers(), token.expose_secret())?;
    Ok(next.run(request).await)
}

pub fn verify_admin_headers(headers: &HeaderMap, expected_token: &str) -> AppResult<()> {
    if expected_token.trim().is_empty() {
        return Err(AppError::Unauthorized("API access disabled".to_owned()));
    }
    let bearer = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));

    let api_key = headers.get(X_API_KEY).and_then(|value| value.to_str().ok());

    let matches = bearer
        .map(|b| constant_time_eq(b, expected_token))
        .unwrap_or(false)
        || api_key
            .map(|k| constant_time_eq(k, expected_token))
            .unwrap_or(false);

    if matches {
        Ok(())
    } else {
        Err(AppError::Unauthorized(
            "missing or invalid admin API token".to_owned(),
        ))
    }
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq;
    let a = a.as_bytes();
    let b = b.as_bytes();
    a.len() == b.len() && a.ct_eq(b).into()
}
