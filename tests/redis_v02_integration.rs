use std::env;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    middleware,
    routing::{get, post},
    Json, Router,
};
use chrono::{Duration as ChronoDuration, Utc};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tokio::sync::watch;
use tower::ServiceExt;
use uuid::Uuid;

use rakit_be_rust::prelude::*;

#[tokio::test]
async fn tenant_guard_idempotency_rate_limit_sse_and_worker_live_redis() {
    let Ok(redis_url) = env::var("TEST_REDIS_URL") else {
        eprintln!("Melewati redis_v02_integration test (TEST_REDIS_URL tidak diset)");
        return;
    };

    let conn = create_redis_manager(&redis_url)
        .await
        .expect("connect redis");
    let ns = format!("rakit_v02_{}", Uuid::now_v7());

    // =========================================================================
    // 1. TenantStore + tenant_guard_middleware (Redis Hash + Cold-Start Fallback)
    // =========================================================================
    let vcache = VersionedHashCache::new(conn.clone());
    let fallback_hits = Arc::new(AtomicUsize::new(0));
    let fb_hits_clone = Arc::clone(&fallback_hits);
    let tenant_id = Uuid::now_v7();

    let store = TenantStore::new(vcache, &ns).with_fallback_loader(move |slug| {
        let hits = Arc::clone(&fb_hits_clone);
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            if slug == "warung-budi" {
                Ok(Some(TenantRecord {
                    id: tenant_id,
                    slug,
                    name: "Warung Budi".into(),
                    status: SubscriptionStatus::Active,
                    expires_at: Utc::now() + ChronoDuration::days(30),
                    is_open: true,
                    tax_bps: 1000,
                    service_charge_bps: 500,
                    quota: TenantQuota::default(),
                    version: 1,
                }))
            } else {
                Ok(None)
            }
        }
    });

    let store_mw = store.clone();
    let tenant_router = Router::new()
        .route(
            "/api/v1/t/{slug}/menu",
            get(|TenantContext(t): TenantContext| async move { ApiResponse::ok(t.name) }),
        )
        .layer(middleware::from_fn(move |req, next| {
            tenant_guard_middleware(store_mw.clone(), true, req, next)
        }));

    // Call 1: cold-start hits fallback loader & populates Redis Hash
    let res = tenant_router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/t/warung-budi/menu")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(fallback_hits.load(Ordering::SeqCst), 1);

    // Call 2: served 100% from Redis Hash (fallback_hits stays 1!)
    let res = tenant_router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/t/warung-budi/menu")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(fallback_hits.load(Ordering::SeqCst), 1);

    // Admin pauses outlet (v2, is_open = false) -> public route returns 503
    let paused = TenantRecord {
        id: tenant_id,
        slug: "warung-budi".into(),
        name: "Warung Budi".into(),
        status: SubscriptionStatus::Active,
        expires_at: Utc::now() + ChronoDuration::days(30),
        is_open: false,
        tax_bps: 1000,
        service_charge_bps: 500,
        quota: TenantQuota::default(),
        version: 2,
    };
    store.upsert(&paused).await.unwrap();
    let res = tenant_router
        .oneshot(
            Request::builder()
                .uri("/api/v1/t/warung-budi/menu")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);

    // =========================================================================
    // 2. IdempotencyLayer (replay, key-reused 422, concurrent in-progress 409, retry on 5xx)
    // =========================================================================
    let order_execs = Arc::new(AtomicUsize::new(0));
    let execs_clone = Arc::clone(&order_execs);
    let idem_conn = conn.clone();
    let idem_cfg = IdempotencyConfig {
        key_prefix: format!("{ns}:idem"),
        in_progress_ttl_secs: 10,
        completed_ttl_secs: 60,
        ..Default::default()
    };

    let idem_router = Router::new()
        .route(
            "/orders",
            post(move |Json(payload): Json<Value>| {
                let execs = Arc::clone(&execs_clone);
                async move {
                    if payload.get("delay_ms").and_then(Value::as_u64).unwrap_or(0) > 0 {
                        tokio::time::sleep(Duration::from_millis(120)).await;
                    }
                    if payload.get("fail").and_then(Value::as_bool).unwrap_or(false) {
                        return Err(AppError::Internal("simulated db blip".into()));
                    }
                    let count = execs.fetch_add(1, Ordering::SeqCst) + 1;
                    Ok::<_, AppError>(ApiResponse::created(json!({ "order_seq": count })))
                }
            }),
        )
        .layer(middleware::from_fn(move |req, next| {
            idempotency_middleware(idem_conn.clone(), idem_cfg.clone(), req, next)
        }));

    // 2a. Missing header -> 400
    let res = idem_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/orders")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"item":"mie"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 2b. First request -> 201 Created, replayed = false
    let res1 = idem_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/orders")
                .header(header::CONTENT_TYPE, "application/json")
                .header(IDEMPOTENCY_KEY_HEADER, "idem-order-1")
                .body(Body::from(r#"{"item":"mie"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res1.status(), StatusCode::CREATED);
    assert_eq!(res1.headers().get(IDEMPOTENCY_REPLAYED_HEADER).unwrap(), "false");
    assert_eq!(order_execs.load(Ordering::SeqCst), 1);

    // 2c. Replay same key + same body -> 201 Created, replayed = true, handler NOT called again!
    let res2 = idem_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/orders")
                .header(header::CONTENT_TYPE, "application/json")
                .header(IDEMPOTENCY_KEY_HEADER, "idem-order-1")
                .body(Body::from(r#"{"item":"mie"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res2.status(), StatusCode::CREATED);
    assert_eq!(res2.headers().get(IDEMPOTENCY_REPLAYED_HEADER).unwrap(), "true");
    let body2 = res2.into_body().collect().await.unwrap().to_bytes();
    let json2: Value = serde_json::from_slice(&body2).unwrap();
    assert_eq!(json2["data"]["order_seq"], 1);
    assert_eq!(order_execs.load(Ordering::SeqCst), 1);

    // 2d. Reuse key with DIFFERENT body -> 422 IDEMPOTENCY_KEY_REUSED
    let res3 = idem_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/orders")
                .header(header::CONTENT_TYPE, "application/json")
                .header(IDEMPOTENCY_KEY_HEADER, "idem-order-1")
                .body(Body::from(r#"{"item":"dimsum"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res3.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 2e. Concurrent duplicate click -> 1 succeeds (201), 1 gets 409 IDEMPOTENCY_IN_PROGRESS
    let r_a = idem_router.clone();
    let r_b = idem_router.clone();
    let (h1, h2) = tokio::join!(
        tokio::spawn(async move {
            r_a.oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/orders")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(IDEMPOTENCY_KEY_HEADER, "idem-concurrent")
                    .body(Body::from(r#"{"delay_ms":120}"#))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
        }),
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(25)).await;
            r_b.oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/orders")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(IDEMPOTENCY_KEY_HEADER, "idem-concurrent")
                    .body(Body::from(r#"{"delay_ms":120}"#))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
        })
    );
    let statuses = [h1.unwrap(), h2.unwrap()];
    assert!(statuses.contains(&StatusCode::CREATED));
    assert!(statuses.contains(&StatusCode::CONFLICT));
    assert_eq!(order_execs.load(Ordering::SeqCst), 2);

    // 2f. 5xx clears lock so retry with same key succeeds!
    let res_fail = idem_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/orders")
                .header(header::CONTENT_TYPE, "application/json")
                .header(IDEMPOTENCY_KEY_HEADER, "idem-retry")
                .body(Body::from(r#"{"fail":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_fail.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let res_retry = idem_router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/orders")
                .header(header::CONTENT_TYPE, "application/json")
                .header(IDEMPOTENCY_KEY_HEADER, "idem-retry")
                .body(Body::from(r#"{"fail":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_retry.status(), StatusCode::CREATED);

    // =========================================================================
    // 3. Sliding Window Rate Limiter
    // =========================================================================
    let limiter = RateLimiter::new(
        conn.clone(),
        RateLimitConfig {
            key_prefix: format!("{ns}:rl"),
            max_requests: 3,
            window_secs: 5,
        },
    );
    let rl_router = Router::new()
        .route("/ping", get(|| async { StatusCode::OK }))
        .layer(middleware::from_fn(move |req, next| {
            rate_limit_middleware(limiter.clone(), req, next)
        }));

    for expected_rem in ["2", "1", "0"] {
        let r = rl_router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/ping")
                    .header("x-forwarded-for", "203.0.113.10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers().get(RATE_LIMIT_REMAINING_HEADER).unwrap(), expected_rem);
    }

    let r4 = rl_router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ping")
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r4.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(r4.headers().get(header::RETRY_AFTER).is_some());

    // Klien yang menyisipkan X-Forwarded-For palsu di kiri tetap di bucket IP aslinya
    // (entri paling kanan = alamat yang ditambahkan proxy).
    let spoofed = rl_router
        .oneshot(
            Request::builder()
                .uri("/ping")
                .header("x-forwarded-for", "198.51.100.77, 203.0.113.10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(spoofed.status(), StatusCode::TOO_MANY_REQUESTS);

    // =========================================================================
    // 4. SseTicketStore (Single-Use GETDEL) & PubSubHub Live Event Delivery
    // =========================================================================
    let ticket_store = SseTicketStore::new(conn.clone(), format!("{ns}:sse_ticket"));
    let ticket_payload = SseTicketPayload {
        user_id: Uuid::now_v7(),
        tenant_id: Some(tenant_id),
        role: "kitchen".into(),
        channel: format!("{ns}:events"),
    };
    let ticket = ticket_store.issue(&ticket_payload).await.unwrap();
    assert!(ticket.starts_with("sse_"));
    // First consume succeeds
    assert_eq!(ticket_store.consume(&ticket).await.unwrap(), ticket_payload);
    // Second consume of same ticket MUST fail with 401
    assert_eq!(
        ticket_store.consume(&ticket).await.unwrap_err().status_code(),
        StatusCode::UNAUTHORIZED
    );

    let hub = PubSubHub::new(&redis_url, conn.clone());
    let channel = format!("{ns}:events");
    let mut stream = hub.subscribe_stream(channel.clone()).await.unwrap();

    // Publish event after subscribing
    hub.publish(&channel, "order.queued", &json!({ "queue": "A-001" }))
        .await
        .unwrap();

    let received = tokio::time::timeout(Duration::from_secs(3), stream.next())
        .await
        .expect("sse event timeout")
        .expect("sse event present");
    assert_eq!(received.event, "order.queued");
    assert_eq!(received.data["queue"], "A-001");

    // =========================================================================
    // 5. DistributedLock & BackgroundWorker (3 concurrent workers -> 1 execution)
    // =========================================================================
    let lock = DistributedLock::new(
        conn.clone(),
        format!("{ns}:lock:qris_expire"),
        Duration::from_secs(2),
    );

    let lease_a = lock.try_acquire().await.unwrap().expect("acquire A");
    assert!(lock.try_acquire().await.unwrap().is_none(), "B blocked while A holds lock");
    assert!(lease_a.release().await.unwrap());
    let lease_b = lock.try_acquire().await.unwrap().expect("B acquires after release");
    assert!(lease_b.release().await.unwrap());

    let worker_runs = Arc::new(AtomicUsize::new(0));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let mut worker_handles = Vec::new();
    for i in 0..3 {
        let w_lock = DistributedLock::new(
            conn.clone(),
            format!("{ns}:worker:shared_job"),
            Duration::from_secs(2),
        );
        let worker = BackgroundWorker::new(format!("qris-expire-{i}"), Duration::from_millis(80), w_lock)
            .with_release_after_tick(false);
        let runs = Arc::clone(&worker_runs);
        let rx = shutdown_rx.clone();
        worker_handles.push(tokio::spawn(async move {
            worker
                .run(rx, move || {
                    let runs = Arc::clone(&runs);
                    async move {
                        runs.fetch_add(1, Ordering::SeqCst);
                        Ok::<(), &str>(())
                    }
                })
                .await;
        }));
    }

    tokio::time::sleep(Duration::from_millis(260)).await;
    let _ = shutdown_tx.send(true);
    for h in worker_handles {
        h.await.unwrap();
    }

    // Across 3 competing workers within lock TTL, job executed EXACTLY ONCE!
    assert_eq!(worker_runs.load(Ordering::SeqCst), 1);

    // Cleanup tenant hash test key
    let mut c = conn;
    let _: () = redis::cmd("DEL")
        .arg(store.hash_key())
        .query_async(&mut c)
        .await
        .unwrap();
}
