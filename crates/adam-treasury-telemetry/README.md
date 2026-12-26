# adam-treasury-telemetry

OpenTelemetry for adam-treasury: **traces, metrics and logs through the OpenTelemetry SDK over OTLP/HTTP with JSON
bodies, off unless you set an endpoint.** [ADR 0007](../../docs/architecture/09-architecture-decisions.md) says why the
crate has this design. The dashboards that read what it exports are in
[`deploy/dashboards`](../../deploy/dashboards/README.md).

## What CrateStack gives, and what it does not

*Verified 2026-11-27 by reading the `=0.20.6` sources in the cargo registry (`cratestack-macros`,
`cratestack-service`) and a search of crates.io for `cratestack`.*

- CrateStack **emits `tracing` spans** from the code its macros generate: `cratestack_procedure_route` (fields
  `cratestack_route`, `cratestack_procedure`), `cratestack_procedure_invoke_with_db` (`cratestack_procedure`,
  `cratestack_authenticated`), `cratestack_model_list_route` (`cratestack_route`, `cratestack_model`,
  `cratestack_paged`), and events on `target: "cratestack"` that carry `cratestack_error` when a procedure fails.
- CrateStack has **no OpenTelemetry exporter**. `cratestack-service` offers `telemetry::init`, a `tracing_subscriber`
  text or JSON formatter; the crates.io listing of the `cratestack-*` crates holds no OTel crate.

So the exporter is this crate: `tracing-opentelemetry` turns those spans, and ours, into OpenTelemetry spans, and the
SDK exports them over OTLP. It reads the spans CrateStack already emits, adds nothing to CrateStack, and is the place
where the allowlist below is held.

## Configuration

The crate reads the standard `OTEL_*` names, a strict subset, through a lookup function, so a test needs no `set_var`. The
service builds that lookup from the `telemetry:` section of its YAML file. It **reads none of them from the environment**
(ADR 0014). Each key stands for one variable:

| Key | Variable |
|---|---|
| `endpoint`, `traces_endpoint`, `metrics_endpoint`, `logs_endpoint` | `OTEL_EXPORTER_OTLP_ENDPOINT` and the per-signal endpoints |
| `headers_file` | `TREASURY_OTEL_HEADERS_FILE` |
| `service_name`, `resource_attributes` (a map) | `OTEL_SERVICE_NAME`, `OTEL_RESOURCE_ATTRIBUTES` |
| `traces_sampler_arg`, `metric_export_interval_ms`, `bsp_schedule_delay_ms`, `exporter_timeout_ms` | the numbers beside them in the table below |
| `traces_exporter`, `metrics_exporter`, `logs_exporter` | the `*_EXPORTER` variables |
| `sdk_disabled` | `OTEL_SDK_DISABLED` |

The messages of a refusal name the variable. **No endpoint, no telemetry.**

| Variable | Meaning |
|---|---|
| `OTEL_EXPORTER_OTLP_ENDPOINT` | The collector's base URL; `/v1/traces`, `/v1/metrics`, `/v1/logs` are appended. `OTEL_EXPORTER_OTLP_{TRACES,METRICS,LOGS}_ENDPOINT` give a full URL for one signal |
| `TREASURY_OTEL_HEADERS_FILE` | A file of `Name: value` lines sent with every export. https, or this machine only |
| `OTEL_SERVICE_NAME`, `OTEL_RESOURCE_ATTRIBUTES` | `service.name` (default `adam-treasury`); `deployment.environment.name` (or `deployment.environment`) and `service.instance.id` are read, other keys ignored. `service.version` is the release |
| `OTEL_TRACES_SAMPLER_ARG` | The share of traces kept, 0 to 1 (default 1), decided from the trace id at the root |
| `OTEL_METRIC_EXPORT_INTERVAL`, `OTEL_BSP_SCHEDULE_DELAY`, `OTEL_EXPORTER_OTLP_TIMEOUT` | Milliseconds: 15000, 5000 and 10000 by default |
| `OTEL_TRACES_EXPORTER`, `OTEL_METRICS_EXPORTER`, `OTEL_LOGS_EXPORTER` | `otlp` or `none` |
| `OTEL_SDK_DISABLED` | `true` turns everything off |
| `OTEL_EXPORTER_OTLP_CERTIFICATE` | A PEM CA bundle; the only trust for an `https` collector |
| `OTEL_TRACES_SAMPLER` | `always_on`, `always_off`, `traceidratio` (with `OTEL_TRACES_SAMPLER_ARG`), or the `parentbased_` forms |

