//! # rakit_be_rust
//!
//! Internal Backend Core Framework untuk layanan API & platform Cloud SaaS berbasis Rust (`Axum`, `Tokio`, `SQLx`, `Redis`).
//! Dirancang sinkron 1:1 dengan kontrak **`Rakit Protocol v1`** dari `rakit-fe-react`.

pub mod cache;
pub mod config;
pub mod db;
pub mod error;
pub mod health;
pub mod middleware;
pub mod money;
pub mod prelude;
pub mod query;
pub mod response;
pub mod server;
