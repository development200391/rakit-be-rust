use std::time::Duration;

use sqlx::{postgres::PgPoolOptions, PgPool};

use crate::error::AppError;

/// Membuka koneksi pool PostgreSQL dengan konfigurasi produksi yang aman.
pub async fn create_pg_pool(
    database_url: &str,
    max_connections: u32,
) -> Result<PgPool, AppError> {
    PgPoolOptions::new()
        .max_connections(max_connections.max(2))
        .acquire_timeout(Duration::from_secs(5))
        .idle_timeout(Duration::from_secs(300))
        .test_before_acquire(true)
        .connect(database_url)
        .await
        .map_err(|e| AppError::Internal(format!("Gagal terhubung ke PostgreSQL: {e}")))
}

/// Ping ringan ke PostgreSQL untuk endpoint `/ready`.
pub async fn ping_pg(pool: &PgPool) -> Result<(), AppError> {
    sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(pool)
        .await
        .map(|_| ())
        .map_err(|e| AppError::ServiceUnavailable(format!("PostgreSQL tidak siap: {e}")))
}

/// Memvalidasi hasil `UPDATE` / *soft* `DELETE` dengan *optimistic locking* (`WHERE ... AND version = $v`).
/// Jika `rows_affected == 0`, mengembalikan `AppError::VersionConflict` (`409 VERSION_CONFLICT`).
pub fn ensure_optimistic_update(
    rows_affected: u64,
    received_version: i64,
    expected_version: Option<i64>,
) -> Result<(), AppError> {
    if rows_affected == 0 {
        return Err(AppError::VersionConflict {
            expected: expected_version,
            received: received_version,
        });
    }
    Ok(())
}
