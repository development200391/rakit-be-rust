# rakit-be-rust (`rakit_be_rust`)

**`rakit-be-rust`** adalah internal Backend Core Framework berbasis **Rust (`Axum`, `Tokio`, `SQLx`, `Redis`)** untuk merakit layanan API & platform Cloud SaaS dengan cepat, aman, berperforma tinggi, dan 100% sinkron dengan protokol **`rakit-fe-react`**.

Dirancang sebagai **repo mandiri** yang dipasang ke dalam aplikasi konsumen (seperti **MejaQ**) melalui **Git Submodule** (`frameworks/rakit-be-rust`), sehingga tetap *reusable* lintas proyek sekaligus menyatu mulus dalam satu build Docker tanpa kendala path eksternal.

---

## Filosofi & Tujuan

- **Zero Boilerplate untuk Proyek Baru:** Semua kebutuhan berulang backend—envelope JSON, penanganan error + validasi per-field, paginasi/filter query, JWT/RBAC, multi-tenant guard, *versioned Redis Hash caching*, idempotency, enkripsi rahasia, background worker, dan SSE—dikemas dalam satu library crate siap pakai.
- **Aman dari Race Condition secara Bawaan:** Pola **Optimistic Locking (`version`)**, **Soft Delete + Tombstone ber-TTL (`HEXPIRE`)**, **Lua Script Anti-Stale Write**, dan **Idempotency In-Progress Lock** menjadi fitur inti framework.
- **Kontrak 1:1 dengan `rakit-fe-react`:** Extractor `ListQuery` (mendukung `eq`, `in`, `gte`, `lte`) dan serializer `PaginatedResponse<T>` / `ApiError` langsung cocok dengan komponen `DataGrid`, `FilterBar`, dan `createRakitClient` di frontend.

---

## Stack Teknologi

| Komponen | Crate Utama | Peran |
| :--- | :--- | :--- |
| **HTTP & Async** | `axum`, `tokio`, `tower`, `tower-http` | Router, middleware, CORS, compression, body limit, panic catcher, & graceful shutdown |
| **Database** | `sqlx` (`postgres`, `uuid`, `chrono`, `json`) | Async pool, migrasi, `QueryBuilder` dinamis aman, & transaksi ACID PostgreSQL |
| **Cache & Pub/Sub** | `redis` (`tokio-comp`, `connection-manager`) | Redis 7.4+ Hash (`HEXPIRE`), Lua scripts, rate-limit, idempotency, distributed lock, & Pub/Sub |
| **Auth & Crypto** | `jsonwebtoken`, `argon2`, `aes-gcm`, `hmac`, `sha2`, `axum-extra` | JWT Access/Refresh, `HttpOnly Cookie`, enkripsi rahasia tenant, & verifikasi HMAC webhook |
| **Validation & IDs** | `serde`, `validator`, `uuid` (`v7`) | Validasi payload request (`422` per-field) & ID publik berbasis UUIDv7 |
| **Observability** | `tracing`, `tracing-subscriber` | Structured JSON logging & end-to-end `X-Request-Id` |

---

## Modul Inti (`rakit_be_rust`)

### 1. HTTP Envelope, Error & Query Protocol (`http` & `query`)
- [x] **`ApiResponse<T>` & `PaginatedResponse<T>`:** Pembungkus respons JSON seragam lengkap dengan `meta.request_id` dan objek `pagination` (`page`, `limit`, `total`, `total_pages`, serta opsional `next_cursor`).
- [x] **`AppError`:** Enum error terpusat yang otomatis terkonversi menjadi HTTP status & JSON terstruktur:
  - `BadRequest` (`400`), `Unauthorized` (`401`), `Forbidden` (`403`), `NotFound` (`404`), `VersionConflict` (`409` → `VERSION_CONFLICT`), `IdempotencyConflict` (`409` → `IDEMPOTENCY_IN_PROGRESS`), `IdempotencyKeyReused` (`422` → `IDEMPOTENCY_KEY_REUSED`), `ValidationError` (`422` lengkap dengan `details.fields` per kolom untuk React Hook Form), `QuotaExceeded` (`402/403`), `RateLimited` (`429`), `Internal` (`500`).
- [x] **`ListQuery` & `SqlBuilder` (`sqlx::QueryBuilder`):**
  - Otomatis mem-parsing query standar `Rakit Protocol v1` dari `rakit-fe-react`:
    `?page=1&limit=20&sort=-created_at,name&search=mie&filter[status]=active&filter[category_id][in]=1,2&filter[created_at][gte]=2026-12-01&filter[created_at][lte]=2026-12-10`
  - Menggunakan **`sqlx::QueryBuilder`** dengan *parameterized binding* (`.push_bind()`) dan **whitelist kolom + operator (`eq`, `in`, `gte`, `lte`, `ilike`)** untuk mencegah SQL injection 100%.
  - Mendukung **offset pagination** (untuk admin/master data) dan **cursor pagination** berbasis UUIDv7/`created_at` (untuk tabel transaksi besar agar tetap kencang di ratusan ribu baris).

