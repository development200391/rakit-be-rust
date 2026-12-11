---
name: rakit-protocol-contract
description: "Rakit Protocol v1 HTTP contract shared with rakit-fe-react, error codes, query syntax, client IP trust for rate limiting, and verified v0.3.x crate capabilities"
type: decision
status: active
volatility: low
last_verified: 2026-12-11
verified_against: "git:2f55b1e:src/error.rs; src/query/list_query.rs; src/response.rs; tests/core_protocol.rs; tests/security_and_saas.rs; tag v0.3.1:src/middleware/client_ip.rs, tests/client_ip.rs, tests/redis_v02_integration.rs"
scope: "src/error.rs; src/response.rs; src/query/; src/auth/; src/middleware/; src/tenant/"
keywords: "rakit protocol, api response, paginated response, app error, validation 422, version conflict 409, list query, idempotency, jwt, rbac, client ip, x-forwarded-for, trusted_proxy_hops"
---

# Rakit Protocol v1 Contract & Module Map

## Current durable knowledge

- **Client IP trust (`v0.3.1`, `src/middleware/client_ip.rs`):** never key security decisions on the leftmost `X-Forwarded-For` entry, which the client controls. `ClientIpConfig` takes the entry `trusted_proxy_hops` from the right (env `TRUSTED_PROXY_HOPS`, default `1`, `0` = ignore headers), then `X-Real-IP`, then `ConnectInfo<SocketAddr>`; values that are not IP addresses are rejected so they never become Redis keys. `extract_client_ip` and `RateLimiter::new` use the default; consumers wire `RateLimiter::with_client_ip(ClientIpConfig::from_env()?)`. Before `v0.3.1` the leftmost entry was trusted and any client could get a fresh rate-limit bucket per request. The API port must only be reachable through the proxy.

- **Release Checkpoint (`2026-12-11`):** Tag `v0.3.0` (`2f55b1e`) implements all core, SaaS security, real-time SSE, distributed worker, and S3 storage modules with **17/17 tests passing** under `RUSTFLAGS="-D warnings"`.
- **Standard JSON Envelopes:**
  - Single item: `{ "data": T, "meta": { "request_id"?: string } }` (`ApiResponse<T>`).
  - Paginated list: `{ "data": T[], "pagination": { "page", "limit", "total", "total_pages", "next_cursor" }, "meta": { "request_id"?: string } }` (`PaginatedResponse<T>`).
  - Error: `{ "error": { "code", "message", "details"?: ... }, "meta": { "request_id"?: string } }` (`ErrorEnvelope`).
- **Key Error Codes Consumed by `rakit-fe-react`:**
  - `422 VALIDATION_ERROR`: includes `details.fields` (single string per field for React Hook Form) and `details.field_messages` (full arrays).
  - `409 VERSION_CONFLICT`: includes `details.expected_version` and `details.received_version`.
  - `409 IDEMPOTENCY_IN_PROGRESS` (parallel click within `SET NX EX` lock window) and `422 IDEMPOTENCY_KEY_REUSED` (body SHA-256 mismatch).
  - `500 INTERNAL_ERROR`: raw internal details are logged via `tracing::error!` and redacted from HTTP responses.
- **Query Protocol (`ListQuery`):** Parses `page`, `limit` (clamped `1..=100`), `cursor`, `sort=-created_at,name`, `search`, `filter[col]=val` (`eq`), and `filter[col][eq|in|gte|lte|ilike]=val` via `url::form_urlencoded` because `serde_urlencoded` cannot parse bracket syntax cleanly.
- **Consumer Mounting:** Designed to be mounted inside consumer apps (such as `MejaQ/frameworks/rakit-be-rust`) as a Git Submodule with `path = "../frameworks/rakit-be-rust"`.

## Why this exists

- Keeping an explicit 1:1 protocol between `rakit-be-rust` and `rakit-fe-react` prevents drift across `DataGrid`, `FilterBar`, `useRakitForm`, `useOptimisticVersion`, and backend handlers.

## How to apply

- Whenever adding a new error variant, filter operator, or header in `rakit-be-rust`, update the matching TypeScript parser in `rakit-fe-react/src/types/protocol.ts` and bump tags together.

## Verification

- Re-run `RUSTFLAGS="-D warnings" cargo test --all-targets` inside Docker `rust:slim` with live `redis:7-alpine` (`7.4.9`) and `rustfs/rustfs:latest`.

## Related

- [README.md](../../../README.md)
- [Toolchain, Redis 7.4+, and RustFS S3 Gotchas](redis-and-storage-gotchas.md)
