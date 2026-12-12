---
name: rakit-be-rust-memory-index
description: "Routing index for rakit-be-rust shared cross-agent project memory"
type: index
---

# rakit-be-rust Shared Project Memory

Client-neutral, Git-tracked project memory for the `rakit_be_rust` internal Rust backend framework. Keep each client's native memory enabled separately.

## Trust Order

1. Current code, Git history, and live `cargo test` runs.
2. Verified topics linked below.
3. Client-native memory (candidates only until verified).

## Topics

- [Rakit Protocol v1 Contract & Module Map](topics/rakit-protocol-contract.md) — Read when changing HTTP envelopes, `AppError` status/codes, `ListQuery`/`QuerySpec`, `Money`, Auth/RBAC, or Idempotency contracts shared with `rakit-fe-react`. <!-- cues: rakit protocol, api response, paginated response, app error, validation 422, version conflict 409, list query, idempotency, jwt, rbac, client ip, x-forwarded-for, trusted_proxy_hops, src/error.rs, src/response.rs, src/query/, src/auth/, src/middleware/, src/tenant/ -->
- [Toolchain, Redis 7.4+, and RustFS S3 Gotchas](topics/redis-and-storage-gotchas.md) — Read before running Docker `cargo test`, editing Lua cache scripts, updating Axum/Tower middleware, or testing S3 object storage. <!-- cues: rust:slim, msrv, redis 7.4, hexpire, hpersist, rustfs, minio, docker, timeoutlayer, axum-extra, cookie, bucket policy, public read, access denied, r2, mail, smtp, lettre, mailpit, Cargo.toml, src/cache/, src/storage/, src/server.rs, src/auth/jwt.rs, tests/ -->

## Active handoffs

<!-- cross-agent-handoffs:start -->
- None.
<!-- cross-agent-handoffs:end -->
