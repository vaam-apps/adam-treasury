//! What only the PostgreSQL store can show: the migrations, the SQL's own invariants, the queue's locks, partitions,
//! the wake-up and the error classes. Each test runs on a fresh database.
//!
//! Needs `TREASURY_TEST_DATABASE_URL`; skips without it, and fails instead under `TREASURY_TEST_REQUIRE_DB=1`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::time::Duration;

use adam_treasury_core::PriceBook;
use adam_treasury_core::{
    Classify, CreditSource, ErrorClass, EventOutcome, LedgerError, LedgerStore, ReversalKind, Rule,
};
use adam_treasury_pg::{LedgerSettings, PgLedger, Woken, migrator};
use adam_treasury_testkit::fixtures::{
    MINUTE, account, credit_id, credit_to, drain_all, eur, event, micros, now, open, owner, pay,
    plus, take,
};
use adam_treasury_testkit::price_cases::{example_list, raw};
use sqlx::{AssertSqlSafe, PgPool};

async fn ledger_and_pool() -> Option<(PgLedger, PgPool)> {
    let store = support::fresh_store().await?;
    let ledger = PgLedger::new(
        &store,
        LedgerSettings::default(),
        adam_treasury_testkit::fixtures::config(),
    );
    ledger.prepare_partitions().await.expect("partitions");
    Some((ledger, store.pool().clone()))
}

fn sqlstate(error: &sqlx::Error) -> String {
    match error {
        sqlx::Error::Database(database) => {
            database.code().map(|c| c.into_owned()).unwrap_or_default()
        }
        other => panic!("not a database error: {other:?}"),
    }
}

async fn scalar(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.expect(sql)
}

