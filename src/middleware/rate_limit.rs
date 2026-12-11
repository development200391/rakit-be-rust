use axum::{
    extract::Request,
    http::{header::HeaderName, HeaderValue},
    middleware::Next,
    response::Response,
};
use redis::{aio::ConnectionManager, Script};
use uuid::Uuid;

use crate::error::AppError;
use crate::middleware::client_ip::ClientIpConfig;

pub const RATE_LIMIT_LIMIT_HEADER: &str = "x-ratelimit-limit";
pub const RATE_LIMIT_REMAINING_HEADER: &str = "x-ratelimit-remaining";

/// Lua script atomik **Sliding Window Log** berbasis waktu server Redis (`redis.call('TIME')`),
/// bebas *clock skew* antar container API.
const LUA_SLIDING_WINDOW: &str = r#"
local key = KEYS[1]
local max_req = tonumber(ARGV[1])
local window_ms = tonumber(ARGV[2])
local member = ARGV[3]

local t = redis.call('TIME')
local now_ms = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
local window_start = now_ms - window_ms

redis.call('ZREMRANGEBYSCORE', key, '-inf', window_start)
local count = redis.call('ZCARD', key)

if count >= max_req then
  local oldest = redis.call('ZRANGE', key, 0, 0, 'WITHSCORES')
  local retry_ms = window_ms
  if oldest and oldest[2] then
    retry_ms = math.max(1000, (tonumber(oldest[2]) + window_ms) - now_ms)
  end
  return {0, 0, math.ceil(retry_ms / 1000)}
end

redis.call('ZADD', key, now_ms, member)
redis.call('PEXPIRE', key, window_ms)
return {1, max_req - count - 1, 0}
"#;

/// Konfigurasi sliding window rate limiter.
#[derive(Debug, Clone)]
pub struct RateLimitConfig {
    pub key_prefix: String,
    pub max_requests: u64,
    pub window_secs: u64,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            key_prefix: "rakit:rl".to_string(),
            max_requests: 60,
            window_secs: 60,
        }
    }
}

/// Keputusan rate limiter untuk satu subject (IP / tenant / user).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitDecision {
    pub allowed: bool,
    pub limit: u64,
    pub remaining: u64,
    pub retry_after_secs: u64,
}

/// Sliding Window Rate Limiter berbasis Redis.
#[derive(Clone)]
pub struct RateLimiter {
    conn: ConnectionManager,
    config: RateLimitConfig,
    client_ip: ClientIpConfig,
}

impl RateLimiter {
    /// Limiter dengan kebijakan IP default ([`ClientIpConfig::default`]: satu reverse proxy).
    pub fn new(conn: ConnectionManager, config: RateLimitConfig) -> Self {
        Self {
            conn,
            config,
            client_ip: ClientIpConfig::default(),
        }
    }

    /// Mengganti kebijakan penentuan IP klien (misal dari [`ClientIpConfig::from_env`]).
    pub fn with_client_ip(mut self, client_ip: ClientIpConfig) -> Self {
        self.client_ip = client_ip;
        self
    }

    /// IP klien untuk key rate limit menurut kebijakan limiter ini.
    pub fn client_ip(&self, req: &Request) -> String {
        self.client_ip.client_ip(req)
    }

    /// Mengecek dan mencatat satu hit untuk `subject_key` (misal IP pelanggan atau `tenant_id:ip`).
    pub async fn check(&self, subject_key: &str) -> Result<RateLimitDecision, AppError> {
        let redis_key = format!("{}:{}", self.config.key_prefix, subject_key);
        let window_ms = self.config.window_secs.saturating_mul(1000).max(1000);
        let member = Uuid::now_v7().to_string();

        let mut conn = self.conn.clone();
        let script = Script::new(LUA_SLIDING_WINDOW);
        let (allowed, remaining, retry_after): (i64, i64, i64) = script
            .key(&redis_key)
            .arg(self.config.max_requests)
            .arg(window_ms)
            .arg(member)
            .invoke_async(&mut conn)
            .await?;

        Ok(RateLimitDecision {
            allowed: allowed == 1,
            limit: self.config.max_requests,
            remaining: remaining.max(0) as u64,
            retry_after_secs: retry_after.max(0) as u64,
        })
    }
}

/// IP klien menurut kebijakan default ([`ClientIpConfig::default`]: satu reverse proxy yang
/// menambahkan alamat ke `X-Forwarded-For`). Entri paling kiri `X-Forwarded-For` diisi klien dan
/// tidak dipercaya. Gunakan [`ClientIpConfig::client_ip`] / [`RateLimiter::client_ip`] bila jumlah
/// proxy berbeda.
pub fn extract_client_ip(req: &Request) -> String {
    ClientIpConfig::default().client_ip(req)
}

/// Middleware Axum rate limiting berbasis IP + path bucket.
pub async fn rate_limit_middleware(
    limiter: RateLimiter,
    req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let ip = limiter.client_ip(&req);
    let subject = format!("{}:{}", ip, req.uri().path());
    let decision = limiter.check(&subject).await?;

    if !decision.allowed {
        return Err(AppError::RateLimited {
            retry_after_secs: Some(decision.retry_after_secs.max(1)),
        });
    }

    let mut resp = next.run(req).await;
    if let Ok(v) = HeaderValue::from_str(&decision.limit.to_string()) {
        resp.headers_mut()
            .insert(HeaderName::from_static(RATE_LIMIT_LIMIT_HEADER), v);
    }
    if let Ok(v) = HeaderValue::from_str(&decision.remaining.to_string()) {
        resp.headers_mut()
            .insert(HeaderName::from_static(RATE_LIMIT_REMAINING_HEADER), v);
    }
    Ok(resp)
}
