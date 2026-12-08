use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;

use super::state::MAX_CONCURRENT_JOBS;

#[derive(Serialize)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
}

#[derive(Debug, Serialize, Clone)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Vec<FieldError>>,
}

#[derive(Debug, Serialize, Clone)]
pub struct FieldError {
    pub field: String,
    pub message: String,
    pub code: String,
}

#[derive(Debug)]
pub struct ApiError {
    pub(super) status: StatusCode,
    pub(super) body: ErrorBody,
}

impl ApiError {
    pub(super) fn bad_request(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            body: ErrorBody {
                code: code.into(),
                message: message.into(),
                details: None,
            },
        }
    }

    pub(super) fn validation(
        code: impl Into<String>,
        message: impl Into<String>,
        details: Option<Vec<FieldError>>,
    ) -> Self {
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            body: ErrorBody {
                code: code.into(),
                message: message.into(),
                details,
            },
        }
    }

    pub(super) fn busy() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            body: ErrorBody {
                code: "server_busy".into(),
                message: format!(
                    "Too many concurrent optimizations (max {MAX_CONCURRENT_JOBS}). Retry shortly."
                ),
                details: None,
            },
        }
    }

    fn is_busy(&self) -> bool {
        self.body.code == "server_busy"
    }

    pub(super) fn internal(message: impl std::fmt::Display) -> Self {
        tracing::error!("internal error: {message}");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            body: ErrorBody {
                code: "internal_error".into(),
                message: "An unexpected error occurred".into(),
                details: None,
            },
        }
    }

    pub(super) fn from_opt_error(e: optica_core::OpticaError) -> Self {
        use optica_core::OpticaError;
        match &e {
            OpticaError::UnsupportedFormat(msg) => Self::validation(
                "unsupported_format",
                msg.clone(),
                Some(vec![FieldError {
                    field: "file".into(),
                    message: msg.clone(),
                    code: "unsupported_format".into(),
                }]),
            ),
            OpticaError::Decode(msg) => Self::validation(
                "decode_failed",
                msg.clone(),
                Some(vec![FieldError {
                    field: "file".into(),
                    message: msg.clone(),
                    code: "decode_failed".into(),
                }]),
            ),
            OpticaError::Config(msg) => Self::bad_request("config_error", msg.clone()),
            OpticaError::Skipped(msg) => Self::bad_request("skipped", msg.clone()),
            OpticaError::Encode(_) | OpticaError::Io(_) | OpticaError::Other(_) => {
                tracing::error!("optimization failed: {e}");
                Self::internal("Optimization failed")
            }
            OpticaError::FileNotFound(p) => {
                Self::bad_request("file_not_found", format!("File not found: {}", p.display()))
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut res = (
            self.status,
            Json(ErrorEnvelope {
                error: self.body.clone(),
            }),
        )
            .into_response();
        if self.is_busy() {
            res.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from_static("2"),
            );
        }
        res
    }
}
