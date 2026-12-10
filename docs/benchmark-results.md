# Benchmark results

What `tools/bench/usage.sh` measured on one container on 2026-12-08. This is not a production measurement. One box ran
the load driver, the service and PostgreSQL together, so they shared four CPUs. Use the numbers to compare scenarios,
not to promise a rate on other hardware.

To run the benchmark yourself, see [the tool's README](../tools/bench/README.md). To turn the numbers into a size for
your deployment, see [size a deployment](size-a-deployment.md). For the reasons behind them, see
[what limits throughput](what-limits-throughput.md).

## The machine and the method

| Item | Value |
|---|---|
| CPUs and memory | 4 vCPUs (Intel Xeon, 2.30 GHz), 16 GB, Linux 6.18 |
| PostgreSQL | 19.0 (PGDG package), a throwaway cluster with the server's defaults |
| Settings that matter | `shared_buffers` 160 MB, `work_mem` 4 MB, `max_connections` 100, `fsync` on, `synchronous_commit` on, `wal_sync_method` fdatasync, `max_wal_size` 1 GB, autovacuum on |
| Service | The release build of this commit, `auth.mode: headers`, one EUR currency, one label |
| Data | 20 000 events per scenario (one run of 200 000), each worth 1 000 micro-units. Every owner holds more credit than it uses, so no debt is booked |
| Ids | Event ids of 18 characters and owner ids of 16 characters. Longer ids make every row larger |

Each scenario starts a fresh database and a fresh service. The driver seeds the owners, sends the events, and the script
waits until every event is decided. It then sends 5 000 `getAllowed` calls. A batch is one `recordUsage` call and belongs
to one owner. Every run ended with every event applied and the ledger's entries summing to zero.

Each scenario ran once. Run-to-run variation was not measured, so treat differences under about 10% as noise.

## Throughput and latency

"Accepted" is the rate at which `recordUsage` calls returned. "Decided" is events divided by the time from the first call
until the last event had an outcome. Latency is per call, in milliseconds.

| Owners | Events per call | Concurrent calls | Pool | Services | Accepted events/s | Decided events/s | Call p50 | p95 | p99 |
|---|---|---|---|---|---|---|---|---|---|
| 100 | 100 | 1 | 10 | 1 | 12 359 | 2 352 | 7.4 | 12.6 | 15.9 |
| 100 | 100 | 4 | 10 | 1 | 31 190 | 2 376 | 11.6 | 18.5 | 23.6 |
| 100 | 100 | 16 | 10 | 1 | 39 888 | 2 217 | 37.7 | 55.3 | 60.7 |
| 100 | 100 | 64 | 10 | 1 | 40 709 | 2 194 | 150.5 | 183.7 | 190.6 |
| 1 | 100 | 16 | 10 | 1 | 37 906 | 1 639 | 37.3 | 70.5 | 79.7 |
| 100 | 1 | 16 | 10 | 1 | 1 329 | 1 325 | 11.5 | 18.0 | 21.8 |
| 100 | 1 000 | 16 | 10 | 1 | 59 297 | 1 731 | 188.0 | 274.4 | 275.1 |
| 100 | 100 | 64 | 50 | 1 | 29 256 | 2 059 | 203.1 | 275.6 | 358.1 |
| 100 | 100 | 16 | 10 | 2 | 31 045 | 3 450 | 45.6 | 90.3 | 101.6 |
| 100 | 100 | 16 | 10 | 3 | 27 709 | 5 034 | 51.4 | 92.9 | 112.5 |

A longer run used 200 000 events, 100 owners, 100 events per call, 16 calls at a time, a pool of 10 and one service.
It decided 2 112 events/s over 95 s.

## Reads

`getAllowed` ran after the drain had finished, with the same concurrency as the write phase.

| Owners | Concurrent calls | Pool | Services | Calls/s | p50 | p95 | p99 |
|---|---|---|---|---|---|---|---|
| 100 | 1 | 10 | 1 | 202 | 4.4 | 6.9 | 8.0 |
| 100 | 4 | 10 | 1 | 556 | 6.9 | 11.9 | 14.7 |
| 100 | 16 | 10 | 1 | 843 | 18.3 | 29.5 | 36.4 |
| 100 | 64 | 10 | 1 | 902 | 69.9 | 84.1 | 97.5 |
| 1 | 16 | 10 | 1 | 158 | 42.8 | 483.9 | 571.9 |
| 100 | 64 | 50 | 1 | 758 | 81.4 | 131.5 | 187.3 |

The row with one owner is the outlier. All 20 000 events belong to one member of that owner, and no member cap was set.

## Growth per event

Sizes are `pg_total_relation_size` (heap, indexes and TOAST), measured after the drain finished. No manual vacuum ran. The figures are the range over the scenarios with 100 events per call. The 200 000-event run fell
inside it.

| Table | Rows per event | Bytes per event | Kept |
|---|---|---|---|
| `ob_usage_event` (the queue, all partitions) | 1 | 460 to 500 | Until its day's partition is dropped |
| `ob_event_outcome` | 1 | 590 to 640 | For good |
| `ob_txn` | 1 | 210 to 230 | For good |
| `ob_entry` | 2 | 325 to 335 | For good |
| `ob_lot` | none added | 60 to 140 | Dead row versions that autovacuum reclaims |
| `cratestack_idempotency` | 1 per call | 10 at 100 events per call; 390 at 1 event per call | 24 hours |
| The whole database | | 1 640 to 1 840 | |

`pg_database_size` excludes the write-ahead log. The permanent tables hold about 1 150 bytes per event: 610 for the outcome,
210 for the transaction and 330 for the two entries. The queue holds about 480 more until its partition is dropped.

## What the sampler saw

During each run the script read `pg_stat_activity` twice a second and counted the active sessions by statement and wait.
Sessions inside `ob_drain` were on CPU in 54% to 100% of the samples, except at one event per call (15%). The waits were few.
`LWLock:WALWrite` and `IO:WalSync` made up about half the samples at one event per call only.
`Buffer:BufferExclusive` reached 8% at 64 calls at a time. `LWLock:LockManager` stayed at 3% to 7%.
A run lasts 10 to 100 s, so there are few samples per scenario. The shares show the shape, not exact figures.

## What was not measured

- Real hardware, a network between the service and PostgreSQL, a pooler, replicas, or storage that is not a container's.
- Raw events (priced by the price book), top-ups, refunds, or `auth.mode` with tokens. The run used pre-priced events.
- A run longer than 95 s, so the effect of checkpoints, autovacuum and a table of many millions of rows is unknown.
- Writes and reads at the same time, and several services on one owner. A later run on another box measured both. That
  box was shared, with a load average of 6 to 17. See [what limits throughput](what-limits-throughput.md#one-owner-several-services).
- A member cap, a debt limit, or owners with several accounts and lots.
