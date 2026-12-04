//! The conformance suite of `adam-treasury-testkit` against the PostgreSQL store: every case on a fresh database.
//!
//! Needs `TREASURY_TEST_DATABASE_URL` (a PostgreSQL 19 server whose user may create databases); skips without it,
//! and fails instead under `TREASURY_TEST_REQUIRE_DB=1`.

mod support;

adam_treasury_testkit::ledger_conformance!(support::fresh_ledger);

/// A fresh ledger with the configuration a case gives it: the draw order is the deployer's file (ADR 0013).
async fn fresh_ledger_with(
    config: adam_treasury_core::LedgerConfig,
) -> Option<adam_treasury_pg::PgLedger> {
    support::fresh_ledger_with(config).await
}

adam_treasury_testkit::ledger_config_conformance!(fresh_ledger_with);
