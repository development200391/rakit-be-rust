use std::sync::Arc;

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    middleware,
    routing::get,
    Extension, Router,
};
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

use rakit_be_rust::prelude::*;

const TEST_HEX_KEY_V1: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TEST_HEX_KEY_V2: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

#[test]
fn aes_gcm_secret_cipher_roundtrip_tamper_and_key_rotation() {
    let cipher_v1 = SecretCipher::from_hex("v1", TEST_HEX_KEY_V1).expect("valid v1 key");
    let secret = "xnd_production_secret_key_warung_budi_999";

    let enc1 = cipher_v1.encrypt(secret).unwrap();
    let enc2 = cipher_v1.encrypt(secret).unwrap();
    assert!(enc1.starts_with("v1:"));
    // Nonce acak -> ciphertext berbeda tiap enkripsi
    assert_ne!(enc1, enc2);
    assert_eq!(cipher_v1.decrypt(&enc1).unwrap(), secret);

    // Deteksi modifikasi/tamper
    let mut tampered = enc1.clone();
    tampered.push('A');
    assert!(cipher_v1.decrypt(&tampered).is_err());

    // Rotasi key ke v2 dengan legacy key v1 terdaftar
    let cipher_v2 = SecretCipher::from_hex("v2", TEST_HEX_KEY_V2)
        .unwrap()
        .with_legacy_hex_key("v1", TEST_HEX_KEY_V1)
        .unwrap();

    // Data lama (v1) tetap bisa didekripsi, data baru dienkripsi dengan v2
    assert_eq!(cipher_v2.decrypt(&enc1).unwrap(), secret);
    let enc_v2 = cipher_v2.encrypt(secret).unwrap();
    assert!(enc_v2.starts_with("v2:"));
    assert_eq!(cipher_v2.decrypt(&enc_v2).unwrap(), secret);
}

#[test]
fn hmac_webhook_signature_verification() {
    let secret = b"whsec_mejaq_super_secret";
    let payload = br#"{"order_id":"ORD-1","status":"paid"}"#;

    let sig = sign_hmac_sha256_hex(secret, payload).unwrap();
    assert!(verify_hmac_sha256_hex(secret, payload, &sig).unwrap());
    assert!(verify_hmac_sha256_hex(secret, payload, &format!("sha256={sig}")).unwrap());

    // Tampered payload or wrong signature rejected
    assert!(!verify_hmac_sha256_hex(secret, br#"{"order_id":"ORD-1","status":"free"}"#, &sig).unwrap());
    assert!(!verify_hmac_sha256_hex(secret, payload, "deadbeef").unwrap());
    assert!(!verify_hmac_sha256_hex(secret, payload, "not-even-hex!").unwrap());
}

#[tokio::test]
async fn jwt_tokens_password_hash_and_rbac_middleware() {
    // Reject short secret
    assert!(JwtService::new(JwtConfig::new("too_short", "mejaq")).is_err());

    // Argon2id password hash & verify
    let hashed = hash_password("RahasiaKasir#2026".into()).await.unwrap();
    assert!(verify_password("RahasiaKasir#2026".into(), hashed.clone()).await.unwrap());
    assert!(!verify_password("SalahPassword".into(), hashed).await.unwrap());

    let jwt = Arc::new(
        JwtService::new(JwtConfig::new(
            "super_strong_jwt_secret_minimum_32_characters_long",
            "mejaq-saas",
        ))
        .unwrap(),
    );

    let user_id = Uuid::now_v7();
    let tenant_id = Uuid::now_v7();

    let access = jwt.issue_access_token(user_id, Some(tenant_id), "owner").unwrap();
    let refresh = jwt.issue_refresh_token(user_id, Some(tenant_id), "owner").unwrap();
    let kitchen_access = jwt
        .issue_access_token(Uuid::now_v7(), Some(tenant_id), "kitchen")
        .unwrap();

    // Refresh token MUST NOT be accepted as access token
    assert!(jwt.verify_access_token(&refresh).is_err());
    assert!(jwt.verify_refresh_token(&access).is_err());

    let claims = jwt.verify_access_token(&access).unwrap();
    assert_eq!(claims.sub, user_id);
    assert_eq!(claims.tid, Some(tenant_id));
    assert_eq!(claims.role, "owner");

    // Cookie helper check
    let cookie = jwt.build_access_cookie(access.clone());
    assert_eq!(cookie.http_only(), Some(true));
    assert_eq!(cookie.name(), DEFAULT_ACCESS_COOKIE_NAME);

    // Axum router with RBAC middleware (owner only)
    let allowed = Arc::new(vec!["owner".to_string()]);
    let jwt_mw = Arc::clone(&jwt);
    let admin_route = Router::new()
        .route(
            "/admin/secret",
            get(|user: AuthUser| async move { ApiResponse::ok(user.role) }),
        )
        .layer(middleware::from_fn(move |req, next| {
            require_roles_middleware(Arc::clone(&allowed), Arc::clone(&jwt_mw), req, next)
        }))
        .layer(Extension(Arc::clone(&jwt)));

    // 1. No auth -> 401
    let res = admin_route
        .clone()
        .oneshot(Request::builder().uri("/admin/secret").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // 2. Kitchen role -> 403
    let res = admin_route
        .clone()
        .oneshot(
            Request::builder()
                .uri("/admin/secret")
                .header(header::AUTHORIZATION, format!("Bearer {kitchen_access}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // 3. Owner via Bearer -> 200
    let res = admin_route
        .clone()
        .oneshot(
            Request::builder()
                .uri("/admin/secret")
                .header(header::AUTHORIZATION, format!("Bearer {access}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // 4. Owner via HttpOnly Cookie -> 200
    let res = admin_route
        .oneshot(
            Request::builder()
                .uri("/admin/secret")
                .header(header::COOKIE, format!("{DEFAULT_ACCESS_COOKIE_NAME}={access}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["data"], "owner");
}

#[test]
fn subscription_guard_and_quota_rules() {
    let now = Utc::now();
    let mut tenant = TenantRecord {
        id: Uuid::now_v7(),
        slug: "warung-budi".into(),
        name: "Warung Budi".into(),
        status: SubscriptionStatus::Active,
        expires_at: now + Duration::days(30),
        is_open: true,
        tax_bps: 1000,
        service_charge_bps: 500,
        quota: TenantQuota {
            max_tables: 20,
            max_menus: 50,
        },
        version: 1,
    };

    assert!(validate_subscription(&tenant, now, true).is_ok());

    // Outlet pause order -> 503 for public ordering, Ok for admin dashboard
    tenant.is_open = false;
    assert_eq!(
        validate_subscription(&tenant, now, true).unwrap_err().status_code(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(validate_subscription(&tenant, now, false).is_ok());

    // Expired timestamp -> 403
    tenant.is_open = true;
    tenant.expires_at = now - Duration::minutes(1);
    assert_eq!(
        validate_subscription(&tenant, now, false).unwrap_err().status_code(),
        StatusCode::FORBIDDEN
    );

    // Grace period allowed
    tenant.status = SubscriptionStatus::GracePeriod;
    assert!(validate_subscription(&tenant, now, true).is_ok());

    // Suspended -> 403
    tenant.status = SubscriptionStatus::Suspended;
    assert_eq!(
        validate_subscription(&tenant, now, false).unwrap_err().status_code(),
        StatusCode::FORBIDDEN
    );

    // Quota check
    assert!(ensure_within_quota(19, 20, "meja").is_ok());
    let err = ensure_within_quota(20, 20, "meja").unwrap_err();
    assert_eq!(err.error_code(), "QUOTA_EXCEEDED");
}
