use std::collections::HashMap;

use redis::{aio::ConnectionManager, AsyncCommands, Script};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::error::AppError;

/// TTL default untuk *tombstone* soft-delete pada field Redis Hash (`HEXPIRE` 24 jam).
pub const DEFAULT_TOMBSTONE_TTL_SECS: u64 = 86_400;

/// Lua script atomik: tulis field Hash **hanya jika `new_version > cached_version`**.
/// Juga memanggil `HPERSIST` (via `pcall`) untuk menghapus sisa TTL tombstone jika field dihidupkan lagi dengan versi lebih tinggi.
const LUA_PUT_IF_NEWER: &str = r#"
local cur = redis.call('HGET', KEYS[1], ARGV[1])
local new_ver = tonumber(ARGV[2])
if cur then
  local ok, decoded = pcall(cjson.decode, cur)
  if ok and decoded and decoded.version ~= nil and tonumber(decoded.version) >= new_ver then
    return {0, tonumber(decoded.version)}
  end
end
redis.call('HSET', KEYS[1], ARGV[1], ARGV[3])
pcall(redis.call, 'HPERSIST', KEYS[1], 'FIELDS', 1, ARGV[1])
return {1, new_ver}
"#;

/// Lua script atomik: tulis *tombstone* soft-delete (`deleted: true`) **hanya jika `new_version > cached_version`**,
/// lalu pasang TTL per-field menggunakan `HEXPIRE` (Redis 7.4+) agar RAM tidak menumpuk tombstone mati.
const LUA_TOMBSTONE_IF_NEWER: &str = r#"
local cur = redis.call('HGET', KEYS[1], ARGV[1])
local new_ver = tonumber(ARGV[2])
local ttl = tonumber(ARGV[4])
if cur then
  local ok, decoded = pcall(cjson.decode, cur)
  if ok and decoded and decoded.version ~= nil and tonumber(decoded.version) >= new_ver then
    return {0, tonumber(decoded.version)}
  end
end
redis.call('HSET', KEYS[1], ARGV[1], ARGV[3])
if ttl and ttl > 0 then
  redis.call('HEXPIRE', KEYS[1], ttl, 'FIELDS', 1, ARGV[1])
end
return {1, new_ver}
"#;

/// Amplop penyimpanan item di dalam Redis Hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionedEnvelope<T> {
    pub version: i64,
    pub deleted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
}

/// Item aktif (bukan *tombstone*) yang dikembalikan saat membaca dari `VersionedHashCache`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionedItem<T> {
    pub version: i64,
    pub data: T,
}

/// Hasil eksekusi atomik `put_if_newer` / `tombstone_if_newer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheWriteOutcome {
    Written { version: i64 },
    IgnoredStale { current_version: i64 },
}

/// Wrapper sinkronisasi PostgreSQL ↔ Redis 7.4+ Hash dengan perlindungan:
/// - **Anti-Stale Write:** hanya menulis jika `new_version > cached_version` (Lua script).
/// - **Anti Zombie-Cache:** *soft delete* menulis *tombstone* berversi + `HEXPIRE` (TTL per-field).
/// - **Filter Otomatis:** `get_active` & `get_all_active` menyaring item `deleted: true`.
#[derive(Clone)]
pub struct VersionedHashCache {
    conn: ConnectionManager,
}

impl VersionedHashCache {
    pub fn new(conn: ConnectionManager) -> Self {
        Self { conn }
    }

    /// Menulis data ke field Hash secara atomik hanya jika `version` lebih baru dari versi di cache.
    pub async fn put_if_newer<T: Serialize>(
        &self,
        hash_key: &str,
        field: &str,
        version: i64,
        data: &T,
    ) -> Result<CacheWriteOutcome, AppError> {
        let envelope = VersionedEnvelope {
            version,
            deleted: false,
            data: Some(data),
        };
        let payload = serde_json::to_string(&envelope)
            .map_err(|e| AppError::Internal(format!("Gagal serialisasi cache payload: {e}")))?;

        let mut conn = self.conn.clone();
        let script = Script::new(LUA_PUT_IF_NEWER);
        let result: (i64, i64) = script
            .key(hash_key)
            .arg(field)
            .arg(version)
            .arg(payload)
            .invoke_async(&mut conn)
            .await?;

        if result.0 == 1 {
            Ok(CacheWriteOutcome::Written { version: result.1 })
        } else {
            Ok(CacheWriteOutcome::IgnoredStale {
                current_version: result.1,
            })
        }
    }

