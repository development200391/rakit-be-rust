use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::{header, HeaderValue, StatusCode},
    middleware::Next,
    response::Response,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use redis::{aio::ConnectionManager, AsyncCommands};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::AppError;

pub const IDEMPOTENCY_KEY_HEADER: &str = "idempotency-key";
pub const IDEMPOTENCY_REPLAYED_HEADER: &str = "x-idempotency-replayed";

/// Konfigurasi `IdempotencyLayer` berbasis Redis.
#[derive(Debug, Clone)]
pub struct IdempotencyConfig {
    pub key_prefix: String,
    /// TTL lock saat request sedang diproses (mencegah klik ganda paralel 50ms).
    pub in_progress_ttl_secs: u64,
    /// TTL penyimpanan hasil respons untuk replay (default 24 jam).
    pub completed_ttl_secs: u64,
    /// Batas ukuran body yang di-buffer untuk hash & replay (default 2 MiB).
    pub max_body_bytes: usize,
    /// Jika `true`, request tanpa header `Idempotency-Key` ditolak dengan `400 BAD_REQUEST`.
    pub require_header: bool,
}

impl Default for IdempotencyConfig {
    fn default() -> Self {
        Self {
            key_prefix: "rakit:idem".to_string(),
            in_progress_ttl_secs: 30,
            completed_ttl_secs: 86_400,
            max_body_bytes: 2 * 1024 * 1024,
            require_header: true,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum IdempotencyRecord {
    InProgress {
        request_hash: String,
    },
    Completed {
        request_hash: String,
        status: u16,
        content_type: Option<String>,
        body_b64: String,
    },
}

/// Middleware Idempotency-Key penuh berbasis Redis:
/// 1. **In-Progress Lock (`SET NX EX`):** klik ganda paralel saat request pertama belum selesai → `409 IDEMPOTENCY_IN_PROGRESS`.
/// 2. **Request Body Hash Check:** pemakaian ulang key dengan body berbeda → `422 IDEMPOTENCY_KEY_REUSED`.
/// 3. **Deterministic Replay:** request ulang yang valid mengembalikan respons tersimpan tanpa memproses ulang DB.
/// 4. **Safe Retry on 5xx:** jika handler gagal dengan status `>= 500`, lock dihapus otomatis agar klien dapat retry.
pub async fn idempotency_middleware(
    mut conn: ConnectionManager,
    config: IdempotencyConfig,
    req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let raw_key = req
        .headers()
        .get(IDEMPOTENCY_KEY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let Some(idem_key) = raw_key else {
        if config.require_header {
            return Err(AppError::BadRequest(
                "Header 'Idempotency-Key' wajib disertakan pada permintaan ini.".into(),
            ));
        }
        return Ok(next.run(req).await);
    };

    if idem_key.len() > 128 || !idem_key.is_ascii() {
        return Err(AppError::BadRequest(
            "Header 'Idempotency-Key' harus ASCII maksimal 128 karakter.".into(),
        ));
    }

    let (parts, body) = req.into_parts();
    let req_bytes = to_bytes(body, config.max_body_bytes)
        .await
        .map_err(|_| AppError::BadRequest("Ukuran body melebihi batas maksimal".into()))?;

    let request_hash = compute_request_hash(parts.method.as_str(), parts.uri.path(), &req_bytes);
    let redis_key = format!(
        "{}:{}:{}:{}",
        config.key_prefix,
        parts.method.as_str(),
        parts.uri.path(),
        idem_key
    );

    let in_progress_json = serde_json::to_string(&IdempotencyRecord::InProgress {
        request_hash: request_hash.clone(),
    })
    .map_err(|e| AppError::Internal(format!("Gagal serialisasi lock idempotency: {e}")))?;

    // Acquire lock atomik via SET key val NX EX ttl
    let acquired: Option<String> = redis::cmd("SET")
        .arg(&redis_key)
        .arg(&in_progress_json)
        .arg("NX")
        .arg("EX")
        .arg(config.in_progress_ttl_secs)
        .query_async(&mut conn)
        .await?;

    if acquired.is_none() {
        // Key sudah ada di Redis: cek apakah in_progress, key reused, atau completed replay
        let existing_raw: Option<String> = conn.get(&redis_key).await?;
        let Some(existing_json) = existing_raw else {
            return Err(AppError::IdempotencyInProgress);
        };

        let record: IdempotencyRecord = serde_json::from_str(&existing_json).map_err(|e| {
            AppError::Internal(format!("Record idempotency rusak di Redis: {e}"))
        })?;

        return match record {
            IdempotencyRecord::InProgress {
                request_hash: stored_hash,
            } => {
                if stored_hash != request_hash {
                    Err(AppError::IdempotencyKeyReused)
                } else {
                    Err(AppError::IdempotencyInProgress)
                }
            }
            IdempotencyRecord::Completed {
                request_hash: stored_hash,
                status,
                content_type,
                body_b64,
            } => {
                if stored_hash != request_hash {
                    return Err(AppError::IdempotencyKeyReused);
                }

                let cached_body = B64
                    .decode(body_b64)
                    .map_err(|_| AppError::Internal("Body replay idempotency rusak".into()))?;

                let status_code =
                    StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                let mut builder = Response::builder()
                    .status(status_code)
                    .header(IDEMPOTENCY_REPLAYED_HEADER, "true");

                if let Some(ct) = content_type {
                    builder = builder.header(header::CONTENT_TYPE, ct);
                }

                builder
                    .body(Body::from(cached_body))
                    .map_err(|e| AppError::Internal(format!("Gagal membangun replay response: {e}")))
            }
        };
    }

    // Rekonstruksi request untuk diteruskan ke handler
    let rebuilt_req = Request::from_parts(parts, Body::from(req_bytes));
    let response = next.run(rebuilt_req).await;

    let status = response.status();
    if status.is_server_error() {
        // Gagal 5xx -> hapus lock agar klien boleh mencoba ulang secara aman
        let _: Result<(), _> = conn.del(&redis_key).await;
        return Ok(response);
    }

    let (resp_parts, resp_body) = response.into_parts();
    let resp_bytes = to_bytes(resp_body, config.max_body_bytes)
        .await
        .map_err(|_| AppError::Internal("Gagal membaca body response untuk cache idempotency".into()))?;

    let content_type = resp_parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let completed_json = serde_json::to_string(&IdempotencyRecord::Completed {
        request_hash,
        status: status.as_u16(),
        content_type,
        body_b64: B64.encode(&resp_bytes),
    })
    .map_err(|e| AppError::Internal(format!("Gagal serialisasi hasil idempotency: {e}")))?;

    let _: () = conn
        .set_ex(&redis_key, completed_json, config.completed_ttl_secs)
        .await?;

    let mut final_resp = Response::from_parts(resp_parts, Body::from(resp_bytes));
    final_resp
        .headers_mut()
        .insert(IDEMPOTENCY_REPLAYED_HEADER, HeaderValue::from_static("false"));
    Ok(final_resp)
}

fn compute_request_hash(method: &str, path: &str, body: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(method.as_bytes());
    hasher.update(b":");
    hasher.update(path.as_bytes());
    hasher.update(b":");
    hasher.update(body);
    hex::encode(hasher.finalize())
}
