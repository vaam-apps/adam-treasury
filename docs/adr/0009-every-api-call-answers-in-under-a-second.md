# 0009. Every API call answers in under a second

Status: **Proposed** (2026-11-28). The owner's requirement quoted under *Context* stands; the reading in *Decision* is
the card's (ANR-1522) and is for the owner to confirm.

## Summary

Speed is a requirement of the service: **every `/v1` route answers with a 99th percentile under one second**, measured
on the server (`http_server_request_duration_seconds`) under concurrent load on PostgreSQL 19. Three things hold it:
an end-to-end test that fails when a route's p99 reaches one second, an alert that fires when a deployed route's p99
reaches 0.5 s (warning) or 1 s (critical), and the indexes that keep the reads from growing with the size of a table.

## Context

The owner, 2026-11-28: *"one quality requirement of usage-data and openbilling-rs is speed: they should answer in
less than a second."*

"They" is every call a caller makes, not the average one, and "a second" is what a person or a producer waits for
before it counts the service as slow. An average hides the slow call; a maximum is one garbage collection or one
lock away from failing every night. The 99th percentile is the usual middle: one call in a hundred may be slower
than the rest, and none of the routine ones.

## Decision

1. **The requirement.** Every route of the API (`GET`/`POST` under `/v1`: the models `accounts`, `lots`,
   `usage_outcomes`, and the procedures, reads and writes) answers with **p99 < 1 s**. The payment webhook is held to
   the same figure, though it is not under `/v1`. The probes are not the API.
2. **The measure** is the server's: `http_server_request_duration_seconds`, one observation per request, from the
   outermost layer to the end of the response (`observe` in `openbilling-http`), by method, route, procedure and
   status class. The client's wait for a connection and the network are not in it.
3. **The load** is concurrent, with a realistic volume: see *The test*. A single caller on an empty database proves
   nothing about a table with ten million rows.
