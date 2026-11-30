//! A fresh database per test, migrated, on the server `OPENBILLING_TEST_DATABASE_URL` names.
//!
//! Skips (returns `None`) when the variable is unset, and fails instead under `OPENBILLING_TEST_REQUIRE_DB=1` (CI sets
//! it), so a missing database can never pass CI by skipping (agent guide, rule 10). The databases are left behind:
//! CI's server is thrown away with its job.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use openbilling_pg::{LedgerSettings, PgLedger, PgStore, PoolSettings};
use std::time::Duration;

use openbilling_core::UtcDay;
use openbilling_testkit::retention::{Planted, RetentionFixture};
use sqlx::PgPool;
use sqlx::postgres::PgConnectOptions;
use sqlx::{AssertSqlSafe, Connection, Executor, PgConnection};

const URL_VAR: &str = "OPENBILLING_TEST_DATABASE_URL";
const REQUIRE_VAR: &str = "OPENBILLING_TEST_REQUIRE_DB";

/// Connections per test's pool: tests run in parallel, and the server's default limit is 100.
const POOL: u32 = 12;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// The server's URL, or `None` when the test should skip. Panics when skipping is not allowed.
pub fn database_url() -> Option<String> {
    match std::env::var(URL_VAR) {
        Ok(url) if !url.trim().is_empty() => Some(url),
        _ => {
            let required = std::env::var(REQUIRE_VAR).is_ok_and(|v| v == "1");
            assert!(!required, "{REQUIRE_VAR}=1 but {URL_VAR} is unset or empty");
            eprintln!("skipped: {URL_VAR} is unset");
            None
        }
    }
}