/// The migrations apply once. Every function the migrations define answers, and none is left untested.
#[tokio::test]
async fn migrations_apply_once_and_every_function_answers() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    // Applied by `fresh_store`; a second run applies nothing.
    migrator().run(&pool).await.expect("a second run");
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM _sqlx_migrations").await,
        22
    );
    // The flag of owners past their debt limit is a view, read as a plain query (ADR 0001, amended, E3).
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM ob_past_debt_limit").await,
        0
    );

    let functions: Vec<String> = sqlx::query_scalar(
        "SELECT p.proname::text FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
         WHERE n.nspname = current_schema() AND p.proname LIKE 'ob\\_%'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let mut functions = functions;
    functions.sort_unstable();
    let mut expected = [
        "ob_add_debt",
        "ob_allowed",
        "ob_balance_of",
        "ob_budget_allowed",
        "ob_budget_hash",
        "ob_budget_usage",
        "ob_check_outcome_decided",
        "ob_check_reversal_cap",
        "ob_check_txn_balanced",
        "ob_claim_expiring_top_ups",
        "ob_claim_pending_top_ups",
        "ob_clamp",
        "ob_config_gaps",
        "ob_currency_code",
        "ob_currency_listed",
        "ob_currency_rank",
        "ob_label_listed",
        "ob_label_rank",
        "ob_lot_rank",
        "ob_lot_soonest",
        "ob_credit",
        "ob_daily_usage",
        "ob_day",
        "ob_dimensions",
        "ob_draw",
        "ob_drain",
        "ob_drop_partition",
        "ob_event_outcome_guard",
        "ob_expire_pending_top_ups",
        "ob_expire_top_up",
        "ob_expired_partitions",
        "ob_grant_allowance",
        "ob_in_alphabet",
        "ob_intake",
        "ob_intake_rows",
        "ob_is_dimensions",
        "ob_is_id",
        "ob_is_name",
        "ob_load_price_list",
        "ob_lot_only_remaining_moves",
        "ob_lots_of",
        "ob_micros",
        "ob_open_account",
        "ob_open_mismatches",
        "ob_partition_blocked",
        "ob_partition_day",
        "ob_partition_shape_ok",
        "ob_payload_canonical",
        "ob_payload_hash",
        "ob_prepare_partitions",
        "ob_price_back_dated",
        "ob_price_child_of_unsealed",
        "ob_price_content_hash",
        "ob_price_of",
        "ob_price_version_hash",
        "ob_price_version_seal",
        "ob_rate",
        "ob_raw_payload_canonical",
        "ob_raw_payload_hash",
        "ob_reached",
        "ob_record_top_up",
        "ob_refuse_change",
        "ob_repay_from_lot",
        "ob_resolve_top_up",
        "ob_retention_cutoff",
        "ob_retention_try_lock",
        "ob_retention_unlock",
        "ob_reverse",
        "ob_set_budget",
        "ob_round_half_even",
        "ob_set_debt_limit",
        "ob_set_member_cap",
        "ob_settle_top_up",
        "ob_spend_account",
        "ob_spend_currencies",
        "ob_top_up_guard",
        "ob_ts",
        "ob_usage_event_guard",
        "ob_utc_day",
    ];
    expected.sort_unstable();
    assert_eq!(
        functions, expected,
        "a function was added or removed: test it here"
    );

    // Each callable function, once, through the port where it has one.
    open(&ledger, "a1", "o1", eur(), "main").await;
    ledger
        .set_debt_limit(&owner("o1"), &eur(), None)
        .await
        .unwrap();
    ledger
        .set_member_cap(
            &owner("o1"),
            &eur(),
            &adam_treasury_core::MemberId::new("m1").unwrap(),
            Some(micros(5)),
        )
        .await
        .unwrap();
    let t = now(&ledger).await;
    ledger
        .grant_allowance(&account("a1"), t.utc_month(), micros(10))
        .await
        .unwrap();
    pay(&ledger, "p1", "a1", 100).await;
    ledger
        .reverse(&adam_treasury_core::Reversal {
            kind: ReversalKind::Refund,
            id: credit_id("r1"),
            payment: credit_id("p1"),
            amount: micros(1),
        })
        .await
        .unwrap();
    take(&ledger, &[event("e1", "o1", "m1", 3, t)]).await;
    assert_eq!(drain_all(&ledger, 10).await.applied(), 1);
    ledger.balance(&owner("o1"), &eur(), t).await.unwrap();
    ledger
        .allowed(
            &owner("o1"),
            &eur(),
            &adam_treasury_core::MemberId::new("m1").unwrap(),
            t,
            adam_treasury_core::AllowedPolicy::default(),
        )
        .await
        .unwrap();
    ledger.lots(&account("a1")).await.unwrap();
    ledger
        .outcome(&adam_treasury_core::EventId::new("e1").unwrap())
        .await
        .unwrap();
    ledger.daily_usage(&owner("o1"), &eur()).await.unwrap();
    // The price book: load (with the hash, the seal and the back-dating check), rate (with `ob_price_of`), raw intake.
    let loaded = ledger
        .load_price_list(&example_list(plus(t, MINUTE), 150))
        .await
        .unwrap();
    let e = raw(
        "r1",
        "tokens.input",
        1_000_000,
        &[("model", "example-small")],
        plus(t, 2 * MINUTE),
    );
    assert_eq!(ledger.rate(&e).await.unwrap().version, loaded.version);
    assert_eq!(ledger.intake_raw(&[e]).await.unwrap().accepted(), 1);
    assert_eq!(ledger.price_versions().await.unwrap().len(), 1);
    // The helpers.
    let round: i64 = sqlx::query_scalar("SELECT ob_micros(ob_ts(1795737600000042))")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(round, 1_795_737_600_000_042);
    let clamped: i64 = sqlx::query_scalar("SELECT ob_clamp(99999999999999999999)")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(clamped, i64::MAX);
    let day: i32 = sqlx::query_scalar("SELECT ob_day(ob_utc_day(ob_ts(1795737600000042)))")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(day, 20_784);
    let ids: Vec<bool> = sqlx::query_scalar(
        "SELECT ob_is_id(v, 128) FROM unnest(ARRAY['a', '!~', 'a b', '', 'caf\u{e9}']) AS v",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(ids, [true, true, false, false, false]);
    // Nothing drifted.
    assert_eq!(scalar(&pool, "SELECT count(*) FROM ob_lot_drift").await, 0);
    assert_eq!(scalar(&pool, "SELECT count(*) FROM ob_debt_drift").await, 0);
}

/// The canonical form and its hash, against the vector computed outside PostgreSQL (`sha256sum` of the text). The
/// same text the core's documentation shows.
#[tokio::test]
async fn the_payload_hash_is_the_test_vector() {
    let Some((_, pool)) = ledger_and_pool().await else {
        return;
    };
    let (canonical, hash): (String, String) = sqlx::query_as(
        "SELECT ob_payload_canonical($1, 'EUR', 'm1', 1500, ob_ts(1795737600000042)), \
                encode(ob_payload_hash($1, 'EUR', 'm1', 1500, ob_ts(1795737600000042)), 'hex')",
    )
    .bind("o\"1\\")
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        canonical,
        r#"{"amount":1500,"currency":"EUR","member":"m1","occurred_at":"2026-11-27T00:00:00.000042Z","owner":"o\"1\\"}"#
    );
    assert_eq!(
        hash,
        "052056fafbe20f920207f2fea64e5894f9aa5535fd9dedf807e971c4617eae7a"
    );
}

