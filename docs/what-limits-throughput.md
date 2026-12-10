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
- More services helped. Two decided 3 450 events/s and three decided 5 034 events/s, on a box whose four CPUs the driver
  and PostgreSQL also used.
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

The measurement did not show this cost. With 100 owners, two and three services gained rate. With one owner and one
service, the rate fell to 1 639 events/s, 26% below the runs with 100 owners. This run had a single service, so the cause is
not isolated. Three services on one owner were not tried. If one owner can send most of your traffic, measure that case.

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

`EXPLAIN (ANALYZE, BUFFERS)` on a warm database with one member of 20 000 events shows the sum is an
`Index Only Scan` on `ob_event_outcome_member`, with no heap fetches. The whole call took about 7 ms, not 484 ms, so
no new index helps. The 484 ms was not reproduced warm and one session. The plan did show the sum, and the cap lookup,
running twice per call, because the derived table was inlined. Migration `20261203000001` computes them once with
`WITH … AS MATERIALIZED`. The answer is the same; the call was about a quarter faster in three runs, which is within
noise. The cause of the 484 ms is open. Check the visibility map and autovacuum of the index, and the drain writing at
the same time, before adding a monthly counter.

## Partitions

Partitions bound the queue's size, not the rate. The service drops a day's partition once the day is older than the intake window (7 days) plus
`retention.margin`. With the default margin the queue holds up to 98 daily partitions. Dropping one is
metadata work. It does not scan rows. The tables that keep the outcome, the transaction and the entries are not
partitioned and are kept for good.

## Related

- [Size a deployment](size-a-deployment.md)
- [Configuration](configuration.md), for the pool and the retention margin
- [The ledger](ledger.md)