/// A new database on the server, created and left behind: its name, and the admin connection's options.
async fn create_database() -> Option<(String, PgConnectOptions)> {
    let url = database_url()?;
    let admin: PgConnectOptions = url.parse().expect("a PostgreSQL URL");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after the epoch")
        .subsec_nanos();
    let name = format!(
        "ob_test_{}_{}_{}",
        std::process::id(),
        nanos,
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let mut conn = PgConnection::connect_with(&admin).await.expect("connect");
    conn.execute(AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .await
        .expect("create a database");
    conn.close().await.expect("close");
    Some((name, admin))
}

/// A new, empty database, not migrated.
pub async fn unmigrated_store() -> Option<PgStore> {
    let (name, admin) = create_database().await?;
    Some(
        PgStore::connect_with(admin.database(&name), POOL)
            .await
            .expect("connect to the new database"),
    )
}

/// A new, empty database, migrated.
pub async fn fresh_store() -> Option<PgStore> {
    let (name, admin) = create_database().await?;
    let store = PgStore::connect_with(admin.database(&name), POOL)
        .await
        .expect("connect to the new database");
    store
        .migrate(&openbilling_testkit::fixtures::config())
        .await
        .expect("migrate");
    Some(store)
}

const POOLER_VAR: &str = "OPENBILLING_TEST_POOLER_URL";
const REQUIRE_POOLER_VAR: &str = "OPENBILLING_TEST_REQUIRE_POOLER";

/// The URL of a PgBouncer in transaction mode in front of the same server, or `None` when the test should skip. Panics
/// when skipping is not allowed.
pub fn pooler_url() -> Option<String> {
    match std::env::var(POOLER_VAR) {
        Ok(url) if !url.trim().is_empty() => Some(url),
        _ => {
            let required = std::env::var(REQUIRE_POOLER_VAR).is_ok_and(|v| v == "1");
            assert!(
                !required,
                "{REQUIRE_POOLER_VAR}=1 but {POOLER_VAR} is unset or empty"
            );
            eprintln!("skipped: {POOLER_VAR} is unset");
            None
        }
    }
}

/// A new database, reached the way a deployment behind a pooler does: the pooled URL through PgBouncer for requests
/// (with a statement timeout set), the direct one for the migrator, the lock and `LISTEN`.
pub async fn fresh_pooled_store() -> Option<PgStore> {
    let pooler: PgConnectOptions = pooler_url()?.parse().expect("a PostgreSQL URL");
    let (name, admin) = create_database().await?;
    let direct = admin.database(&name);
    let pooled = pooler.database(&name);
    let settings = PoolSettings {
        max_connections: POOL,
        statement_timeout: Some(Duration::from_secs(30)),
        ..PoolSettings::default()
    };
    let store = PgStore::connect_pooled_options(pooled, Some(direct), settings)
        .await
        .expect("connect to the new database through the pooler");
    store
        .migrate(&openbilling_testkit::fixtures::config())
        .await
        .expect("migrate");
    Some(store)
}

/// A fresh ledger with the default settings and its partitions made.
pub async fn fresh_ledger() -> Option<PgLedger> {
    fresh_ledger_with(openbilling_testkit::fixtures::config()).await
}

/// A fresh ledger with the default settings, the configuration given, and its partitions made. The database is
/// migrated with the same configuration, as the service does.
pub async fn fresh_ledger_with(config: openbilling_core::LedgerConfig) -> Option<PgLedger> {
    let (name, admin) = create_database().await?;
    let store = PgStore::connect_with(admin.database(&name), POOL)
        .await
        .expect("connect to the new database");
    store.migrate(&config).await.expect("migrate");
    let ledger = PgLedger::new(&store, LedgerSettings::default(), config);
    ledger.prepare_partitions().await.expect("partitions");
    Some(ledger)
}

/// A fresh ledger on a database reached through the pooler, its partitions made.
pub async fn fresh_pooled_ledger() -> Option<PgLedger> {
    let store = fresh_pooled_store().await?;
    let ledger = PgLedger::new(
        &store,
        LedgerSettings::default(),
        openbilling_testkit::fixtures::config(),
    );
    ledger.prepare_partitions().await.expect("partitions");
    Some(ledger)
}

/// A ledger and its pool, which plants old records in the queue the way an intake long ago would have left them.
#[derive(Clone)]
pub struct PgFixture {
    pub ledger: PgLedger,
    pub pool: PgPool,
}

impl RetentionFixture for PgFixture {
    type Store = PgLedger;

    fn store(&self) -> PgLedger {
        self.ledger.clone()
    }

    fn window_days(&self) -> u16 {
        self.ledger.settings().window.days()
    }

    async fn plant(&self, id: &str, days_ago: i64, state: Planted) {
        let days = i32::try_from(days_ago).unwrap();
        // Only that day's partition: the days between are empty, and an empty expired partition is dropped too.
        let text = day_text(self, days_ago).await;
        let (from, to): (String, String) = sqlx::query_as(
            "SELECT to_char(ob_utc_day(now()) - $1::int, 'YYYY-MM-DD'), to_char(ob_utc_day(now()) - $1::int + 1, 'YYYY-MM-DD')",
        )
        .bind(days)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "CREATE TABLE IF NOT EXISTS ob_usage_event_{text} PARTITION OF ob_usage_event \
             FOR VALUES FROM ('{from}') TO ('{to}')"
        )))
        .execute(&self.pool)
        .await
        .unwrap();
        let (event_state, applied) = match state {
            Planted::Applied => ("applied", true),
            Planted::Undecided => ("received", false),
        };
        let at =
            "((ob_utc_day(now()) - $2::int)::timestamp + interval '12 hours') AT TIME ZONE 'UTC'";
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO ob_usage_event (event_id, occurred_on, occurred_at, owner, currency, member, amount, \
             payload_hash, state) \
             VALUES ($1, ob_utc_day(now()) - $2::int, {at}, 'o1', 1, 'm1', 10, decode(repeat('00', 32), 'hex'), $3)"
        )))
        .bind(id)
        .bind(days)
        .bind(event_state)
        .execute(&self.pool)
        .await
        .unwrap();
        if applied {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO ob_event_outcome (event_id, occurred_on, occurred_at, owner, currency, member, amount, state) \
                 VALUES ($1, ob_utc_day(now()) - $2::int, {at}, 'o1', 1, 'm1', 10, 'applied')"
            )))
            .bind(id)
            .bind(days)
            .execute(&self.pool)
            .await
            .unwrap();
        }
    }

    async fn partition_days(&self) -> Vec<UtcDay> {
        let names: Vec<String> = sqlx::query_scalar(
            "SELECT c.relname::text FROM pg_inherits i JOIN pg_class c ON c.oid = i.inhrelid \
             WHERE i.inhparent = 'ob_usage_event'::regclass ORDER BY 1",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap();
        names
            .iter()
            .map(|name| {
                let digits = name.strip_prefix("ob_usage_event_").unwrap();
                UtcDay::from_ymd(
                    digits[0..4].parse().unwrap(),
                    digits[4..6].parse().unwrap(),
                    digits[6..8].parse().unwrap(),
                )
                .unwrap()
            })
            .collect()
    }
}

pub async fn day_text(fix: &PgFixture, days_ago: i64) -> String {
    sqlx::query_scalar("SELECT to_char(ob_utc_day(now()) - $1::int, 'YYYYMMDD')")
        .bind(i32::try_from(days_ago).unwrap())
        .fetch_one(&fix.pool)
        .await
        .unwrap()
}