A signal is on when it has a URL (a base, or its own endpoint) and is not `none`: with only `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`, only traces go out.

**Refused at start, with a message that names the variable and never its value:**

- every variable of the specification that this exporter does not honour. These are per-signal `*_HEADERS`, `*_TIMEOUT` and
  `*_CERTIFICATE`, `OTEL_EXPORTER_OTLP_CLIENT_KEY` and `_CLIENT_CERTIFICATE`, `_COMPRESSION`, `OTEL_BLRP_*` and the other
  `OTEL_BSP_*`, `OTEL_PROPAGATORS`, and the attribute limits;
- a sampler other than `always_on`, `always_off`, `traceidratio` and their `parentbased_` forms;
- a per-signal protocol other than `http/json`, and `OTEL_EXPORTER_OTLP_PROTOCOL` other than `http/json`;
- `OTEL_EXPORTER_OTLP_HEADERS`, because a credential in an environment variable shows in a process listing: use the file;
- an endpoint with a user, a password or a query;
- headers over plain `http` to another host.

A variable the YAML file has no key for cannot be set at all.

## What leaves the process

**This crate exports an attribute only if its field name is in the allowlist.** The allowlist is `filter::FIELDS`: the
CrateStack fields above, `http.request.method`, `http.route`, `http.response.status_code`, `db.system`, `db.operation`,
and four counts and a class on the loop spans. `tracing-opentelemetry` records every field of a span, so **the exporter
cleans each finished span** (`filter::clean`, in the exporter that wraps the OTLP one). It drops every other field,
whatever its value. Span events and links never leave; CrateStack's `cratestack_error` event becomes the span's
`error.type` and error status. The span's status carries no message. `filter::plain` also holds a text value to a plain
alphabet and 64 bytes. `layer::LogLayer` filters logs at their source and never reads `Debug` values. The layers look
only at spans and events whose target starts with `adam-treasury` or `cratestack`, at `INFO` or above. This is a
per-layer filter, so tracing never dispatches the `TRACE` callsites of sqlx, hyper and rustls. A log is an
`INFO`-or-above event of `adam-treasury*` whose message **holds words of letters only** (`filter::plain_message`).
`drain failed (unavailable).` passes; `account acct-42 refused` or anything over 128 bytes goes out as `redacted`. So an
id with a digit in it cannot leave through a log. A message of letters alone is the code's own to keep static.

**Metrics cannot carry an identity or an amount**: a counter adds a count, a histogram records a duration, a gauge
holds a count or an age, and a label is a pair of `&'static str` taken from a closed enum or a literal.

So **no secret, token, owner, account, member, event id, credit id, idempotency key or amount is an attribute**. The
route is a fixed name (`/v1/$procs/{name}`, never a path with an id). `adam-treasury-http/tests/otel.rs` runs a flow
with sentinel values and scans every byte the collector received for each of them.

### Spans

