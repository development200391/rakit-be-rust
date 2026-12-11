use std::env;
use std::net::SocketAddr;
use std::time::Duration;

use crate::error::AppError;

/// Lingkungan runtime aplikasi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEnv {
    Development,
    Staging,
    Production,
}

impl AppEnv {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "prod" | "production" => Self::Production,
            "staging" | "stage" => Self::Staging,
            _ => Self::Development,
        }
    }

    pub fn is_production(self) -> bool {
        matches!(self, Self::Production)
    }
}

/// Konfigurasi dasar standar untuk seluruh layanan berbasis `rakit_be_rust`.
#[derive(Debug, Clone)]
pub struct BaseConfig {
    pub app_env: AppEnv,
    pub server_host: String,
    pub server_port: u16,
    pub database_url: String,
    pub database_max_connections: u32,
    pub redis_url: String,
    pub cors_allowed_origins: Vec<String>,
    pub body_limit_bytes: usize,
    pub request_timeout: Duration,
}

impl Default for BaseConfig {
    fn default() -> Self {
        Self {
            app_env: AppEnv::Development,
            server_host: "0.0.0.0".to_string(),
            server_port: 8080,
            database_url: String::new(),
            database_max_connections: 20,
            redis_url: "redis://127.0.0.1:6379".to_string(),
            cors_allowed_origins: vec!["http://localhost:5173".to_string()],
            body_limit_bytes: 2 * 1024 * 1024, // 2 MiB JSON default
            request_timeout: Duration::from_secs(30),
        }
    }
}

impl BaseConfig {
    /// Memuat konfigurasi dari environment variables (mendukung `.env` di development).
    pub fn from_env() -> Result<Self, AppError> {
        let _ = dotenvy::dotenv();

        let app_env = env::var("APP_ENV")
            .map(|v| AppEnv::parse(&v))
            .unwrap_or(AppEnv::Development);

        let server_host = env::var("SERVER_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
        let server_port = env::var("SERVER_PORT")
            .ok()
            .map(|v| v.parse::<u16>())
            .transpose()
            .map_err(|_| AppError::Internal("SERVER_PORT tidak valid".to_string()))?
            .unwrap_or(8080);

        let database_url = env::var("DATABASE_URL")
            .map_err(|_| AppError::Internal("DATABASE_URL wajib diisi".to_string()))?;

        let database_max_connections = env::var("DATABASE_MAX_CONNECTIONS")
            .ok()
            .map(|v| v.parse::<u32>())
            .transpose()
            .map_err(|_| AppError::Internal("DATABASE_MAX_CONNECTIONS tidak valid".to_string()))?
            .unwrap_or(20);

        let redis_url =
            env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".to_string());

        let cors_allowed_origins = env::var("CORS_ALLOWED_ORIGINS")
            .unwrap_or_else(|_| "http://localhost:5173".to_string())
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();

        let body_limit_bytes = env::var("BODY_LIMIT_BYTES")
            .ok()
            .map(|v| v.parse::<usize>())
            .transpose()
            .map_err(|_| AppError::Internal("BODY_LIMIT_BYTES tidak valid".to_string()))?
            .unwrap_or(2 * 1024 * 1024);

        let request_timeout_secs = env::var("REQUEST_TIMEOUT_SECS")
            .ok()
            .map(|v| v.parse::<u64>())
            .transpose()
            .map_err(|_| AppError::Internal("REQUEST_TIMEOUT_SECS tidak valid".to_string()))?
            .unwrap_or(30);

        Ok(Self {
            app_env,
            server_host,
            server_port,
            database_url,
            database_max_connections,
            redis_url,
            cors_allowed_origins,
            body_limit_bytes,
            request_timeout: Duration::from_secs(request_timeout_secs),
        })
    }

    /// Mengembalikan alamat bind server (`host:port`).
    pub fn socket_addr(&self) -> Result<SocketAddr, AppError> {
        format!("{}:{}", self.server_host, self.server_port)
            .parse::<SocketAddr>()
            .map_err(|e| AppError::Internal(format!("Alamat server tidak valid: {e}")))
    }
}

/// Inisialisasi structured logging (`tracing`).
/// Di Production menghasilkan JSON logs; di Development menghasilkan logs ringkas ramah dibaca.
pub fn init_tracing(app_env: AppEnv) {
    use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,tower_http=info,sqlx=warn"));

    let registry = tracing_subscriber::registry().with(filter);
    if app_env.is_production() {
        let _ = registry
            .with(tracing_subscriber::fmt::layer().json().flatten_event(true))
            .try_init();
    } else {
        let _ = registry
            .with(tracing_subscriber::fmt::layer().compact())
            .try_init();
    }
}
