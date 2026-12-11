use std::collections::BTreeMap;

use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use serde_json::{json, Value};
use thiserror::Error;

use crate::response::ResponseMeta;

/// Struktur payload error standar `Rakit Protocol v1`.
#[derive(Debug, Clone, Serialize)]
pub struct ErrorBody {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

/// Envelope respons error standar `Rakit Protocol v1`.
#[derive(Debug, Clone, Serialize)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
    pub meta: ResponseMeta,
}

/// Enum error terpusat untuk seluruh layanan berbasis `rakit_be_rust`.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("{0}")]
    BadRequest(String),

    #[error("{0}")]
    Unauthorized(String),

    #[error("{0}")]
    Forbidden(String),

    #[error("{0}")]
    NotFound(String),

    #[error("Data telah diperbarui pengguna lain. Silakan muat ulang.")]
    VersionConflict {
        expected: Option<i64>,
        received: i64,
    },

    #[error("Permintaan dengan Idempotency-Key ini sedang diproses.")]
    IdempotencyInProgress,

    #[error("Idempotency-Key sudah digunakan dengan payload berbeda.")]
    IdempotencyKeyReused,

    #[error("Input tidak valid.")]
    ValidationError(BTreeMap<String, Vec<String>>),

    #[error("{0}")]
    QuotaExceeded(String),

    #[error("Terlalu banyak permintaan. Coba lagi beberapa saat.")]
    RateLimited { retry_after_secs: Option<u64> },

    #[error("{0}")]
    ServiceUnavailable(String),

    #[error("Terjadi kesalahan internal pada server.")]
    Internal(String),
}

impl AppError {
    /// Membuat `ValidationError` dari satu field secara cepat.
    pub fn validation_field(field: impl Into<String>, message: impl Into<String>) -> Self {
        let mut map = BTreeMap::new();
        map.insert(field.into(), vec![message.into()]);
        Self::ValidationError(map)
    }

    pub fn status_code(&self) -> StatusCode {
        match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            Self::Forbidden(_) | Self::QuotaExceeded(_) => StatusCode::FORBIDDEN,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::VersionConflict { .. } | Self::IdempotencyInProgress => StatusCode::CONFLICT,
            Self::IdempotencyKeyReused | Self::ValidationError(_) => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            Self::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
            Self::ServiceUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn error_code(&self) -> &'static str {
        match self {
            Self::BadRequest(_) => "BAD_REQUEST",
            Self::Unauthorized(_) => "UNAUTHORIZED",
            Self::Forbidden(_) => "FORBIDDEN",
            Self::NotFound(_) => "NOT_FOUND",
            Self::VersionConflict { .. } => "VERSION_CONFLICT",
            Self::IdempotencyInProgress => "IDEMPOTENCY_IN_PROGRESS",
            Self::IdempotencyKeyReused => "IDEMPOTENCY_KEY_REUSED",
            Self::ValidationError(_) => "VALIDATION_ERROR",
            Self::QuotaExceeded(_) => "QUOTA_EXCEEDED",
            Self::RateLimited { .. } => "RATE_LIMITED",
            Self::ServiceUnavailable(_) => "SERVICE_UNAVAILABLE",
            Self::Internal(_) => "INTERNAL_ERROR",
        }
    }

    /// Membangun JSON envelope sesuai `Rakit Protocol v1` (tidak membocorkan detail error internal ke client).
    pub fn to_envelope(&self, request_id: Option<String>) -> ErrorEnvelope {
        let (message, details) = match self {
            Self::VersionConflict { expected, received } => (
                self.to_string(),
                Some(json!({
                    "expected_version": expected,
                    "received_version": received
                })),
            ),
            Self::ValidationError(fields) => {
                // Format ramah untuk React Hook Form: satu pesan ringkas per field + array lengkap
                let first_messages: BTreeMap<&String, &str> = fields
                    .iter()
                    .filter_map(|(k, v)| v.first().map(|m| (k, m.as_str())))
                    .collect();
                (
                    self.to_string(),
                    Some(json!({
                        "fields": first_messages,
                        "field_messages": fields
                    })),
                )
            }
            Self::Internal(raw) => {
                tracing::error!(internal_error = %raw, "Internal server error");
                (self.to_string(), None)
            }
            _ => (self.to_string(), None),
        };

        ErrorEnvelope {
            error: ErrorBody {
                code: self.error_code(),
                message,
                details,
            },
            meta: ResponseMeta { request_id },
        }
    }

    /// Mengonversi error menjadi HTTP response dengan `request_id` eksplisit.
    pub fn into_response_with_request_id(self, request_id: Option<String>) -> Response {
        let status = self.status_code();
        let retry_after = match &self {
            Self::RateLimited { retry_after_secs } => *retry_after_secs,
            _ => None,
        };
        let envelope = self.to_envelope(request_id);
        let mut resp = (status, Json(envelope)).into_response();

        if let Some(secs) = retry_after {
            if let Ok(val) = HeaderValue::from_str(&secs.to_string()) {
                resp.headers_mut().insert(header::RETRY_AFTER, val);
            }
        }
        resp
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        self.into_response_with_request_id(None)
    }
}

impl From<validator::ValidationErrors> for AppError {
    fn from(errors: validator::ValidationErrors) -> Self {
        let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (field, field_errors) in errors.field_errors() {
            let messages = field_errors
                .iter()
                .map(|err| {
                    err.message
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_else(|| format!("Validasi gagal ({})", err.code))
                })
                .collect();
            map.insert(field.to_string(), messages);
        }
        Self::ValidationError(map)
    }
}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        match err {
            sqlx::Error::RowNotFound => Self::NotFound("Data tidak ditemukan".to_string()),
            other => Self::Internal(format!("Database error: {other}")),
        }
    }
}

impl From<redis::RedisError> for AppError {
    fn from(err: redis::RedisError) -> Self {
        Self::Internal(format!("Redis error: {err}"))
    }
}
