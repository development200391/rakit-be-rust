use std::future::Future;
use std::time::Duration;

use redis::{aio::ConnectionManager, Script};
use tokio::sync::watch;
use uuid::Uuid;

use crate::error::AppError;

/// Lua script atomik untuk melepas distributed lock **hanya jika pemilik token cocok**
/// (mencegah instance A menghapus lock milik instance B jika TTL sempat habis).
const LUA_RELEASE_LOCK: &str = r#"
if redis.call('GET', KEYS[1]) == ARGV[1] then
  return redis.call('DEL', KEYS[1])
else
  return 0
end
"#;

/// Distributed Lock berbasis Redis (`SET key token NX PX ttl_ms`) untuk koordinasi job antar container.
#[derive(Clone)]
pub struct DistributedLock {
    conn: ConnectionManager,
    lock_key: String,
    ttl_ms: u64,
}

/// Guard token lock aktif; panggil `.release().await` setelah pekerjaan selesai.
pub struct LockLease {
    conn: ConnectionManager,
    lock_key: String,
    token: String,
}

impl LockLease {
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Melepas lock secara aman (hanya jika token masih milik lease ini).
    pub async fn release(mut self) -> Result<bool, AppError> {
        let script = Script::new(LUA_RELEASE_LOCK);
        let deleted: i64 = script
            .key(&self.lock_key)
            .arg(&self.token)
            .invoke_async(&mut self.conn)
            .await?;
        Ok(deleted == 1)
    }
}

impl DistributedLock {
    pub fn new(conn: ConnectionManager, lock_key: impl Into<String>, ttl: Duration) -> Self {
        Self {
            conn,
            lock_key: lock_key.into(),
            ttl_ms: (ttl.as_millis() as u64).max(1_000),
        }
    }

    /// Mencoba mengambil lock tanpa blocking. Mengembalikan `Some(LockLease)` jika berhasil,
    /// atau `None` jika container/instance lain sedang memegang lock tersebut.
    pub async fn try_acquire(&self) -> Result<Option<LockLease>, AppError> {
        let token = Uuid::now_v7().to_string();
        let mut conn = self.conn.clone();

        let acquired: Option<String> = redis::cmd("SET")
            .arg(&self.lock_key)
            .arg(&token)
            .arg("NX")
            .arg("PX")
            .arg(self.ttl_ms)
            .query_async(&mut conn)
            .await?;

        if acquired.is_some() {
            Ok(Some(LockLease {
                conn,
                lock_key: self.lock_key.clone(),
                token,
            }))
        } else {
            Ok(None)
        }
    }
}

/// Runner background job berkala yang dilindungi **Redis Distributed Lock** sehingga
/// meski API di-scale ke banyak container, hanya **1 instance** yang menjalankan tiap siklus job
/// (misal *auto-expire QRIS 15 menit*).
pub struct BackgroundWorker {
    name: String,
    interval: Duration,
    lock: DistributedLock,
    release_after_tick: bool,
}

impl BackgroundWorker {
    pub fn new(
        name: impl Into<String>,
        interval: Duration,
        lock: DistributedLock,
    ) -> Self {
        Self {
            name: name.into(),
            interval,
            lock,
            release_after_tick: true,
        }
    }

    /// Jika `false`, lock dibiarkan kedaluwarsa sesuai TTL untuk mencegah instance lain langsung
    /// mengeksekusi ulang pada tick yang sama jika job selesai sangat cepat.
    pub fn with_release_after_tick(mut self, release: bool) -> Self {
        self.release_after_tick = release;
        self
    }

    /// Menjalankan loop worker hingga `shutdown_rx` menerima sinyal `true` (atau sender di-drop).
    pub async fn run<F, Fut, E>(self, mut shutdown_rx: watch::Receiver<bool>, mut job: F)
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<(), E>>,
        E: std::fmt::Display,
    {
        let mut ticker = tokio::time::interval(self.interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    match self.lock.try_acquire().await {
                        Ok(Some(lease)) => {
                            if let Err(err) = job().await {
                                tracing::error!(worker = %self.name, error = %err, "BackgroundWorker job gagal");
                            }
                            if self.release_after_tick {
                                if let Err(err) = lease.release().await {
                                    tracing::warn!(worker = %self.name, error = %err, "Gagal melepas distributed lock worker");
                                }
                            }
                        }
                        Ok(None) => {
                            tracing::debug!(worker = %self.name, "Lock dipegang instance lain, melewati tick");
                        }
                        Err(err) => {
                            tracing::warn!(worker = %self.name, error = %err, "Gagal mengambil distributed lock worker");
                        }
                    }
                }
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        tracing::info!(worker = %self.name, "BackgroundWorker berhenti dengan graceful");
                        break;
                    }
                }
            }
        }
    }
}
