//! # rakit_be_rust
//!
//! Internal Backend Core Framework untuk layanan API & platform Cloud SaaS berbasis Rust (`Axum`, `Tokio`, `SQLx`, `Redis`).
//! Dirancang sinkron 1:1 dengan kontrak **`Rakit Protocol v1`** dari `rakit-fe-react`.

pub mod auth;
pub mod cache;
pub mod config;
pub mod crypto;
pub mod db;
pub mod error;
pub mod health;
#[cfg(feature = "mail")]
pub mod mail;
pub mod middleware;
pub mod money;
pub mod prelude;
pub mod query;
#[cfg(feature = "sse")]
pub mod realtime;
pub mod response;
pub mod server;
#[cfg(feature = "storage")]
pub mod storage;
#[cfg(feature = "tenant")]
pub mod tenant;
#[cfg(feature = "worker")]
pub mod worker;
