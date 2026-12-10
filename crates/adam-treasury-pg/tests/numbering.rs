//! Currencies and labels are numbers in the database, and the configuration file is what they mean (ADR 0013): the
//! migration that converts a database that holds names, the service's refusal to run against numbers the file no
//! longer lists, and the SQL rules that take the configuration as an argument.
//!
//! Needs `TREASURY_TEST_DATABASE_URL`; skips without it, and fails instead under `TREASURY_TEST_REQUIRE_DB=1`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use adam_treasury_core::{EventOutcome, Intake, LedgerConfig, LedgerStore, LotOrder, Rule};
use adam_treasury_pg::{Error, LedgerSettings, PgLedger, PgStore, migrator};
use adam_treasury_testkit::fixtures::{
    config, currency_entry, eur, event, label_entry, now, owner, rule_of, usd,
};
use sqlx::{Connection, PgConnection};

/// The last migration before the one that numbers currencies and labels.
const BEFORE_NUMBERING: i64 = 20_261_129_000_001;

/// A database at the schema a v0.8 deployment has, holding what the old `configure` and the old functions wrote: EUR
/// and USD, `promo` and `main`, three accounts, credit, a drained event, an event still queued, and a top-up.
async fn old_database() -> Option<PgStore> {
    let store = support::unmigrated_store().await?;
    migrator()
        .run_to(BEFORE_NUMBERING, store.direct_pool())
        .await
        .expect("the schema before the numbering");
    // The old data comes from a session of its own that is closed after: PostgreSQL caches the plans of a PL/pgSQL
    // function per session, and a session that ran the old trigger functions would keep their old column types. (A
    // replica of the old release still running meets the same wall: see ADR 0013, *Consequences*.)
    let mut old = PgConnection::connect_with(&store.direct_pool().connect_options())
        .await
        .expect("a session for the old data");
    sqlx::raw_sql(
        "SELECT ob_prepare_partitions(7, 2);
         SELECT ob_configure(ARRAY['EUR', 'USD'], ARRAY['promo', 'main'],
                             ARRAY['allowance', 'promotion', 'adjustment', 'payment'],
                             ARRAY[true, true, false, false]);
         SELECT ob_open_account('a1', 'o1', 'EUR', 'main');
         SELECT ob_open_account('a2', 'o1', 'EUR', 'promo');
         SELECT ob_open_account('a3', 'o2', 'USD', 'main');
         SELECT ob_set_member_cap('o1', 'EUR', 'm1', 900);
         SELECT * FROM ob_credit('payment', 'p1', 'a1', NULL, NULL, NULL, 5000, NULL);
         SELECT * FROM ob_credit('promotion', 'g1', 'a2', NULL, NULL, NULL, 300, NULL);
         SELECT ob_record_top_up('t1', 'k1', 'o2', 'USD', 'main', 40);",
    )
    .execute(&mut old)
    .await
    .expect("the old data");
    // An event drained under the old functions, and one still queued.
    sqlx::query(
        "SELECT * FROM ob_intake(ARRAY['old-1'], ARRAY['o1'], ARRAY['EUR'], ARRAY['m1'], ARRAY[1000::bigint],
                                 ARRAY[ob_micros(now())], ARRAY[NULL]::text[], ARRAY[NULL]::bigint[],
                                 ARRAY[]::integer[], ARRAY[]::text[], ARRAY[]::text[], 7, 300000000)",
    )
    .execute(&mut old)
    .await
    .expect("an old event");
    sqlx::query("SELECT * FROM ob_drain(10)")
        .execute(&mut old)
        .await
        .expect("the old drain");
    sqlx::query(
        "SELECT * FROM ob_intake(ARRAY['old-2'], ARRAY['o1'], ARRAY['EUR'], ARRAY['m1'], ARRAY[50::bigint],
                                 ARRAY[ob_micros(now())], ARRAY[NULL]::text[], ARRAY[NULL]::bigint[],
                                 ARRAY[]::integer[], ARRAY[]::text[], ARRAY[]::text[], 7, 300000000)",
    )
    .execute(&mut old)
    .await
    .expect("a queued event");
    old.close().await.expect("close the old session");
    Some(store)
}