/// The ledger is append-only; a lot changes only its remainder.
#[tokio::test]
async fn the_ledger_is_append_only() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    open(&ledger, "a1", "o1", eur(), "main").await;
    pay(&ledger, "p1", "a1", 100).await;
    for statement in [
        "UPDATE ob_entry SET amount = amount",
        "DELETE FROM ob_entry",
        "TRUNCATE ob_entry",
        "UPDATE ob_txn SET kind = kind",
        "DELETE FROM ob_credit",
        "UPDATE ob_credit SET amount = 1",
        "DELETE FROM ob_lot",
        "UPDATE ob_lot SET amount = amount + 1",
        "TRUNCATE ob_event_outcome CASCADE",
    ] {
        let error = sqlx::query(AssertSqlSafe(statement))
            .execute(&pool)
            .await
            .expect_err(statement);
        assert_eq!(sqlstate(&error), "OB901", "{statement}");
    }
}

/// A ledger transaction that does not balance cannot commit, and a fault of the SQL is `internal`.
#[tokio::test]
async fn an_unbalanced_transaction_cannot_commit() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "WITH t AS (INSERT INTO ob_txn (kind, currency) VALUES ('credit', 1) RETURNING txn_id) \
         INSERT INTO ob_entry (txn_id, currency, book, amount) SELECT t.txn_id, 1, 'revenue', 5 FROM t",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    let error = tx.commit().await.expect_err("does not balance");
    assert_eq!(sqlstate(&error), "OB900");
    let fault = ledger.drain(1).await;
    assert!(fault.is_ok(), "the failed transaction left nothing behind");
    assert_eq!(
        adam_treasury_pg::sqlstate::meaning_of("OB900"),
        Some(adam_treasury_pg::sqlstate::Meaning::Fault(
            ErrorClass::Internal
        ))
    );
}

/// The reversal cap is a fact of the database, whoever writes the row.
#[tokio::test]
async fn the_reversal_cap_holds_whoever_writes() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    open(&ledger, "a1", "o1", eur(), "main").await;
    pay(&ledger, "p1", "a1", 100).await;
    let error = sqlx::query(
        "INSERT INTO ob_reversal (kind, reversal_id, payment_id, amount, txn_id) \
         VALUES ('refund', 'r-direct', 'p1', 101, uuidv7())",
    )
    .execute(&pool)
    .await
    .expect_err("past the payment");
    assert_eq!(sqlstate(&error), "OB004");
}

/// A drain that fails at its last
/// write leaves every event received and every lot whole; the next drain applies each event once.
#[tokio::test]
async fn a_drain_that_dies_books_nothing_and_the_next_applies_once() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    open(&ledger, "a1", "o1", eur(), "main").await;
    pay(&ledger, "p1", "a1", 5_000).await;
    let t = now(&ledger).await;
    take(
        &ledger,
        &[
            event("e1", "o1", "m1", 1_000, t),
            event("e2", "o1", "m1", 500, t),
        ],
    )
    .await;
    sqlx::query(
        "CREATE FUNCTION fail_once() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN RAISE EXCEPTION 'the worker died'; END $$",
    )
    .execute(&pool)
    .await
    .unwrap();
    // The last write of a drain moves the event rows to their final state.
    sqlx::query("CREATE TRIGGER fail_once BEFORE UPDATE ON ob_usage_event FOR EACH ROW EXECUTE FUNCTION fail_once()")
        .execute(&pool)
        .await
        .unwrap();
    let error = ledger.drain(10).await.expect_err("the worker died");
    assert_eq!(error.class(), ErrorClass::Internal);
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM ob_event_outcome").await,
        0
    );
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM ob_txn WHERE kind = 'usage'").await,
        0
    );
    assert_eq!(
        scalar(&pool, "SELECT sum(remaining)::bigint FROM ob_lot").await,
        5_000
    );

    sqlx::query("DROP TRIGGER fail_once ON ob_usage_event")
        .execute(&pool)
        .await
        .unwrap();
    let report = drain_all(&ledger, 10).await;
    assert_eq!(report.applied(), 2);
    assert!(drain_all(&ledger, 10).await.decided.is_empty());
    assert_eq!(
        scalar(&pool, "SELECT sum(remaining)::bigint FROM ob_lot").await,
        3_500
    );
    assert_eq!(scalar(&pool, "SELECT count(*) FROM ob_lot_drift").await, 0);
}

