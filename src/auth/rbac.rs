use std::sync::Arc;

use axum::{
    extract::{FromRequestParts, Request},
    http::{header, request::Parts},
    middleware::Next,
    response::Response,
};
use axum_extra::extract::CookieJar;
use uuid::Uuid;

use crate::auth::jwt::{Claims, JwtService};
use crate::error::AppError;

/// Identitas pengguna terautentikasi yang diekstrak dari JWT (`Authorization: Bearer` atau `HttpOnly Cookie`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthUser {
    pub user_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub role: String,
    pub token_id: Uuid,
}

impl From<Claims> for AuthUser {
    fn from(c: Claims) -> Self {
        Self {
            user_id: c.sub,
            tenant_id: c.tid,
            role: c.role,
            token_id: c.jti,
        }
    }
}

impl AuthUser {
    /// Memastikan pengguna memiliki salah satu role yang diizinkan (`403 FORBIDDEN` jika tidak).
    pub fn ensure_role(&self, allowed_roles: &[&str]) -> Result<(), AppError> {
        if allowed_roles.iter().any(|r| self.role.eq_ignore_ascii_case(r)) {
            Ok(())
        } else {
            Err(AppError::Forbidden(
                "Anda tidak memiliki hak akses untuk tindakan ini.".into(),
            ))
        }
    }

    /// Memastikan pengguna terikat pada sebuah tenant/outlet.
    pub fn require_tenant_id(&self) -> Result<Uuid, AppError> {
        self.tenant_id.ok_or_else(|| {
            AppError::Forbidden("Aksi ini memerlukan konteks outlet/tenant.".into())
        })
    }
}

/// Ekstraksi `AuthUser` langsung dari request (membutuhkan `Extension<Arc<JwtService>>` pada router,
/// atau sudah disisipkan oleh `auth_middleware`).
impl<S> FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        if let Some(existing) = parts.extensions.get::<AuthUser>() {
            return Ok(existing.clone());
        }

        let jwt = parts
            .extensions
            .get::<Arc<JwtService>>()
            .cloned()
            .ok_or_else(|| {
                AppError::Internal("JwtService extension belum dipasang pada router".into())
            })?;

        extract_user_from_parts(parts, state, &jwt).await
    }
}

async fn extract_user_from_parts<S: Send + Sync>(
    parts: &mut Parts,
    state: &S,
    jwt: &JwtService,
) -> Result<AuthUser, AppError> {
    // 1. Prioritaskan Authorization: Bearer <token>
    if let Some(auth_header) = parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(token) = auth_header.strip_prefix("Bearer ").map(str::trim) {
            if !token.is_empty() {
                let claims = jwt.verify_access_token(token)?;
                return Ok(AuthUser::from(claims));
            }
        }
    }

    // 2. Fallback ke HttpOnly Cookie (untuk Web Dashboard & KDS)
    let jar = CookieJar::from_request_parts(parts, state)
        .await
        .map_err(|_| AppError::Unauthorized("Gagal membaca cookie autentikasi".into()))?;

    if let Some(cookie) = jar.get(&jwt.config().access_cookie_name) {
        let token = cookie.value().trim();
        if !token.is_empty() {
            let claims = jwt.verify_access_token(token)?;
            return Ok(AuthUser::from(claims));
        }
    }

    Err(AppError::Unauthorized(
        "Autentikasi diperlukan (Bearer token atau cookie tidak ditemukan).".into(),
    ))
}

/// Middleware RBAC: memverifikasi autentikasi JWT + membatasi akses berdasarkan daftar role.
pub async fn require_roles_middleware(
    allowed_roles: Arc<Vec<String>>,
    jwt: Arc<JwtService>,
    mut req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let token_opt = extract_token_from_request(&req, &jwt);
    let token = token_opt.ok_or_else(|| {
        AppError::Unauthorized("Autentikasi diperlukan untuk mengakses endpoint ini.".into())
    })?;

    let claims = jwt.verify_access_token(&token)?;
    let user = AuthUser::from(claims);

    let allowed = allowed_roles
        .iter()
        .any(|r| user.role.eq_ignore_ascii_case(r));
    if !allowed {
        return Err(AppError::Forbidden(
            "Role Anda tidak diizinkan mengakses endpoint ini.".into(),
        ));
    }

    req.extensions_mut().insert(user);
    Ok(next.run(req).await)
}

fn extract_token_from_request(req: &Request, jwt: &JwtService) -> Option<String> {
    if let Some(auth_header) = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(token) = auth_header.strip_prefix("Bearer ").map(str::trim) {
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }

    let jar = CookieJar::from_headers(req.headers());
    jar.get(&jwt.config().access_cookie_name)
        .map(|c| c.value().trim().to_string())
        .filter(|s| !s.is_empty())
}
