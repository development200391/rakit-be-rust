---
name: redis-and-storage-gotchas
description: "Verified Docker test environment, Rust 1.89+ MSRV, Redis 7.4+ HEXPIRE requirement, RustFS S3 replacement for MinIO, optional SMTP mail feature, and crate API pitfalls"
type: gotcha
status: active
volatility: medium
last_verified: 2026-12-12
verified_against: "git:2f55b1e:Cargo.toml; src/server.rs; src/auth/jwt.rs; src/cache/versioned_hash.rs; tests/redis_versioned_cache.rs; tests/storage_minio.rs; v0.4.0:src/storage/s3.rs + tests/storage_minio.rs live against rustfs on 2026-12-11; v0.5.0:src/mail/mod.rs + tests/mail_smtp.rs live against mailpit on 2026-12-12"
scope: "Cargo.toml; src/cache/; src/storage/; src/server.rs; src/auth/jwt.rs; tests/"
keywords: "rust:slim, msrv, redis 7.4, hexpire, hpersist, rustfs, minio, docker, timeoutlayer, axum-extra, cookie, bucket policy, public read, access denied, r2, mail, smtp, lettre, mailpit"
---

# Toolchain, Redis 7.4+, and RustFS S3 Gotchas

## Current durable knowledge

- **Email (`mail` feature, v0.5.0):** optional and off by default; it pulls `lettre` 0.11 with `tokio1-rustls-tls`, which uses the same `ring` provider as sqlx (`tls-rustls-ring-webpki`), so no second crypto backend. The live test `tests/mail_smtp.rs` needs `TEST_SMTP_HOST`, `TEST_SMTP_PORT` and `TEST_MAILPIT_URL` (Mailpit on the MejaQ Compose network: SMTP `mailpit:1025`, API `http://mailpit:8025`) and is compiled only with `--all-features`, because it reads the Mailpit API through the optional `reqwest` (storage feature). The crate enables `reqwest` without its `json` feature: parse `text()` with `serde_json`. Some repo files use CRLF line endings (`src/lib.rs`), so scripted multi-line edits must match `\r?\n`.
- **Docker Rust Toolchain & MSRV:** Local Windows machine runs Cargo tests inside Docker (`rust:slim`, verified `rustc 1.100.1`). Do not downgrade to `rust:1.85-slim` because current crates (`uuid 1.29`, `validator_derive 0.20.1`, `darling 0.23`, `icu_* 2.4`) require `rustc >= 1.89`. Also avoid `bash -lc` in `rust:slim` because login shells reset `PATH` and drop `/usr/local/cargo/bin`; invoke `cargo` directly or via `sh -c`.
- **Redis 7.4+ Required:** `VersionedHashCache` Lua scripts rely on `HEXPIRE` (24-hour tombstone field expiration) and `HPERSIST` (clearing field TTL upon resurrection with a newer version). Verified against `redis:7-alpine` (`Redis server v=7.4.9`).
- **MinIO Public Images Unavailable → Use RustFS:** Pulling `minio/minio:latest` returned repository access denied and `quay.io/minio/minio:latest` returned `401 Unauthorized` on `2026-12-11`. Live S3 integration tests run cleanly against **`rustfs/rustfs:latest`** (Apache-2.0 S3-compatible server on port `9000`, env `RUSTFS_ACCESS_KEY` / `RUSTFS_SECRET_KEY`, arg `/data`).
- **RustFS buckets are private by default:** an anonymous `GET` of an object returns `403 AccessDenied`, so `public_url` alone does not make images viewable. Call `put_public_read_policy("tenants/")` (verified against RustFS on 2026-12-11 UTC: objects under the prefix become readable, other objects and bucket listing stay `403`). It replaces the whole bucket policy. Cloudflare R2 has no PutBucketPolicy: expose R2 media through a public bucket or custom domain and leave the call out.
- **Pure-Rust S3 SigV4 (`reqwest` + `rustls`):** Uses `reqwest 0.12` (`default-features = false, features = ["rustls-tls"]`) instead of `aws-sdk-s3` to keep compile time fast (~22s incremental) and avoid C OpenSSL dependencies.
- **Axum 0.8 / Tower-HTTP 0.6 / Cookie APIs:**
  - Use `tower_http::timeout::TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, duration)` (`TimeoutLayer::new` is deprecated and fails `-D warnings`).
  - Import `time = "0.3"` directly for `Cookie::build(...).max_age(time::Duration::seconds(...))` because `axum_extra::extract::cookie` does not re-export `time`.

## Why this exists

- Each gotcha above was hit and resolved during `v0.1.0`–`v0.3.0` live builds and tests; recording them avoids repeating failed pulls and compiler errors across agents.

## How to apply

- Reuse persistent Docker volumes (`rakit-cargo-registry` and `rakit-cargo-target`) when running `cargo test` in Docker.
- Pass `TEST_REDIS_URL` and `TEST_S3_ENDPOINT` (`TEST_S3_ACCESS_KEY`, `TEST_S3_SECRET_KEY`) on a shared Docker test network to run all live integration tests.

## Verification

- Verified `17/17` passing tests with `RUSTFLAGS="-D warnings" cargo test --all-targets` against `redis:7-alpine` (`7.4.9`) and `rustfs/rustfs:latest` on `2026-12-11`.

## Related

- [Cargo.toml](../../../Cargo.toml)
- [Rakit Protocol v1 Contract & Module Map](rakit-protocol-contract.md)
