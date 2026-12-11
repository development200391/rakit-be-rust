use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;

use crate::middleware::request_id::RequestId;

/// Metadata standar di setiap respons `Rakit Protocol v1`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ResponseMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

/// Metadata paginasi standar (kompatibel langsung dengan `DataGrid` di `rakit-fe-react`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PaginationMeta {
    pub page: u64,
    pub limit: u64,
    pub total: u64,
    pub total_pages: u64,
    pub next_cursor: Option<String>,
}

impl PaginationMeta {
    pub fn new(page: u64, limit: u64, total: u64) -> Self {
        let safe_limit = limit.max(1);
        let total_pages = if total == 0 {
            0
        } else {
            total.div_ceil(safe_limit)
        };
        Self {
            page: page.max(1),
            limit: safe_limit,
            total,
            total_pages,
            next_cursor: None,
        }
    }

    pub fn with_next_cursor(mut self, next_cursor: Option<String>) -> Self {
        self.next_cursor = next_cursor;
        self
    }
}

/// Envelope respons objek tunggal (`{ "data": ..., "meta": { "request_id": ... } }`).
#[derive(Debug, Clone, Serialize)]
pub struct ApiResponse<T> {
    #[serde(skip)]
    status: StatusCode,
    pub data: T,
    pub meta: ResponseMeta,
}

impl<T> ApiResponse<T> {
    pub fn ok(data: T) -> Self {
        Self {
            status: StatusCode::OK,
            data,
            meta: ResponseMeta::default(),
        }
    }

    pub fn created(data: T) -> Self {
        Self {
            status: StatusCode::CREATED,
            data,
            meta: ResponseMeta::default(),
        }
    }

    pub fn with_status(mut self, status: StatusCode) -> Self {
        self.status = status;
        self
    }

    pub fn with_request_id(mut self, request_id: &RequestId) -> Self {
        self.meta.request_id = Some(request_id.as_str().to_string());
        self
    }
}

impl<T: Serialize> IntoResponse for ApiResponse<T> {
    fn into_response(self) -> Response {
        (self.status, Json(self)).into_response()
    }
}

/// Envelope respons list terpaginasi (`{ "data": [...], "pagination": {...}, "meta": {...} }`).
#[derive(Debug, Clone, Serialize)]
pub struct PaginatedResponse<T> {
    pub data: Vec<T>,
    pub pagination: PaginationMeta,
    pub meta: ResponseMeta,
}

impl<T> PaginatedResponse<T> {
    pub fn new(data: Vec<T>, page: u64, limit: u64, total: u64) -> Self {
        Self {
            data,
            pagination: PaginationMeta::new(page, limit, total),
            meta: ResponseMeta::default(),
        }
    }

    pub fn with_next_cursor(mut self, next_cursor: Option<String>) -> Self {
        self.pagination.next_cursor = next_cursor;
        self
    }

    pub fn with_request_id(mut self, request_id: &RequestId) -> Self {
        self.meta.request_id = Some(request_id.as_str().to_string());
        self
    }
}

impl<T: Serialize> IntoResponse for PaginatedResponse<T> {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}