/// ADR 0001, point 4: intake takes no row lock a drain holds, so a replay is answered while a drain holds its row.
#[tokio::test]
async fn a_replay_is_not_blocked_by_a_drain_holding_the_row() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    let t = now(&ledger).await;
    let batch = [event("held", "o1", "m1", 1, t)];
    take(&ledger, &batch).await;
    let mut drain = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM ob_usage_event WHERE event_id = 'held' FOR UPDATE")
        .execute(&mut *drain)
        .await
        .unwrap();
    let replay = tokio::time::timeout(Duration::from_secs(5), ledger.intake(&batch))
        .await
        .expect("the replay does not wait for the lock")
        .expect("a replay");
    assert_eq!(replay.replayed(), 1);
    drain.rollback().await.unwrap();
}

/// ADR 0001, point 10: an event for a day without a partition is unavailable, not refused, and writes nothing.
#[tokio::test]
async fn a_day_without_a_partition_is_unavailable() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    let t = now(&ledger).await;
    let name = format!(
        "ob_usage_event_{}",
        t.utc_day().to_string().replace('-', "")
    );
    sqlx::query(AssertSqlSafe(format!("DROP TABLE {name}")))
        .execute(&pool)
        .await
        .unwrap();
    let error = ledger
        .intake(&[event("e1", "o1", "m1", 1, t)])
        .await
        .expect_err("no partition");
    assert_eq!(error.class(), ErrorClass::Unavailable);
    assert!(error.rule().is_none());
    assert_eq!(
        ledger.prepare_partitions().await.unwrap(),
        1,
        "the job puts it back"
    );
    assert_eq!(
        take(&ledger, &[event("e1", "o1", "m1", 1, t)])
            .await
            .accepted(),
        1
    );
}

