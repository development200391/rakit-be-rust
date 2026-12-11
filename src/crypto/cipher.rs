use std::collections::HashMap;

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rand::RngCore;

use crate::error::AppError;

const NONCE_LEN: usize = 12;

/// Enkripsi kolom rahasia di database (misal kredensial Payment Gateway per outlet)
/// berbasis **AES-256-GCM** dengan dukungan **rotasi key** (`{key_id}:{base64(nonce || ciphertext)}`).
#[derive(Clone)]
pub struct SecretCipher {
    active_key_id: String,
    keys: HashMap<String, [u8; 32]>,
}

impl SecretCipher {
    /// Membuat cipher dengan satu key aktif (`32 byte`, misalnya dari 64 karakter hex atau 32-byte raw).
    pub fn new(active_key_id: impl Into<String>, key: [u8; 32]) -> Self {
        let id = active_key_id.into();
        let mut keys = HashMap::new();
        keys.insert(id.clone(), key);
        Self {
            active_key_id: id,
            keys,
        }
    }

    /// Membuat cipher dari string hex 64 karakter (32 byte).
    pub fn from_hex(active_key_id: impl Into<String>, hex_key: &str) -> Result<Self, AppError> {
        let key = decode_32_byte_hex(hex_key)?;
        Ok(Self::new(active_key_id, key))
    }

    /// Mendaftarkan key lama agar ciphertext lama tetap bisa didekripsi saat rotasi key.
    pub fn with_legacy_key(mut self, key_id: impl Into<String>, key: [u8; 32]) -> Self {
        self.keys.insert(key_id.into(), key);
        self
    }

    /// Mendaftarkan key lama dalam format hex 64 karakter.
    pub fn with_legacy_hex_key(
        self,
        key_id: impl Into<String>,
        hex_key: &str,
    ) -> Result<Self, AppError> {
        let key = decode_32_byte_hex(hex_key)?;
        Ok(self.with_legacy_key(key_id, key))
    }

    /// Mengenkripsi plaintext UTF-8 menjadi string terformat `{key_id}:{base64(nonce || ciphertext)}`.
    pub fn encrypt(&self, plaintext: &str) -> Result<String, AppError> {
        let key = self
            .keys
            .get(&self.active_key_id)
            .ok_or_else(|| AppError::Internal("Active encryption key tidak ditemukan".into()))?;

        let cipher = Aes256Gcm::new_from_slice(key)
            .map_err(|e| AppError::Internal(format!("Gagal inisialisasi AES-256-GCM: {e}")))?;

        let mut nonce_bytes = [0u8; NONCE_LEN];
        rand::rngs::OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|e| AppError::Internal(format!("Gagal mengenkripsi secret: {e}")))?;

        let mut combined = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);

        Ok(format!("{}:{}", self.active_key_id, B64.encode(combined)))
    }

    /// Mendekripsi string `{key_id}:{base64(nonce || ciphertext)}` dan memverifikasi tag autentikasi GCM.
    pub fn decrypt(&self, encoded: &str) -> Result<String, AppError> {
        let (key_id, b64_payload) = encoded
            .split_once(':')
            .ok_or_else(|| AppError::Internal("Format secret terenkripsi tidak valid".into()))?;

        let key = self.keys.get(key_id).ok_or_else(|| {
            AppError::Internal(format!("Encryption key '{key_id}' tidak terdaftar"))
        })?;

        let combined = B64
            .decode(b64_payload)
            .map_err(|_| AppError::Internal("Payload base64 secret rusak".into()))?;

        if combined.len() <= NONCE_LEN {
            return Err(AppError::Internal("Payload secret terlalu pendek".into()));
        }

        let (nonce_bytes, ciphertext) = combined.split_at(NONCE_LEN);
        let cipher = Aes256Gcm::new_from_slice(key)
            .map_err(|e| AppError::Internal(format!("Gagal inisialisasi AES-256-GCM: {e}")))?;

        let plaintext = cipher
            .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
            .map_err(|_| {
                AppError::Internal("Dekripsi secret gagal (key salah atau data termodifikasi)".into())
            })?;

        String::from_utf8(plaintext)
            .map_err(|_| AppError::Internal("Plaintext secret bukan UTF-8 valid".into()))
    }
}

fn decode_32_byte_hex(hex_key: &str) -> Result<[u8; 32], AppError> {
    let bytes = hex::decode(hex_key.trim())
        .map_err(|_| AppError::Internal("Encryption key harus format hex valid".into()))?;
    let arr: [u8; 32] = bytes.try_into().map_err(|_| {
        AppError::Internal("Encryption key AES-256 harus tepat 32 byte (64 karakter hex)".into())
    })?;
    Ok(arr)
}
