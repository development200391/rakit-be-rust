use redis::aio::ConnectionManager;

use crate::error::AppError;

/// Membuat `ConnectionManager` Redis yang mendukung *auto-reconnect* dan aman di-clone antar handler Tokio.
pub async fn create_redis_manager(redis_url: &str) -> Result<ConnectionManager, AppError> {
    let client = redis::Client::open(redis_url)
        .map_err(|e| AppError::Internal(format!("URL Redis tidak valid: {e}")))?;

    ConnectionManager::new(client)
        .await
        .map_err(|e| AppError::Internal(format!("Gagal terhubung ke Redis: {e}")))
}

/// Ping ringan ke Redis untuk endpoint `/ready`.
pub async fn ping_redis(conn: &mut ConnectionManager) -> Result<(), AppError> {
    let pong: String = redis::cmd("PING")
        .query_async(conn)
        .await
        .map_err(|e| AppError::ServiceUnavailable(format!("Redis tidak siap: {e}")))?;

    if pong.eq_ignore_ascii_case("PONG") {
        Ok(())
    } else {
        Err(AppError::ServiceUnavailable(format!(
            "Respon ping Redis tidak valid: {pong}"
        )))
    }
}
