use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue, Request, StatusCode},
    routing::get,
    Router,
};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Postgres, QueryBuilder};
use tower::ServiceExt;
use uuid::Uuid;
use validator::Validate;

use rakit_be_rust::prelude::*;

#[derive(Debug, Validate, Deserialize)]
struct CreateMenuInput {
    #[validate(length(min = 2, message = "Nama menu minimal 2 karakter"))]
    name: String,
    #[validate(range(min = 100, message = "Harga minimal Rp100"))]
    price: i64,
}

#[derive(Debug, Serialize)]
struct DummyItem {
    id: u64,
    name: String,
}

#[test]
fn money_arithmetic_bps_and_idr_formatting() {
    let item = Money::new(12_500);
    let subtotal = item.checked_mul_qty(3).expect("mul qty");
    assert_eq!(subtotal.amount(), 37_500);

    // PB1 10% = 1000 bps -> 3750
    let pb1 = subtotal.apply_bps(1_000).expect("pb1");
    assert_eq!(pb1.amount(), 3_750);

    // Service 5% = 500 bps -> 1875
    let service = subtotal.apply_bps(500).expect("service");
    assert_eq!(service.amount(), 1_875);

    // Pembulatan half-up: 1005 * 10% = 100.5 -> 101
    assert_eq!(Money::new(1_005).apply_bps(1_000).unwrap().amount(), 101);

    let grand_total = subtotal
        .checked_add(pb1)
        .unwrap()
        .checked_add(service)
        .unwrap();
    assert_eq!(grand_total.amount(), 43_125);
    assert_eq!(grand_total.format_idr(), "Rp43.125");
    assert_eq!(Money::ZERO.format_idr(), "Rp0");
    assert_eq!(Money::new(1_250_000).format_idr(), "Rp1.250.000");
    assert_eq!(Money::new(-5_000).format_idr(), "-Rp5.000");

    // Overflow protection
    assert!(Money::new(i64::MAX).checked_add(Money::new(1)).is_err());

    // Serde transparent integer
    let json = serde_json::to_string(&grand_total).unwrap();
    assert_eq!(json, "43125");
}

