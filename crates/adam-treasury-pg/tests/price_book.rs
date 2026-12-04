//! The price book's conformance suite of `adam-treasury-testkit` against the PostgreSQL store: every case on a fresh
//! database.
//!
//! Needs `TREASURY_TEST_DATABASE_URL` (a PostgreSQL 19 server whose user may create databases); skips without it,
//! and fails instead under `TREASURY_TEST_REQUIRE_DB=1`.

mod support;

adam_treasury_testkit::price_book_conformance!(support::fresh_ledger);