/// A database with rows converts through the file's numbers, and every row keeps its meaning.
#[tokio::test]
async fn a_database_with_rows_is_converted_through_the_configuration() {
    let Some(store) = old_database().await else {
        return;
    };
    store.migrate(&config()).await.expect("migrates");
    let ledger = PgLedger::new(&store, LedgerSettings::default(), config());
    ledger
        .verify_config()
        .await
        .expect("every number is listed");

    // The columns are numbers, the three tables are gone, and the numbers are the file's.
    let kinds: Vec<(String, String)> = sqlx::query_as(
        "SELECT table_name::text, data_type::text FROM information_schema.columns
         WHERE table_schema = current_schema() AND column_name = 'currency'
           AND table_name IN ('ob_account', 'ob_balance', 'ob_txn', 'ob_entry', 'ob_usage_event',
                              'ob_event_outcome', 'ob_member_cap', 'ob_top_up')
         ORDER BY 1",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(kinds.len(), 8);
    assert!(
        kinds.iter().all(|(_, kind)| kind == "smallint"),
        "{kinds:?}"
    );
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables
         WHERE table_schema = current_schema() AND table_name IN ('ob_currency', 'ob_label', 'ob_lot_order')",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert!(tables.is_empty(), "{tables:?}");
    let accounts: Vec<(String, i16, i16)> =
        sqlx::query_as("SELECT account_id, currency, label FROM ob_account ORDER BY 1")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(
        accounts,
        [
            ("a1".to_owned(), 1, 1),
            ("a2".to_owned(), 1, 2),
            ("a3".to_owned(), 2, 1)
        ]
    );

    // Through the port, the names come back and the money is where it was.
    let at = now(&ledger).await;
    let balance = ledger.balance(&owner("o1"), &eur(), at).await.unwrap();
    let labels: Vec<_> = balance.accounts.iter().map(|a| a.label.as_str()).collect();
    assert_eq!(labels, ["promo", "main"], "the file's draw order");
    // 5000 and 300 less what the old drain took for `old-1`, drawn from `promo` first.
    assert_eq!(balance.available.micros(), 5_000 + 300 - 1_000);
    let usd_balance = ledger.balance(&owner("o2"), &usd(), at).await.unwrap();
    assert_eq!(usd_balance.accounts.len(), 1);
    let outcome = ledger
        .outcome(&adam_treasury_testkit::fixtures::event_id("old-1"))
        .await
        .unwrap()
        .expect("decided before the migration");
    assert_eq!(outcome.outcome, EventOutcome::Applied);

    // The queued event is still drained.
    let report = adam_treasury_testkit::fixtures::drain_all(&ledger, 10).await;
    assert_eq!(report.decided.len(), 1, "the queued event is drained");
    assert_eq!(report.decided[0].outcome, EventOutcome::Applied);
    // The top-up row kept its terms.
    let top_up: (i16, i16, i64) =
        sqlx::query_as("SELECT currency, label, amount FROM ob_top_up WHERE payment_id = 't1'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(top_up, (2, 1, 40));
    let versions: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE success")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(versions, 19);
}

/// An event repeated after the migration with the very payload it had before is a replay: its hash is over the ISO
/// code, which the numbering does not change.
#[tokio::test]
async fn an_event_sent_before_the_migration_replays_after_it() {
    let Some(store) = support::unmigrated_store().await else {
        return;
    };
    migrator()
        .run_to(BEFORE_NUMBERING, store.direct_pool())
        .await
        .unwrap();
    let mut old = PgConnection::connect_with(&store.direct_pool().connect_options())
        .await
        .unwrap();
    sqlx::raw_sql(
        "SELECT ob_prepare_partitions(7, 2);
         SELECT ob_configure(ARRAY['EUR'], ARRAY['main'], ARRAY['allowance', 'promotion', 'adjustment', 'payment'],
                             ARRAY[true, true, false, false])",
    )
    .execute(&mut old)
    .await
    .unwrap();
    sqlx::query(
        "SELECT * FROM ob_intake(ARRAY['e1'], ARRAY['o1'], ARRAY['EUR'], ARRAY['m1'], ARRAY[10::bigint],
                                 ARRAY[ob_micros(now() - interval '1 hour')], ARRAY[NULL]::text[], ARRAY[NULL]::bigint[],
                                 ARRAY[]::integer[], ARRAY[]::text[], ARRAY[]::text[], 7, 300000000)",
    )
    .execute(&mut old)
    .await
    .expect("an old event");
    old.close().await.unwrap();
    store.migrate(&config()).await.unwrap();
    let ledger = PgLedger::new(&store, LedgerSettings::default(), config());
    let micros: i64 = sqlx::query_scalar(
        "SELECT ob_micros(occurred_at) FROM ob_usage_event WHERE event_id = 'e1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    let sent = adam_treasury_core::UsageEvent {
        occurred_at: adam_treasury_core::Timestamp::from_unix_micros(micros).unwrap(),
        ..event("e1", "o1", "m1", 10, now(&ledger).await)
    };
    let report = ledger
        .intake(&[sent])
        .await
        .expect("a replay, not a conflict");
    assert_eq!(report.answers[0].1, Intake::Replayed);
}

/// A currency or a label the file does not number stops the migration, naming the code, and nothing changes.
#[tokio::test]
async fn a_name_the_file_does_not_number_stops_the_migration_and_changes_nothing() {
    let Some(store) = old_database().await else {
        return;
    };
    let eur_only = LedgerConfig::new(
        vec![currency_entry(1, "EUR", 2)],
        vec![label_entry(1, "main"), label_entry(2, "promo")],
        LotOrder::default(),
    )
    .unwrap();
    let error = store
        .migrate(&eur_only)
        .await
        .expect_err("USD has no number");
    let Error::Migrate(source) = &error else {
        panic!("{error:?}");
    };
    assert!(source.to_string().contains("USD"), "{source}");
    let no_promo = LedgerConfig::new(
        vec![currency_entry(1, "EUR", 2), currency_entry(2, "USD", 2)],
        vec![label_entry(1, "main")],
        LotOrder::default(),
    )
    .unwrap();
    let error = store
        .migrate(&no_promo)
        .await
        .expect_err("promo has no number");
    assert!(
        matches!(&error, Error::Migrate(source) if source.to_string().contains("promo")),
        "{error:?}"
    );
    // Rolled back whole: the old schema, the old rows.
    let kind: String = sqlx::query_scalar(
        "SELECT data_type::text FROM information_schema.columns
         WHERE table_schema = current_schema() AND table_name = 'ob_account' AND column_name = 'currency'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(kind, "text");
    let latest: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations WHERE success")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(latest, BEFORE_NUMBERING);
    // And the right file still migrates it.
    store.migrate(&config()).await.expect("migrates");
}

/// A database with no rows needs no numbers: the migration reads none.
#[tokio::test]
async fn an_empty_database_migrates_without_a_mapping() {
    let Some(store) = support::unmigrated_store().await else {
        return;
    };
    // The migrator alone, with no session setting: nothing to convert, so nothing is asked.
    migrator().run(store.direct_pool()).await.expect("migrates");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM ob_account")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);
}

/// The service refuses to run against numbers the file does not list, and says which.
#[tokio::test]
async fn numbers_the_file_does_not_list_are_refused_at_start() {
    let Some(store) = support::fresh_store().await else {
        return;
    };
    let ledger = PgLedger::new(&store, LedgerSettings::default(), config());
    ledger.verify_config().await.expect("an empty database");
    adam_treasury_testkit::fixtures::open(&ledger, "a1", "o1", usd(), "promo").await;
    adam_treasury_testkit::fixtures::open(&ledger, "a2", "o1", eur(), "main").await;
    ledger
        .verify_config()
        .await
        .expect("every number is listed");
    // The same database, read with a file that dropped USD and promo.
    let dropped = LedgerConfig::new(
        vec![currency_entry(1, "EUR", 2)],
        vec![label_entry(1, "main")],
        LotOrder::default(),
    )
    .unwrap();
    let restarted = PgLedger::new(&store, LedgerSettings::default(), dropped);
    let error = restarted
        .verify_config()
        .await
        .expect_err("USD and promo are dropped");
    assert!(
        matches!(&error, Error::UnlistedNumbers { currencies, labels }
            if currencies == &[2] && labels == &[2]),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "the database holds currency numbers [2] and label numbers [2] that the configuration does not list"
    );
}

/// An account in a currency or with a label the configuration does not list is refused by the SQL rule itself, which
/// takes the configuration as an argument; and a number is never read as another's.
#[tokio::test]
async fn the_sql_rules_refuse_a_number_the_configuration_does_not_list() {
    let Some(store) = support::fresh_store().await else {
        return;
    };
    let ledger = PgLedger::new(&store, LedgerSettings::default(), config());
    let json = config().to_json();
    for (currency, label, code) in [
        (9_i16, 1_i16, "OB003"),
        (1, 9, "OB006"),
        (0, 1, "OB003"),
        (1, 0, "OB006"),
    ] {
        let error = sqlx::query("SELECT ob_open_account('a1', 'o1', $1, $2, $3::jsonb)")
            .bind(currency)
            .bind(label)
            .bind(&json)
            .execute(store.pool())
            .await
            .expect_err("refused");
        assert_eq!(
            error.as_database_error().and_then(|e| e.code()).as_deref(),
            Some(code),
            "{currency} {label}"
        );
    }
    // The name-level refusals are the same rules as before, through the port.
    let gbp = adam_treasury_core::CurrencyCode::new("GBP").unwrap();
    assert_eq!(
        rule_of(
            ledger
                .open_account(&adam_treasury_core::NewAccount {
                    id: adam_treasury_testkit::fixtures::account("a2"),
                    owner: owner("o1"),
                    currency: gbp,
                    label: adam_treasury_testkit::fixtures::label("main"),
                })
                .await
        ),
        Rule::UnknownCurrency
    );
    // The column refuses what the function would not: zero is no currency.
    let error = sqlx::query("INSERT INTO ob_balance (owner, currency) VALUES ('o1', 0)")
        .execute(store.pool())
        .await
        .expect_err("a check");
    assert_eq!(
        error.as_database_error().and_then(|e| e.code()).as_deref(),
        Some("23514")
    );
}