#[test]
fn validation_error_maps_to_rakit_422_fields() {
    let invalid = CreateMenuInput {
        name: "A".to_string(),
        price: 0,
    };
    let err: AppError = invalid.validate().unwrap_err().into();
    assert_eq!(err.status_code(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(err.error_code(), "VALIDATION_ERROR");

    let env = err.to_envelope(Some("req_test".to_string()));
    let json = serde_json::to_value(&env).unwrap();
    assert_eq!(json["error"]["code"], "VALIDATION_ERROR");
    assert_eq!(
        json["error"]["details"]["fields"]["name"],
        "Nama menu minimal 2 karakter"
    );
    assert_eq!(
        json["error"]["details"]["fields"]["price"],
        "Harga minimal Rp100"
    );
    assert_eq!(json["meta"]["request_id"], "req_test");
}

#[test]
fn optimistic_lock_and_internal_error_redaction() {
    assert!(ensure_optimistic_update(1, 3, Some(3)).is_ok());

    let conflict = ensure_optimistic_update(0, 3, Some(4)).unwrap_err();
    assert_eq!(conflict.status_code(), StatusCode::CONFLICT);
    let json = serde_json::to_value(conflict.to_envelope(None)).unwrap();
    assert_eq!(json["error"]["code"], "VERSION_CONFLICT");
    assert_eq!(json["error"]["details"]["expected_version"], 4);
    assert_eq!(json["error"]["details"]["received_version"], 3);

    // Internal error must NEVER leak raw SQL/secrets to client
    let internal = AppError::Internal("SELECT * FROM secrets_password_leak".to_string());
    let internal_json = serde_json::to_value(internal.to_envelope(None)).unwrap();
    assert_eq!(internal_json["error"]["code"], "INTERNAL_ERROR");
    assert!(!internal_json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("secrets_password_leak"));
}

#[test]
fn list_query_parses_full_rakit_protocol_v1() {
    let raw = "page=2&limit=500&sort=-created_at,name&search=mie%20gacoan&filter[status]=active&filter[category_id][in]=1,2,3&filter[created_at][gte]=2026-12-01&filter[created_at][lte]=2026-12-10";
    let q = ListQuery::from_query_str(raw).expect("valid query");

    assert_eq!(q.page, 2);
    assert_eq!(q.limit, 100); // clamped to MAX_LIMIT
    assert_eq!(q.offset(), 100);
    assert_eq!(q.search.as_deref(), Some("mie gacoan"));
    assert_eq!(
        q.sort,
        vec![
            SortField {
                field: "created_at".into(),
                direction: SortDirection::Desc
            },
            SortField {
                field: "name".into(),
                direction: SortDirection::Asc
            },
        ]
    );
    assert_eq!(q.filters.len(), 4);
    assert_eq!(q.filters[0].op, FilterOp::Eq);
    assert_eq!(q.filters[0].values, vec!["active"]);
    assert_eq!(q.filters[1].op, FilterOp::In);
    assert_eq!(q.filters[1].values, vec!["1", "2", "3"]);
    assert_eq!(q.filters[2].op, FilterOp::Gte);
    assert_eq!(q.filters[3].op, FilterOp::Lte);

    // Invalid filter operator rejected
    let bad = ListQuery::from_query_str("filter[status][drop_table]=1");
    assert!(bad.is_err());
}

#[test]
fn sql_builder_enforces_whitelist_and_builds_parameterized_sql() {
    let spec = QuerySpec::new()
        .allow_filter("status", "o.status", FieldType::Text, &[FilterOp::Eq, FilterOp::In])
        .allow_filter("total", "o.total", FieldType::Int, &[FilterOp::Gte, FilterOp::Lte])
        .allow_filter("created_at", "o.created_at", FieldType::Timestamp, &[FilterOp::Gte, FilterOp::Lte])
        .allow_sort("created_at", "o.created_at")
        .allow_sort("total", "o.total")
        .allow_search(&["o.queue_number", "o.customer_name"]);

    let q = ListQuery::from_query_str(
        "page=2&limit=10&sort=-total&search=A-01&filter[status][in]=queued,preparing&filter[total][gte]=15000&filter[created_at][gte]=2026-12-01",
    )
    .unwrap();

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new("SELECT o.id FROM orders o WHERE o.tenant_id = ");
    qb.push_bind(Uuid::now_v7());

    spec.apply_where(&mut qb, &q, true).unwrap();
    spec.apply_sort(&mut qb, &q, "o.created_at DESC").unwrap();
    apply_offset_pagination(&mut qb, &q);

    let sql = qb.sql();
    assert!(sql.contains("o.queue_number ILIKE"));
    assert!(sql.contains("o.status IN ($"));
    assert!(sql.contains("o.total >= $"));
    assert!(sql.contains("o.created_at >= $"));
    assert!(sql.contains("ORDER BY o.total DESC"));
    assert!(sql.contains("LIMIT $"));
    assert!(sql.contains("OFFSET $"));

    // SQL injection / unwhitelisted column must be rejected!
    let evil_filter = ListQuery::from_query_str("filter[id;DROP TABLE orders]=1").unwrap();
    let mut qb_evil: QueryBuilder<Postgres> = QueryBuilder::new("SELECT 1 FROM orders o");
    assert!(spec.apply_where(&mut qb_evil, &evil_filter, false).is_err());

    let evil_sort = ListQuery::from_query_str("sort=password_hash").unwrap();
    assert!(spec
        .apply_sort(&mut qb_evil, &evil_sort, "o.created_at DESC")
        .is_err());

    // Disallowed operator on whitelisted column must be rejected!
    let bad_op = ListQuery::from_query_str("filter[status][gte]=a").unwrap();
    assert!(spec.apply_where(&mut qb_evil, &bad_op, false).is_err());
}

#[test]
fn etag_matching_handles_weak_strong_list_and_wildcard() {
    let etag = format_weak_etag(42);
    assert_eq!(etag, "W/\"v42\"");

    let mut headers = HeaderMap::new();
    headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"v41\", W/\"v42\""));
    assert!(matches_if_none_match(&headers, &etag));
    assert!(matches_if_none_match(&headers, &format_strong_etag(42)));

    headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("*"));
    assert!(matches_if_none_match(&headers, &etag));

    headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"v99\""));
    assert!(!matches_if_none_match(&headers, &etag));

    let resp = not_modified_response(&etag);
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers().get(header::ETAG).unwrap(), "W/\"v42\"");
}

