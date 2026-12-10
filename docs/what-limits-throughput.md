# What limits throughput

On the measured container, the drain limits adam-treasury, not intake. A service took events more than 10 times faster than
it decided them. This page explains why, with the numbers of [the benchmark results](benchmark-results.md). They come
from one container, not from production.

## Two rates, not one

`recordUsage` stores events in a queue table and returns. The drain decides them later, one at a time. See
[the ledger](ledger.md) for the flow. So a service has an intake rate and a decision rate.

In the measurement the intake rate was 30 000 to 60 000 events/s with batches of 100 or 1 000 events. The decision rate
was 2 100 to 2 400 events/s for one service. When intake runs faster than the drain, the queue grows, and an event waits
longer for its outcome. In the 20 000-event runs the last call returned after 0.5 to 1.6 s, and the last event was decided after 8 to 9 s.

Producers feel this as lag, not as an error. The metrics `treasury.queue.backlog` and `treasury.queue.oldest_age` show it.

## Why the drain sets the rate

A drain pass claims up to 500 events with `FOR UPDATE SKIP LOCKED`. It locks the balance row of every owner and currency
in the batch, in a fixed order. It then decides the events one by one in a single transaction. Each event writes a
transaction row, two entry rows, a lot update and an outcome (`ob_drain`, in the migrations). Several services run
their own drains. They claim different events, because a claimed row is skipped by the others.

The measurement points at that loop:

- The decision rate stayed at 2 200 to 2 400 events/s while the calls in flight went from 1 to 64.
  Only the latency of a call grew, from 7 ms to 150 ms at p50.