### 2. Versioned Redis Hash Cache & Optimistic Locking (`cache` & `versioning`)
- [x] **`VersionedHashCache`:** Wrapper generik untuk sinkronisasi PostgreSQL ↔ **Redis 7.4+ Hash**:
  - **`put_if_newer` (Lua Script):** Menulis field ke Redis Hash **hanya jika `new_version > cached_version`** (mencegah *out-of-order stale write*).
  - **`tombstone_if_newer` (Lua Script + `HEXPIRE`):** Menulis penanda *soft-delete* (`{"deleted": true, "version": N}`) **hanya jika `new_version > cached_version`** dan memasang **TTL per-field (`HEXPIRE` 24 jam)** agar *zombie cache* dicegah sekaligus RAM Redis tidak menumpuk *tombstone* mati dalam jangka panjang. Item `deleted: true` disaring otomatis saat dibaca.
  - **`Singleflight` Cold-Start Guard:** Jika Redis baru restart (*cache miss*), hanya 1 task yang memuat ulang data dari PostgreSQL ke Redis untuk mencegah *cache stampede*.
  - **Global ETag Counter (`INCR`):** Helper `ETag` / `If-None-Match` → otomatis balas `304 Not Modified`.
- [x] **`OptimisticLock` Helper:** Utility untuk mengecek `rows_affected() == 0` saat `UPDATE` / `DELETE` dengan syarat `WHERE id = $1 AND tenant_id = $2 AND deleted_at IS NULL AND version = $3` → otomatis mengembalikan `AppError::VersionConflict`.

### 3. Keamanan, Crypto, Middleware & SaaS Guard (`auth`, `crypto`, `tenant`, `middleware`)
- [x] **JWT + `HttpOnly Cookie` & RBAC Guard:** Extractor `AuthUser<Role>` & layer `require_roles(&[Role::Owner, Role::Cashier])`.
- [x] **Multi-Tenant & Subscription Guard (`TenantContext`):** Middleware generik yang menyelesaikan `:slug` / JWT `tenant_id` dari Redis Hash (`{app}:tenants`), mengecek status langganan (`active`, `grace_period`, `expired`, `suspended`), `expires_at`, kuota, serta status operasional (`is_open`).
- [x] **`IdempotencyLayer` (Redis — Full Protection):**
  - **In-Progress Lock (`SET NX EX 30`):** Jika klik ganda masuk dalam jarak 50ms saat request pertama masih diproses DB → tolak cepat `409 IDEMPOTENCY_IN_PROGRESS`.
  - **Response Replay + Request Body Hash Check:** Setelah selesai, simpan `(status_code, body, sha256_request_hash)` selama 24 jam. Jika key sama dikirim ulang dengan body berbeda → balas `422 IDEMPOTENCY_KEY_REUSED`.
- [x] **`RateLimitLayer` (Redis Sliding Window):** Pembatasan request per IP / tenant / endpoint publik.
- [x] **IP Klien Anti-Spoofing (`ClientIpConfig`):** IP klien diambil dari entri `X-Forwarded-For` ke-`TRUSTED_PROXY_HOPS` **dari kanan** (default `1` = satu Nginx yang memakai `$proxy_add_x_forwarded_for`), lalu `X-Real-IP`, lalu alamat TCP peer (`ConnectInfo`). Entri kiri yang diisi klien diabaikan dan nilai yang bukan alamat IP tidak pernah menjadi key Redis. `TRUSTED_PROXY_HOPS=0` = tanpa proxy (header diabaikan). Port API tidak boleh dibuka langsung ke publik; semua trafik harus lewat proxy. Pasang lewat `RateLimiter::new(..).with_client_ip(ClientIpConfig::from_env()?)`; server yang tidak memakai `serve_with_graceful_shutdown` perlu `into_make_service_with_connect_info::<SocketAddr>()`.
- [x] **`crypto` Module (`AES-256-GCM` & `HMAC`):** Enkripsi/dekripsi kolom rahasia di DB (seperti kredensial Payment Gateway per outlet) dengan dukungan rotasi key, serta helper verifikasi **HMAC Webhook Signature** (*constant-time compare*).
- [x] **Server Hardening Defaults (`server`):** `DefaultBodyLimit` (2MB JSON / 10MB upload), request timeout, CORS whitelist, `RequestIdLayer` (`X-Request-Id` + `tracing` span), dan `CatchPanicLayer` (cegah 1 panic menjatuhkan seluruh proses server).

