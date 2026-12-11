use std::env;

use uuid::Uuid;

use rakit_be_rust::prelude::*;

/// Payload minimal valid WebP (12-byte RIFF/WEBP header + VP8 chunk).
fn sample_webp_bytes() -> Vec<u8> {
    let mut b = Vec::from(&b"RIFF\x14\x00\x00\x00WEBPVP8 \x08\x00\x00\x00\x00\x00\x00\x00"[..]);
    b.extend_from_slice(&[0u8; 4]);
    b
}

#[test]
fn magic_byte_validation_blocks_spoofed_uploads_and_builds_safe_tenant_keys() {
    let webp = sample_webp_bytes();
    assert_eq!(sniff_image_type(&webp), Some(DetectedImageType::WebP));
    assert_eq!(
        validate_image_upload(&webp, Some("image/webp"), DEFAULT_MAX_UPLOAD_BYTES).unwrap(),
        DetectedImageType::WebP
    );

    // Anti-spoofing: script HTML yang menyamar dengan Content-Type image/webp WAJIB ditolak!
    let spoofed_html = b"<script>alert('xss')</script>".to_vec();
    assert!(validate_image_upload(&spoofed_html, Some("image/webp"), DEFAULT_MAX_UPLOAD_BYTES).is_err());

    // Mismatch claimed Content-Type vs magic bytes asli (WebP diklaim PNG) ditolak!
    assert!(validate_image_upload(&webp, Some("image/png"), DEFAULT_MAX_UPLOAD_BYTES).is_err());

    // PNG & JPEG magic bytes valid
    let png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x01];
    assert_eq!(
        validate_image_upload(&png, Some("image/png"), 1024).unwrap(),
        DetectedImageType::Png
    );
    let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
    assert_eq!(
        validate_image_upload(&jpeg, Some("image/jpeg"), 1024).unwrap(),
        DetectedImageType::Jpeg
    );

    // Melebihi batas ukuran ditolak
    assert!(validate_image_upload(&webp, Some("image/webp"), 10).is_err());

    // Path traversal pada folder ditolak
    let tid = Uuid::now_v7();
    assert!(build_tenant_object_key(tid, "../etc", "webp").is_err());
    let key = build_tenant_object_key(tid, "menu", "webp").unwrap();
    assert!(key.starts_with(&format!("tenants/{tid}/menu/")));
    assert!(key.ends_with(".webp"));
}

