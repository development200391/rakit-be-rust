use std::convert::Infallible;
use std::time::Duration;

use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::StreamExt;
use redis::{aio::ConnectionManager, AsyncCommands};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::error::AppError;

/// Amplop event real-time standar yang dikirim via Redis Pub/Sub dan diteruskan ke SSE.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealtimeEvent {
    pub event: String,
    pub data: Value,
}

/// Hub real-time berbasis **Redis Pub/Sub → Axum SSE**, siap *scale* ke banyak instance API.
#[derive(Clone)]
pub struct PubSubHub {
    redis_url: String,
    pub_conn: ConnectionManager,
    keep_alive_secs: u64,
}

impl PubSubHub {
    pub fn new(redis_url: impl Into<String>, pub_conn: ConnectionManager) -> Self {
        Self {
            redis_url: redis_url.into(),
            pub_conn,
            keep_alive_secs: 15,
        }
    }

    pub fn with_keep_alive_secs(mut self, secs: u64) -> Self {
        self.keep_alive_secs = secs.max(5);
        self
    }

    /// Menerbitkan event JSON ke channel Redis Pub/Sub (misal `mejaq:{tenant_id}:events`).
    pub async fn publish<T: Serialize>(
        &self,
        channel: &str,
        event_name: impl Into<String>,
        payload: &T,
    ) -> Result<u64, AppError> {
        let data = serde_json::to_value(payload)
            .map_err(|e| AppError::Internal(format!("Gagal serialisasi data event SSE: {e}")))?;
        let envelope = RealtimeEvent {
            event: event_name.into(),
            data,
        };
        let raw = serde_json::to_string(&envelope)
            .map_err(|e| AppError::Internal(format!("Gagal encode amplop event SSE: {e}")))?;

        let mut conn = self.pub_conn.clone();
        let receivers: u64 = conn.publish(channel, raw).await?;
        Ok(receivers)
    }

    /// Membuka subscriber channel Redis Pub/Sub sebagai `ReceiverStream<RealtimeEvent>`.
    /// Koneksi Pub/Sub otomatis ditutup saat stream di-drop (klien putus).
    pub async fn subscribe_stream(
        &self,
        channel: impl Into<String>,
    ) -> Result<ReceiverStream<RealtimeEvent>, AppError> {
        let channel = channel.into();
        let client = redis::Client::open(self.redis_url.as_str())
            .map_err(|e| AppError::Internal(format!("URL Redis Pub/Sub tidak valid: {e}")))?;
        let mut pubsub = client
            .get_async_pubsub()
            .await
            .map_err(|e| AppError::Internal(format!("Gagal membuka koneksi Redis Pub/Sub: {e}")))?;

        pubsub
            .subscribe(&channel)
            .await
            .map_err(|e| AppError::Internal(format!("Gagal subscribe channel '{channel}': {e}")))?;

        let (tx, rx) = mpsc::channel::<RealtimeEvent>(64);

        tokio::spawn(async move {
            let mut stream = pubsub.into_on_message();
            while let Some(msg) = stream.next().await {
                if let Ok(raw) = msg.get_payload::<String>() {
                    if let Ok(evt) = serde_json::from_str::<RealtimeEvent>(&raw) {
                        if tx.send(evt).await.is_err() {
                            // Klien SSE sudah memutus koneksi -> akhiri task & tutup Pub/Sub
                            break;
                        }
                    }
                }
            }
        });

        Ok(ReceiverStream::new(rx))
    }

    /// Membuka stream Axum `Sse` siap dikembalikan langsung dari handler HTTP lengkap dengan keep-alive heartbeat.
    pub async fn subscribe_sse(
        &self,
        channel: impl Into<String>,
    ) -> Result<Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>>, AppError> {
        let rx_stream = self.subscribe_stream(channel).await?;
        let sse_stream = rx_stream.map(|evt| {
            let data_str = evt.data.to_string();
            Ok::<Event, Infallible>(Event::default().event(evt.event).data(data_str))
        });

        Ok(Sse::new(sse_stream).keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(self.keep_alive_secs))
                .text("ping"),
        ))
    }
}