/// The owner's decision of 2026-11-27 (ADR 0001, amended, F1, F2): `ob_reached` is a plain comparison, each mode at
/// its boundaries (nothing used against a bound of zero, used equal to the bound, one under, one over, no bound),
/// and `ob_allowed` takes nothing but the three names: anything else, or nothing, fails at the call.
#[tokio::test]
async fn each_comparison_is_plain_and_an_unknown_one_fails_at_the_call() {
    let Some((_, pool)) = ledger_and_pool().await else {
        return;
    };
    // (used, bound): 0 against 0, equal, one under, one over, no bound.
    let cases: [(i64, Option<i64>); 5] = [
        (0, Some(0)),
        (5, Some(5)),
        (4, Some(5)),
        (6, Some(5)),
        (5, None),
    ];
    for (mode, expected) in [
        ("at_or_above", [true, true, false, true, false]),
        ("above", [false, false, false, true, false]),
        ("never", [false, false, false, false, false]),
    ] {
        let mut answers = Vec::new();
        for (used, bound) in cases {
            let reached: bool =
                sqlx::query_scalar("SELECT ob_reached($1, $2::numeric, $3::numeric)")
                    .bind(mode)
                    .bind(used)
                    .bind(bound)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            answers.push(reached);
        }
        assert_eq!(answers, expected, "{mode} over {cases:?}");
    }

    // An owner the ledger has never seen: no limit, no cap, nothing held. Each check of `ob_allowed` takes its own
    // argument: the balance alone refuses, and only where its mode says.
    let verdict = async |modes: [&str; 3]| -> Option<String> {
        sqlx::query_scalar(
            "SELECT o_refused FROM ob_allowed('o-x', 1::smallint, 'm1', 0, $1, $2, $3)",
        )
        .bind(modes[0])
        .bind(modes[1])
        .bind(modes[2])
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    assert_eq!(
        verdict(["at_or_above", "at_or_above", "at_or_above"])
            .await
            .as_deref(),
        Some("balance")
    );
    assert_eq!(verdict(["at_or_above", "above", "at_or_above"]).await, None);
    assert_eq!(verdict(["never", "never", "never"]).await, None);

    for (modes, code) in [
        (["at_or_above", "below", "never"], "23514"),
        (["At_Or_Above", "never", "never"], "23514"),
        (["never", "never", ""], "23514"),
    ] {
        let error =
            sqlx::query("SELECT * FROM ob_allowed('o-x', 1::smallint, 'm1', 0, $1, $2, $3)")
                .bind(modes[0])
                .bind(modes[1])
                .bind(modes[2])
                .fetch_one(&pool)
                .await
                .expect_err("an unknown comparison");
        assert_eq!(sqlstate(&error), code, "{modes:?}");
    }
    let none =
        sqlx::query("SELECT * FROM ob_allowed('o-x', 1::smallint, 'm1', 0, $1, 'never', 'never')")
            .bind(None::<String>)
            .fetch_one(&pool)
            .await
            .expect_err("no comparison");
    assert_eq!(sqlstate(&none), "23502");
}

/// `ob_allowed` sums the member's month once and answers the same for a member with a cap, one without and one the
/// ledger has never seen: the sum and the cap lookup are part of every answer.
#[tokio::test]
async fn allowed_answers_for_a_capped_an_uncapped_and_an_unknown_member() {
    let Some((ledger, _)) = ledger_and_pool().await else {
        return;
    };
    open(&ledger, "a1", "o1", eur(), "main").await;
    pay(&ledger, "p1", "a1", 100_000).await;
    let t = now(&ledger).await;
    ledger
        .set_member_cap(
            &owner("o1"),
            &eur(),
            &adam_treasury_core::MemberId::new("capped").unwrap(),
            Some(micros(5_000)),
        )
        .await
        .unwrap();
    take(
        &ledger,
        &[
            event("e1", "o1", "capped", 3_000, t),
            event("e2", "o1", "capped", 2_500, t),
            event("e3", "o1", "free", 700, t),
        ],
    )
    .await;
    assert_eq!(drain_all(&ledger, 10).await.applied(), 3);
    let allowed = async |member: &str| {
        ledger
            .allowed(
                &owner("o1"),
                &eur(),
                &adam_treasury_core::MemberId::new(member).unwrap(),
                t,
                adam_treasury_core::AllowedPolicy::default(),
            )
            .await
            .unwrap()
    };

    let capped = allowed("capped").await;
    assert_eq!(capped.member_spent, micros(5_500));
    assert_eq!(capped.member_cap, Some(micros(5_000)));
    assert!(capped.member_remaining.is_some());
    assert_eq!(
        capped.refused,
        Some(adam_treasury_core::NotAllowed::MemberCap)
    );

    let free = allowed("free").await;
    assert_eq!(free.member_spent, micros(700));
    assert_eq!(free.member_cap, None);
    assert_eq!(free.member_remaining, None);
    assert_eq!(free.refused, None);

    let unknown = allowed("ghost").await;
    assert_eq!(unknown.member_spent, micros(0));
    assert_eq!(unknown.member_cap, None);
    assert_eq!(unknown.member_remaining, None);
    assert_eq!(unknown.refused, None);
    // The owner-level numbers do not depend on the member asked about.
    assert_eq!(unknown.available, free.available);
    assert_eq!(unknown.debt, capped.debt);
}

/// The reads that grew with a whole table answer from an index (ANR-1522, ADR 0009). The planner is told it may use
/// nothing else, so the test holds that the index exists and fits the query, never what the planner would prefer on
/// a table this small: that choice is measured by the end-to-end latency test and written down in the migration.
#[tokio::test]
async fn the_reads_over_a_whole_table_have_an_index_to_answer_from() {
    let Some((_ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    let cases: [(&str, &str); 4] = [
        (
            "Index Only Scan using ob_event_outcome_day",
            "SELECT o.occurred_on, sum(o.amount) FROM ob_event_outcome o \
             WHERE o.state = 'applied' AND o.owner = 'o' AND o.currency = 1 \
               AND o.occurred_on >= '2026-01-01' AND o.occurred_on <= '2026-02-01' GROUP BY o.occurred_on",
        ),
        (
            "Index Only Scan using ob_event_outcome_member",
            "SELECT sum(o.amount) FROM ob_event_outcome o \
             WHERE o.state = 'applied' AND o.owner = 'o' AND o.currency = 1 AND o.member = 'm' \
               AND o.occurred_at >= '2026-01-01' AND o.occurred_at < '2026-02-01'",
        ),
        (
            "Index Only Scan using ob_event_outcome_owner",
            "SELECT count(*) FROM ob_event_outcome WHERE owner = 'o' AND (owner = 'o' OR false)",
        ),
        (
            "using ob_credit_account",
            "SELECT c.credit_id FROM ob_credit c WHERE c.account_id = 'a' ORDER BY c.created_at DESC",
        ),
    ];
    for (index, query) in cases {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL enable_seqscan = off")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("SET LOCAL enable_bitmapscan = off")
            .execute(&mut *tx)
            .await
            .unwrap();
        let plan: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("EXPLAIN {query}")))
            .fetch_all(&mut *tx)
            .await
            .expect(query);
        let plan = plan.join("\n");
        assert!(plan.contains(index), "{query}\n{plan}");
    }
}

/// TRE-15: a draw changes the lot's `remaining`, so no index may read that column, or no update of a lot can be
/// heap-only. A pass of 500 events on one owner then touched about 620 buffers per event. The results stay what they were.
#[tokio::test]
async fn a_drain_updates_the_lot_in_the_heap_only() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    open(&ledger, "a1", "o1", eur(), "main").await;
    pay(&ledger, "p1", "a1", 1_000_000).await;
    let t = now(&ledger).await;
    let events: Vec<_> = (0..200)
        .map(|i| event(&format!("e{i}"), "o1", "m1", 100, t))
        .collect();
    take(&ledger, &events).await;
    let report = drain_all(&ledger, 500).await;
    assert_eq!(report.applied(), 200);
    // The same results as before the migration: the lot holds what is left, and the projection matches the entries.
    assert_eq!(
        scalar(&pool, "SELECT sum(remaining)::bigint FROM ob_lot").await,
        1_000_000 - 200 * 100
    );
    assert_eq!(scalar(&pool, "SELECT count(*) FROM ob_lot_drift").await, 0);
    // No index of `ob_lot` reads `remaining`: not as a column, and not in a predicate.
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM pg_indexes WHERE tablename = 'ob_lot' AND indexdef ~ 'remaining'"
        )
        .await,
        0
    );
    // Fifty draws in one transaction, as a pass does: the transaction's own counters say how many were heap-only. A page
    // that fills moves a row version to another page, so not every update is. Before the change none was.
    let mut tx = pool.begin().await.unwrap();
    for _ in 0..50 {
        sqlx::query("UPDATE ob_lot SET remaining = remaining - 1")
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let updates: i64 =
        sqlx::query_scalar("SELECT pg_stat_get_xact_tuples_updated('ob_lot'::regclass)")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    let heap_only: i64 =
        sqlx::query_scalar("SELECT pg_stat_get_xact_tuples_hot_updated('ob_lot'::regclass)")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(updates, 50);
    assert!(
        heap_only >= 45,
        "{heap_only} of {updates} updates were heap-only"
    );
}

