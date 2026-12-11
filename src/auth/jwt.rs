use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum_extra::extract::cookie::{Cookie, SameSite};
use chrono::{Duration, Utc};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::AppError;

pub const DEFAULT_ACCESS_COOKIE_NAME: &str = "rakit_access_token";
pub const DEFAULT_REFRESH_COOKIE_NAME: &str = "rakit_refresh_token";

/// Jenis token JWT agar refresh token tidak pernah bisa disalahgunakan sebagai access token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenType {
    Access,
    Refresh,
}

/// Payload klaim standar JWT `rakit_be_rust`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claims {
    /// Subject (`user_id`).
    pub sub: Uuid,
    /// Tenant / Outlet ID (`None` untuk `superadmin` lintas-tenant).
    pub tid: Option<Uuid>,
    /// Role pengguna (misal `superadmin`, `owner`, `cashier`, `kitchen`).
    pub role: String,
    /// Tipe token (`access` / `refresh`).
    pub typ: TokenType,
    /// JWT ID unik (`UUIDv7`).
    pub jti: Uuid,
    /// Issued-at (epoch detik).
    pub iat: i64,
    /// Expiry (epoch detik).
    pub exp: i64,
}

/// Konfigurasi `JwtService`.
#[derive(Debug, Clone)]
pub struct JwtConfig {
    pub secret: String,
    pub issuer: String,
    pub access_ttl_secs: i64,
    pub refresh_ttl_secs: i64,
    pub access_cookie_name: String,
    pub refresh_cookie_name: String,
    pub cookie_secure: bool,
}

impl JwtConfig {
    pub fn new(secret: impl Into<String>, issuer: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            issuer: issuer.into(),
            access_ttl_secs: 15 * 60,            // 15 menit
            refresh_ttl_secs: 7 * 24 * 60 * 60,  // 7 hari
            access_cookie_name: DEFAULT_ACCESS_COOKIE_NAME.to_string(),
            refresh_cookie_name: DEFAULT_REFRESH_COOKIE_NAME.to_string(),
            cookie_secure: true,
        }
    }
}

/// Layanan penerbitan, verifikasi JWT, dan pembuatan `HttpOnly Cookie`.
#[derive(Clone)]
pub struct JwtService {
    config: JwtConfig,
    encoding_key: EncodingKey,
    decoding_key: DecodingKey,
}

impl JwtService {
    pub fn new(config: JwtConfig) -> Result<Self, AppError> {
        if config.secret.len() < 32 {
            return Err(AppError::Internal(
                "JWT secret wajib minimal 32 karakter".to_string(),
            ));
        }
        let encoding_key = EncodingKey::from_secret(config.secret.as_bytes());
        let decoding_key = DecodingKey::from_secret(config.secret.as_bytes());
        Ok(Self {
            config,
            encoding_key,
            decoding_key,
        })
    }

    pub fn config(&self) -> &JwtConfig {
        &self.config
    }

    pub fn issue_access_token(
        &self,
        user_id: Uuid,
        tenant_id: Option<Uuid>,
        role: impl Into<String>,
    ) -> Result<String, AppError> {
        self.issue_token(
            user_id,
            tenant_id,
            role.into(),
            TokenType::Access,
            self.config.access_ttl_secs,
        )
    }

    pub fn issue_refresh_token(
        &self,
        user_id: Uuid,
        tenant_id: Option<Uuid>,
        role: impl Into<String>,
    ) -> Result<String, AppError> {
        self.issue_token(
            user_id,
            tenant_id,
            role.into(),
            TokenType::Refresh,
            self.config.refresh_ttl_secs,
        )
    }

    fn issue_token(
        &self,
        user_id: Uuid,
        tenant_id: Option<Uuid>,
        role: String,
        typ: TokenType,
        ttl_secs: i64,
    ) -> Result<String, AppError> {
        let now = Utc::now();
        let exp = now + Duration::seconds(ttl_secs);

        #[derive(Serialize)]
        struct WireClaims<'a> {
            iss: &'a str,
            #[serde(flatten)]
            inner: Claims,
        }