### 4. Real-Time SSE & Background Worker (`realtime` & `worker`)
- [x] **`PubSubHub` (Redis Pub/Sub → Axum SSE):** Menghubungkan channel Redis per tenant (`{app}:{tenant_id}:events`) ke stream *Server-Sent Events* dengan *keep-alive heartbeat*.
- [x] **`SseTicketStore`:** Generator & validator *short-lived SSE ticket* (TTL 30 detik di Redis) agar browser `EventSource` terautentikasi aman tanpa mengekspos JWT di URL.
- [x] **`BackgroundWorker` + Redis Distributed Lock (`SET NX EX`):** Runner job berkala (misal *auto-expire QRIS 15 menit*) dengan *distributed lock* Redis agar job hanya berjalan di **1 instance** meski API di-scale ke banyak container.

### 5. Database, Storage & Observability (`db`, `storage`, `health`)
- [x] **PostgreSQL Pool & Transaction Helper:** Setup `PgPool` dengan tuning koneksi, helper transaksi ACID, dan tipe uang aman **`Money(i64)`** (wrapper `BIGINT` Rupiah bulat).
- [x] **S3 / RustFS / MinIO / R2 Storage Client (`feature = "storage"`):** Pure-Rust AWS SigV4 (`put_object`, `put_validated_image`, `get_object`, `delete_object`, `presign_get_url`, `ensure_bucket_exists`, `ping`, `put_public_read_policy` untuk baca anonim per prefix di RustFS/MinIO/S3, `object_key_from_url` untuk membersihkan file lama dengan aman), validasi ukuran & *magic-byte* anti-spoofing (WebP/PNG/JPEG), serta isolasi path per tenant (`tenants/{tenant_id}/{folder}/{uuidv7}.{ext}`).
- [x] **Email SMTP (`feature = "mail"`):** `MailConfig::from_env` (`SMTP_HOST`, `SMTP_PORT`, `SMTP_SECURITY` none/starttls/tls, `SMTP_USERNAME`/`SMTP_PASSWORD` berpasangan, `SMTP_FROM`, `SMTP_TIMEOUT_SECS`; `None` bila `SMTP_HOST` kosong, `Debug` tanpa password), `Mailer::send` (teks + HTML `multipart/alternative` lewat `lettre` + rustls/ring, koneksi di-*pool*), `Mailer::ping`, dan `build_message` yang menolak sisipan header.
- [x] **Health & Readiness Routes:** Router siap pakai `/health` (liveness) dan `/ready` (cek ping PostgreSQL, Redis, & Storage) + *graceful shutdown* (`SIGTERM`/`SIGINT`).

---

## Rangka / Struktur Repo

```text
rakit-be-rust/
├── Cargo.toml                  # Crate "rakit_be_rust" dengan feature flags (storage, sse, tenant, worker)
├── src/
│   ├── lib.rs                  # Public API & prelude
│   ├── prelude.rs              # Re-export tipe yang paling sering dipakai
│   ├── config.rs               # Base config loader (env: DB, Redis, JWT, Crypto Key, S3, Server)
│   ├── server.rs               # Hardened router builder (body limit, timeout, CORS, catch-panic, graceful shutdown)
│   ├── error.rs                # AppError enum + IntoResponse JSON envelope (termasuk 422 field errors)
│   ├── response.rs             # ApiResponse<T>, PaginatedResponse<T>, ResponseMeta
│   ├── money.rs                # Money(i64) newtype untuk nilai uang BIGINT aman
│   ├── query/
│   │   ├── mod.rs
│   │   ├── list_query.rs       # Extractor page, limit, cursor, sort, search, filter[col][op]
│   │   └── sql_builder.rs      # Whitelisted dynamic filter/sort helper berbasis sqlx::QueryBuilder
│   ├── cache/
│   │   ├── mod.rs
│   │   ├── redis_pool.rs       # Setup koneksi Redis + health check
│   │   ├── versioned_hash.rs   # VersionedHashCache + Lua scripts (anti-stale & tombstone + HEXPIRE)
│   │   ├── singleflight.rs     # Proteksi cache stampede saat cold-start
│   │   └── etag.rs             # Helper ETag / 304 Not Modified
│   ├── auth/
│   │   ├── mod.rs
│   │   ├── jwt.rs              # Sign/verify access & refresh token + HttpOnly cookie
│   │   └── rbac.rs             # Role extractor & guard middleware
│   ├── crypto/
│   │   ├── mod.rs
│   │   ├── cipher.rs           # AES-256-GCM enkripsi kolom rahasia (kredensial gateway per tenant)
│   │   └── webhook.rs          # Verifikasi HMAC signature (constant-time)
│   ├── tenant/
│   │   ├── mod.rs
│   │   └── guard.rs            # TenantContext & SubscriptionGuard middleware
│   ├── middleware/
│   │   ├── mod.rs
│   │   ├── client_ip.rs        # IP klien dari X-Forwarded-For (trusted proxy hops dari kanan)
│   │   ├── idempotency.rs      # Idempotency-Key (IN_PROGRESS lock + replay + body hash check)
│   │   ├── rate_limit.rs       # Sliding window rate limiter berbasis Redis
│   │   └── request_id.rs       # X-Request-Id + tracing span
│   ├── realtime/
│   │   ├── mod.rs
│   │   ├── pubsub.rs           # Redis Pub/Sub → Axum SSE fan-out
│   │   └── ticket.rs           # Short-lived SSE ticket di Redis
│   ├── worker/
│   │   ├── mod.rs
│   │   └── runner.rs           # BackgroundWorker + Redis distributed lock (SET NX EX)
│   ├── storage/                # (opsional feature = "storage") Klien S3 / MinIO / R2
│   └── health.rs               # Router /health & /ready
├── tests/                      # Integration tests (Redis Lua scripts + HEXPIRE, ListQuery, Idempotency, Auth)
└── README.md
```

