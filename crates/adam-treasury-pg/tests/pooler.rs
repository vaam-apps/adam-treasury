//! The store behind a PgBouncer in transaction mode (ADR 0010): the conformance suites on a database reached through
//! the pooler, with the migrator, the retention lock and `LISTEN` on the direct URL and a statement timeout set.
//!
//! Needs `TREASURY_TEST_DATABASE_URL` (the server itself) and `TREASURY_TEST_POOLER_URL` (PgBouncer 1.21 or later,
//! `pool_mode = transaction`, `max_prepared_statements > 0`, in front of the same server; any database name passes
//! through). Skips without them; `TREASURY_TEST_REQUIRE_POOLER=1` (CI sets it) fails instead of skipping.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::time::Duration;

use adam_treasury_core::{PartitionRetention, RetentionMargin};
use adam_treasury_pg::{LedgerSettings, PgLedger, Woken};

adam_treasury_testkit::ledger_conformance!(support::fresh_pooled_ledger);

async fn fixture() -> Option<support::PgFixture> {
    let store = support::fresh_pooled_store().await?;
    let ledger = PgLedger::new(
        &store,
        LedgerSettings::default(),
        adam_treasury_testkit::fixtures::config(),
    );
    ledger.prepare_partitions().await.expect("partitions");
    Some(support::PgFixture {
        ledger,
        pool: store.pool().clone(),
    })
}

adam_treasury_testkit::retention_conformance!(fixture);

/// `LISTEN` and a session advisory lock work because they ride the direct pool: a notification sent through the pooler
/// arrives, and a retention run through it takes and releases its lock.
#[tokio::test]
async fn listen_and_the_retention_lock_use_the_direct_pool() {
    let Some(store) = support::fresh_pooled_store().await else {
        return;
    };
    assert!(!std::ptr::eq(store.pool(), store.direct_pool()));
    let ledger = PgLedger::new(
        &store,
        LedgerSettings::default(),
        adam_treasury_testkit::fixtures::config(),
    );
    ledger.prepare_partitions().await.expect("partitions");
    let mut wakeup = ledger.wakeup().await.expect("listen");
    assert_eq!(
        wakeup.wait(Duration::from_millis(200)).await.unwrap(),
        Woken::Polled
    );
    sqlx::query("SELECT pg_notify($1, '')")
        .bind(adam_treasury_pg::NOTIFY_CHANNEL)
        .execute(store.pool())
        .await
        .unwrap();
    assert_eq!(
        wakeup.wait(Duration::from_secs(5)).await.unwrap(),
        Woken::Notified
    );
    let report = ledger
        .drop_expired_partitions(RetentionMargin::new(90).unwrap())
        .await
        .unwrap();
    assert!(!report.skipped, "the lock is taken on a direct connection");
    // Nothing of the retention run's session state is left behind: a later run takes the lock again.
    let again = ledger
        .drop_expired_partitions(RetentionMargin::new(90).unwrap())
        .await
        .unwrap();
    assert!(!again.skipped);
}
