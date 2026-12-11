use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::error::AppError;

type HmacSha256 = Hmac<Sha256>;

/// Menghasilkan signature HMAC-SHA256 dalam format lowercase hex (berguna untuk signing & testing).
pub fn sign_hmac_sha256_hex(secret: &[u8], payload: &[u8]) -> Result<String, AppError> {
    let mut mac = HmacSha256::new_from_slice(secret)
        .map_err(|e| AppError::Internal(format!("Gagal inisialisasi HMAC-SHA256: {e}")))?;
    mac.update(payload);
    Ok(hex::encode(mac.finalize().into_bytes()))
}

/// Memverifikasi signature HMAC-SHA256 (format hex, opsional diawali `sha256=`) secara **constant-time**
/// untuk mencegah *timing attack* pada endpoint webhook Payment Gateway.
pub fn verify_hmac_sha256_hex(
    secret: &[u8],
    payload: &[u8],
    provided_signature: &str,
) -> Result<bool, AppError> {
    let normalized = provided_signature
        .trim()
        .strip_prefix("sha256=")
        .unwrap_or_else(|| provided_signature.trim());

    let Ok(provided_bytes) = hex::decode(normalized) else {
        return Ok(false);
    };

    let mut mac = HmacSha256::new_from_slice(secret)
        .map_err(|e| AppError::Internal(format!("Gagal inisialisasi HMAC-SHA256: {e}")))?;
    mac.update(payload);
    let expected = mac.finalize().into_bytes();

    if expected.len() != provided_bytes.len() {
        return Ok(false);
    }

    Ok(bool::from(expected.as_slice().ct_eq(&provided_bytes)))
}
