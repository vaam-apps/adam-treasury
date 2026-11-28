//! Scenario: the service behind a pooler (ADR 0010). `openbilling serve` reaches its database through a PgBouncer in
//! transaction mode with the pooled URL, and the database itself with the direct one (the migrations, the retention
//! job's session advisory lock, `LISTEN`), with a pool and a statement timeout from the configuration file. Usage is
//! taken in, the drain decides it (woken by `LISTEN` or by its poll) and the books balance.
//!
//! **Gated**: needs `OPENBILLING_TEST_POOLER_URL` (PgBouncer 1.21 or later, `pool_mode = transaction`,
//! `max_prepared_statements > 0`, in front of the server `OPENBILLING_TEST_DATABASE_URL` names); skips without it, and
//! fails instead under `OPENBILLING_TEST_REQUIRE_POOLER=1` (CI sets it).

use std::time::Duration;

use crate::support::{Deployment, now, priced, read_only_pool};

const OWNER: &str = "tenant-pool-1";

#[tokio::test(flavor = "multi_thread")]
async fn usage_is_taken_in_and_drained_through_a_transaction_mode_pooler() {
    let Some(deployment) = Deployment::start_behind_pooler().await else {
        return;
    };
    let d = &deployment;
    let log = d.services[0].log();
    assert!(
        log.contains("database pool: at most 6, at least 1 connections; migrations, advisory locks and LISTEN on the direct URL"),
        "{log}"
    );
    d.configure().await;
    d.open("acct-pool-1", OWNER).await;
    d.grant("adjustment", "prepaid-pool-1", OWNER, 10_000_000)
        .await;

    let t = now();
    let events: Vec<_> = (0..20)
        .map(|n| {
            priced(
                &format!("call-pool-{n}"),
                OWNER,
                "member-pool-1",
                100_000,
                t,
            )
        })
        .collect();
    let taken = d.usage(events).await.ok();
    assert_eq!(taken.body["accepted"].as_i64(), Some(20));
    d.wait_decided(20, Duration::from_secs(30)).await;
    assert_eq!(d.net(OWNER).await, 10_000_000 - 20 * 100_000);

    // The books balance, read on the database itself (not through the pooler).
    let pool = read_only_pool(&d.database_url).await;
    let drift: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM ob_lot_drift) + (SELECT count(*) FROM ob_debt_drift)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(drift, 0);

    // Nothing failed in the loops that need a direct session: the drain's LISTEN, the partition and retention jobs.
    let log = d.services[0].log();
    for bad in [
        "no LISTEN connection",
        "preparing partitions failed",
        "drain failed",
        "dropping expired partitions failed",
    ] {
        assert!(!log.contains(bad), "{bad}:\n{log}");
    }
}
