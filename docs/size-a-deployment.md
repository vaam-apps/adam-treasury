# Size a deployment

To size a deployment, estimate the disk the events need, check that the drain keeps up, and set the pool and the
retention margin. The figures come from one container ([the results](benchmark-results.md)). Measure your own hardware
before you rely on them: `sh tools/bench/usage.sh` does it.

## Before you start

- Know your events per day, `N`, and the peak in events per second, `P`.
- Know how many days the deployment must run, `D`. The ledger keeps its outcomes, transactions and entries for good.
- Know the `retention.margin` you will set. The default is 90 days.

## Estimate the disk

1. Count the days a usage partition lives: 7 days of intake window, plus the margin, plus today. With the default margin
   that is 98 days. Call it `R`.
2. Estimate the permanent growth: `N × D × 1.2 KB`. Each event adds a row to `ob_event_outcome` and `ob_txn`, and two
   rows to `ob_entry`. Measured: 1 150 bytes with 18-character event ids.
3. Estimate the queue: `N × R × 0.5 KB`. Each event adds one row to `ob_usage_event` for `R` days. Measured: 480
   bytes. Dropping a partition returns its space.
4. Add the two. Leave room for what the measurement did not cover. That is longer ids, dead rows before autovacuum,
   the write-ahead log, and the dump you take to [back up](back-up-and-restore-the-database.md). The measurement gives no
   factor for these.

Example: 100 000 events a day, the default margin and 1 year (365 days).

- The permanent tables reach 1.2 KB × 100 000 × 365 = 43 800 000 KB, about 44 GB.
- The queue is 0.5 KB × 100 000 × 98 = 4 900 000 KB, about 4.9 GB.
- The sum is about 49 GB, before the extra room from step 4.

Larger example: 1 000 000 events a day, the default margin and 3 years (1 095 days).

- The permanent tables reach 1.2 KB × 1 000 000 × 1 095, about 1.3 TB.
- The queue is 0.5 KB × 1 000 000 × 98, about 49 GB.

Check the result against a run of the benchmark with your own id lengths. Longer ids make every row larger.

Longer retention costs disk in proportion. Raising `retention.margin` from 90 to 180 days raises the queue's share by 1.9 times.
To shorten it, set `retention.margin` ([the configuration](configuration.md)).

## Check that the drain keeps up

1. Compute the average rate, `N ÷ 86 400` events/s, and use your peak `P` as well. 100 000 events a day is 1.2
   events/s on average, and a million a day is 12.
2. Compare `P` with the rate of one service on your hardware. On the measured container one service decided 2 100 to
   2 400 events/s. Treat that as a ceiling you must re-measure, not as a promise.
3. Run the service and watch `treasury.queue.backlog` and `treasury.queue.oldest_age`. A backlog that returns to zero
   after a peak is fine. A backlog that only grows means the drain is too slow.
4. If it is too slow, and your events come from many owners, run more services against the same database. Each runs
   its own drain. On the container, three services decided 5 034 events/s against 2 217 for one, with 100 owners.
5. If one owner, or a few, send most of your events, more services do not help. In a later test two services on one owner
   decided 21% fewer events than one, and four decided 51% fewer. Two services on 2 owners and four on 4 owners gained
   nothing. See [one owner, several services](what-limits-throughput.md#one-owner-several-services).

## Set the pool

`database.pool.maxConnections` is 10 by default. At start the service prints `database pool: at most N`.

1. Keep the default until a measurement says otherwise. On the container, 50 connections gave no gain at 64 calls at a
   time.
2. With several services, keep the sum of their pools under PostgreSQL's `max_connections`, with room for the migration
   and `LISTEN` connections and your own tools.
3. If you use a pooler, set `database.direct_url_file` as [the configuration](configuration.md) says.

## Send events in batches

Send up to 100 to 1 000 events per `recordUsage` call. On the container, one event per call accepted 1 329 events/s, and
100 per call accepted 12 000 to 40 000 events/s. Every call is one commit.

## Keep reads cheap

`getAllowed` sums the member's applied events of the month, so its cost grows with them. Two things inflated it in the
measurement:

- **Statistics on a new database.** Until autovacuum has analysed `ob_event_outcome`, the planner picks a poor plan.
  For a member with 20 000 to 60 000 events, p95 was 400 to 530 ms against 90 ms after an `ANALYZE`. In one run autovacuum
  took 80 s to do this. On a new database you can run `ANALYZE ob_event_outcome` before you send load.
- **The sum ran four times per call.** Migration `20261203000001` fixes it. The service runs it from the release after 0.15.0. See
  [what limits throughput](what-limits-throughput.md#what-explains-the-gap).

With statistics and one sum, a member of 60 000 events in the month had p95 29 ms under the drain. If one member can
record more than about 100 000 events a month, test the call with that load.

## Not covered

Raw events, top-ups, refunds, real hardware, storage with a network, replicas, and runs of more than 95 s were not
measured. See [what was not measured](benchmark-results.md#what-was-not-measured). The reasons for each figure are in
[what limits throughput](what-limits-throughput.md).