        let claims = WireClaims {
            iss: &self.config.issuer,
            inner: Claims {
                sub: user_id,
                tid: tenant_id,
                role,
                typ,
                jti: Uuid::now_v7(),
                iat: now.timestamp(),
                exp: exp.timestamp(),
            },
        };

        encode(&Header::new(Algorithm::HS256), &claims, &self.encoding_key)
            .map_err(|e| AppError::Internal(format!("Gagal menandatangani JWT: {e}")))
    }

    pub fn verify_access_token(&self, token: &str) -> Result<Claims, AppError> {
        self.verify_token(token, TokenType::Access)
    }

    pub fn verify_refresh_token(&self, token: &str) -> Result<Claims, AppError> {
        self.verify_token(token, TokenType::Refresh)
    }

    fn verify_token(&self, token: &str, expected_type: TokenType) -> Result<Claims, AppError> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_issuer(&[&self.config.issuer]);
        validation.leeway = 10;

        let data = decode::<Claims>(token, &self.decoding_key, &validation)
            .map_err(|_| AppError::Unauthorized("Token tidak valid atau telah kedaluwarsa".into()))?;

        if data.claims.typ != expected_type {
            return Err(AppError::Unauthorized("Tipe token tidak sesuai".into()));
        }

        Ok(data.claims)
    }

    /// Membuat `HttpOnly` cookie untuk access token.
    pub fn build_access_cookie(&self, token: String) -> Cookie<'static> {
        build_auth_cookie(
            self.config.access_cookie_name.clone(),
            token,
            self.config.access_ttl_secs,
            self.config.cookie_secure,
        )
    }

    /// Membuat `HttpOnly` cookie untuk refresh token.
    pub fn build_refresh_cookie(&self, token: String) -> Cookie<'static> {
        build_auth_cookie(
            self.config.refresh_cookie_name.clone(),
            token,
            self.config.refresh_ttl_secs,
            self.config.cookie_secure,
        )
    }

    /// Membuat cookie penghapus saat logout.
    pub fn clear_access_cookie(&self) -> Cookie<'static> {
        build_clear_cookie(
            self.config.access_cookie_name.clone(),
            self.config.cookie_secure,
        )
    }

    pub fn clear_refresh_cookie(&self) -> Cookie<'static> {
        build_clear_cookie(
            self.config.refresh_cookie_name.clone(),
            self.config.cookie_secure,
        )
    }
}

pub fn build_auth_cookie(
    name: String,
    value: String,
    max_age_secs: i64,
    secure: bool,
) -> Cookie<'static> {
    Cookie::build((name, value))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(secure)
        .max_age(time::Duration::seconds(max_age_secs))
        .build()
}

pub fn build_clear_cookie(name: String, secure: bool) -> Cookie<'static> {
    Cookie::build((name, String::new()))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(secure)
        .max_age(time::Duration::ZERO)
        .build()
}

/// Hash password menggunakan **Argon2id** secara non-blocking (`spawn_blocking`).
pub async fn hash_password(password: String) -> Result<String, AppError> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|e| AppError::Internal(format!("Gagal hashing password: {e}")))
    })
    .await
    .map_err(|e| AppError::Internal(format!("Join error hashing password: {e}")))?
}

/// Verifikasi password terhadap hash Argon2id secara non-blocking (`spawn_blocking`).
pub async fn verify_password(password: String, password_hash: String) -> Result<bool, AppError> {
    tokio::task::spawn_blocking(move || {
        let parsed = PasswordHash::new(&password_hash)
            .map_err(|_| AppError::Internal("Format password hash tidak valid".into()))?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    })
    .await
    .map_err(|e| AppError::Internal(format!("Join error verifikasi password: {e}")))?
}