#[test]
fn presigned_url_contains_valid_aws_sigv4_query_params() {
    let client = S3StorageClient::new(StorageConfig::minio_local(
        "http://127.0.0.1:9000",
        "mejaq-media",
        "minioadmin",
        "minioadmin123",
    ))
    .unwrap();

    let url = client
        .presign_get_url("tenants/t1/menu/sample.webp", 300)
        .unwrap();

    assert!(url.starts_with("http://127.0.0.1:9000/mejaq-media/tenants/t1/menu/sample.webp?"));
    assert!(url.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"));
    assert!(url.contains("X-Amz-Expires=300"));
    assert!(url.contains("X-Amz-SignedHeaders=host"));
    assert!(url.contains("X-Amz-Signature="));
}

#[test]
fn object_key_from_url_round_trips_public_urls_and_rejects_foreign_or_unsafe_keys() {
    let direct = S3StorageClient::new(StorageConfig::minio_local(
        "http://127.0.0.1:9000",
        "mejaq-media",
        "minioadmin",
        "minioadmin123",
    ))
    .unwrap();
    let key = "tenants/t1/menu/0190.webp";
    let url = direct.public_url(key);
    assert_eq!(url, "http://127.0.0.1:9000/mejaq-media/tenants/t1/menu/0190.webp");
    assert_eq!(direct.object_key_from_url(&url).as_deref(), Some(key));

    let mut cdn_cfg = StorageConfig::minio_local("http://rustfs:9000", "media", "a", "b");
    cdn_cfg.public_base_url = Some("https://cdn.example.test/media/".into());
    let cdn = S3StorageClient::new(cdn_cfg).unwrap();
    let cdn_url = cdn.public_url(key);
    assert_eq!(cdn_url, "https://cdn.example.test/media/tenants/t1/menu/0190.webp");
    assert_eq!(cdn.object_key_from_url(&cdn_url).as_deref(), Some(key));

    for foreign in [
        "https://evil.example.test/media/tenants/t1/menu/0190.webp",
        "https://cdn.example.test/mediax/tenants/t1/menu/0190.webp",
        "https://cdn.example.test/media",
        "https://cdn.example.test/media/",
        "https://cdn.example.test/media/tenants/../secret.webp",
        "https://cdn.example.test/media/tenants/t1/%2e%2e/x.webp",
        "https://cdn.example.test/media/tenants/t1/a.webp?x=1",
        "https://cdn.example.test/media//etc/passwd",
    ] {
        assert_eq!(cdn.object_key_from_url(foreign), None, "{foreign}");
    }
}

#[test]
fn public_read_policy_allows_only_get_object_under_prefix() {
    let json = public_read_policy_json("mejaq-media", "tenants/").unwrap();
    let policy: serde_json::Value = serde_json::from_str(&json).unwrap();
    let statement = &policy["Statement"][0];
    assert_eq!(statement["Effect"], "Allow");
    assert_eq!(statement["Action"], serde_json::json!(["s3:GetObject"]));
    assert_eq!(
        statement["Resource"],
        serde_json::json!(["arn:aws:s3:::mejaq-media/tenants/*"])
    );

    for bad in ["tenants/*", "../", "a\"b", "x%2f", "a/../b"] {
        assert!(public_read_policy_json("mejaq-media", bad).is_err(), "{bad}");
    }
}

/// Live: policy publik membuat objek di bawah prefix bisa diunduh tanpa tanda tangan,
/// sementara objek di luar prefix tetap `403`.
#[tokio::test]
async fn live_public_read_policy_exposes_only_the_prefix() {
    let Ok(endpoint) = env::var("TEST_S3_ENDPOINT") else {
        eprintln!("Melewati live public policy test (TEST_S3_ENDPOINT tidak diset)");
        return;
    };
    let access_key = env::var("TEST_S3_ACCESS_KEY").unwrap_or_else(|_| "minioadmin".into());
    let secret_key = env::var("TEST_S3_SECRET_KEY").unwrap_or_else(|_| "minioadmin123".into());
    let bucket = format!("rakit-pub-{}", &Uuid::now_v7().simple().to_string()[..12]);
    let client = S3StorageClient::new(StorageConfig::minio_local(
        endpoint, bucket, access_key, secret_key,
    ))
    .expect("create S3 client");
    client.ensure_bucket_exists().await.expect("bucket");

    let payload = sample_webp_bytes();
    let public = client
        .put_validated_image(Uuid::now_v7(), "menu", payload.clone(), Some("image/webp"))
        .await
        .expect("upload public");
    let private = client
        .put_object("private/secret.webp", payload.clone(), "image/webp")
        .await
        .expect("upload private");

    let before = reqwest::get(&public.url).await.expect("anon get before");
    assert_eq!(before.status(), reqwest::StatusCode::FORBIDDEN, "bucket private by default");

    client
        .put_public_read_policy("tenants/")
        .await
        .expect("put policy");
    client.put_public_read_policy("tenants/").await.expect("policy is idempotent");

    let after = reqwest::get(&public.url).await.expect("anon get after");
    assert!(after.status().is_success(), "public prefix: {}", after.status());
    assert_eq!(after.bytes().await.unwrap().to_vec(), payload);

    let outside = reqwest::get(&private.url).await.expect("anon get outside");
    assert_eq!(outside.status(), reqwest::StatusCode::FORBIDDEN, "outside prefix stays private");

    let listing = reqwest::get(client.public_url("").trim_end_matches('/'))
        .await
        .expect("anon list");
    assert!(!listing.status().is_success(), "listing must stay private");

    assert_eq!(client.object_key_from_url(&public.url).as_deref(), Some(public.key.as_str()));
    client.delete_object(&public.key).await.expect("cleanup public");
    client.delete_object(&private.key).await.expect("cleanup private");
}

/// Integration test langsung terhadap server **MinIO / S3** nyata:
/// `ensure_bucket_exists` -> `ping` -> `put_validated_image` -> `get_object`
/// -> HTTP GET via `presign_get_url` (tanpa header auth!) -> `delete_object` -> verifikasi 404.
#[tokio::test]
async fn live_minio_upload_download_presigned_url_and_delete() {
    let Ok(endpoint) = env::var("TEST_S3_ENDPOINT") else {
        eprintln!("Melewati live_minio test (TEST_S3_ENDPOINT tidak diset)");
        return;
    };

    let access_key = env::var("TEST_S3_ACCESS_KEY").unwrap_or_else(|_| "minioadmin".into());
    let secret_key = env::var("TEST_S3_SECRET_KEY").unwrap_or_else(|_| "minioadmin123".into());
    let bucket = format!("rakit-test-{}", &Uuid::now_v7().simple().to_string()[..12]);

    let cfg = StorageConfig::minio_local(endpoint, bucket, access_key, secret_key);
    let client = S3StorageClient::new(cfg).expect("create S3 client");

    // 1. Auto-create bucket + ping readiness
    client
        .ensure_bucket_exists()
        .await
        .expect("ensure_bucket_exists");
    client.ping().await.expect("ping bucket");

    // 2. Upload validated WebP image scoped to tenant
    let tenant_id = Uuid::now_v7();
    let payload = sample_webp_bytes();
    let uploaded = client
        .put_validated_image(tenant_id, "menu", payload.clone(), Some("image/webp"))
        .await
        .expect("upload webp");

    assert!(uploaded.key.starts_with(&format!("tenants/{tenant_id}/menu/")));
    assert_eq!(uploaded.size_bytes, payload.len());
    assert_eq!(uploaded.content_type, "image/webp");
    assert!(uploaded.etag.is_some());

    // 3. Authenticated GET returns exact uploaded bytes
    let (downloaded, ct) = client
        .get_object(&uploaded.key)
        .await
        .expect("get_object")
        .expect("object exists");
    assert_eq!(downloaded, payload);
    assert_eq!(ct.as_deref(), Some("image/webp"));

    // 4. Presigned GET URL works with a plain unauthenticated HTTP client!
    let presigned = client
        .presign_get_url(&uploaded.key, 120)
        .expect("presign_get_url");
    let plain_res = reqwest::get(&presigned).await.expect("fetch presigned URL");
    assert!(
        plain_res.status().is_success(),
        "Presigned URL harus sukses 200 OK, dapat: {}",
        plain_res.status()
    );
    let plain_bytes = plain_res.bytes().await.unwrap().to_vec();
    assert_eq!(plain_bytes, payload);

    // 5. Delete object -> subsequent get_object returns None
    client
        .delete_object(&uploaded.key)
        .await
        .expect("delete_object");
    assert!(client
        .get_object(&uploaded.key)
        .await
        .expect("get after delete")
        .is_none());
}
