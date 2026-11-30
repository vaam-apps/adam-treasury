# 0010. The database pool is configured, and the service is ready for a transaction-mode pooler

Status: **Proposed** (2026-11-28). The owner's requirement quoted under *Context* stands; the names are the shared
contract of every backend; the readings in *Decision* are for the owner to confirm.

## Summary

The pool's size and timeouts and a per-statement timeout are settings of the deployment, not constants:

- the configuration file's `database.pool.maxConnections`, `minConnections`, `acquireTimeoutMs`, `idleTimeoutMs` and
  `maxLifetimeMs`, and `database.statementTimeoutMs`; every default is what the service did before (10, 0, 5 s,
  10 min, 30 min, none), so nothing changes until a deployment sets a value;
- a second, optional secret, `OPENBILLING_DATABASE_DIRECT_URL` (or `_FILE`): the database itself, for what a
  transaction-mode pooler cannot carry: the migrator, the retention job's session advisory lock and `LISTEN`. Left out,
  `OPENBILLING_DATABASE_URL` serves them, as before. With it, `OPENBILLING_DATABASE_URL` may be a PgBouncer or a
  CloudNativePG `Pooler` in transaction mode.

## Context

The owner, 2026-11-28: *"we need external control over the db-pool for better scaling. All backends should know how to
configure that."*

The contract every backend follows (the same keys in every service, `database.url`, `database.directUrl`,
`database.pool.*`, `database.statementTimeoutMs`) is kept outside this repository. Before this record the store opened
one pool of ten connections with a five-second wait (`ACQUIRE_TIMEOUT`, `DEFAULT_MAX_CONNECTIONS` in
`openbilling-pg`), and three things only worked on a direct session:

| What | Where | Why a transaction-mode pooler breaks it |
|---|---|---|
| The migrator | `PgStore::migrate` | sqlx takes a session `pg_advisory_lock` for the run |
| The retention job's lock | `ob_retention_try_lock` (`pg_try_advisory_lock`), migration `20261128000001` | a session lock is the server connection's; the pooler hands that connection to another client between statements, and the job also sets `lock_timeout` and `statement_timeout` with `set_config(…, false)` on the session |
| The drain's wake-up | `PgLedger::wakeup` (`LISTEN`) | a notification goes to the server session that listens, not to the client |

## Decision

1. **The keys.** The file named by `OPENBILLING_CONFIG` takes `database.pool.maxConnections` (1 to 1000),
   `minConnections` (0 to `maxConnections`), `acquireTimeoutMs` (1 to 3 600 000), `idleTimeoutMs` and `maxLifetimeMs`
   (0 is never, else up to 604 800 000) and `database.statementTimeoutMs` (0 is none, else up to 86 400 000). Each is
   validated at start; a refusal names the key, never the value, and the chart refuses the same values at render
   (`templates/_validate.tpl`). They are wired into sqlx's `PgPoolOptions` (`max_connections`, `min_connections`,
   `acquire_timeout`, `idle_timeout`, `max_lifetime`).

   **Departure from the contract's env column.** The contract lists an environment variable per key
   (`OPENBILLING_DATABASE_POOL_MAX_CONNECTIONS`, …). This repository's rule is that no setting is read from both the
   environment and the file, and the policy lives in the file; so the non-secret knobs have **no variable** here, and
   only the two URLs, which are secrets, are environment variables (`OPENBILLING_DATABASE_URL` and the new
   `OPENBILLING_DATABASE_DIRECT_URL`, each with a `_FILE` form). The names in the file are the contract's camelCase
   (`maxConnections`), not the snake_case the file's older keys use (`debt_limit`): the contract binds every backend.
   The URLs are refused in the file (`deny_unknown_fields`), and the direct URL is refused when it equals the pooled one.

   *Amended 2026-11-30 (ADR 0014).* No setting is read from the environment now. The two URLs are files the YAML names,
   `database.url_file` and `database.direct_url_file`, each holding the URL. The direct one is still refused when it holds
   the pooled URL. The rest of this point stands.