| Span | From | Attributes |
|---|---|---|
| `http.server.request` (server) | `adam-treasury-http`, every request but the probes | `http.request.method`, `http.route`, `http.response.status_code`; error on 5xx |
| `cratestack_procedure_route`, `cratestack_procedure_invoke_with_db`, `cratestack_model_list_route` | CrateStack | `http.route`, `cratestack.procedure`, `cratestack.model`, `cratestack.paged`, `cratestack.authenticated`; `error.type` (CrateStack's error code) and an error status when a procedure fails |
| `db.query` (client) | `adam-treasury-pg`, one per ledger operation | `db.system.name` = `postgresql`, `db.operation.name`, and for the drain `treasury.events.decided` |
| `drain.cycle` | `adam-treasury serve`, one per drain pass | `treasury.batch.limit`, `treasury.events.decided`, `.applied`, `.refused` |
| `partitions.run` | `adam-treasury serve`, hourly | none |
| `retention.run` | `adam-treasury serve`, hourly, after `partitions.run` | none |
| `reconcile.run` | `adam-treasury serve`, every `reconcile.every`, only with a payment provider | none |
| `price_book.run` | `adam-treasury serve`, every `price_book.every`, only with `price_book`; its `db.query` child only when the file changed | none |

An inbound `traceparent` is **not** read: this is a public API, and a caller must not choose the trace of its request.

### Metrics

Names below are OTLP names; a Prometheus-compatible store has them as `treasury_intake_events_total` and so on
(`metrics::exposed_names`, which the dashboards test uses).

| Metric | Type | Labels | What |
|---|---|---|---|
| `treasury.intake.events` | counter | `result` (`accepted`, `replayed`, `refused`), `reason` (the rule, on a refusal) | Events at intake |
| `treasury.drain.events` | counter | `outcome` (`applied`, `refused`), `reason` | Events the drain decided |
| `treasury.drain.runs` | counter | `result` (`ok`, `error`) | Drain passes |
| `treasury.drain.duration` | histogram, s | none | One drain pass |
| `treasury.drain.lag` | gauge, s | none | Seconds since a drain pass last succeeded |
| `treasury.queue.backlog` | gauge | none | Events received and not yet decided, counted up to 1 000 000 (that value means "at least") |
| `treasury.queue.oldest_age` | gauge, s | none | Age of the oldest of them |
| `treasury.ledger.postings` | counter | `kind` (`usage_debit`, `credit`, `allowance`, `reversal`) | Transactions booked; replays not counted |
| `treasury.allowed.checks` | counter | `verdict` (`allowed`, `refused`), `check` (`debt_limit`, `balance`, `member_cap`, `budget_cap`, `budget_member_cap`, `none`, `other`), `mode` (`at_or_above`, `above`, `never`: the deployer's comparison for that check; `none` when allowed) | `getAllowed` and `getBudgetAllowed` verdicts |
| `treasury.telemetry.dropped` | counter | `signal` (`traces`, `logs`) | Spans or logs dropped because the exporter's queue (4096) was full |
| `treasury.telemetry.exports` | counter | `signal` (`traces`, `metrics`, `logs`), `result` (`ok`, `failed`) | Export requests to the collector; `failed` is after the SDK's retries |
| `treasury.partitions.dropped` | counter | none | Usage partitions the retention job detached and dropped |
| `treasury.payments.mismatches` | counter | `field` (`owner`, `label`, `currency`, `amount`, `unrecorded`) | Payments read back that differ from the top-up recorded for them: nothing is credited. Counted once, where the ledger decides; also a warning with `treasury.mismatch.field` and the class |
| `treasury.topups.reconciled` | counter | `outcome` (`credited`, `replayed`, `pending`, `not_ours`, `canceled`, `mismatch`, `expired`, `error`) | Pending top-ups the reconciler read back, by due reads and last reads at `reconcile.stop_after` alike; `expired` is a last read that still found the top-up pending |
| `treasury.topups.expired` | counter | none | Pending top-ups moved to `expired` after a last read at `reconcile.stop_after` found them still pending (or, unread, because the provider said no such payment or, past `last_read_for`, a failing last read was given up); a webhook or `reconcilePayment` still settles them |
| `treasury.topups.resolved` | counter | `outcome` (`credit_recorded`, `dismiss`), `result` (`resolved`, `replayed`) | Mismatched top-ups an operator resolved; `replayed` is a call that found the decision already taken. Also an info log with `treasury.resolution`, `treasury.mismatch.field` and `replayed`, and no id, owner, subject or amount |
| `treasury.price_book.loads` | counter | `outcome` (`loaded`, `replayed`, `refused`, `unreadable`, `failed`) | Tries to load the price book from its file (`price_book`): one per content not tried yet, and one per read that fails. A refused list counts once and is not tried again until the file changes. Also a log with the class, and on stderr the version, the rule or the reason; never a price |
| `treasury.errors` | counter | `class` (`invalid`, `conflict`, `unavailable`, `internal`), `source` (`api`, `drain`, `partitions`, `retention`, `reconcile`, `price_book`) | Errors by class |
| `http.server.request.duration` | histogram, s | `method`, `route`, `procedure`, `status` (`2xx` …) | Requests |
| `db.client.operation.duration` | histogram, s | `operation` (a closed list, else `other`) | Ledger database operations |
| `db.client.connection.count` | gauge | `state` (`idle`, `used`) | The pool |
| `db.client.connection.max` | gauge | none | The pool's maximum |

The queue and pool gauges are read every 15 s by `PgLedger::sample_metrics`.

### Logs

`INFO` and above from `adam-treasury*` targets: `drain failed`, `preparing partitions failed`, `dropping expired partitions failed`, with the error class, in
the trace of the span they happened in. The price book file's loads log the same way. The same lines still go to stderr, as before.

## Layout

| File | What |
|---|---|
| `src/settings.rs` | `Settings::from_lookup`: the variables, their refusals, the resource |
| (`adam-treasury-metrics`) | The registry: `Counter`, `Histogram`, `Gauge`, `global()`, `exposed_names()`: a crate of its own with no dependency, re-exported here, so `adam-treasury-pg` and `adam-treasury-http` record without an HTTP client |
| `src/filter.rs` | The allowlist (`FIELDS`, `clean`), the text rules, and the wrappers around the SDK's processors and exporters that count, bound and clean |
| `src/layer.rs` | `LogLayer` (logs, filtered where they are made) and `DbTimingLayer` (the database histogram) |
| `src/meter.rs` | The bridge: the registry's counters and histograms into the SDK's instruments, its gauges as observable instruments |
| `src/export.rs` | `start`: builds the tracer, meter and logger providers over one `reqwest` client and installs the subscriber; `Guard::shutdown` flushes with a deadline |
| `src/testkit.rs` | Feature `testkit`: a collector in the process (`TestCollector`), in no image |

## Dependencies

*Verified 2026-11-27 (crates.io and each crate's `Cargo.toml`).* `opentelemetry` 0.33.1, `opentelemetry_sdk` 0.33.1,
`opentelemetry-otlp` 0.33.1 (features `http-json` and `reqwest-blocking-client`: message types and a blocking client, no
`tonic`) and `tracing-opentelemetry` 0.34.0, which move together. The HTTP client is the workspace's `reqwest` 0.13 on
rustls with aws-lc-rs, the workspace's one TLS provider (hybrid X25519MLKEM768 first). This crate supplies it and does
not use the SDK's own client builder. So the static binary stays free of OpenSSL, `tonic` and any new `-sys`
crate beyond `aws-lc-sys`. `cargo tree` on both musl targets, before and after, shows
the new packages ([ADR 0007](../../docs/architecture/09-architecture-decisions.md), after ADR 0006). They are the four
crates, `opentelemetry-http`, `opentelemetry-proto`, `prost`, `rand` 0.9 and its parts, `getrandom` 0.3,
`futures-executor`, `const-hex`, `itertools`, `zerocopy` and `ppv-lite86`. `adam-treasury-metrics` depends on none of
them: it offers a `Recorder` seam that this crate attaches.

## Tests

`cargo test -p adam-treasury-telemetry` runs these tests:

- Settings and their refusals: the unsupported variables, the sampler, the CA, one signal alone.
- The metrics registry and its `Recorder` seam.
- The pipeline against in-memory exporters (`src/pipeline_tests.rs`): the allowlist, parents, a failure marking its
  span, sampling, the database histogram, a full queue dropping and counting.
- The exporter against a collector in the process (`tests/export.rs`): what arrives, the headers, the resource, the
  exporter's own metrics, and no byte of a sentinel.
- A collector that never answers (`tests/hang.rs`): recording is instant and `shutdown` ends by its deadline.
- A full queue, in a unit test.
- The dashboards against the service (`tests/dashboards.rs`): every metric and label a panel queries exists, every panel
  has a description, the chart's copy equals the files.
- The alert rules likewise (`tests/alerts.rs`): every metric and label an expression queries exists. Every alert has a
  severity, a `for` and a description, and each warning has its critical pair. Every alert is in
  `deploy/alerts/README.md`, and the chart's copy equals the file. The PromQL reader is `tests/common/promql.rs`.

The flow test with a database is `adam-treasury-http/tests/otel.rs`. Against a real Collector, Prometheus and Grafana:
`e2e/observability_stack.rs`, run by `tools/observability/run.sh` (gated; *verified locally 2026-11-28*).