#[tokio::test]
async fn singleflight_deduplicates_concurrent_cold_start_loads() {
    let sf: Singleflight<String, String> = Singleflight::new();
    let calls = Arc::new(AtomicUsize::new(0));

    let mut handles = Vec::new();
    for _ in 0..20 {
        let sf = sf.clone();
        let calls = Arc::clone(&calls);
        handles.push(tokio::spawn(async move {
            sf.work("mejaq:t1:menu".to_string(), || async move {
                calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(40)).await;
                Ok::<_, &str>("loaded_catalog".to_string())
            })
            .await
        }));
    }

    for h in handles {
        let res = h.await.unwrap().unwrap();
        assert_eq!(res, "loaded_catalog");
    }

    // 20 concurrent requests -> ONLY 1 DB load!
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Next request after completion executes freshly
    let second = sf
        .work("mejaq:t1:menu".to_string(), || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, &str>("loaded_again".to_string())
        })
        .await
        .unwrap();
    assert_eq!(second, "loaded_again");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn hardened_router_health_ready_request_id_list_and_panic_recovery() {
    let registry = ReadinessRegistry::new(vec![
        HealthCheck::new("postgres", || async { Ok(()) }),
        HealthCheck::new("redis", || async { Ok(()) }),
    ]);

    let app = Router::new()
        .merge(health_router(registry))
        .route(
            "/items",
            get(|req_id: RequestId, query: ListQuery| async move {
                let items = vec![DummyItem {
                    id: 1,
                    name: query.search.unwrap_or_else(|| "default".into()),
                }];
                PaginatedResponse::new(items, query.page, query.limit, 1).with_request_id(&req_id)
            }),
        )
        .route(
            "/boom",
            get(|| async {
                panic!("simulated handler panic");
                #[allow(unreachable_code)]
                StatusCode::OK
            }),
        );

    let router = build_hardened_router(app, &BaseConfig::default());

    // 1. /health returns 200 + generated X-Request-Id
    let res = router
        .clone()
        .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let gen_id = res
        .headers()
        .get(REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(gen_id.starts_with("req_"));

    // 2. /ready returns 200 when all checks pass
    let res = router
        .clone()
        .oneshot(Request::builder().uri("/ready").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "ready");
    assert_eq!(json["checks"]["postgres"]["ok"], true);

    // 3. /items propagates incoming X-Request-Id and ListQuery
    let res = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/items?page=1&limit=10&search=gacoan")
                .header(REQUEST_ID_HEADER, "req_client_123")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers().get(REQUEST_ID_HEADER).unwrap(), "req_client_123");
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["data"][0]["name"], "gacoan");
    assert_eq!(json["pagination"]["total_pages"], 1);
    assert_eq!(json["meta"]["request_id"], "req_client_123");

    // 4. /boom panic caught cleanly as 500 JSON envelope
    let res = router
        .oneshot(Request::builder().uri("/boom").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"]["code"], "INTERNAL_ERROR");
    assert!(!json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("simulated handler panic"));

    // 5. /ready returns 503 when a dependency is down
    let degraded_router = health_router(ReadinessRegistry::new(vec![
        HealthCheck::new("postgres", || async { Ok(()) }),
        HealthCheck::new("redis", || async { Err("connection refused".into()) }),
    ]));
    let res = degraded_router
        .oneshot(Request::builder().uri("/ready").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
}