/// A closed pool is `unavailable`.
#[tokio::test]
async fn a_closed_pool_is_unavailable() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    pool.close().await;
    let error = ledger.now().await.expect_err("closed");
    assert_eq!(error.class(), ErrorClass::Unavailable);
    let error = ledger
        .allowed(
            &owner("o1"),
            &eur(),
            &adam_treasury_core::MemberId::new("m1").unwrap(),
            adam_treasury_core::Timestamp::EPOCH,
            adam_treasury_core::AllowedPolicy::default(),
        )
        .await
        .expect_err("closed");
    assert!(matches!(
        error,
        LedgerError::Store {
            class: ErrorClass::Unavailable,
            ..
        }
    ));
}

/// ADR 0001, points 16 and 17: intake wakes a listening worker; with nothing new the wait ends at the poll.
#[tokio::test]
async fn intake_wakes_a_listening_worker() {
    let Some((ledger, _)) = ledger_and_pool().await else {
        return;
    };
    let mut wakeup = ledger.wakeup().await.expect("listen");
    assert_eq!(
        wakeup.wait(Duration::from_millis(200)).await.unwrap(),
        Woken::Polled
    );
    let t = now(&ledger).await;
    take(&ledger, &[event("e1", "o1", "m1", 1, t)]).await;
    assert_eq!(
        wakeup.wait(Duration::from_secs(5)).await.unwrap(),
        Woken::Notified
    );
}

/// The error classes: each `OB` SQLSTATE reaches the caller as its refusal, through the real SQL.
#[tokio::test]
async fn the_sql_refusals_reach_the_caller_with_their_class() {
    let Some((ledger, _)) = ledger_and_pool().await else {
        return;
    };
    open(&ledger, "a1", "o1", eur(), "main").await;
    pay(&ledger, "p1", "a1", 10).await;
    let conflict = ledger
        .credit(&credit_to(CreditSource::Payment, "p1", "a1", 11, None))
        .await
        .expect_err("a conflict");
    assert_eq!(
        (conflict.rule(), conflict.class()),
        (Some(Rule::CreditConflict), ErrorClass::Conflict)
    );
    let invalid = ledger
        .credit(&credit_to(CreditSource::Payment, "p2", "a1", 0, None))
        .await
        .expect_err("invalid");
    assert_eq!(
        (invalid.rule(), invalid.class()),
        (Some(Rule::InvalidAmount), ErrorClass::Invalid)
    );
    let t = now(&ledger).await;
    take(&ledger, &[event("e1", "o1", "m1", 1, t)]).await;
    let other = event("e1", "o1", "m1", 2, t);
    let named = ledger
        .intake(&[other])
        .await
        .expect_err("a payload conflict");
    let refusal = named.refusal().expect("a refusal");
    assert_eq!(refusal.rule(), Rule::PayloadConflict);
    assert_eq!(
        refusal
            .events()
            .iter()
            .map(|e| e.as_str())
            .collect::<Vec<_>>(),
        ["e1"]
    );
    assert_eq!(named.class(), ErrorClass::Conflict);
    let report = drain_all(&ledger, 10).await;
    assert_eq!(report.decided[0].outcome, EventOutcome::Applied);
}

