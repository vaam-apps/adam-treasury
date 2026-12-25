# adam-treasury-pg

The PostgreSQL store of adam-treasury, on [sqlx](https://crates.io/crates/sqlx), and the price book's YAML parser,
[serde-saphyr](https://crates.io/crates/serde-saphyr) (deserializing only). The sqlx features are `runtime-tokio`,
`tls-rustls`, `postgres` and `migrate`. Without `macros`, the build checks no query against a database.

**PostgreSQL 19 is the minimum.** The store uses its features rather than workarounds for older versions (ADR 0001,
amended 2026-11-27): `INSERT … ON CONFLICT … DO SELECT … RETURNING old…` for every once-only write, `uuidv7()` for the
ids the service makes. `connect` refuses an older server with `Error::UnsupportedServer`.

**Every rule of the ledger is SQL** in `migrations/` (agent guide, rule 12; [ADR 0002](../../docs/architecture/09-architecture-decisions.md)).
The Rust code calls one function per write or internal operation and maps the answer; a read that carries no rule
is a plain parameterized query (the owner's decision of 2026-11-27). It implements no rule.

The migrations, one row each: [How the ledger's rules live in SQL migrations](../../docs/migrations.md).

**Telemetry.** Every `LedgerStore` and `PriceBook` method, `prepare_partitions` and `queue_stats` runs in a `db.query`
span (`db.operation`, never a parameter). They record into `adam-treasury-telemetry`'s registry: events at intake by
result and refusal rule, the drain's decisions and a debit posting per applied event. They also record the drain's
duration and its last success (the drain's lag). Last, they record a posting per credit, allowance or reversal that was
not a replay. `PgLedger::queue_stats` and `sample_metrics` feed the gauges the dashboards read. `queue_stats` gives the
backlog and the age of the oldest event; `sample_metrics` gives those and the pool's gauges. The backlog counts up to
`QUEUE_BACKLOG_CAP` = 1 000 000, so the query's cost stays bounded. A gauge at the cap means "at least", and an alert
threshold above it never fires.

Each function says why it is `LANGUAGE sql` with a SQL-standard body or `plpgsql`. The functions raise SQLSTATEs of
class `OB`; `src/sqlstate.rs` maps each one, in one table, to a refusal or an error class.

## API

- `PgStore::connect(url)` and `connect_with(options, max_connections)` open a pool and check the server version.
  `connect_pooled(url, direct_url, PoolSettings)` (and `connect_pooled_options` with parsed options) opens the pool with
  every setting of [ADR 0010](../../docs/architecture/09-architecture-decisions.md). With a direct URL
  it also opens a second small pool, of at most four connections, for what needs a session.
- `PoolSettings` holds `max_connections` (10), `min_connections` (0), `acquire_timeout` (5 s), `idle_timeout` (10 min,
  `None` is never), `max_lifetime` (30 min, `None` is never) and `statement_timeout` (`None`: none). `Default` is the old
  behaviour.
- `migrate(&LedgerConfig)` applies `migrator()` **on the direct pool**. It runs on one connection that has the file's
  currency and label numbers as two session settings. The migration that numbers them reads those settings to convert
  rows that exist; see below. The store also has `server_version_num()`, `ping()`, `pool()`, `direct_pool()` (the same
  pool as `pool()` when no direct URL was given), `statement_timeout()` and `close()`.
- No startup option is sent. sqlx's `extra_float_digits` is turned off, because PgBouncer refuses it. So the pooled URL can be a PgBouncer in transaction mode. That needs 1.21 or later, with `max_prepared_statements` above 0. sqlx keeps its default cache of 100 named statements (*verified 2026-11-28*, PgBouncer 1.26.1).
- **A statement timeout** (`PoolSettings::statement_timeout`) is `SET LOCAL`: `src/timed.rs` is an `sqlx::Executor` over
  the pooled pool that runs each statement of `PgLedger` in a transaction whose first statement is
  `set_config('statement_timeout', '<n>ms', true)`; with none, a statement runs as before, with no transaction. The
  retention run and the listener are not wrapped (they use the direct pool).
- `migrator()`: the twenty-one migrations, embedded. sqlx sends each file whole as one simple-protocol query, so no
  `BEGIN ATOMIC` body is split on `;`.
- `PgLedger::new(&store, LedgerSettings, LedgerConfig)` takes the deployer's currencies, labels and lot order (ADR 0013). It
  implements `adam_treasury_core::LedgerStore` and `adam_treasury_core::PriceBook`. `load_price_list` parses the YAML
  (`src/price_list.rs`) and calls `ob_load_price_list`. `rate` calls `ob_rate`, in the currency `ob_spend_account` chooses when the event names none. `intake` and
  `intake_raw` call `ob_intake`, with the currencies `ob_spend_currencies` fills in for raw events that name none (ADR 0017). `price_versions` and `outcome` are plain queries.
- `LedgerSettings` holds four values. They are the window (default seven days and five minutes) and the partitions made ahead (default 2 days). They are also the `NOTIFY` interval (default 100 ms) and the retention margin (default 90 days). `prepare_partitions()` makes the
  partitions of every day intake accepts and of the days ahead.
- The ledger turns a currency code or a label name into the number the database holds, and back, at its edge. A name the
  file does not list is sent as `0`, which no row has, so the SQL refuses it by its own rules. The ledger passes the
  configuration to each function that needs it as `p_config jsonb` (`LedgerConfig::to_json`). `verify_config()` returns
  `Error::UnlistedNumbers` when the database holds a currency or label number the file does not list.
- `PgLedger` implements `adam_treasury_core::BudgetLedger` (ADR 0020, proposed): `set_budget`, `budget_allowed` and
  `budget_usage` call `ob_set_budget`, `ob_budget_allowed` and `ob_budget_usage`.
- `PgLedger` implements `adam_treasury_core::PartitionRetention` (ADR 0001, point 10, amended 2026-11-28).
  `drop_expired_partitions(margin)` drops every partition whose whole day is older than the window plus the margin, and
  answers the days it dropped. `run_retention()` does so with `LedgerSettings::retention_margin` (default 90 days; the
  deployer's, from `retention.margin` of the configuration file). It never drops a partition inside the window plus the
  margin. Nor does it drop one holding an event still `received`, or one whose day has an outcome still `pending`. **It
  runs four steps on one connection.** First `ob_retention_try_lock`: a run that does not get it answers `skipped` and
  does nothing. Then `ob_expired_partitions`, the plan. Then, for each partition, the statement the plan returned:
  `ALTER TABLE … DETACH PARTITION … CONCURRENTLY`, or `FINALIZE` for a partition a cut-short detach left pending. It
  runs that as a top-level command, because PostgreSQL 19 refuses it in a transaction block, a function or a procedure
  (*verified 2026-11-28*). Last, `ob_drop_partition`. The next run finishes a run that stopped between the steps.
  PostgreSQL refuses a second detach while another partition is pending-detach (*verified 2026-11-28*), so the plan
  lists pending partitions first, as `finalize`. One partition failing does not stop the others: it counts each drop as
  it happens and returns the first failure. The connection has the `lock_timeout` and `statement_timeout` of
  `LedgerSettings::retention_timeout` (default 5 minutes), and a timeout is `unavailable`. It closes the connection
  after each run, so the session lock cannot outlive it. Outcomes stay for good, so the ledger still refuses an id
  applied in a dropped partition as `id_reused`. It counts `treasury.partitions.dropped`.
- `PgLedger` implements `adam_treasury_core::TopUpLedger` (ADR 0003, amended 2026-11-28). `record_top_up`,
  `settle_top_up`, `claim_expiring_top_ups`, `expire_top_up`, `resolve_top_up`, `expire_stale_top_ups` and
  `claim_pending_top_ups` each call one function of `…top_ups.sql`. `treasury.topups.resolved` counts `resolve_top_up`
  by `outcome` and `result`; its log line holds the resolution, the field and `replayed` only. `expire_stale_top_ups` is
  the backstop, `ob_expire_pending_top_ups($stop_after, $batch, $last_read_for)`. It expires top-ups at
  `stop_after + last_read_for`, and only when `last_read_at >= created_at + stop_after`, a last read attempted.
  `LedgerSettings::unrecorded_top_ups` (default `Refuse`, the deployer's `payments.unrecorded`) goes to
  `ob_settle_top_up` as an argument. `PgLedger` counts a mismatch once, here, only when the call marked it (`o_marked`),
  in `treasury.payments.mismatches` (the field is the label). It logs the mismatch as a warning with the field and the
  class, never a value.
- `PgLedger::wakeup()` returns a `Wakeup` listening on `NOTIFY_CHANNEL`; `wait(poll)` answers `Woken::Notified` or
  `Woken::Polled`. Intake notifies after it commits, at most once per interval; a notification carries no data. The
  listener is a connection of the direct pool: `LISTEN` does not work behind a pooler in transaction mode. The retention run takes
  its session advisory lock on a direct connection too.
- `sqlstate::{LEDGER_SQLSTATES, RULES_DECIDED_IN_RUST, meaning_of, Meaning, Names}`: the map, and what a DETAIL names (events or a position in a price list).

Errors carry a class (`adam_treasury_core::Classify`). A network failure, a pool timeout or a SQLSTATE of class `08`,
`53` or `57P01`–`57P03` is `unavailable`. So are a serialization failure, a deadlock and an event for a day with no
partition. A refusal has its rule's class; the rest is `internal`. An error's message never holds the URL, which can
carry a password.

**Not built:** an external read API for the price book (it will be
CrateStack's, in `adam-treasury-http`, which today only loads one: `loadPriceList`). The worker loop is
`adam-treasury serve` (`bin/adam-treasury`), which drains on `LISTEN/NOTIFY`, prepares partitions and, with
`price_book`, loads the price book from a file through `load_price_list`.

## sqlx version

This crate pins sqlx `=0.9.0`, not the newer 0.9.1. CrateStack 0.21.2, the stack ADR 0001 names, pins `=0.9.0`. Cargo
cannot build two semver-compatible versions of one crate, so move them together.

## Tests

| Test | Needs |
|---|---|
| Unit tests in `src/` (error classes, every SQLSTATE's meaning, the table and the migrations naming the same codes, every file in `migrations/` listed in `MIGRATIONS`, DETAIL parsing of events and of positions, a malformed URL, the YAML parser's lines and refusals, a refusal that quotes nothing of the list) | nothing |
| `tests/connect.rs` (connect, the server version, ping, close) | `TREASURY_TEST_DATABASE_URL`, a PostgreSQL 19 or later |
| `tests/pool_settings.rs` (the defaults, every setting reaching the pool, a direct URL making a pool of its own, a bad direct URL failing the start without quoting it) and `src/timed.rs`'s tests (the timeout cancels a slow statement with `57014`, is seen inside and gone from the connection after, with none nothing is cut short) | the same |
| `tests/pooler.rs`: the ledger and retention conformance suites, and `LISTEN` and the retention lock, with the pooled URL through a PgBouncer in transaction mode, the direct URL on the server and a statement timeout | the same, and `TREASURY_TEST_POOLER_URL`, a PgBouncer 1.21 or later (`pool_mode = transaction`, `max_prepared_statements` above 0; any database name passes through); skips without it, fails instead under `TREASURY_TEST_REQUIRE_POOLER=1` (CI sets it) |
| `tests/ledger.rs`: the whole conformance suite of `adam-treasury-testkit`, 27 cases, each on a fresh database | the same, and a user that may create databases |
| `tests/price_book.rs`: the price book's conformance suite, 9 cases, each on a fresh database | the same |
| `tests/top_ups.rs`: the top-up conformance suite, 6 cases (and 2 of its own, below), each on a fresh database (recorded once and other terms refused; every field that differs credits nothing and stays refused; the unrecorded policy both ways; the recorded terms credited once by eight settles at once; canceled is final; claims respect the three windows and the limit and are disjoint under concurrency), and what only PostgreSQL shows: a claim skips a row another connection holds locked and still fills its limit; an unrecorded payment is kept as a mismatched row; the table refuses a change of terms, a delete, a truncate and a second final state (`OB901`); `ob_open_mismatches` lists only the open mismatches, oldest first, with the filters, keyset pages over rows of one creation time, and a bound of 500 rows | the same |
| `tests/retention.rs`: the retention conformance suite, 5 cases, each on a fresh database, and what only PostgreSQL shows: the settings' margin decides what `run_retention` drops (default 90 days), a run cut short after the detach, or in it (a partition left pending-detach), is finished by the next, a run that finds the lock held does nothing and a run releases it, an outcome still `pending` keeps its partition, `ob_drop_partition` refuses (`OB904`) a name that is not a partition's, a day inside the margin, an attached partition and one holding an undecided event, and a table that is not ours is never listed | the same |
| `tests/sql.rs`: migrations apply once and every function answers (and none is untested), the payload hash test vector, append-only tables, an unbalanced transaction cannot commit, the cap whoever writes, a drain that dies books nothing, a replay is not blocked by a held row, a missing partition is unavailable, a closed pool is unavailable, each comparison of `ob_reached` at its boundaries and an unknown or missing mode failing at the call of `ob_allowed`, intake wakes a listener, refusals reach the caller with their class; the raw payload hash test vector, half-to-even rounding in SQL, a version cannot be modified (append-only, sealed, its hash, back-dated even when written directly), a load waits for an intake that is rating, the price book's refusals reach the caller with their rule, class and position | the same |

The database tests skip (passing, with `skipped:` on stderr) when `TREASURY_TEST_DATABASE_URL` is unset. Under
`TREASURY_TEST_REQUIRE_DB=1` an unset variable is a failure instead; CI sets it. Each test creates its own database,
`ob_test_<pid>_<nanos>_<n>`, and leaves it behind: CI's server is thrown away with its job.

```sh
docker run --rm -d --name adam-treasury-pg -p 127.0.0.1:5432:5432 -e POSTGRES_HOST_AUTH_METHOD=trust postgres:19.0
TREASURY_TEST_DATABASE_URL=postgres://postgres@127.0.0.1:5432/postgres cargo test -p adam-treasury-pg
```
