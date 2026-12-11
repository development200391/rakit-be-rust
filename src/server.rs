use std::any::Any;
use std::net::SocketAddr;

use axum::{
    body::Body,
    extract::DefaultBodyLimit,
    http::{header, HeaderValue, Method, StatusCode},
    middleware,
    response::Response,
    Router,
};
use tokio::net::TcpListener;
use tower_http::{
    catch_panic::CatchPanicLayer,
    compression::CompressionLayer,
    cors::CorsLayer,
    timeout::TimeoutLayer,
    trace::TraceLayer,
};

use crate::config::BaseConfig;
use crate::error::AppError;
use crate::middleware::request_id::request_id_middleware;

/// Membungkus `Router` aplikasi dengan lapisan keamanan & observability standar `rakit_be_rust`:
/// - `X-Request-Id` + `tracing` span
/// - `TraceLayer` HTTP logging
/// - `CatchPanicLayer` (mengembalikan JSON `500 INTERNAL_ERROR`, tidak menjatuhkan server)
/// - `DefaultBodyLimit` (default 2 MiB)
/// - `TimeoutLayer` (default 30 detik → `408`)
/// - `CorsLayer` berbasis whitelist `BaseConfig.cors_allowed_origins`
/// - `CompressionLayer` (gzip & brotli)
pub fn build_hardened_router(router: Router, config: &BaseConfig) -> Router {
    let cors = build_cors_layer(&config.cors_allowed_origins);

    router
        .layer(DefaultBodyLimit::max(config.body_limit_bytes))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            config.request_timeout,
        ))
        .layer(CatchPanicLayer::custom(handle_panic))
        .layer(CompressionLayer::new())
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn(request_id_middleware))
}

fn build_cors_layer(allowed_origins: &[String]) -> CorsLayer {
    let origins: Vec<HeaderValue> = allowed_origins
        .iter()
        .filter_map(|origin| HeaderValue::from_str(origin).ok())
        .collect();

    let layer = CorsLayer::new()
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::ACCEPT,
            header::IF_NONE_MATCH,
            header::HeaderName::from_static("idempotency-key"),
            header::HeaderName::from_static("x-request-id"),
        ])
        .expose_headers([
            header::ETAG,
            header::HeaderName::from_static("x-request-id"),
        ])
        .allow_credentials(true);

    if origins.is_empty() {
        layer
    } else {
        layer.allow_origin(origins)
    }
}

fn handle_panic(err: Box<dyn Any + Send + 'static>) -> Response<Body> {
    let details = if let Some(s) = err.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = err.downcast_ref::<String>() {
        s.clone()
    } else {
        "Unknown panic payload".to_string()
    };

    tracing::error!(panic = %details, "Handler panic tertangkap oleh CatchPanicLayer");

    let envelope = AppError::Internal(details).to_envelope(None);
    let body = serde_json::to_string(&envelope).unwrap_or_else(|_| {
        r#"{"error":{"code":"INTERNAL_ERROR","message":"Terjadi kesalahan internal pada server."},"meta":{}}"#
            .to_string()
    });

    Response::builder()
        .status(StatusCode::INTERNAL_SERVER_ERROR)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

/// Menjalankan Axum server dengan *graceful shutdown* pada sinyal `Ctrl+C` dan `SIGTERM` (Docker stop).
/// Alamat TCP peer tersedia sebagai `ConnectInfo<SocketAddr>` (fallback `ClientIpConfig`).
pub async fn serve_with_graceful_shutdown(
    listener: TcpListener,
    router: Router,
) -> Result<(), AppError> {
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| AppError::Internal(format!("HTTP server error: {e}")))
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => tracing::info!("Sinyal Ctrl+C diterima, memulai graceful shutdown..."),
        _ = terminate => tracing::info!("Sinyal SIGTERM diterima, memulai graceful shutdown..."),
    }
}
