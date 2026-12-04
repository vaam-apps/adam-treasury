//! The pool is built with the values it is given (ADR 0010), and the direct pool is a pool of its own only when a
//! direct URL is given.
//!
//! Needs `TREASURY_TEST_DATABASE_URL`; skips without it, and fails instead under `TREASURY_TEST_REQUIRE_DB=1`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::Duration;

use adam_treasury_pg::{
    DEFAULT_ACQUIRE_TIMEOUT, DEFAULT_IDLE_TIMEOUT, DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_LIFETIME,
    PgStore, PoolSettings,
};

#[test]
fn the_defaults_are_what_the_store_did_before_the_settings() {
    let defaults = PoolSettings::default();
    assert_eq!(defaults.max_connections, 10);
    assert_eq!(defaults.max_connections, DEFAULT_MAX_CONNECTIONS);
    assert_eq!(defaults.min_connections, 0);
    assert_eq!(defaults.acquire_timeout, Duration::from_secs(5));
    assert_eq!(defaults.acquire_timeout, DEFAULT_ACQUIRE_TIMEOUT);
    assert_eq!(defaults.idle_timeout, Some(Duration::from_secs(600)));
    assert_eq!(defaults.idle_timeout, Some(DEFAULT_IDLE_TIMEOUT));
    assert_eq!(defaults.max_lifetime, Some(Duration::from_secs(1800)));
    assert_eq!(defaults.max_lifetime, Some(DEFAULT_MAX_LIFETIME));
    assert_eq!(defaults.statement_timeout, None);
}

#[tokio::test]
async fn the_pool_takes_every_setting() {
    let Some(url) = support::database_url() else {
        return;
    };
    let settings = PoolSettings {
        max_connections: 7,
        min_connections: 2,
        acquire_timeout: Duration::from_millis(1500),
        idle_timeout: None,
        max_lifetime: Some(Duration::from_secs(90)),
        statement_timeout: Some(Duration::from_secs(4)),
    };
    let store = PgStore::connect_pooled(&url, None, settings)
        .await
        .expect("connect");
    let options = store.pool().options();
    assert_eq!(options.get_max_connections(), 7);
    assert_eq!(options.get_min_connections(), 2);
    assert_eq!(options.get_acquire_timeout(), Duration::from_millis(1500));
    assert_eq!(options.get_idle_timeout(), None);
    assert_eq!(options.get_max_lifetime(), Some(Duration::from_secs(90)));
    assert_eq!(store.statement_timeout(), Some(Duration::from_secs(4)));
    // No direct URL: the direct pool is the pool.
    assert!(std::ptr::eq(
        store.pool().options(),
        store.direct_pool().options()
    ));
    store.close().await;
}

#[tokio::test]
async fn a_direct_url_makes_a_pool_of_its_own() {
    let Some(url) = support::database_url() else {
        return;
    };
    let settings = PoolSettings {
        max_connections: 3,
        ..PoolSettings::default()
    };
    let store = PgStore::connect_pooled(&url, Some(&url), settings)
        .await
        .expect("connect");
    assert_eq!(store.pool().options().get_max_connections(), 3);
    assert!(!std::ptr::eq(
        store.pool().options(),
        store.direct_pool().options()
    ));
    store
        .migrate(&adam_treasury_testkit::fixtures::config())
        .await
        .expect("migrates on the direct pool");
    store.close().await;
}

/// A bad direct URL fails the start, and the error names no URL.
#[tokio::test]
async fn an_unreachable_direct_url_fails_the_start_without_quoting_it() {
    let Some(url) = support::database_url() else {
        return;
    };
    let error = PgStore::connect_pooled(
        &url,
        Some("postgres://nobody:hunter2@127.0.0.1:1/nowhere"),
        PoolSettings {
            acquire_timeout: Duration::from_millis(500),
            ..PoolSettings::default()
        },
    )
    .await
    .unwrap_err();
    assert!(!format!("{error:?}").contains("hunter2"));
    assert!(matches!(error, adam_treasury_pg::Error::Connect(_)));
}
