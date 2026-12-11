# AGENTS.md — rakit-be-rust Repository Instructions

## Shared Project Memory

- Keep your client's native/auto-memory enabled separately; never merge or copy another client's native store.
- Read [docs/agent-memory/MEMORY.md](docs/agent-memory/MEMORY.md) first when you need protocol contracts, Redis/S3 gotchas, or verified release context, then open only relevant topic files.
- Trust order for mutable facts: (1) live code, Git, and `cargo test`; (2) `docs/agent-memory/`; (3) client-native memory as candidates only.
- Promote verified durable decisions or costly lessons via `cross-agent-memory`; use `cross-agent-handoff` only for explicit WIP transfers.

## Normative Engineering Rules

1. **Zero Warnings & No Library Panics:** All changes must pass `RUSTFLAGS="-D warnings" cargo test --all-targets`. Never use `.unwrap()` or `.expect()` in `src/`.
2. **Protocol Parity:** Keep `Rakit Protocol v1` response envelopes (`ApiResponse`, `PaginatedResponse`, `ErrorEnvelope`), `422` `details.fields`, `409 VERSION_CONFLICT`, and `ListQuery` operators (`eq`, `in`, `gte`, `lte`, `ilike`) strictly aligned with `rakit-fe-react`.
3. **Parameterized Whitelisted SQL:** Dynamic queries must use `sqlx::QueryBuilder` with `.push_bind(...)` and `QuerySpec` column/operator whitelists.
4. **Redis 7.4+ Lua Invariants:** Keep `put_if_newer` (`HPERSIST`) and `tombstone_if_newer` (`HEXPIRE`) atomic so out-of-order writes never overwrite newer versions or revive soft-deleted items.
5. **Financial & Security Safety:** Keep monetary values as `Money(i64)`, encrypt tenant secrets with `SecretCipher` (AES-256-GCM), and verify webhooks via constant-time HMAC.
