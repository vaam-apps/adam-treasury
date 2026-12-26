# Alert rules

Prometheus alert rules for the operators of adam-treasury, as code: [`treasury.rules.yaml`](treasury.rules.yaml)
is **generated** by [`tools/dashboards/alerts.py`](../../tools/dashboards/alerts.py) from
[`tools/dashboards/thresholds.toml`](../../tools/dashboards/thresholds.toml), the same file that sets the colours of
the stat panels of the [dashboards](../dashboards/README.md), so a panel and its alert never disagree. Edit the
thresholds, never the YAML: CI regenerates the files, fails on any difference, and runs `promtool check rules` and
`promtool test rules` (the unit tests are [`tools/dashboards/tests/alerts.test.yaml`](../../tools/dashboards/tests/alerts.test.yaml),
generated too).

Each signal has two alerts over the same query as its panel, per `job` (the service; the latency ones also per `route` and `procedure`): the **warning** one fires from
the `warning` threshold up to the `critical` one (inclusive at the bottom), the **critical** one from `critical` up.
Both wait for the signal to hold for `for` before they fire. Rates are taken over a 5 minute window; the payment and price book alerts count an `increase` over the last hour, because such events are rare. A ratio over a
counter that has never counted has no series, so its alert cannot fire until the first event (ADR 0007, *Still
open*). That gap is closed by one more alert, `TreasuryNotReportingCritical`, which fires when the service has
reported no `treasury_drain_lag_seconds` sample for the `absence.window` of the thresholds file (10 minutes by
default) for `absence.for` (5 minutes). It has no warning pair.

**It assumes a single job per Prometheus.** Its expression has no `job` matcher, so it is true only when the metric is
absent from every job that Prometheus scrapes. Where one Prometheus holds several deployments of the service, or
anything else that exports that metric, it cannot fire for one of them: write a `absent_over_time(…{job="…"}[10m])`
rule per job of your own.

## Changing a threshold

Without editing the defaults: write a partial file in the shape of `thresholds.toml`, naming only what changes, and
generate the rules for it:

```sh
cat > mine.toml <<'EOF'
[signals.queue_backlog]
warning = 50000
critical = 500000
EOF
python3 tools/dashboards/alerts.py --thresholds mine.toml --out ./my-rules
```

An unknown signal or key, a value of the wrong type, or a warning at or above its critical is refused with the
file's path in the message. `--out` writes the rules file alone, and not the tests or the chart's copy.

## The alerts