4. **The test** (`e2e/latency.rs`, a scenario of the end-to-end suite, in CI's Test job) starts the real service,
   seeds it, calls every route 100 to 400 times at 32 calls in flight, mixed and shuffled so that reads compete with
   writes and with the drain, and fails if any route's p99 is one second or more. It times calls **on the client**,
   which measures more than the server does (the socket, the client's own scheduling): the figure it finds is an
   upper bound of the server's, and a pass proves the requirement with room to spare. It prints a table of p50, p95,
   p99 and the maximum per route, and appends it to the job's summary.
5. **The alert** is `OpenbillingHttpP99Warning` (0.5 s) and `OpenbillingHttpP99Critical` (1 s), both for 5 minutes,
   over `histogram_quantile(0.99, sum by (le, job, route, procedure) (rate(…_bucket{route!~"/healthz|/readyz"}[5m])))`
   (signal `http_p99_seconds` of `tools/dashboards/thresholds.toml`). It groups by `procedure` as well as `route`
   because every procedure shares the route `/v1/$procs/{name}`: a slow `getStatement` would otherwise be averaged
   into the fast writes. Both labels are closed sets (`route`: the models, `/v1/$procs/{name}`, the webhook, `other`;
   `procedure`: the 17 names, `unknown` or empty), so the cardinality is a few dozen series. 0.5 and 1 are bounds of
   the duration buckets (`BUCKETS`), so the quantile is not interpolated across the threshold. The dashboard shows the
   quantiles by route and procedure and a stat, `Slowest p99`, coloured by the same thresholds.
6. **The fix, where one is needed, is in SQL** (agent guide, rule 12): a new migration, never an edit of an applied
   one. `20261128000005_read_indexes.sql` is the first.

## The test

Seeded through the API: 40 owners with two accounts each, a debt limit and a member cap, credits of three kinds,
a price book, 40 000 pre-priced and 3 000 raw usage events over five days, drained into the ledger by the service's own
drain. Written straight into the tables, because the intake window is seven days and older usage cannot be sent:
**a month of history, 1 000 000 applied outcomes**, and 200 000 credits of 2 000 other owners; then `VACUUM ANALYZE`,
which is what autovacuum does within a minute of a load this size. This is the one write of the end-to-end suite that is
not the API's, and it is only history.

Each of the 26 routes below is called 100 times (the administrative ones), 250 (the writes of the hot path) or 400 (the
reads): the 13 reads of `/v1` and the procedures, the 12 writes, and the webhook. The suite runs the server as a debug
build, which is several times slower than the release one.

## What it found

At 1 000 000 outcomes of history nothing reached a second, before or after. The reads were already the slowest part
and grew with the table. Before and after `20261128000005_read_indexes.sql`, the same test, p99 of the client's
timings, locally (PostgreSQL 19.0, debug build, 4 cores):

| Route | Before | After |
|---|---|---|
| `GET /v1/usage_outcomes?owner=…` | 344 ms | 118 ms |
| `GET /v1/usage_outcomes` (operator, every owner) | 286 ms | 151 ms |
| `GET /v1/usage_outcomes?owner=…&member=…&state=applied` | 207 ms | 108 ms |
| `getStatement` | 272 ms | 102 ms |
| `getUsageSeries` | 218 ms | 81 ms |
| `getAllowed` | 263 ms | 77 ms |
| `listCredits` | 155 ms | 73 ms |

The statements behind them, on PostgreSQL 19.0 with 4.2 million outcomes (100 000 of the owner asked about) and one
million credits, `EXPLAIN (ANALYZE)`:

| Read | Before | After | Why |
|---|---|---|---|
| Usage per day, the statement's usage lines | 190 ms | 13 ms | A heap read of every applied row of the owner; now an index-only scan |
| The list's total count of one owner's outcomes | 130 ms | 11 ms | A scan of the whole table: no index began with `owner` for every state |
| One owner's credits (the credits list, the statement) | 50 ms | 0.1 ms | A scan of the whole table: the table's only index is its key |

These grow in proportion to the table, so a table ten times larger would have crossed a second where the test's does
not. The migration adds `INCLUDE (amount, meter)` to the per-day partial index, `INCLUDE (amount)` to the per-member
one, an index `(owner, event_id)` and an index `(account_id, created_at)` on credits. No function changes; the store's
test (`the_reads_over_a_whole_table_have_an_index_to_answer_from`) holds that the indexes exist and fit the queries.
Building them blocks writes to their tables for as long as the build takes: apply the migration in a quiet minute on
a table of tens of millions of rows.

**Still linear, and not fixed here.** The operator's list of every owner's outcomes carries CrateStack's `totalCount`,
a `count(*)` of the whole table (125 ms at 4.2 million rows; no filter, so no index helps), and a usage series or
statement of one owner with a hundred thousand outcomes a month reads that many index entries (13 ms). Both are
well under a second at the volumes above and cross it at about ten times more. The answer then is a rollup table kept in
the commit of the drain, and a list that does not count; neither is built, and the alert is how it would be noticed.

## Consequences

- A change that makes a route slow fails the Test job before it merges; a deployment that is slow says so by the
  alert.
- The test is slower than the other scenarios (about 45 s locally, the seeding apart) and uses one service and one
  database. It prints the table only when it runs with `--nocapture`; CI runs it as a step of its own for that reason.
- The p99 of a route with a handful of requests in the window is noisy: the alert's `for` of 5 minutes is what holds
  it. A route that is rarely called can be slow for a while unnoticed.
- The measure on the client is not the server's histogram. The server's own is what the alert reads, proven against a
  real Prometheus by `tools/observability/run.sh`, and by `promtool test rules` for the thresholds.

## Still open

- **The reading.** The owner said "less than a second"; this ADR reads it as p99 on the server, for every route, under
  load. If the owner means the maximum, or the median, the test and the thresholds change in one place each.
- **The load.** 32 calls in flight and a million outcomes of history are the test's choice, not a measured production
  profile; nobody has run this service in production.
- **A release build.** The test measures a debug build in CI; a release build is several times faster, and the
  figures of this page are not the production ones.

*Verified:* the local figures above, on 2026-11-28, with the commands of this repository (`cargo test -p openbilling
--test e2e latency -- --nocapture`, `EXPLAIN (ANALYZE)` on PostgreSQL 19.0). **In CI** (run 46161177629, job 141028609576, at 741d11c, a GitHub-hosted runner, PostgreSQL 19.0 service): all 26 routes passed; the slowest p99 was 267 ms (`GET /v1/usage_outcomes`, operator, every owner), then 236 ms (`startTopUp`), 208 ms (`reconcileRefund`), 201 ms (`reconcilePayment`) and 196 ms (`recordRawUsage`); every other route's p99 was under 195 ms.

## Amended 2026-11-29 (ANR-1663): cheap wins

- `20261129000001_autovacuum.sql`: vacuum at 2% (analyze at 1%) on `ob_event_outcome` and every usage partition, so the
  visibility map the index-only scans of `…005` rely on does not go stale on a large table. `fillfactor` is left alone:
  the one update of a row changes `state`, which the partial indexes' predicates read, so it is never heap-only.
- The queue gauge counts at most 1 000 000 events (`QUEUE_BACKLOG_CAP`) instead of the whole queue every 15 s; a value at
  the cap means "at least". An alert threshold above it would never fire.
- `serve` deletes the expired idempotency records every hour; CrateStack never does.
- The release profile is thin LTO, one codegen unit, symbols stripped. The latency figures above are a debug build.
