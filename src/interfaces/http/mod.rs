#[cfg(feature = "discord-admin")]
pub mod agent;
#[cfg(feature = "discord-admin")]
pub mod ai;
#[cfg(feature = "discord-admin")]
pub mod audit;
pub mod chat;
#[cfg(feature = "discord-admin")]
pub mod guilds;
pub mod health;
#[cfg(feature = "discord-admin")]
pub mod plans;
pub mod transcribe;
pub mod transcribe_live;
pub mod translate;

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::core::errors::AppError;

/// Keep the audit endpoint's existing validation status and JSON error code.
pub struct AppErrorResponse<const AUDIT: bool = false>(pub AppError);

impl<const AUDIT: bool> From<AppError> for AppErrorResponse<AUDIT> {
    fn from(error: AppError) -> Self {
        Self(error)
    }
}

impl From<reqwest::Error> for AppErrorResponse {
    fn from(error: reqwest::Error) -> Self {
        Self(AppError::HttpClient(error))
    }
}

impl From<serde_json::Error> for AppErrorResponse {
    fn from(error: serde_json::Error) -> Self {
        Self(AppError::Json(error))
    }
}

impl<const AUDIT: bool> IntoResponse for AppErrorResponse<AUDIT> {
    fn into_response(self) -> Response {
        let invalid = if AUDIT {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::UNPROCESSABLE_ENTITY
        };
        let internal = StatusCode::INTERNAL_SERVER_ERROR;
        let (status, code, message) = match self.0 {
            AppError::Config(_) => (internal, "config", "Service configuration error."),
            AppError::Database(_) => (internal, "database", "Database operation failed."),
            AppError::Migration(_) => (internal, "migration", "Database migration failed."),
            AppError::Io(_) => (internal, "io", "Input or output operation failed."),
            AppError::Json(_) => (
                internal,
                if AUDIT { "json" } else { "json_error" },
                "JSON processing failed.",
            ),
            AppError::HttpClient(_) => (
                StatusCode::BAD_GATEWAY,
                "http_client",
                "Upstream request failed.",
            ),
            AppError::Discord(_) => (
                StatusCode::BAD_GATEWAY,
                "discord_api",
                "External service request failed.",
            ),
            AppError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found", "Resource not found."),
            AppError::Validation(_) => (invalid, "validation", "Invalid request."),
            AppError::Unauthorized(_) => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Authentication failed.",
            ),
            AppError::PlanNotConfirmed(_) => (
                invalid,
                "plan_not_confirmed",
                "Confirm the plan before applying it.",
            ),
            AppError::PlanNotFound(_) => {
                (StatusCode::NOT_FOUND, "plan_not_found", "Plan not found.")
            }
        };

        tracing::error!(
            error_type = code,
            status = status.as_u16(),
            "request failed"
        );
        (status, Json(json!({"error": code, "message": message}))).into_response()
    }
}

/// Limit the cost of untrusted operator text separately from the JSON body cap.
fn validate_text_length(text: &str) -> Result<(), AppErrorResponse> {
    if text.len() > 16 * 1024 {
        return Err(AppError::Validation("Text exceeds 16 KiB".into()).into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    #[tokio::test]
    async fn error_responses_exclude_sentinel_and_preserve_status() {
        let sentinel = "https://example.invalid/private?input=SENTINEL";
        let invalid = || AppError::Validation(sentinel.into());
        for (response, status, code, message) in [
            (
                AppErrorResponse::<false>(invalid()).into_response(),
                422,
                "validation",
                "Invalid request.",
            ),
            (
                AppErrorResponse::<true>::from(invalid()).into_response(),
                400,
                "validation",
                "Invalid request.",
            ),
            (
                AppErrorResponse::<false>(AppError::Discord(sentinel.into())).into_response(),
                502,
                "discord_api",
                "External service request failed.",
            ),
            (
                AppErrorResponse::<false>(AppError::Config(sentinel.into())).into_response(),
                500,
                "config",
                "Service configuration error.",
            ),
            (
                AppErrorResponse::<false>(AppError::PlanNotFound(uuid::Uuid::nil()))
                    .into_response(),
                404,
                "plan_not_found",
                "Plan not found.",
            ),
        ] {
            assert_eq!(response.status().as_u16(), status);
            let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body, json!({"error": code, "message": message}));
        }
    }
}
