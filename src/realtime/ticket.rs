use redis::{aio::ConnectionManager, AsyncCommands};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::AppError;

pub const DEFAULT_SSE_TICKET_TTL_SECS: u64 = 30;

/// Payload tiket sekali pakai untuk membuka koneksi `EventSource` SSE secara aman
/// tanpa mengekspos JWT di query string URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseTicketPayload {
    pub user_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub role: String,
    pub channel: String,
}

/// Penyimpanan tiket SSE jangka pendek di Redis (`EX 30` + konsumsi atomik sekali pakai `GETDEL`).
#[derive(Clone)]
pub struct SseTicketStore {
    conn: ConnectionManager,
    key_prefix: String,
    ttl_secs: u64,
}

impl SseTicketStore {
    pub fn new(conn: ConnectionManager, key_prefix: impl Into<String>) -> Self {
        Self {
            conn,
            key_prefix: key_prefix.into(),
            ttl_secs: DEFAULT_SSE_TICKET_TTL_SECS,
        }
    }

    pub fn with_ttl_secs(mut self, ttl_secs: u64) -> Self {
        self.ttl_secs = ttl_secs.max(5);
        self
    }

    /// Menerbitkan tiket acak sekali pakai (format `sse_<uuidv7>`) berlaku selama `ttl_secs` detik.
    pub async fn issue(&self, payload: &SseTicketPayload) -> Result<String, AppError> {
        let ticket = format!("sse_{}", Uuid::now_v7());
        let redis_key = format!("{}:{}", self.key_prefix, ticket);
        let serialized = serde_json::to_string(payload)
            .map_err(|e| AppError::Internal(format!("Gagal serialisasi tiket SSE: {e}")))?;

        let mut conn = self.conn.clone();
        let _: () = conn.set_ex(&redis_key, serialized, self.ttl_secs).await?;
        Ok(ticket)
    }

    /// Mengonsumsi tiket secara atomik (`GETDEL`) — hanya valid tepat **1 kali**;
    /// pemakaian ulang atau tiket kedaluwarsa mengembalikan `401 UNAUTHORIZED`.
    pub async fn consume(&self, ticket: &str) -> Result<SseTicketPayload, AppError> {
        let trimmed = ticket.trim();
        if trimmed.is_empty() || trimmed.len() > 128 {
            return Err(AppError::Unauthorized("Tiket SSE tidak valid".into()));
        }

        let redis_key = format!("{}:{}", self.key_prefix, trimmed);
        let mut conn = self.conn.clone();
        let raw: Option<String> = redis::cmd("GETDEL")
            .arg(&redis_key)
            .query_async(&mut conn)
            .await?;

        let Some(json_str) = raw else {
            return Err(AppError::Unauthorized(
                "Tiket SSE tidak ditemukan, sudah digunakan, atau kedaluwarsa.".into(),
            ));
        };

        serde_json::from_str(&json_str)
            .map_err(|e| AppError::Internal(format!("Payload tiket SSE rusak di Redis: {e}")))
    }
}