| Alert | Fires when | What to do |
|---|---|---|
| `TreasuryHttp5xxWarning`, `TreasuryHttp5xxCritical` | The share of requests answered 5xx is at least 0.1% (warning) or 1% (critical) for 5 minutes | Look at the errors by class and source on the service dashboard, then PostgreSQL and the latest deployment |
| `TreasuryHttp4xxWarning`, `TreasuryHttp4xxCritical` | The share refused with 4xx is at least 5% or 20% for 10 minutes | A producer on an old contract or an expired token; the issuer's keys |
| `TreasuryHttpP99Warning`, `TreasuryHttpP99Critical` | The 99th percentile of a route's request duration, as the server measures it, is at least 0.5 s or 1 s for 5 minutes. One alert per route and, for `/v1/$procs/{name}`, per procedure; the labels `route` and `procedure` say which | The requirement of the owner (2026-11-28, ADR 0009) is that every route answers in under a second. Read `Latency by route and procedure` on the service dashboard, then the database panels and the pool. A route with a handful of requests in the window has a noisy p99: the long `for` is why |
| `TreasuryAllowedRefusedWarning`, `TreasuryAllowedRefusedCritical` | The share of `getAllowed` answers that refuse is at least 20% or 50% for 10 minutes | Usage is being stopped: read the `check` label of the verdicts panel (`debt_limit`, `balance`, `member_cap`, `budget_cap`, `budget_member_cap`) |
| `TreasuryQueueBacklogWarning`, `TreasuryQueueBacklogCritical` | Undecided usage events number at least 10 000 or 100 000 for 10 minutes | The drain is behind or stopped: its lag, its error ratio, the pool |
| `TreasuryQueueOldestAgeWarning`, `TreasuryQueueOldestAgeCritical` | The oldest undecided event has waited at least 30 s or 300 s for 5 minutes | What producers feel as lag; the same causes as the backlog |
| `TreasuryDrainLagWarning`, `TreasuryDrainLagCritical` | No drain pass has succeeded for at least 30 s or 120 s, for 5 minutes | The drain fails or has stopped while the service still reports: the service's log, PostgreSQL |
| `TreasuryDrainErrorsWarning`, `TreasuryDrainErrorsCritical` | At least 1% or 10% of drain passes fail for 5 minutes | The service's log for the failing pass; PostgreSQL |
| `TreasuryNotReportingCritical` | No `treasury_drain_lag_seconds` sample at all for 10 minutes, for 5 minutes (the service is down, or its export, the Collector or the scrape is broken) | Whether the pods run and whether `OTEL_EXPORTER_OTLP_ENDPOINT` reaches the Collector; every other alert is silent while this one fires |
| `TreasuryPoolSaturatedWarning`, `TreasuryPoolSaturatedCritical` | At least 70% or 90% of the connection pool is in use for 10 minutes | Requests wait for a connection: slow queries, a lock, or a pool smaller than the load |
| `TreasuryPaymentMismatchesWarning`, `TreasuryPaymentMismatchesCritical` | At least 1 or 10 payments read back differ from their top-up over the last hour, for 1 minute | Read the `field` label on `Payment mismatches by field`, then list the open mismatches with `listMismatchedTopUps` and resolve the payment with `resolveTopUp` ([runbook](../../docs/resolve-a-payment-mismatch.md)). The first mismatch counts: a counter's new series is read at its value (see below) |
| `TreasuryTopUpsExpiredWarning`, `TreasuryTopUpsExpiredCritical` | At least 5 or 50 pending top-ups expired over the last hour, for 1 minute | Webhooks may be lost: check the webhook route's traffic and the provider's delivery log; a late webhook or `reconcilePayment` still settles an expired top-up |
| `TreasuryPriceBookNotLoadedWarning`, `TreasuryPriceBookNotLoadedCritical` | Loading the price book from its file (`price_book.file`) was `refused` or `unreadable` at least 1 or 10 times over the last hour, for 1 minute. A refused list counts once; a file that cannot be read counts at every read, so about five minutes of a missing file is critical | The version in force stays and the service keeps serving. The service's log names the rule (such as `back_dated`) and the line, or why the file could not be read. Fix the file or its ConfigMap |

The payment counters and the price book counter are read as `sum by (job) ((m unless m offset 1h) or increase(m[1h]))`: a counter has no
series until its first add, so `increase` alone reads a series that starts at 1 as 0, and the left branch takes a series
with no sample an hour ago at its value. Residual risk: a scrape gap exactly at t-1h makes an old series look new for
that evaluation, and it then reports its all-time value (a false warning or critical until the next evaluation).

The numbers above are the defaults. Each alert's summary and description state the threshold it was generated with.

## Using them

- **Prometheus, Mimir, VictoriaMetrics:** list the file under `rule_files`, or load it with the vmalert/ruler of your
  store.
- **The Helm chart** ([`deploy/adam-treasury/README.md`](../adam-treasury/README.md), *Alert rules*) can render them as a
  `PrometheusRule` for the Prometheus Operator (`prometheusRule.enabled`, off by default). The chart's copy in
  `deploy/adam-treasury/alerts/` is held equal to these files by a test and by `tests/check.sh`.

## Routing and paging

[`alertmanager.example.yaml`](alertmanager.example.yaml) is an Alertmanager configuration to copy and adapt. It routes on
the `severity` label of the rules:

