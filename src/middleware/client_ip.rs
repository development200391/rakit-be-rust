//! Penentuan IP klien di balik reverse proxy tanpa bisa dipalsukan lewat header.
//!
//! Proxy standar (Nginx `$proxy_add_x_forwarded_for`, load balancer, CDN) **menambahkan** alamat
//! peer-nya ke ujung kanan `X-Forwarded-For`; bagian kiri berasal dari klien dan bebas diisi apa
//! pun. Karena itu IP klien diambil dari entri ke-`trusted_proxy_hops` **dari kanan**, bukan entri
//! pertama. Dengan satu Nginx di depan API (`trusted_proxy_hops = 1`), entri paling kanan adalah
//! `$remote_addr` yang dilihat Nginx.
//!
//! Syarat deployment: port API tidak boleh bisa diakses langsung dari luar (hanya lewat proxy),
//! karena request langsung dapat mengirim `X-Forwarded-For` buatan sendiri.

use std::env;
use std::net::{IpAddr, SocketAddr};

use axum::extract::ConnectInfo;
use http::{HeaderMap, Request};

use crate::error::AppError;

/// Nama env var jumlah reverse proxy tepercaya (lihat [`ClientIpConfig::from_env`]).
pub const TRUSTED_PROXY_HOPS_ENV: &str = "TRUSTED_PROXY_HOPS";

/// Batas atas `trusted_proxy_hops`; nilai lebih besar hampir pasti salah konfigurasi.
pub const MAX_TRUSTED_PROXY_HOPS: usize = 10;

/// Nilai pengganti bila IP klien tidak dapat ditentukan.
pub const UNKNOWN_CLIENT_IP: &str = "unknown";

const X_FORWARDED_FOR: &str = "x-forwarded-for";
const X_REAL_IP: &str = "x-real-ip";

/// Kebijakan kepercayaan header proxy untuk menentukan IP klien.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientIpConfig {
    /// Jumlah reverse proxy tepercaya di depan aplikasi yang **menambahkan** alamat peer-nya ke
    /// `X-Forwarded-For`. `0` = header diabaikan, hanya alamat TCP peer (`ConnectInfo`) yang dipakai.
    pub trusted_proxy_hops: usize,
}

impl Default for ClientIpConfig {
    /// Satu reverse proxy (Nginx) di depan API.
    fn default() -> Self {
        Self::behind_proxies(1)
    }
}

impl ClientIpConfig {
    /// API diakses langsung tanpa proxy: header `X-Forwarded-For`/`X-Real-IP` tidak dipercaya.
    pub const fn direct() -> Self {
        Self {
            trusted_proxy_hops: 0,
        }
    }

    /// API berada di balik `hops` reverse proxy tepercaya (misal CDN + Nginx = `2`).
    pub const fn behind_proxies(hops: usize) -> Self {
        Self {
            trusted_proxy_hops: hops,
        }
    }

    /// Membaca `TRUSTED_PROXY_HOPS` (default `1`, rentang `0..=10`).
    pub fn from_env() -> Result<Self, AppError> {
        Self::parse_hops(env::var(TRUSTED_PROXY_HOPS_ENV).ok().as_deref())
    }

    /// Mem-parsing nilai mentah `TRUSTED_PROXY_HOPS`; `None`/kosong = default `1`.
    pub fn parse_hops(raw: Option<&str>) -> Result<Self, AppError> {
        let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(Self::default());
        };
        match raw.parse::<usize>() {
            Ok(hops) if hops <= MAX_TRUSTED_PROXY_HOPS => Ok(Self::behind_proxies(hops)),
            _ => Err(AppError::Internal(format!(
                "{TRUSTED_PROXY_HOPS_ENV} tidak valid (harus 0-{MAX_TRUSTED_PROXY_HOPS})"
            ))),
        }
    }

    /// IP klien menurut kebijakan ini, dinormalisasi (IPv4-mapped IPv6 -> IPv4).
    ///
    /// Urutan: entri `X-Forwarded-For` ke-`trusted_proxy_hops` dari kanan (entri paling kiri bila
    /// rantainya lebih pendek) -> `X-Real-IP` -> alamat TCP peer (`ConnectInfo<SocketAddr>`).
    /// Header hanya dibaca bila `trusted_proxy_hops > 0`, dan nilai yang bukan alamat IP ditolak
    /// sehingga tidak pernah menjadi bagian key rate limit.
    pub fn resolve<B>(&self, req: &Request<B>) -> Option<IpAddr> {
        let peer = req
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip().to_canonical());
        if self.trusted_proxy_hops == 0 {
            return peer;
        }
        let headers = req.headers();
        forwarded_client(headers, self.trusted_proxy_hops)
            .or_else(|| {
                headers
                    .get(X_REAL_IP)
                    .and_then(|v| parse_ip(v.as_bytes()))
            })
            .or(peer)
    }

    /// Seperti [`resolve`](Self::resolve), dalam bentuk string untuk key rate limit / log;
    /// `"unknown"` bila tidak dapat ditentukan.
    pub fn client_ip<B>(&self, req: &Request<B>) -> String {
        self.resolve(req)
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| UNKNOWN_CLIENT_IP.to_string())
    }
}

/// Entri `X-Forwarded-For` ke-`hops` dari kanan, lintas beberapa baris header (urutan dijaga).
/// Entri kosong dilewati; entri yang dipilih harus berupa alamat IP yang valid.
fn forwarded_client(headers: &HeaderMap, hops: usize) -> Option<IpAddr> {
    let mut chosen: Option<&[u8]> = None;
    let mut seen = 0usize;
    'lines: for value in headers.get_all(X_FORWARDED_FOR).iter().rev() {
        for part in value.as_bytes().rsplit(|b| *b == b',') {
            let part = part.trim_ascii();
            if part.is_empty() {
                continue;
            }
            chosen = Some(part);
            seen += 1;
            if seen == hops {
                break 'lines;
            }
        }
    }
    chosen.and_then(parse_ip)
}

/// Menerima `1.2.3.4`, `1.2.3.4:5678`, `2001:db8::1`, dan `[2001:db8::1]:443`.
fn parse_ip(raw: &[u8]) -> Option<IpAddr> {
    let text = std::str::from_utf8(raw).ok()?.trim();
    let ip = text
        .parse::<IpAddr>()
        .ok()
        .or_else(|| text.parse::<SocketAddr>().ok().map(|addr| addr.ip()))
        .or_else(|| {
            text.strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
                .and_then(|inner| inner.parse::<IpAddr>().ok())
        })?;
    Some(ip.to_canonical())
}
