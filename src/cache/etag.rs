use axum::{
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};

/// Menghasilkan strong ETag dari counter versi katalog (misal `"v42"`).
pub fn format_strong_etag(version: i64) -> String {
    format!("\"v{version}\"")
}

/// Menghasilkan weak ETag dari counter versi katalog (misal `W/"v42"`).
pub fn format_weak_etag(version: i64) -> String {
    format!("W/\"v{version}\"")
}

/// Memeriksa apakah header `If-None-Match` dari browser/React cocok dengan `current_etag`
/// (mendukung list comma-separated, wildcard `*`, maupun perbandingan weak/strong).
pub fn matches_if_none_match(headers: &HeaderMap, current_etag: &str) -> bool {
    let Some(raw) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) else {
        return false;
    };

    let target = normalize_etag(current_etag);
    raw.split(',').map(str::trim).any(|candidate| {
        candidate == "*" || normalize_etag(candidate) == target
    })
}

/// Membangun respons `304 Not Modified` lengkap dengan header `ETag`.
pub fn not_modified_response(etag: &str) -> Response {
    let mut resp = StatusCode::NOT_MODIFIED.into_response();
    if let Ok(val) = HeaderValue::from_str(etag) {
        resp.headers_mut().insert(header::ETAG, val);
    }
    resp
}

fn normalize_etag(etag: &str) -> &str {
    let trimmed = etag.trim();
    trimmed.strip_prefix("W/").unwrap_or(trimmed)
}
