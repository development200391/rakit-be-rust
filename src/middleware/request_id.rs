use axum::{
    extract::{FromRequestParts, Request},
    http::{header::HeaderName, request::Parts, HeaderValue},
    middleware::Next,
    response::Response,
};
use tracing::Instrument;
use uuid::Uuid;

use crate::error::AppError;

pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// ID unik per request (diteruskan dari header `X-Request-Id` atau dibuat baru `req_<uuidv7>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestId(pub String);

impl RequestId {
    pub fn generate() -> Self {
        Self(format!("req_{}", Uuid::now_v7()))
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<S> FromRequestParts<S> for RequestId
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if let Some(existing) = parts.extensions.get::<RequestId>() {
            return Ok(existing.clone());
        }
        Ok(RequestId::generate())
    }
}

/// Middleware Axum untuk menyisipkan `X-Request-Id` ke:
/// 1. Request extensions (agar dapat diekstrak sebagai `RequestId` di handler),
/// 2. Tracing span (agar seluruh log selama request membawa `request_id`),
/// 3. Response header `X-Request-Id`.
pub async fn request_id_middleware(mut req: Request, next: Next) -> Response {
    let header_name = HeaderName::from_static(REQUEST_ID_HEADER);

    let req_id = req
        .headers()
        .get(&header_name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128 && s.is_ascii())
        .map(|s| RequestId(s.to_string()))
        .unwrap_or_else(RequestId::generate);

    req.extensions_mut().insert(req_id.clone());

    let span = tracing::info_span!(
        "http_request",
        request_id = %req_id.as_str(),
        method = %req.method(),
        uri = %req.uri().path(),
    );

    let mut response = next.run(req).instrument(span).await;
    if let Ok(val) = HeaderValue::from_str(req_id.as_str()) {
        response.headers_mut().insert(header_name, val);
    }
    response
}