    /// Menulis *tombstone* soft-delete (`deleted: true`) hanya jika `version` lebih baru,
    /// lalu menempelkan `HEXPIRE` pada field tersebut agar bersih otomatis setelah `ttl_secs` detik.
    pub async fn tombstone_if_newer(
        &self,
        hash_key: &str,
        field: &str,
        version: i64,
        ttl_secs: u64,
    ) -> Result<CacheWriteOutcome, AppError> {
        let envelope: VersionedEnvelope<()> = VersionedEnvelope {
            version,
            deleted: true,
            data: None,
        };
        let payload = serde_json::to_string(&envelope)
            .map_err(|e| AppError::Internal(format!("Gagal serialisasi tombstone: {e}")))?;

        let mut conn = self.conn.clone();
        let script = Script::new(LUA_TOMBSTONE_IF_NEWER);
        let result: (i64, i64) = script
            .key(hash_key)
            .arg(field)
            .arg(version)
            .arg(payload)
            .arg(ttl_secs)
            .invoke_async(&mut conn)
            .await?;

        if result.0 == 1 {
            Ok(CacheWriteOutcome::Written { version: result.1 })
        } else {
            Ok(CacheWriteOutcome::IgnoredStale {
                current_version: result.1,
            })
        }
    }

    /// Membaca amplop mentah (termasuk *tombstone*) untuk validasi cepat saat checkout.
    pub async fn get_raw<T: DeserializeOwned>(
        &self,
        hash_key: &str,
        field: &str,
    ) -> Result<Option<VersionedEnvelope<T>>, AppError> {
        let mut conn = self.conn.clone();
        let raw: Option<String> = conn.hget(hash_key, field).await?;
        match raw {
            Some(json_str) => {
                let env: VersionedEnvelope<T> = serde_json::from_str(&json_str).map_err(|e| {
                    AppError::Internal(format!("Gagal deserialisasi cache field '{field}': {e}"))
                })?;
                Ok(Some(env))
            }
            None => Ok(None),
        }
    }

    /// Membaca 1 item aktif dari Redis Hash; mengembalikan `None` jika tidak ada atau berstatus *tombstone*.
    pub async fn get_active<T: DeserializeOwned>(
        &self,
        hash_key: &str,
        field: &str,
    ) -> Result<Option<VersionedItem<T>>, AppError> {
        match self.get_raw::<T>(hash_key, field).await? {
            Some(VersionedEnvelope {
                version,
                deleted: false,
                data: Some(data),
            }) => Ok(Some(VersionedItem { version, data })),
            _ => Ok(None),
        }
    }

    /// Membaca seluruh item aktif di dalam Redis Hash (otomatis menyaring *tombstone* `deleted: true`).
    pub async fn get_all_active<T: DeserializeOwned>(
        &self,
        hash_key: &str,
    ) -> Result<HashMap<String, VersionedItem<T>>, AppError> {
        let mut conn = self.conn.clone();
        let entries: HashMap<String, String> = conn.hgetall(hash_key).await?;
        let mut active = HashMap::with_capacity(entries.len());

        for (field, raw_json) in entries {
            let env: VersionedEnvelope<T> = serde_json::from_str(&raw_json).map_err(|e| {
                AppError::Internal(format!(
                    "Gagal deserialisasi entry '{field}' pada hash '{hash_key}': {e}"
                ))
            })?;
            if !env.deleted {
                if let Some(data) = env.data {
                    active.insert(
                        field,
                        VersionedItem {
                            version: env.version,
                            data,
                        },
                    );
                }
            }
        }

        Ok(active)
    }

    /// Mengecek apakah key Hash sudah ada di Redis (untuk mendeteksi *cold-start* / Redis restart).
    pub async fn hash_exists(&self, hash_key: &str) -> Result<bool, AppError> {
        let mut conn = self.conn.clone();
        let exists: bool = conn.exists(hash_key).await?;
        Ok(exists)
    }

    /// Menaikkan counter versi global katalog (`INCR`, digunakan untuk HTTP `ETag`).
    pub async fn bump_catalog_version(&self, version_key: &str) -> Result<i64, AppError> {
        let mut conn = self.conn.clone();
        let ver: i64 = conn.incr(version_key, 1).await?;
        Ok(ver)
    }

    /// Membaca counter versi global katalog (default `0` jika belum pernah dibuat).
    pub async fn get_catalog_version(&self, version_key: &str) -> Result<i64, AppError> {
        let mut conn = self.conn.clone();
        let ver: Option<i64> = conn.get(version_key).await?;
        Ok(ver.unwrap_or(0))
    }
}