- A bigger batch did not help. A batch of 1 000 events decided 1 731 events/s.
- A bigger pool did not help. A pool of 50 decided 2 059 events/s against 2 194 with a pool of 10.
- More services helped when the events came from 100 owners. Two decided 3 450 events/s and three decided 5 034 events/s,
  on a box whose four CPUs the driver and PostgreSQL also used. With one owner they did not: see
  [one owner, several services](#one-owner-several-services).
- The sampler found a session inside `ob_drain` on CPU in most samples. It found few lock waits.

So one drain loop is bound by the work of deciding events in order, mostly CPU in PostgreSQL. Where the limit sits on
other hardware is not measured.

## The drain batch

One drain pass takes at most 500 events. The value is the constant `DRAIN_BATCH` in `bin/adam-treasury/src/serve.rs`.
It is not a configuration key, so you cannot change it without a new build.

- **What it is:** the number of events one pass claims and decides in one transaction. The span `drain.cycle` records it
  as `treasury.batch.limit`.
- **Why 500:** it bounds the transaction and the row locks of one pass. The study found no gain from a larger batch.
  The original reasoning for 500 is not recorded here.
- **The evidence:** a batch of 1 000 events decided 1 731 events/s, below the 2 100 to 2 400 events/s of a batch of 500.
  One container produced both numbers.
- **What changes it:** only a code change. To raise the total rate, run more services. See [size a deployment](size-a-deployment.md).

Open follow-up: make the batch configurable. That adds a configuration key, which needs its own decision.

## Serialisation per owner

The drain holds an owner's balance row while it decides that owner's events. Two services cannot decide events of
one owner at the same moment. One waits for the other.

The study did not isolate this cost. It ran one service on one owner, and that run decided 26% fewer events than the
runs with 100 owners. Several services on one owner were measured on 2026-12-10, as the next section shows. The lot row,
updated 500 times a pass, was part of it: see [drain buffers](drain-buffers-with-one-owner.md).

## One owner, several services

The setup: 20 000 events, 100 events per call and 16 calls at a time. Each service had a pool of 10, and each run had
a fresh database. Each case ran five times. The table shows the median and the range of the decided rate. The batches go round
the owners and the services, so with 4 owners and 4 services each service sends the events of one owner.

The box had 4 CPUs (Intel Xeon, 2.10 GHz, 16 GB) and ran PostgreSQL 19.0 with its defaults. The driver, the service and
PostgreSQL shared it with other jobs, and its load average was 6 to 17. The rates are therefore about two thirds of the
study's. Compare the ratios, not the rates.

| Owners | Services | Decided events/s, median (range) | Against one service, same owners | Call p95, ms |
|---|---|---|---|---|
| 1 | 1 | 1 140 (1 090 to 1 397) | 1.00 | 100 |
| 1 | 2 | 904 (833 to 958) | 0.79 | 120 |
| 1 | 4 | 553 (527 to 695) | 0.49 | 120 |
| 2 | 2 | 1 031 (915 to 1 251) | | 130 |
| 4 | 4 | 1 029 (876 to 1 119) | | 141 |
| 100 | 1 | 1 520 (1 284 to 1 660) | 1.00 | 108 |
| 100 | 2 | 2 334 (2 008 to 2 884) | 1.54 | 124 |
| 100 | 4 | 3 277 (3 009 to 4 109) | 2.16 | 147 |

What the table shows:

- **One service on one owner is 25% slower** than on 100 owners (1 140 against 1 520 events/s). The study found 26%.
- **More services on one owner make the drain slower, not faster.** Two services decided 21% fewer events, four decided 51% fewer.
- **The same services spread over 100 owners gain.** Two gained 54% and four gained 116%.
- **A few owners are not enough.** Two services on 2 owners and four on 4 owners decided about what one service on one
  owner did. They did not gain, though no two services shared an owner in what they sent.

The sampler explains the loss. With two services on one owner, the drain sessions waited on `Lock:transactionid` in 40%
of the samples. With four, they waited on `Lock:tuple` in 46% and on `Lock:transactionid` in 24%. With 100 owners the
lock waits were below the top six wait events. A drain pass claims the oldest events of every owner, not only those its
service received. With few owners, every pass needs the same balance rows, and the services queue on them.

Two limits remain. Between 4 and 100 owners nothing was measured, so the owner count where services start to gain is
unknown. A mix of one heavy owner among many small ones was not measured either.

## What the pool does

The pool is the number of connections the service opens (`database.pool.maxConnections`, 10 by default). A request and the
drain take their connections from it. At 64 calls at a time with a pool of 10, a call waited for a connection and its
p50 was 150 ms. The throughput did not change with 50 connections, and p99 got worse (358 ms against 191 ms).
On four shared CPUs, more connections add contention without adding work.

Do not raise the pool because calls are slow. Check first whether the CPUs of PostgreSQL are busy. With several services,
the sum of their pools must stay under `max_connections` of PostgreSQL.

## Intake and the commit

One event per call is the slow way to write. It decided 1 325 events/s, and half of the sampled time was the write-ahead
log (`WALWrite`, `WalSync`). Every call commits and waits for the flush. A batch of 100 spreads one flush over 100 events.
The API takes up to 1 000 events per call.

## Reads

`getAllowed` ran 760 to 900 calls/s at 16 to 64 calls at a time. It sums the member's applied events of the month, so its
cost grows with them. In the run with one owner, whose one member had 20 000 events, p95 was 484 ms instead of about
30 ms. No member cap was set in that run. That the sum is also computed when no cap exists follows from reading
`ob_allowed`, which sums the month's outcomes in the same query.

The study's 484 ms did not reproduce on a warm, idle database: one session took about 7 ms. It did reproduce under
the drain, and the next section explains it.

## `getAllowed` while the drain runs

The setup: one owner with one member. The drain decided a first round of 20 000 events, and then 40 000 more arrived.
During that drain, 4 `getAllowed` calls ran at a time for 25 s. The member's month sum grew from 20 000 to
60 000 events. The same box and load as above. Each row is one run, except the first, which is four runs.

| Case | Reads during the drain, p95 ms | Reads after the drain, p95 ms |
|---|---|---|
| As built, nothing run on the database | 404, 460, 504 and 528 | 181, 192 and 225 |
| `ANALYZE ob_event_outcome` before the drain | 94 | 192 |
| `VACUUM (ANALYZE) ob_event_outcome` before the drain | 88 | 189 |
| Migration `20261203000001` applied by hand | 197 | 56 |
| The same, and `ANALYZE` | 29 | 57 |
| As built, 100 owners (members of 200 to 600 events) | 62 | 59 |

Reads after the drain used 16 calls at a time, as in the study. The p50 of the first case was 264 to 393 ms.

### What explains the gap

`EXPLAIN (ANALYZE, BUFFERS)` of the month sum, run every 3 s during the drain and then after it, shows four causes.
Their order of weight is the order below.

1. **No statistics, so a bad plan.** The runs lasted 45 to 52 s, and autovacuum had not touched the new tables when they
   ended. `ob_event_outcome` had never been analysed. The planner guessed one row and chose
   `ob_event_outcome_day`. It fetched all 60 000 heap rows to test the member there, with 1 519 buffer hits and
   120 to 200 ms. After `ANALYZE` the plan changed to a sequential scan, and the p95 under the drain fell by a factor of 5.
2. **The sum ran four times.** The plan of the service's query holds four index scans of the month, each 45 to 80 ms
   under load. Migration `20261203000001` (#103) was meant to make it one. It was missing from `MIGRATIONS` in
   `crates/adam-treasury-pg/src/lib.rs`, so no service and no database test ran it before the release after 0.15.0.
   A test now fails if a file in `migrations/` is not listed. Applied by hand, the migration cut the p95 after the
   drain from about 190 ms to 56 ms. This is the largest fix that is in the repository already.
3. **Heap fetches and the visibility map.** After the drain and before any vacuum, the visibility map held 642 of
   2 000 pages. Forcing `ob_event_outcome_member` (by hiding the day index in a scratch database) gave an index-only scan
   with 21 018 heap fetches for 60 000 rows. It took 30 to 33 ms and 1 004 buffers. After `VACUUM` the same scan had
   90 heap fetches and took 14 to 36 ms. So heap fetches cost little on their own. The visibility map matters because the
   planner counts it: with a stale map it prefers the sequential scan (92 to 134 ms, 2 000 buffers).
4. **CPU contention and cold cache.** Every plan read only shared buffers (`shared hit`, no `read`), so the cache was not cold.
   CPU contention made the numbers noisy, about 2 times from run to run, and it did not change the order of the cases.

Autovacuum did run, late. In the run of 140 000 events (130 s), it first vacuumed and analysed `ob_event_outcome` 80 s
after the database was made. It then ran once a minute. After the first pass the planner used
`ob_event_outcome_member`. The sum took 50 to 120 ms for 70 000 to 140 000 events, and heap fetches rose as the drain
dirtied the map again. In that run the reads during the drain still had a p95 of 483 ms. Most of them ran before the
first pass, and the sum still ran four times.

This fits the gap. The 7 ms of #103 was most likely a database that autovacuum had already analysed. The 484 ms came
from a fresh database, a few seconds after the load began. The risk is the first minute or two of a new table. After it,
autovacuum keeps the statistics, because the migration `20261129000001` sets vacuum at 2% and analyse at 1%.

### Is a monthly counter worth it?

Not now. The sum ran once and statistics were present. Then it took 11 to 36 ms for a member of 60 000 events.
The p95 under the drain was 29 ms. The cost grows with the member's events in the month: 140 000 events took
about 140 ms under load. A counter pays only for a member who records more than about 100 000 events a month.
Skipping the sum when no cap exists would change the answer, because `memberSpentMicros` is part of every answer.
That is an API decision, so it is not made here.

## Partitions

Partitions bound the queue's size, not the rate. The service drops a day's partition once the day is older than the intake window (7 days) plus
`retention.margin`. With the default margin the queue holds up to 98 daily partitions. Dropping one is
metadata work. It does not scan rows. The tables that keep the outcome, the transaction and the entries are not
partitioned and are kept for good.

## Related

- [Size a deployment](size-a-deployment.md)
- [Drain buffers with one owner](drain-buffers-with-one-owner.md): why one owner's passes were costly, and the fix
- [Configuration](configuration.md), for the pool and the retention margin
- [The ledger](ledger.md)
