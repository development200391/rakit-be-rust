use std::time::Duration;

use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use reqwest::{header, Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::error::AppError;
use crate::storage::validation::{
    build_tenant_object_key, validate_image_upload, DEFAULT_MAX_UPLOAD_BYTES,
};

type HmacSha256 = Hmac<Sha256>;

const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// Konfigurasi Object Storage yang kompatibel dengan **MinIO (lokal)**, **Cloudflare R2**, & **AWS S3**.
#[derive(Debug, Clone)]
pub struct StorageConfig {
    /// Endpoint S3/MinIO (contoh lokal: `http://minio:9000`, R2: `https://<account>.r2.cloudflarestorage.com`).
    pub endpoint: String,
    /// Region S3 (MinIO default: `us-east-1`, Cloudflare R2: `auto`).
    pub region: String,
    /// Nama bucket penyimpanan media.
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    /// Opsional URL publik CDN/domain untuk menyusun URL objek (contoh: `https://cdn.mejaq.app`).
    pub public_base_url: Option<String>,
    /// Gunakan path-style (`{endpoint}/{bucket}/{key}`). Wajib `true` untuk MinIO & R2.
    pub path_style: bool,
    pub max_upload_bytes: usize,
}

impl StorageConfig {
    pub fn minio_local(
        endpoint: impl Into<String>,
        bucket: impl Into<String>,
        access_key_id: impl Into<String>,
        secret_access_key: impl Into<String>,
    ) -> Self {
        Self {
            endpoint: endpoint.into(),
            region: "us-east-1".to_string(),
            bucket: bucket.into(),
            access_key_id: access_key_id.into(),
            secret_access_key: secret_access_key.into(),
            public_base_url: None,
            path_style: true,
            max_upload_bytes: DEFAULT_MAX_UPLOAD_BYTES,
        }
    }
}

/// Metadata objek hasil upload ke S3/MinIO/R2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadedObject {
    pub key: String,
    pub url: String,
    pub size_bytes: usize,
    pub content_type: String,
    pub etag: Option<String>,
}

/// Klien Object Storage S3/MinIO/R2 pure-Rust berbasis **AWS Signature Version 4**.
#[derive(Clone)]
pub struct S3StorageClient {
    http: Client,
    config: StorageConfig,
    endpoint_url: Url,
}

impl S3StorageClient {
    pub fn new(config: StorageConfig) -> Result<Self, AppError> {
        let endpoint_url = Url::parse(config.endpoint.trim_end_matches('/'))
            .map_err(|e| AppError::Internal(format!("STORAGE endpoint URL tidak valid: {e}")))?;

        if config.bucket.trim().is_empty() {
            return Err(AppError::Internal("STORAGE bucket wajib diisi".into()));
        }

        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| AppError::Internal(format!("Gagal membuat HTTP client storage: {e}")))?;