/// The raw payload's canonical form and hash (ADR 0004), against the vector computed outside PostgreSQL (Python's
/// `json.dumps(..., separators=(",", ":"), sort_keys=True)` and `hashlib.sha256`).
#[tokio::test]
async fn the_raw_payload_hash_is_the_test_vector() {
    let Some((_, pool)) = ledger_and_pool().await else {
        return;
    };
    let (canonical, hash): (String, String) = sqlx::query_as(
        "SELECT ob_raw_payload_canonical($1, 'EUR', 'm1', 'tokens.input', 1500, $2::jsonb, ob_ts(1795737600000042)), \
                encode(ob_raw_payload_hash($1, 'EUR', 'm1', 'tokens.input', 1500, $2::jsonb, \
                                           ob_ts(1795737600000042)), 'hex')",
    )
    .bind("o\"1\\")
    .bind(r#"{"tier": "b", "model": "example-small"}"#)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        canonical,
        r#"{"currency":"EUR","dimensions":{"model":"example-small","tier":"b"},"member":"m1","meter":"tokens.input","occurred_at":"2026-11-27T00:00:00.000042Z","owner":"o\"1\\","quantity":1500}"#
    );
    assert_eq!(
        hash,
        "9dabd16959da9c93d5deb884e95affe1429d9a6175e54627c4ab57d85968cc3d"
    );
}

/// Half to even, at the boundary and with numerators past the range of an `i64`.
#[tokio::test]
async fn the_rounding_is_half_to_even() {
    let Some((_, pool)) = ledger_and_pool().await else {
        return;
    };
    let rounded: Vec<String> = sqlx::query_scalar(
        "SELECT ob_round_half_even(n, d)::text FROM (VALUES (0, 1), (1, 2), (3, 2), (5, 2), (7, 2), (4999, 10000), \
         (5000, 10000), (5001, 10000), (15000, 10000), (85070591730234615847396907784232501249, 1000000), \
         (85070591730234615847396907784232500000, 1000000), (17, 1)) AS t(n, d)",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rounded,
        [
            "0",
            "0",
            "2",
            "2",
            "4",
            "0",
            "0",
            "1",
            "2",
            "85070591730234615847396907784233",
            "85070591730234615847396907784232",
            "17"
        ]
    );
}

/// A version cannot be modified, whoever writes: its rows are append-only, nothing is added to a sealed version, a
/// version row must carry its rows' hash, and a version written directly is still never back-dated.
#[tokio::test]
async fn a_version_cannot_be_modified() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    let t = now(&ledger).await;
    ledger
        .load_price_list(&example_list(plus(t, MINUTE), 150))
        .await
        .unwrap();
    for statement in [
        "UPDATE ob_price SET price_micros = 1",
        "DELETE FROM ob_price",
        "TRUNCATE ob_price",
        "UPDATE ob_price_meter SET unit = NULL",
        "DELETE FROM ob_price_dimension",
        "UPDATE ob_price_version SET effective_from = effective_from - interval '1 day'",
        "DELETE FROM ob_price_version",
        "TRUNCATE ob_price_version CASCADE",
        "INSERT INTO ob_price_meter (version_id, meter) SELECT version_id, 'sneak' FROM ob_price_version",
    ] {
        let error = sqlx::query(AssertSqlSafe(statement))
            .execute(&pool)
            .await
            .expect_err(statement);
        assert_eq!(sqlstate(&error), "OB901", "{statement}");
    }
    let error = sqlx::query(
        "INSERT INTO ob_price_version (effective_from, content_hash) \
         VALUES (now() + interval '1 day', sha256('not its rows'))",
    )
    .execute(&pool)
    .await
    .expect_err("a hash that is not its rows'");
    assert_eq!(sqlstate(&error), "OB903");
    let error = sqlx::query(
        "INSERT INTO ob_price_version (effective_from, content_hash) \
         VALUES (now() - interval '1 day', ob_price_content_hash(now() - interval '1 day', '[]', '[]'))",
    )
    .execute(&pool)
    .await
    .expect_err("back-dated");
    assert_eq!(sqlstate(&error), "OB205");
    assert_eq!(ledger.price_versions().await.unwrap().len(), 1);
}

/// A version is written while no intake rates: a load waits for an intake that holds the price book's ROW SHARE
/// lock, and goes on when it ends.
#[tokio::test]
async fn a_load_waits_for_an_intake_that_is_rating() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    let t = now(&ledger).await;
    let mut rating = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE ob_price_version IN ROW SHARE MODE")
        .execute(&mut *rating)
        .await
        .unwrap();
    let loader = ledger.clone();
    let list = example_list(plus(t, MINUTE), 150);
    let load = tokio::spawn(async move { loader.load_price_list(&list).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!load.is_finished(), "the load waits for the lock");
    rating.rollback().await.unwrap();
    let loaded = tokio::time::timeout(Duration::from_secs(5), load)
        .await
        .expect("the load goes on")
        .unwrap()
        .unwrap();
    assert!(!loaded.replayed);
}