| Severity | Receiver | Meant for |
|---|---|---|
| `critical` | `page` | Waking someone: a webhook that a paging bridge accepts, with a bearer token |
| `warning`, and any other value | `ticket` | A ticket or a chat message, read in working hours |

An inhibit rule mutes a `warning` while a `critical` alert of the same `job` fires, so one fault pages once.

The file holds no address and no secret. Each receiver reads its target and its credential from a file
(`url_file`, `credentials_file`), which the deployment mounts from its secret store. These are the placeholders:

| File | Holds |
|---|---|
| `/etc/alertmanager/secrets/page-url` | The HTTPS endpoint of the paging service or its bridge |
| `/etc/alertmanager/secrets/page-token` | The bearer token for that endpoint |
| `/etc/alertmanager/secrets/ticket-url` | The HTTPS endpoint for tickets or chat |

To use a paging service's own receiver (its integration key or routing key), replace the `webhook_configs` of `page` with
that receiver and keep its key in a file (`routing_key_file` and its like). Keep the route tree as it is.
Alertmanager reads the files when it sends, so a rotated secret needs no restart.

**Verified 2026-12-10 locally** by [`tools/observability/routing-check.sh`](../../tools/observability/routing-check.sh), and
run in CI by the job `routing` of `observability.yml`: `amtool check-config` accepts the file, a real Alertmanager v0.35.1 starts
on a copy with shorter timers, and two local webhook stand-ins stand for the receivers. A critical alert reaches only
`page`, with the bearer token read from its file. A warning alone reaches only `ticket`. A warning beside a critical one
of the same job is not sent. An unknown severity reaches `ticket`.

**Not proven:** no real paging service or on-call schedule has received an alert from this file. The routing proof sends
synthetic alerts to Alertmanager: the end-to-end stack test still uses its own single-receiver configuration. The chart
render of the routing (below) is checked against the schema and against this file, but no Prometheus Operator has loaded it.

### With the Prometheus Operator

The Helm chart can render this routing as an `AlertmanagerConfig`, so you do not copy the file. Set
`alertmanagerConfig.enabled: true` and name, for each receiver, the Secret keys it reads:

```yaml
alertmanagerConfig:
  enabled: true
  receivers:
    page:
      url: {name: my-page-secret, key: url}
      bearer: {name: my-page-secret, key: token}
    ticket:
      url: {name: my-ticket-secret, key: url}
```

The Secrets must exist in the release's namespace. The chart never holds a target or a token. The routes, the timers and
the inhibit rule are the ones in this file: the chart carries a copy of it, and its check fails when the two differ. A
receiver of this file that you leave out, or name wrongly, fails the render. The operator adds a namespace matcher to every
route, so the alerts must come from the namespace of the release. Your Alertmanager must select the object, by the
labels in `alertmanagerConfig.labels` if its `alertmanagerConfigSelector` asks for some.
The chart reads only the shapes this file uses. If you change the file to use another receiver type, the render fails
and says which key it does not know.

**Verified 2026-11-28** by `tools/observability/run.sh`, locally and in CI (observability.yml run 46097502499, job 140832142178, at 14fd8e1): the file loads in Prometheus v3.16.0 and every rule
evaluates without error against series made by a real Collector (see ADR 0007, *Amended 2026-11-28*). That an alert *fires* is proven twice: by `promtool test rules` for every rule at its shipped thresholds, and, *verified locally 2026-11-28* (ANR-1477; and in CI, observability.yml run 46140332223, jobs 140964619890 (scrape) and 140964620123 (otlp), at 5a2473f), end to end for
`TreasuryHttp4xxCritical` at test thresholds (a 10 s window, `for: 2s`, generated by `alerts.py --thresholds`): the real service is driven past the
threshold, Prometheus sends the alert to Alertmanager v0.35.1, and a webhook receives it `firing` with the labels `alertname`, `severity` and `job` and no
identity, then `resolved` after the traffic stops (see ADR 0007, *Amended 2026-11-28 (ANR-1477)*).