        Ok(Self {
            http,
            config,
            endpoint_url,
        })
    }

    pub fn config(&self) -> &StorageConfig {
        &self.config
    }

    /// Membentuk URL publik (menggunakan `public_base_url` jika dikonfigurasi, atau endpoint langsung).
    pub fn public_url(&self, object_key: &str) -> String {
        let key = object_key.trim_start_matches('/');
        if let Some(base) = &self.config.public_base_url {
            return format!("{}/{}", base.trim_end_matches('/'), key);
        }
        let (url, _, _) = self.build_target(Some(key));
        url
    }

    /// Kebalikan `public_url`: mengambil object key dari URL publik milik bucket ini.
    ///
    /// Mengembalikan `None` bila URL bukan milik bucket/CDN ini atau key tidak aman
    /// (kosong, mengandung `..`, `%`, `?`, `#`, atau `\`), sehingga aman dipakai sebelum
    /// `delete_object` untuk membersihkan file lama.
    pub fn object_key_from_url(&self, url: &str) -> Option<String> {
        let base = match &self.config.public_base_url {
            Some(base) => base.trim_end_matches('/').to_string(),
            None => self.build_target(None).0,
        };
        let key = url.strip_prefix(&base)?.strip_prefix('/')?;
        let unsafe_key = key.is_empty()
            || key.starts_with('/')
            || key.split('/').any(|segment| segment == ".." || segment == ".")
            || key.contains(['%', '?', '#', '\\']);
        (!unsafe_key).then(|| key.to_string())
    }

    /// Memasang bucket policy baca anonim (`s3:GetObject`) untuk objek berawalan `prefix`
    /// (misal `tenants/`). Tanpa `s3:ListBucket`, jadi isi bucket tidak bisa didaftar.
    ///
    /// Untuk RustFS / MinIO / AWS S3. **Menimpa** seluruh policy bucket yang ada. Cloudflare R2
    /// tidak mendukung API ini: gunakan *public bucket* / custom domain R2 dan jangan panggil.
    pub async fn put_public_read_policy(&self, prefix: &str) -> Result<(), AppError> {
        let policy = public_read_policy_json(&self.config.bucket, prefix)?;
        let res = self
            .send_signed(
                Method::PUT,
                None,
                Some("policy="),
                policy.into_bytes(),
                Some("application/json"),
                None,
            )
            .await?;
        if res.status().is_success() {
            return Ok(());
        }
        let status = res.status();
        let err_body = res.text().await.unwrap_or_default();
        Err(AppError::Internal(format!(
            "Gagal memasang policy baca publik bucket '{}' (HTTP {status}): {err_body}",
            self.config.bucket
        )))
    }

    /// Memastikan bucket sudah tersedia (`HEAD /{bucket}`, lalu `PUT /{bucket}` jika 404).
    /// Sangat praktis untuk inisialisasi otomatis bucket MinIO di lokal/CI.
    pub async fn ensure_bucket_exists(&self) -> Result<(), AppError> {
        let head_res = self
            .send_signed(Method::HEAD, None, None, Vec::new(), None, None)
            .await?;

        if head_res.status().is_success() {
            return Ok(());
        }

        if head_res.status() == StatusCode::NOT_FOUND {
            let create_res = self
                .send_signed(Method::PUT, None, None, Vec::new(), None, None)
                .await?;
            if create_res.status().is_success() || create_res.status() == StatusCode::CONFLICT {
                return Ok(());
            }
            let status = create_res.status();
            let text = create_res.text().await.unwrap_or_default();
            return Err(AppError::Internal(format!(
                "Gagal membuat bucket '{}' (HTTP {}): {}",
                self.config.bucket, status, text
            )));
        }

        Err(AppError::ServiceUnavailable(format!(
            "Gagal mengecek bucket '{}' (HTTP {})",
            self.config.bucket,
            head_res.status()
        )))
    }

    /// Ping kesiapan bucket untuk endpoint `/ready`.
    pub async fn ping(&self) -> Result<(), AppError> {
        let res = self
            .send_signed(Method::HEAD, None, None, Vec::new(), None, None)
            .await
            .map_err(|e| AppError::ServiceUnavailable(format!("Storage tidak dapat dijangkau: {e}")))?;

        if res.status().is_success() {
            Ok(())
        } else {
            Err(AppError::ServiceUnavailable(format!(
                "Storage bucket '{}' mengembalikan HTTP {}",
                self.config.bucket,
                res.status()
            )))
        }
    }

    /// Mengunggah objek mentah dengan `Cache-Control: public, max-age=31536000, immutable`.
    pub async fn put_object(
        &self,
        object_key: &str,
        bytes: Vec<u8>,
        content_type: &str,
    ) -> Result<UploadedObject, AppError> {
        let key = object_key.trim_start_matches('/').to_string();
        let size_bytes = bytes.len();

        let res = self
            .send_signed(
                Method::PUT,
                Some(&key),
                None,
                bytes,
                Some(content_type),
                Some("public, max-age=31536000, immutable"),
            )
            .await?;

        if !res.status().is_success() {
            let status = res.status();
            let err_body = res.text().await.unwrap_or_default();
            return Err(AppError::Internal(format!(
                "Upload storage gagal untuk '{key}' (HTTP {status}): {err_body}"
            )));
        }

        let etag = res
            .headers()
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim_matches('"').to_string());

        Ok(UploadedObject {
            url: self.public_url(&key),
            key,
            size_bytes,
            content_type: content_type.to_string(),
            etag,
        })
    }

    /// Memvalidasi gambar (*magic bytes* WebP/PNG/JPEG + batas ukuran) lalu mengunggahnya ke path terisolasi tenant
    /// (`tenants/{tenant_id}/{folder}/{uuidv7}.{ext}`).
    pub async fn put_validated_image(
        &self,
        tenant_id: Uuid,
        folder: &str,
        bytes: Vec<u8>,
        claimed_mime: Option<&str>,
    ) -> Result<UploadedObject, AppError> {
        let detected = validate_image_upload(&bytes, claimed_mime, self.config.max_upload_bytes)?;
        let key = build_tenant_object_key(tenant_id, folder, detected.extension())?;
        self.put_object(&key, bytes, detected.mime_type()).await
    }

    /// Mengunduh objek dari S3/MinIO (`None` jika 404).
    pub async fn get_object(
        &self,
        object_key: &str,
    ) -> Result<Option<(Vec<u8>, Option<String>)>, AppError> {
        let key = object_key.trim_start_matches('/');
        let res = self
            .send_signed(Method::GET, Some(key), None, Vec::new(), None, None)
            .await?;

        if res.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !res.status().is_success() {
            let status = res.status();
            let err_body = res.text().await.unwrap_or_default();
            return Err(AppError::Internal(format!(
                "Get object gagal untuk '{key}' (HTTP {status}): {err_body}"
            )));
        }

        let content_type = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let bytes = res
            .bytes()
            .await
            .map_err(|e| AppError::Internal(format!("Gagal membaca body objek storage: {e}")))?
            .to_vec();

        Ok(Some((bytes, content_type)))
    }

    /// Menghapus objek dari S3/MinIO (idempotent: 204 / 200 / 404 dianggap sukses).
    pub async fn delete_object(&self, object_key: &str) -> Result<(), AppError> {
        let key = object_key.trim_start_matches('/');
        let res = self
            .send_signed(Method::DELETE, Some(key), None, Vec::new(), None, None)
            .await?;

        if res.status().is_success() || res.status() == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            let status = res.status();
            let err_body = res.text().await.unwrap_or_default();
            Err(AppError::Internal(format!(
                "Delete object gagal untuk '{key}' (HTTP {status}): {err_body}"
            )))
        }
    }

    /// Menghasilkan **Presigned GET URL** bertanda tangan AWS SigV4 (berlaku `1..=604800` detik / maks. 7 hari).
    pub fn presign_get_url(
        &self,
        object_key: &str,
        expires_secs: u64,
    ) -> Result<String, AppError> {
        self.presign_get_url_at(object_key, expires_secs, Utc::now())
    }

    pub fn presign_get_url_at(
        &self,
        object_key: &str,
        expires_secs: u64,
        now: DateTime<Utc>,
    ) -> Result<String, AppError> {
        let key = object_key.trim_start_matches('/');
        let clamped_expires = expires_secs.clamp(1, 604_800);
        let (base_url, host_header, canonical_uri) = self.build_target(Some(key));

        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", self.config.region);
        let credential = format!("{}/{credential_scope}", self.config.access_key_id);

        // Parameter query wajib terurut alfabetis sesuai spesifikasi AWS SigV4
        let canonical_query = format!(
            "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential={}&X-Amz-Date={}&X-Amz-Expires={}&X-Amz-SignedHeaders=host",
            aws_uri_encode(&credential, true),
            amz_date,
            clamped_expires
        );

        let canonical_headers = format!("host:{host_header}\n");
        let canonical_request = format!(
            "GET\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\nhost\nUNSIGNED-PAYLOAD"
        );

        let signature = self.sign_canonical_request(
            &canonical_request,
            &amz_date,
            &date_stamp,
            &credential_scope,
        )?;

        Ok(format!("{base_url}?{canonical_query}&X-Amz-Signature={signature}"))
    }

    async fn send_signed(
        &self,
        method: Method,
        object_key: Option<&str>,
        canonical_query: Option<&str>,
        body: Vec<u8>,
        content_type: Option<&str>,
        cache_control: Option<&str>,
    ) -> Result<reqwest::Response, AppError> {
        let (url, host_header, canonical_uri) = self.build_target(object_key);
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", self.config.region);

        let payload_hash = if body.is_empty() {
            EMPTY_SHA256.to_string()
        } else {
            sha256_hex(&body)
        };

        let canonical_headers = format!(
            "host:{host_header}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
        );
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";

        // `canonical_query` wajib sudah ter-encode & terurut (misal `policy=`); dipakai apa adanya di URL.
        let query = canonical_query.unwrap_or_default();
        let canonical_request = format!(
            "{}\n{canonical_uri}\n{query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}",
            method.as_str()
        );
        let url = if query.is_empty() {
            url
        } else {
            format!("{url}?{query}")
        };

        let signature = self.sign_canonical_request(
            &canonical_request,
            &amz_date,
            &date_stamp,
            &credential_scope,
        )?;

        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.config.access_key_id
        );

        let mut req = self
            .http
            .request(method, &url)
            .header(header::HOST, &host_header)
            .header("x-amz-content-sha256", &payload_hash)
            .header("x-amz-date", &amz_date)
            .header(header::AUTHORIZATION, authorization);

        if let Some(ct) = content_type {
            req = req.header(header::CONTENT_TYPE, ct);
        }
        if let Some(cc) = cache_control {
            req = req.header(header::CACHE_CONTROL, cc);
        }

        req.body(body)
            .send()
            .await
            .map_err(|e| AppError::Internal(format!("HTTP error ke storage S3/MinIO: {e}")))
    }

    fn build_target(&self, object_key: Option<&str>) -> (String, String, String) {
        let scheme = self.endpoint_url.scheme();
        let raw_host = self.endpoint_url.host_str().unwrap_or("localhost");
        let port_suffix = match (scheme, self.endpoint_url.port()) {
            ("http", Some(80)) | ("https", Some(443)) | (_, None) => String::new(),
            (_, Some(p)) => format!(":{p}"),
        };

        let encoded_bucket = aws_uri_encode(&self.config.bucket, true);
        let encoded_key = object_key
            .map(|k| aws_uri_encode(k.trim_start_matches('/'), false))
            .unwrap_or_default();

        if self.config.path_style {
            let host_header = format!("{raw_host}{port_suffix}");
            let canonical_uri = if encoded_key.is_empty() {
                format!("/{encoded_bucket}")
            } else {
                format!("/{encoded_bucket}/{encoded_key}")
            };
            let full_url = format!("{scheme}://{host_header}{canonical_uri}");
            (full_url, host_header, canonical_uri)
        } else {
            let host_header = format!("{}.{raw_host}{port_suffix}", self.config.bucket);
            let canonical_uri = if encoded_key.is_empty() {
                "/".to_string()
            } else {
                format!("/{encoded_key}")
            };
            let full_url = format!("{scheme}://{host_header}{canonical_uri}");
            (full_url, host_header, canonical_uri)
        }
    }

    fn sign_canonical_request(
        &self,
        canonical_request: &str,
        amz_date: &str,
        date_stamp: &str,
        credential_scope: &str,
    ) -> Result<String, AppError> {
        let hashed_req = sha256_hex(canonical_request.as_bytes());
        let string_to_sign =
            format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{hashed_req}");

        let k_secret = format!("AWS4{}", self.config.secret_access_key);
        let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes())?;
        let k_region = hmac_sha256(&k_date, self.config.region.as_bytes())?;
        let k_service = hmac_sha256(&k_region, b"s3")?;
        let k_signing = hmac_sha256(&k_service, b"aws4_request")?;
        let sig = hmac_sha256(&k_signing, string_to_sign.as_bytes())?;
        Ok(hex::encode(sig))
    }
}

