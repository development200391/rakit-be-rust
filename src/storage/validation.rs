use uuid::Uuid;

use crate::error::AppError;

pub const DEFAULT_MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024; // 5 MiB

/// Tipe gambar yang diizinkan secara default (mendeteksi lewat *magic bytes*, bukan hanya ekstensi).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedImageType {
    WebP,
    Png,
    Jpeg,
}

impl DetectedImageType {
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::WebP => "image/webp",
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::WebP => "webp",
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

/// Mendeteksi tipe gambar asli berdasarkan *magic bytes* file untuk mencegah pemalsuan `Content-Type`
/// (misal file HTML/script yang disamarkan sebagai `.webp`).
pub fn sniff_image_type(bytes: &[u8]) -> Option<DetectedImageType> {
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(DetectedImageType::WebP);
    }
    if bytes.len() >= 8 && bytes[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some(DetectedImageType::Png);
    }
    if bytes.len() >= 3 && bytes[0..3] == [0xFF, 0xD8, 0xFF] {
        return Some(DetectedImageType::Jpeg);
    }
    None
}

/// Memvalidasi ukuran file, daftar MIME yang diizinkan, dan *magic bytes* gambar asli.
pub fn validate_image_upload(
    bytes: &[u8],
    claimed_mime: Option<&str>,
    max_bytes: usize,
) -> Result<DetectedImageType, AppError> {
    if bytes.is_empty() {
        return Err(AppError::BadRequest("File upload tidak boleh kosong.".into()));
    }
    if bytes.len() > max_bytes {
        return Err(AppError::BadRequest(format!(
            "Ukuran file melebihi batas maksimal ({} bytes).",
            max_bytes
        )));
    }

    let detected = sniff_image_type(bytes).ok_or_else(|| {
        AppError::BadRequest(
            "Format gambar tidak valid. Hanya mendukung WebP, PNG, atau JPEG asli.".into(),
        )
    })?;

    if let Some(claimed) = claimed_mime.map(str::trim).filter(|s| !s.is_empty()) {
        let normalized = claimed.to_ascii_lowercase();
        let compatible = normalized == detected.mime_type()
            || (detected == DetectedImageType::Jpeg && normalized == "image/jpg");
        if !compatible {
            return Err(AppError::BadRequest(format!(
                "Content-Type '{}' tidak sesuai dengan isi file asli ('{}').",
                claimed,
                detected.mime_type()
            )));
        }
    }

    Ok(detected)
}

/// Membuat object key terisolasi per tenant (`tenants/{tenant_id}/{folder}/{uuidv7}.{ext}`).
pub fn build_tenant_object_key(tenant_id: Uuid, folder: &str, ext: &str) -> Result<String, AppError> {
    let clean_folder = folder.trim().trim_matches('/');
    if clean_folder.is_empty()
        || clean_folder.contains("..")
        || !clean_folder
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/'))
    {
        return Err(AppError::BadRequest("Nama folder storage tidak valid".into()));
    }

    let clean_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if clean_ext.is_empty() || !clean_ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(AppError::BadRequest("Ekstensi file tidak valid".into()));
    }

    Ok(format!(
        "tenants/{tenant_id}/{clean_folder}/{}.{clean_ext}",
        Uuid::now_v7()
    ))
}
