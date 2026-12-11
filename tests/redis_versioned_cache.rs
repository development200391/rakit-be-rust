use std::env;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rakit_be_rust::prelude::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct MenuCacheEntry {
    name: String,
    price: Money,
}

/// Integration test langsung terhadap Redis 7.4+ (menguji Lua script `put_if_newer`,
/// `tombstone_if_newer`, anti *zombie-cache*, `HEXPIRE` per-field TTL, `HPERSIST`, dan `INCR` ETag).
///
/// Jalankan dengan `TEST_REDIS_URL=redis://127.0.0.1:6379 cargo test --test redis_versioned_cache`.
#[tokio::test]
async fn versioned_hash_cache_prevents_stale_writes_and_zombie_cache_with_hexpire() {
    let Ok(redis_url) = env::var("TEST_REDIS_URL") else {
        eprintln!("Melewati redis_versioned_cache test (TEST_REDIS_URL tidak diset)");
        return;
    };

    let mut conn = create_redis_manager(&redis_url)
        .await
        .expect("connect redis");
    ping_redis(&mut conn).await.expect("ping redis");

    let cache = VersionedHashCache::new(conn.clone());
    let prefix = format!("rakit:test:{}", Uuid::now_v7());
    let hash_key = format!("{prefix}:menu:items");
    let ver_key = format!("{prefix}:menu:version");

    // 1. CREATE v1 -> Written
    let v1 = MenuCacheEntry {
        name: "Mie Suit".into(),
        price: Money::new(10_500),
    };
    let res = cache.put_if_newer(&hash_key, "item-1", 1, &v1).await.unwrap();
    assert_eq!(res, CacheWriteOutcome::Written { version: 1 });

    // 2. UPDATE v2 -> Written
    let v2 = MenuCacheEntry {
        name: "Mie Suit Spesial".into(),
        price: Money::new(12_000),
    };
    let res = cache.put_if_newer(&hash_key, "item-1", 2, &v2).await.unwrap();
    assert_eq!(res, CacheWriteOutcome::Written { version: 2 });

    // 3. Out-of-order stale write v1 -> IgnoredStale(2)
    let res = cache.put_if_newer(&hash_key, "item-1", 1, &v1).await.unwrap();
    assert_eq!(
        res,
        CacheWriteOutcome::IgnoredStale { current_version: 2 }
    );

    // Same version v2 -> IgnoredStale(2)
    let res = cache.put_if_newer(&hash_key, "item-1", 2, &v2).await.unwrap();
    assert_eq!(
        res,
        CacheWriteOutcome::IgnoredStale { current_version: 2 }
    );

    // Tambah item-2 aktif di v1
    let item2 = MenuCacheEntry {
        name: "Udang Keju".into(),
        price: Money::new(11_000),
    };
    cache.put_if_newer(&hash_key, "item-2", 1, &item2).await.unwrap();

    // 4. SOFT DELETE item-1 -> Tombstone v3 dengan HEXPIRE 2 detik
    let res = cache
        .tombstone_if_newer(&hash_key, "item-1", 3, 2)
        .await
        .unwrap();
    assert_eq!(res, CacheWriteOutcome::Written { version: 3 });

    // get_active mengembalikan None, get_all_active menyaring item-1 (hanya item-2)
    assert!(cache
        .get_active::<MenuCacheEntry>(&hash_key, "item-1")
        .await
        .unwrap()
        .is_none());
    let active_all = cache
        .get_all_active::<MenuCacheEntry>(&hash_key)
        .await
        .unwrap();
    assert_eq!(active_all.len(), 1);
    assert!(active_all.contains_key("item-2"));

    // get_raw tetap melihat tombstone v3 untuk fast-check checkout
    let raw = cache
        .get_raw::<MenuCacheEntry>(&hash_key, "item-1")
        .await
        .unwrap()
        .unwrap();
    assert!(raw.deleted);
    assert_eq!(raw.version, 3);

    // 5. ANTI ZOMBIE-CACHE: update lama v2 yang terlambat sampai HARUS ditolak!
    let zombie_attempt = cache.put_if_newer(&hash_key, "item-1", 2, &v2).await.unwrap();
    assert_eq!(
        zombie_attempt,
        CacheWriteOutcome::IgnoredStale { current_version: 3 }
    );

    // Verifikasi HTTL di Redis 7.4+ aktif (> 0 detik) pada field tombstone
    let httl: Vec<i64> = redis::cmd("HTTL")
        .arg(&hash_key)
        .arg("FIELDS")
        .arg(1)
        .arg("item-1")
        .query_async(&mut conn)
        .await
        .unwrap();
    assert!(httl[0] > 0 && httl[0] <= 2, "HTTL harus aktif, dapat: {:?}", httl);

    // 6. Tunggu HEXPIRE selesai -> tombstone otomatis bersih dari RAM Redis, item-2 tetap hidup!
    tokio::time::sleep(Duration::from_millis(2300)).await;
    assert!(cache
        .get_raw::<MenuCacheEntry>(&hash_key, "item-1")
        .await
        .unwrap()
        .is_none());
    assert!(cache
        .get_active::<MenuCacheEntry>(&hash_key, "item-2")
        .await
        .unwrap()
        .is_some());

    // 7. Uji HPERSIST: tombstone dengan TTL 60s lalu di-put_if_newer dengan versi lebih baru -> TTL terhapus (-1)
    cache
        .tombstone_if_newer(&hash_key, "item-2", 2, 60)
        .await
        .unwrap();
    let resurrected = cache
        .put_if_newer(&hash_key, "item-2", 3, &item2)
        .await
        .unwrap();
    assert_eq!(resurrected, CacheWriteOutcome::Written { version: 3 });

    let httl_after: Vec<i64> = redis::cmd("HTTL")
        .arg(&hash_key)
        .arg("FIELDS")
        .arg(1)
        .arg("item-2")
        .query_async(&mut conn)
        .await
        .unwrap();
    assert_eq!(httl_after[0], -1, "HPERSIST harus menghapus TTL field");

    // 8. Global ETag counter
    assert_eq!(cache.get_catalog_version(&ver_key).await.unwrap(), 0);
    assert_eq!(cache.bump_catalog_version(&ver_key).await.unwrap(), 1);
    assert_eq!(cache.bump_catalog_version(&ver_key).await.unwrap(), 2);
    assert_eq!(cache.get_catalog_version(&ver_key).await.unwrap(), 2);

    // Cleanup test keys
    let _: () = redis::cmd("DEL")
        .arg(&hash_key)
        .arg(&ver_key)
        .query_async(&mut conn)
        .await
        .unwrap();
}
