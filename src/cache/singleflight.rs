use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

use tokio::sync::broadcast;

/// Proteksi *cache stampede* (*Singleflight*): jika puluhan request datang bersamaan saat
/// *cold-start* (*cache miss* di Redis), hanya **1 eksekusi loader** yang dijalankan ke PostgreSQL
/// untuk key yang sama; request lain otomatis menunggu dan menerima hasilnya.
pub struct Singleflight<K, V> {
    flights: Arc<Mutex<HashMap<K, broadcast::Sender<Result<V, String>>>>>,
}

impl<K, V> Default for Singleflight<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> Clone for Singleflight<K, V> {
    fn clone(&self) -> Self {
        Self {
            flights: Arc::clone(&self.flights),
        }
    }
}

impl<K, V> Singleflight<K, V> {
    pub fn new() -> Self {
        Self {
            flights: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

struct InflightGuard<K: Eq + Hash, V> {
    key: Option<K>,
    flights: Arc<Mutex<HashMap<K, broadcast::Sender<Result<V, String>>>>>,
}

impl<K: Eq + Hash, V> Drop for InflightGuard<K, V> {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            if let Ok(mut map) = self.flights.lock() {
                map.remove(&key);
            }
        }
    }
}

impl<K, V> Singleflight<K, V>
where
    K: Eq + Hash + Clone,
    V: Clone,
{
    /// Menjalankan `loader` hanya satu kali secara konkuren untuk `key` yang sama.
    /// Jika pemanggil leader dibatalkan (*dropped*), guard RAII otomatis membersihkan state agar tidak pernah deadlock.
    pub async fn work<F, Fut, E>(&self, key: K, loader: F) -> Result<V, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>>,
        E: ToString,
    {
        let maybe_rx = {
            let mut map = self
                .flights
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(tx) = map.get(&key) {
                Some(tx.subscribe())
            } else {
                let (tx, _) = broadcast::channel(1);
                map.insert(key.clone(), tx);
                None
            }
        };

        if let Some(mut rx) = maybe_rx {
            return match rx.recv().await {
                Ok(res) => res,
                Err(_) => Err("Singleflight leader dibatalkan sebelum selesai".to_string()),
            };
        }

        // Pastikan key selalu dibersihkan meskipun future leader dibatalkan/panic.
        let _guard = InflightGuard {
            key: Some(key.clone()),
            flights: Arc::clone(&self.flights),
        };

        let result = loader().await.map_err(|e| e.to_string());

        let tx_opt = {
            let mut map = self
                .flights
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.remove(&key)
        };

        if let Some(tx) = tx_opt {
            let _ = tx.send(result.clone());
        }

        result
    }
}