/// Menyusun JSON bucket policy `s3:GetObject` anonim untuk `arn:aws:s3:::{bucket}/{prefix}*`.
pub fn public_read_policy_json(bucket: &str, prefix: &str) -> Result<String, AppError> {
    let prefix = prefix.trim_start_matches('/');
    let invalid = prefix.contains(['*', '?', '"', '\\', '%'])
        || prefix.split('/').any(|segment| segment == ".." || segment == ".")
        || prefix.chars().any(char::is_control);
    if invalid {
        return Err(AppError::Internal(format!(
            "Prefix policy publik tidak valid: '{prefix}'"
        )));
    }
    let policy = serde_json::json!({
        "Version": "2012-10-17",
        "Statement": [{
            "Sid": "RakitPublicRead",
            "Effect": "Allow",
            "Principal": { "AWS": ["*"] },
            "Action": ["s3:GetObject"],
            "Resource": [format!("arn:aws:s3:::{bucket}/{prefix}*")],
        }],
    });
    serde_json::to_string(&policy)
        .map_err(|e| AppError::Internal(format!("Gagal menyusun policy bucket: {e}")))
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<Vec<u8>, AppError> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|e| AppError::Internal(format!("Gagal menghitung HMAC SigV4: {e}")))?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

/// Percent-encoding sesuai spesifikasi AWS SigV4 (`encode_slash = true` untuk query param, `false` untuk URI path).
fn aws_uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let is_unreserved = byte.is_ascii_alphanumeric()
            || matches!(*byte, b'-' | b'_' | b'.' | b'~')
            || (!encode_slash && *byte == b'/');
        if is_unreserved {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}
