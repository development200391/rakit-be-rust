use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Serialize;

type BoxCheckFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;

/// Satu pemeriksaan kesiapan dependensi (misal PostgreSQL, Redis, atau MinIO/S3).
pub struct HealthCheck {
    pub name: String,
    checker: Arc<dyn Fn() -> BoxCheckFuture + Send + Sync>,
}

impl HealthCheck {
    pub fn new<F, Fut>(name: impl Into<String>, f: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        Self {
            name: name.into(),
            checker: Arc::new(move || Box::pin(f())),
        }
    }

    pub async fn run(&self) -> Result<(), String> {
        (self.checker)().await
    }
}

/// Kumpulan readiness checks yang dijalankan saat endpoint `/ready` dipanggil.
#[derive(Clone, Default)]
pub struct ReadinessRegistry {
    checks: Arc<Vec<HealthCheck>>,
}

impl ReadinessRegistry {
    pub fn new(checks: Vec<HealthCheck>) -> Self {
        Self {
            checks: Arc::new(checks),
        }
    }
}

#[derive(Serialize)]
struct LivenessBody {
    status: &'static str,
}

#[derive(Serialize)]
struct ReadinessBody {
    status: &'static str,
    checks: BTreeMap<String, CheckStatus>,
}

#[derive(Serialize)]
struct CheckStatus {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Membuat router siap pakai dengan endpoint `GET /health` (liveness) dan `GET /ready` (readiness).
pub fn health_router(registry: ReadinessRegistry) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/ready", get(ready_handler))
        .with_state(registry)
}

async fn health_handler() -> impl IntoResponse {
    (StatusCode::OK, Json(LivenessBody { status: "ok" }))
}

async fn ready_handler(State(registry): State<ReadinessRegistry>) -> Response {
    let mut all_ok = true;
    let mut results = BTreeMap::new();

    for check in registry.checks.iter() {
        match check.run().await {
            Ok(()) => {
                results.insert(
                    check.name.clone(),
                    CheckStatus {
                        ok: true,
                        error: None,
                    },
                );
            }
            Err(err) => {
                all_ok = false;
                tracing::warn!(dependency = %check.name, error = %err, "Readiness check gagal");
                results.insert(
                    check.name.clone(),
                    CheckStatus {
                        ok: false,
                        error: Some(err),
                    },
                );
            }
        }
    }

    let status = if all_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    (
        status,
        Json(ReadinessBody {
            status: if all_ok { "ready" } else { "degraded" },
            checks: results,
        }),
    )
        .into_response()
}
