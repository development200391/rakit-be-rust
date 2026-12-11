use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::{
    extract::{FromRequestParts, Request},
    http::request::Parts,
    middleware::Next,
    response::Response,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cache::{
    singleflight::Singleflight,
    versioned_hash::{CacheWriteOutcome, VersionedHashCache, DEFAULT_TOMBSTONE_TTL_SECS},
};
use crate::error::AppError;

pub const TENANT_SLUG_HEADER: &str = "x-tenant-slug";

/// Status langganan Cloud SaaS per outlet/tenant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionStatus {
    Active,
    GracePeriod,
    Expired,
    Suspended,
}

/// Batas kuota paket langganan outlet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TenantQuota {
    pub max_tables: u32,
    pub max_menus: u32,
}

impl Default for TenantQuota {
    fn default() -> Self {
        Self {
            max_tables: 20,
            max_menus: 100,
        }
    }
}

/// Snapshot metadata tenant yang di-cache di Redis Hash (`{prefix}:tenants`, field = `slug`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TenantRecord {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub status: SubscriptionStatus,
    pub expires_at: DateTime<Utc>,
    /// Toggle operasional outlet (kasir bisa menutup pemesanan sementara saat dapur penuh/tutup).
    pub is_open: bool,
    /// Pajak (misal PB1 10% = `1000` bps).
    pub tax_bps: u32,
    /// Biaya layanan (misal 5% = `500` bps).
    pub service_charge_bps: u32,
    pub quota: TenantQuota,
    pub version: i64,
}

/// Axum extractor untuk mengakses data tenant terverifikasi di dalam handler.
#[derive(Debug, Clone)]
pub struct TenantContext(pub TenantRecord);

impl<S> FromRequestParts<S> for TenantContext
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<TenantContext>()
            .cloned()
            .ok_or_else(|| {
                AppError::Internal("TenantContext belum dipasang oleh tenant_guard_middleware".into())
            })
    }
}

/// Validasi status langganan, tanggal kedaluwarsa, dan status buka/tutup outlet.
pub fn validate_subscription(
    tenant: &TenantRecord,
    now: DateTime<Utc>,
    require_open: bool,
) -> Result<(), AppError> {
    match tenant.status {
        SubscriptionStatus::Suspended => {
            return Err(AppError::Forbidden(
                "Akses outlet ini sedang dinonaktifkan. Hubungi admin MejaQ.".into(),
            ));
        }
        SubscriptionStatus::Expired => {
            return Err(AppError::Forbidden(
                "Masa aktif langganan outlet telah berakhir.".into(),
            ));
        }
        SubscriptionStatus::Active => {
            if tenant.expires_at <= now {
                return Err(AppError::Forbidden(
                    "Masa aktif langganan outlet telah berakhir.".into(),
                ));
            }
        }
        SubscriptionStatus::GracePeriod => {
            // Diizinkan beroperasi selama masa tenggang
        }
    }

    if require_open && !tenant.is_open {
        return Err(AppError::ServiceUnavailable(
            "Outlet sedang menutup pemesanan sementara. Silakan coba lagi nanti.".into(),
        ));
    }

    Ok(())
}

/// Validasi batas kuota paket SaaS (misal `max_tables` atau `max_menus`).
pub fn ensure_within_quota(
    current_count: u64,
    max_allowed: u32,
    resource_label: &str,
) -> Result<(), AppError> {
    if current_count >= u64::from(max_allowed) {
        return Err(AppError::QuotaExceeded(format!(
            "Kuota {resource_label} paket Anda telah mencapai batas maksimal ({max_allowed}). Silakan upgrade paket."
        )));
    }
    Ok(())
}

type TenantLoaderFn = Arc<
    dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<Option<TenantRecord>, AppError>> + Send>>
        + Send
        + Sync,
>;

/// Store cache tenant di Redis Hash (`{prefix}:tenants`) dilengkapi *Singleflight* cold-start fallback ke DB.
#[derive(Clone)]
pub struct TenantStore {
    cache: VersionedHashCache,
    hash_key: String,
    singleflight: Singleflight<String, Option<TenantRecord>>,
    fallback_loader: Option<TenantLoaderFn>,
}

