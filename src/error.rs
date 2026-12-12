//! Einheitliche API-Fehler (JSON `{ "error": "…" }`).

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    BadRequest(String),
    #[error("Du bist nicht mehr angemeldet. Bitte melde dich neu an.")]
    Unauthorized,
    #[error("Dafür fehlen dir die Rechte.")]
    Forbidden,
    #[error("Das gibt es nicht mehr – vielleicht wurde es gelöscht. Lade die Seite neu.")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("Zu viele Versuche. Warte kurz und versuche es dann noch einmal.")]
    TooManyRequests,
    #[error("Da ist etwas schiefgelaufen. Bitte versuche es noch einmal – wenn es wieder passiert, sag dem Administrator Bescheid.")]
    Internal(#[from] anyhow::Error),
}

pub type ApiResult<T> = Result<T, ApiError>;

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db) = &e {
            if db.is_unique_violation() {
                return ApiError::Conflict("Das gibt es schon – bitte wähle einen anderen Namen.".into());
            }
        }
        if matches!(e, sqlx::Error::RowNotFound) {
            return ApiError::NotFound;
        }
        ApiError::Internal(e.into())
    }
}

pub fn bad(msg: impl Into<String>) -> ApiError {
    ApiError::BadRequest(msg.into())
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self {
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::Unauthorized => StatusCode::UNAUTHORIZED,
            ApiError::Forbidden => StatusCode::FORBIDDEN,
            ApiError::NotFound => StatusCode::NOT_FOUND,
            ApiError::Conflict(_) => StatusCode::CONFLICT,
            ApiError::TooManyRequests => StatusCode::TOO_MANY_REQUESTS,
            ApiError::Internal(e) => {
                tracing::error!("interner Fehler: {e:#}");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        (status, Json(json!({ "error": self.to_string() }))).into_response()
    }
}
