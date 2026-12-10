# adam-treasury-bench

The load driver of [`usage.sh`](usage.sh), the usage benchmark. It is a test tool: nothing ships it.

It talks to a running `adam-treasury serve` in the headers auth mode, through the public API only, and prints one JSON
line per phase.

```sh
cargo build --release -p adam-treasury -p adam-treasury-bench --locked
sh tools/bench/usage.sh --smoke     # one small scenario
sh tools/bench/usage.sh             # the matrix; a few minutes
```

`usage.sh` starts the service on a fresh database for each scenario, calls this driver, reads the database's sizes and
prints the report. How to read the report, and what it measured: [size a deployment](../../docs/size-a-deployment.md).

## Phases

| Command | What it sends | Reports |
|---|---|---|
| `seed` | `openAccount` and `grantCredit` for each owner | the calls' latency |
| `write` | `recordUsage`, `--events` events in batches of `--batch` (1 to 1 000), `--concurrency` calls at a time. `--round NAME` makes a second set of new events for the same owners | events/s, calls/s, latency p50, p95, p99, max |
| `read` | `getAllowed`, `--requests` calls, `--concurrency` at a time. `--max-seconds` stops sending new calls after that time | calls/s, latency p50, p95, p99, max |

A batch belongs to one owner, because the headers mode takes the owner from the `x-account-id` header. The batches go
round `--owners` owners, so `--owners 1` sends every batch to one owner. `--url` takes several comma-separated services; call `i` goes to service `i` modulo their
number. Latency is the time of one call, from the request being sent to the answer being read. A call that is refused
stops the run with a non-zero exit.

`usage.sh` has settings for the heavy-owner and read-under-load cases. `BENCH_PRELOAD` writes and decides some
events first. `BENCH_READ_DURING` sends `getAllowed` calls while the measured events wait for their outcome. The
scenario line `OWNERS BATCH CONCURRENCY POOL SERVICES` sets the number of services; `1 100 16 10 4` is four services
on one owner.

## Tests

`cargo test -p adam-treasury-bench` checks the id and key names, how batches and calls go round owners and services,
the percentiles and the deadline of a run. `usage.sh --smoke` is the end-to-end check. It has a small preload and reads
during the drain. CI's job `bench-smoke` runs it, and it fails when a phase fails or an
event is not applied. It has no threshold on speed.
