use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::AppError;

/// Wrapper nilai uang aman berbasis `i64` (Rupiah bulat / minor unit, map 1:1 ke PostgreSQL `BIGINT`).
/// Mencegah bug pembulatan floating-point (`f32`/`f64`) pada kalkulasi transaksi & laporan omzet.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize, sqlx::Type,
)]
#[serde(transparent)]
#[sqlx(transparent)]
pub struct Money(pub i64);

impl Money {
    pub const ZERO: Self = Self(0);

    #[inline]
    pub const fn new(amount: i64) -> Self {
        Self(amount)
    }

    #[inline]
    pub const fn amount(self) -> i64 {
        self.0
    }

    #[inline]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }

    /// Penjumlahan aman terhadap integer overflow.
    pub fn checked_add(self, rhs: Self) -> Result<Self, AppError> {
        self.0
            .checked_add(rhs.0)
            .map(Self)
            .ok_or_else(|| AppError::BadRequest("Overflow kalkulasi nominal uang".to_string()))
    }

    /// Pengurangan aman terhadap integer overflow.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, AppError> {
        self.0
            .checked_sub(rhs.0)
            .map(Self)
            .ok_or_else(|| AppError::BadRequest("Overflow kalkulasi nominal uang".to_string()))
    }

    /// Perkalian harga satuan dengan jumlah item (`qty`).
    pub fn checked_mul_qty(self, qty: u32) -> Result<Self, AppError> {
        self.0
            .checked_mul(i64::from(qty))
            .map(Self)
            .ok_or_else(|| AppError::BadRequest("Overflow perkalian harga dan jumlah".to_string()))
    }

    /// Menghitung persentase menggunakan *basis points* (`bps`, 100 bps = 1%, 1000 bps = 10% PB1)
    /// dengan pembulatan deterministik *half-up* via `i128` (anti-overflow & anti-float).
    pub fn apply_bps(self, bps: u32) -> Result<Self, AppError> {
        let num = i128::from(self.0) * i128::from(bps);
        let rounded = if num >= 0 {
            (num + 5_000) / 10_000
        } else {
            (num - 5_000) / 10_000
        };
        i64::try_from(rounded)
            .map(Self)
            .map_err(|_| AppError::BadRequest("Overflow kalkulasi pajak/biaya layanan".to_string()))
    }

    /// Format standar tampilan Rupiah Indonesia (contoh: `Rp15.000`, `-Rp2.500`).
    pub fn format_idr(self) -> String {
        let negative = self.0 < 0;
        let abs_str = self.0.unsigned_abs().to_string();
        let mut grouped = String::with_capacity(abs_str.len() + abs_str.len() / 3);
        for (idx, ch) in abs_str.chars().rev().enumerate() {
            if idx > 0 && idx % 3 == 0 {
                grouped.push('.');
            }
            grouped.push(ch);
        }
        let formatted: String = grouped.chars().rev().collect();
        if negative {
            format!("-Rp{formatted}")
        } else {
            format!("Rp{formatted}")
        }
    }
}

impl From<i64> for Money {
    fn from(value: i64) -> Self {
        Self(value)
    }
}

impl From<Money> for i64 {
    fn from(value: Money) -> Self {
        value.0
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format_idr())
    }
}