impl TenantStore {
    pub fn new(cache: VersionedHashCache, app_prefix: &str) -> Self {
        Self {
            cache,
            hash_key: format!("{app_prefix}:tenants"),
            singleflight: Singleflight::new(),
            fallback_loader: None,
        }
    }

    /// Menambahkan fallback loader PostgreSQL jika Redis mengalami *cold-start* (*cache miss*).
    pub fn with_fallback_loader<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<TenantRecord>, AppError>> + Send + 'static,
    {
        self.fallback_loader = Some(Arc::new(move |slug| Box::pin(loader(slug))));
        self
    }

    pub fn hash_key(&self) -> &str {
        &self.hash_key
    }

    /// Sinkronisasi *write-through* tenant ke Redis Hash dengan Lua script anti-stale write.
    pub async fn upsert(&self, tenant: &TenantRecord) -> Result<CacheWriteOutcome, AppError> {
        self.cache
            .put_if_newer(&self.hash_key, &tenant.slug, tenant.version, tenant)
            .await
    }

    /// Soft-delete tenant di cache dengan *tombstone* + `HEXPIRE`.
    pub async fn soft_delete(&self, slug: &str, version: i64) -> Result<CacheWriteOutcome, AppError> {
        self.cache
            .tombstone_if_newer(&self.hash_key, slug, version, DEFAULT_TOMBSTONE_TTL_SECS)
            .await
    }

    /// Mengambil data tenant `O(1)` dari Redis Hash; jika kosong dan ada fallback loader, memuat via Singleflight.
    pub async fn get_by_slug(&self, slug: &str) -> Result<Option<TenantRecord>, AppError> {
        if let Some(env) = self.cache.get_raw::<TenantRecord>(&self.hash_key, slug).await? {
            if env.deleted {
                return Ok(None);
            }
            return Ok(env.data);
        }

        let Some(loader) = &self.fallback_loader else {
            return Ok(None);
        };

        let loader = Arc::clone(loader);
        let cache = self.cache.clone();
        let hash_key = self.hash_key.clone();
        let slug_owned = slug.to_string();

        self.singleflight
            .work(slug_owned.clone(), move || async move {
                let loaded = loader(slug_owned).await.map_err(|e| e.to_string())?;
                if let Some(ref tenant) = loaded {
                    let _ = cache
                        .put_if_newer(&hash_key, &tenant.slug, tenant.version, tenant)
                        .await;
                }
                Ok::<_, String>(loaded)
            })
            .await
            .map_err(AppError::Internal)
    }
}

/// Mengekstrak `slug` outlet dari path (`/api/v1/t/{slug}/...` atau `/t/{slug}/...`) atau header `X-Tenant-Slug`.
pub fn resolve_tenant_slug_from_request(req: &Request) -> Option<String> {
    if let Some(header_val) = req
        .headers()
        .get(TENANT_SLUG_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(header_val.to_string());
    }

    let segments: Vec<&str> = req.uri().path().split('/').filter(|s| !s.is_empty()).collect();
    for window in segments.windows(2) {
        if window[0] == "t" && !window[1].is_empty() {
            return Some(window[1].to_string());
        }
    }

    None
}

/// Middleware Multi-Tenant & Subscription Guard:
/// 1. Resolve `slug` dari URL `/t/{slug}/...` atau header `X-Tenant-Slug`,
/// 2. Lookup `O(1)` di Redis Hash (`TenantStore`),
/// 3. Validasi status langganan (`active`, `grace_period`, `expired`, `suspended`) & `is_open`,
/// 4. Menyisipkan `TenantContext` ke request extensions.
pub async fn tenant_guard_middleware(
    store: TenantStore,
    require_open: bool,
    mut req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let slug = resolve_tenant_slug_from_request(&req)
        .ok_or_else(|| AppError::BadRequest("Slug outlet/tenant tidak ditemukan pada request".into()))?;

    let tenant = store
        .get_by_slug(&slug)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("Outlet '{slug}' tidak ditemukan")))?;

    validate_subscription(&tenant, Utc::now(), require_open)?;

    req.extensions_mut().insert(TenantContext(tenant));
    Ok(next.run(req).await)
}