---

## Cara Menggunakan via Git Submodule (Contoh: MejaQ)

Pasang repo ini sebagai **Git Submodule** di dalam aplikasi konsumen (sehingga `api/Dockerfile` dapat mengakses crate ini langsung dari root build context `.`):

```bash
git submodule add <git-url-rakit-be-rust> frameworks/rakit-be-rust
```

Lalu deklarasikan di `MejaQ/api/Cargo.toml`:
```toml
[dependencies]
rakit_be_rust = { path = "../frameworks/rakit-be-rust", features = ["tenant", "sse", "storage", "worker", "mail"] }
```

### Contoh Pemakaian di Handler
```rust
use rakit_be_rust::prelude::*;

pub async fn list_menu(
    TenantContext(tenant): TenantContext,
    query: ListQuery,
    State(state): State<AppState>,
) -> Result<PaginatedResponse<MenuDto>, AppError> {
    let (items, total) = state.menu_service.list(tenant.id, &query).await?;
    Ok(PaginatedResponse::new(items, query.page, query.limit, total))
}
```

---

## Roadmap Pengembangan (`rakit-be-rust`)

- [x] **v0.1 (MVP — Prioritas untuk MejaQ):** `AppError` (termasuk `422` field errors), `ApiResponse`/`PaginatedResponse`, `ListQuery` + `SqlBuilder` (`eq`/`in`/`gte`/`lte` + cursor), `Money(i64)`, hardened `server` builder, koneksi PostgreSQL & Redis, `VersionedHashCache` (Lua script anti-stale + tombstone `HEXPIRE` + singleflight), `/health` & `/ready`, serta `tracing` + `X-Request-Id`.
- [x] **v0.2 (Keamanan SaaS, Crypto & Real-Time):** `jwt`/`rbac` (`HttpOnly Cookie`), `TenantContext` + `SubscriptionGuard`, `IdempotencyLayer` (in-progress lock + body hash check), `RateLimitLayer`, `crypto` (`AES-256-GCM` + HMAC), `PubSubHub` (SSE), `SseTicketStore`, dan `BackgroundWorker` (distributed lock).
- [x] **v0.3 (Storage & Integration Tests):** Modul `storage` pure-Rust AWS SigV4 (RustFS / MinIO / Cloudflare R2 / AWS S3 + *magic-byte* validation + presigned URL), live integration tests Docker (Redis 7.4.9 + RustFS S3, `17/17` passed *zero-warnings*), siap produksi sebagai Git Submodule.
- [x] **v0.3.1 (Security Fix):** `ClientIpConfig` (`TRUSTED_PROXY_HOPS`): rate limit tidak lagi bisa diakali dengan `X-Forwarded-For` palsu; `serve_with_graceful_shutdown` menyediakan `ConnectInfo<SocketAddr>`.
- [x] **v0.4.0 (Public Media):** `S3StorageClient::put_public_read_policy(prefix)` (bucket policy `s3:GetObject` anonim hanya untuk prefix, tanpa `ListBucket`; R2 pakai *public bucket*), `object_key_from_url` (kebalikan `public_url`, menolak URL asing/traversal), dan `send_signed` mendukung query kanonik SigV4.
- [x] **v0.5.0 (Email):** Fitur opsional `mail` untuk email transaksional SMTP (reset kata sandi, undangan): konfigurasi dari env, `Mailer` asinkron, validasi alamat & subjek anti *header injection*, unit test + live test terhadap Mailpit.