/// The price book's refusals reach the caller with their rule, class and position, through the real SQL.
#[tokio::test]
async fn the_price_book_refusals_reach_the_caller_with_their_class() {
    let Some((ledger, _)) = ledger_and_pool().await else {
        return;
    };
    let t = now(&ledger).await;
    let list = example_list(plus(t, MINUTE), 150);
    ledger.load_price_list(&list).await.unwrap();
    let conflict = ledger
        .load_price_list(&example_list(plus(t, MINUTE), 151))
        .await
        .expect_err("another list at the same time");
    assert_eq!(
        (conflict.rule(), conflict.class()),
        (Some(Rule::VersionConflict), ErrorClass::Conflict)
    );
    let refusal = conflict.refusal().expect("a refusal");
    let at = refusal.position().expect("a position");
    assert_eq!((at.line(), at.key()), (2, Some("effective_from")));
    assert!(refusal.to_string().contains("line 2"), "{refusal}");
    let unpriced = ledger
        .rate(&raw("x", "images.generated", 1, &[], plus(t, 2 * MINUTE)))
        .await
        .expect_err("unpriced");
    assert_eq!(
        (unpriced.rule(), unpriced.class()),
        (Some(Rule::UnpricedMeter), ErrorClass::Invalid)
    );
}

/// ANR-1663: the two tables updated once after their insert vacuum at 2%, and so does every partition, the ones
/// there when the migration ran and the ones the job makes later.
#[tokio::test]
async fn the_updated_tables_and_every_partition_carry_the_autovacuum_settings() {
    let Some((ledger, pool)) = ledger_and_pool().await else {
        return;
    };
    // A day further ahead than the job made at start, so the partition is made by the function as it is now.
    ledger.prepare_partitions().await.unwrap();
    sqlx::query("SELECT ob_prepare_partitions(7, 40)")
        .execute(&pool)
        .await
        .unwrap();
    let tables: Vec<(String, Option<Vec<String>>)> = sqlx::query_as(
        "SELECT c.relname::text, c.reloptions FROM pg_class c \
         WHERE c.relname = 'ob_event_outcome' \
            OR c.oid IN (SELECT inhrelid FROM pg_inherits WHERE inhparent = 'ob_usage_event'::regclass) \
         ORDER BY 1",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        tables.len() > 30,
        "the far partition exists: {}",
        tables.len()
    );
    for (name, options) in tables {
        let options = options.unwrap_or_default();
        assert!(
            options.contains(&"autovacuum_vacuum_scale_factor=0.02".to_owned()),
            "{name}: {options:?}"
        );
    }
}

/// ANR-1663: the backlog is counted up to a cap, so the query's cost does not grow with the queue.
#[tokio::test]
async fn the_queue_backlog_is_counted_up_to_its_cap() {
    let Some((ledger, _pool)) = ledger_and_pool().await else {
        return;
    };
    let empty = ledger.queue_stats().await.unwrap();
    assert_eq!((empty.backlog, empty.oldest_age), (0, Duration::ZERO));
    let t = now(&ledger).await;
    let batch: Vec<_> = (0..5)
        .map(|i| event(&format!("e{i}"), "o1", "m1", 1, t))
        .collect();
    take(&ledger, &batch).await;
    assert_eq!(ledger.queue_stats().await.unwrap().backlog, 5);
    assert_eq!(ledger.queue_stats_up_to(3).await.unwrap().backlog, 3);
    assert_eq!(ledger.queue_stats_up_to(5).await.unwrap().backlog, 5);
    assert_eq!(ledger.queue_stats_up_to(100).await.unwrap().backlog, 5);
    assert_eq!(adam_treasury_pg::QUEUE_BACKLOG_CAP, 1_000_000);
}

/// The configuration the SQL tests write by hand in `jsonb` is the one the testkit builds.
#[test]
fn the_hand_written_config_is_the_testkits() {
    assert_eq!(
        adam_treasury_testkit::fixtures::config().to_json(),
        "{\"currencies\":{\"1\":\"EUR\",\"2\":\"USD\"},\"currency_order\":[1,2],\"labels\":[2,1],\"lots\":[{\"kind\":\"allowance\",\"soonest\":true},{\"kind\":\"promotion\",\"soonest\":true},{\"kind\":\"adjustment\",\"soonest\":false},{\"kind\":\"payment\",\"soonest\":false}]}"
    );
}