2. **The statement timeout is `SET LOCAL`.** With `statementTimeoutMs` above 0, every statement of the ledger runs in a
   transaction whose first statement is `SELECT set_config('statement_timeout', '<n>ms', true)`, which is `SET LOCAL`
   and ends with the transaction. It is never a startup parameter (PgBouncer rejects or drops them) and never a
   session `SET`. The store does this once, in an `Executor` over the pool (`openbilling-pg/src/timed.rs`), so no
   caller changes; with the timeout off a statement runs as it always did, with no transaction. The cost, when it is on,
   is `BEGIN` and `COMMIT` around each single statement. **What it does not cover:** the retention run, which sets its own
   longer `lock_timeout` and `statement_timeout` on its direct connection (`retention.timeout`), and the queries
   CrateStack makes itself through the pool it is handed (the API's reads and its idempotency table), which this
   repository does not wrap.
3. **A direct pool.** `PgStore` holds two pools: the pooled one (`database.pool.*`) and, when `OPENBILLING_DATABASE_DIRECT_URL`
   is set, a small direct one (at most four connections: the listener, a retention run and a migration, with the same acquire
   timeout). With no direct URL the direct pool is the pooled pool, so a deployment that sets nothing behaves as before. The
   migrator, `PgLedger::wakeup` and `run_retention` use the direct pool; everything else the pooled one. With a pooler and
   no direct URL the service starts and then fails at the first thing that needs a session; `serve` prints which of the
   two it is running with, and the chart documents the pair.
4. **No startup options.** sqlx's startup message carries `extra_float_digits=2`, which PgBouncer refuses
   (`unsupported startup parameter`). The store turns it off (`PgConnectOptions::extra_float_digits(None)`); PostgreSQL
   12 and later send floats at full precision by default, and 19 is the minimum. The other startup parameters sqlx sends
   (`DateStyle`, `client_encoding`, `TimeZone`) are tracked by PgBouncer by default. The service sets no `options`.
5. **Prepared statements.** sqlx names its prepared statements and caches 100 per connection
   (`statement_cache_capacity`, default 100). PgBouncer 1.21 and later track protocol-level prepared statements across
   server connections when `max_prepared_statements` is above 0, so the default cache works and **is left as it is**; a
   PgBouncer older than 1.21, or `max_prepared_statements = 0`, does not work with sqlx's cache (the failure is
   `prepared statement "sqlx_s_N" does not exist`), and the documentation says so rather than turning the cache off for
   everyone.
6. **The chart.** `openbilling.database.directKey` (and `directExistingSecret`, default the pooled Secret) names the
   key of the direct URL; with none, `OPENBILLING_DATABASE_DIRECT_URL` is not rendered. The pool's keys are
   `openbilling.config.database.*`, unset by default, so the rendered file is unchanged.

## Evidence

- **Verified 2026-11-28** against PostgreSQL 19.0 and PgBouncer 1.26.1 in transaction mode with
  `max_prepared_statements = 200`: the whole `ledger_conformance!` suite (27 cases), `retention_conformance!` (5, which
  detach and drop partitions) and a test of `LISTEN` and the retention lock (`crates/openbilling-pg/tests/pooler.rs`, 33
  tests in all) pass with the pooled URL through PgBouncer, the direct URL on the server and a statement timeout of 30 s
  (every statement in a transaction with `SET LOCAL`); and the real `openbilling serve` (`e2e/pooler.rs`) takes in 20
  events, drains them and balances, with a pool and a timeout from the configuration file. Before the
  `extra_float_digits` change every one of them failed at connect.
- sqlx 0.9.0 source (`sqlx-postgres-0.9.0/src/options/mod.rs`: `statement_cache_capacity: 100`, `extra_float_digits:
  Some("2")`; `sqlx-core-0.9.0/src/pool/options.rs`: the defaults `idle_timeout` 10 min, `max_lifetime` 30 min,
  `min_connections` 0), *verified 2026-11-28*. The PgBouncer facts (`max_prepared_statements` since 1.21; startup
  parameters; transaction mode drops session state) are from its documentation and the run above.
- The unit tests of `openbilling-pg/src/timed.rs` show the timeout cancelling a slow statement (`57014`), the setting seen
  inside the statement and gone from the connection afterwards.
- CI runs the pooler tests in the Test job against PgBouncer from Ubuntu 24.04's archive (version printed and held at
  1.21 or later by the step) in front of the job's PostgreSQL 19.0, failing instead of skipping.
- **Not proven:** a CloudNativePG `Pooler` (PgBouncer, but its own configuration); a deployment; behaviour under load through
  a pooler (the latency scenario of ADR 0009 does not run through one).

## Consequences

- Nothing changes for a deployment that sets nothing: the same ten connections, five seconds, ten minutes and thirty
  minutes, no timeout, one URL.
- A deployment behind a pooler sets two secrets and (usually) a smaller `maxConnections` per replica; the pooler's
  server pool, not this one, bounds the database.
- Two more places can fail at start (the direct URL, a bad value), and both say which key.
- The `Executor` over the pool is code of ours on sqlx's trait, and `Executor::describe` is a required method behind
  sqlx's `offline` feature, which the workspace now names itself (`sqlx-postgres` with `offline`) so it does not depend on
  another crate turning it on. A sqlx upgrade may change the trait.

## Alternatives rejected

| Alternative | Why not |
|---|---|
| The statement timeout as a connection `options=-c statement_timeout=…` | A startup option: PgBouncer refuses or drops it, and it says nothing about a pooled connection's next client |
| `SET statement_timeout` after connect (`after_connect`) | Session state on a connection the pooler shares between clients: it leaks to or from other clients |
| Wrapping each call site in its own transaction | About thirty call sites repeated, each a chance to forget; the executor does it once |
| Turning the statement cache off (`statement_cache_capacity(0)`) | Slower for everyone, and not needed with PgBouncer 1.21 or later, which the contract requires |
| An environment variable per knob | Rule: no setting is read from both the environment and the file; the deployer's policy is the file's (the contract's env column is set aside for the non-secret knobs) |
