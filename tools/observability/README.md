# The observability stack, locally and in CI

`sh tools/observability/run.sh` runs the whole path the dashboards and the alert rules depend on, with real
binaries and no container runtime:

```mermaid
flowchart LR
  S[adam-treasury serve] -- OTLP/HTTP --> C[OpenTelemetry Collector contrib]
  C -- prometheus exporter :8889 --> P[Prometheus]
  P -- rules from deploy/alerts --> P
  P -- alerts --> A[Alertmanager]
  A -- webhook --> K[sink in the test]
  P --> G[Grafana, dashboards from deploy/dashboards]
  T[e2e/observability_stack.rs] -. HTTP APIs .-> P
  T -. HTTP APIs .-> G
  T -. drives .-> S
```

It then runs the gated scenario [`e2e/observability_stack.rs`](../../e2e/observability_stack.rs), which asks
Prometheus and Grafana what the dashboards and the alert rules ask (what it checks is in
[`e2e/README.md`](../../e2e/README.md)). Everything binds `127.0.0.1`; Grafana gets a random admin password for the run.

Two legs, chosen by `OBS_LEG` (default `scrape`), run the same test:

```mermaid
flowchart LR
  S2[adam-treasury serve] -- OTLP/HTTP --> C2[Collector contrib]
  C2 -- "otlphttp exporter, /api/v1/otlp/v1/metrics" --> P2["Prometheus --web.enable-otlp-receiver"]
  P2 --> G2[Grafana]
```

`OBS_LEG=otlp sh tools/observability/run.sh` is the second diagram: no `prometheus` exporter and no scrape job.

## Run it

Needs `python3`, `curl`, `tar`, `cargo` and a PostgreSQL 19 whose user may create databases:

```sh
export TREASURY_TEST_DATABASE_URL=postgres://postgres@127.0.0.1:5432/postgres
sh tools/observability/run.sh
```

The first run fetches about 700 MB (Grafana's tarball is 485 MB) into `OBS_CACHE` (default
`~/.cache/adam-treasury-observability`). Later runs reuse it after re-hashing. They check each extracted binary against
the digest recorded beside it (`<file>.sha256`), and the Grafana tarball against its pin. They check the extracted
Grafana against a stamp of that tarball's digest. A mismatch fetches or extracts again; a cache hit reads no registry.
The script refuses to start when something already answers on one of its ports. It fails at once when a server dies, and
builds the test binary before starting the stack. Ports are `OBS_OTLP_PORT` 4318, `OBS_EXPORTER_PORT` 8889,
`OBS_PROMETHEUS_PORT` 9090, `OBS_GRAFANA_PORT` 3000, `OBS_ALERTMANAGER_PORT` 9093 and `OBS_SINK_PORT` 9199: set others
when something else holds those. On a failure the script prints the tail of each component's log.
`.github/workflows/observability.yml` runs this same script.

## The pins

[`versions.env`](versions.env) holds every pin, read from the registries on 2026-11-28 (*verified 2026-11-28*):

| Component | Pin | Source |
|---|---|---|
| OpenTelemetry Collector contrib | `otel/opentelemetry-collector-contrib` 0.142.0, `sha256:38c349c3b7a2fd7ea46700cde8fa13d35b699ef2ce245bdf34dae2a413512f76` | Docker Hub, the multi-platform index |
| Prometheus and promtool | `prom/prometheus` v3.16.0, `sha256:e04987641b57704f408e31f6373ba4138ecf27cb4a165d24aabb6c38fddd0f06` | Docker Hub, the multi-platform index |
| Alertmanager | `prom/alertmanager` v0.35.1, `sha256:4e3d029e69c7f61dd53a2b31a3dc427a2b81736cffca185c0854075e07969e36` | Docker Hub, the multi-platform index |
| Grafana | 13.3.1 linux-amd64, `sha256:6acf8939dd2f73332cbcafc27a33973fb1115b8867e7ffa3223c6e2ecbed8531` | `dl.grafana.com/oss/release/` (the sha256 its `.sha256` file lists) |

[`fetch.py`](fetch.py) (standard library) reads the registry's v2 API: the index must hash to the pinned digest, then
the linux/amd64 manifest and each layer are checked by sha256, and only the named files are extracted (`tarfile`
filter `data`; each file is written to `<name>.part` and renamed). A layer that is zstd needs Python 3.14 and is
refused clearly otherwise. Move a pin by reading the new digest from the registry, editing `versions.env` and marking it
*verified* with the date. promtool, used by CI's dashboards job, comes from the same Prometheus pin.

## Files

| File | What |
|---|---|
| `run.sh` | Fetch, start in order (Collector, Prometheus, Grafana) with readiness polls, run the test, stop everything and print logs on failure |
| `otelcol.yaml` | Scrape leg: OTLP/HTTP in, the `prometheus` exporter out (`add_metric_suffixes: true`); traces and logs to `debug` |
| `prometheus.yaml` | Scrape leg: scrape the exporter every 2 s with `honor_labels: true`, load `deploy/alerts/treasury.rules.yaml` |
| `otelcol-otlp.yaml` | OTLP leg: OTLP/HTTP in, the `otlphttp` exporter out to Prometheus's `/api/v1/otlp/v1/metrics` (`metrics_endpoint`, `encoding: proto`) |
| `prometheus-otlp.yaml` | OTLP leg: no scrape job; `otlp.translation_strategy: UnderscoreEscapingWithSuffixes`; run.sh starts it with `--web.enable-otlp-receiver` |
| `alertmanager.yml` | One webhook receiver (`send_resolved`) to the test's sink, `group_wait` 1 s, `group_interval` 2 s, `repeat_interval` 1 m: test values |
| `routing-check.sh`, `routing_sink.py` | Not part of the stack. Starts a real Alertmanager on a copy of `deploy/alerts/alertmanager.example.yaml` with shorter timers and two local webhook stand-ins, posts alerts of three severities and checks which receiver got which (CI job `routing`; ports `OBS_ALERTMANAGER_PORT`, `OBS_PAGE_SINK_PORT` 9291 and `OBS_TICKET_SINK_PORT` 9292) |
| `test-thresholds.toml` | A partial thresholds file (10 s window, `for: 2s` and a Warning level of 0.199 on the 4xx ratio); `run.sh` generates test-only rules from it with `alerts.py --out` and Prometheus loads them beside the shipped ones |
| `grafana/provisioning/` | The Prometheus data source (uid `prometheus`, `timeInterval: 2s`) and a file provider on `deploy/dashboards`, unmodified |

## The OTLP leg's settings

Each *verified 2026-11-28* in the v3.16.0 `docs/configuration/configuration.md`, https://prometheus.io/docs/guides/opentelemetry/,
the v0.142.0 `otlphttpexporter` README, and by running the pinned binaries (`prometheus --help` lists
`--web.enable-otlp-receiver`):

- Prometheus: `--web.enable-otlp-receiver` serves `/api/v1/otlp/v1/metrics`.
- `otlp.translation_strategy` defaults to `UnderscoreEscapingWithSuffixes` (dots to underscores, unit and `_total`
  suffixes): the names of `exposed_names()`. `NoUTF8EscapingWithSuffixes` and `NoTranslation` keep dots (unrun here).
- `service.name` becomes `job` and `service.instance.id` becomes `instance` in the receiver, so
  `promote_resource_attributes` is not set; the other resource attributes go to `target_info`.
- Collector `otlphttp`: `metrics_endpoint` is used as given (the `/v1/metrics` suffix is only appended to `endpoint`);
  `encoding` defaults to `proto`.
- Delta metrics are dropped unless `--enable-feature=otlp-deltatocumulative`; the SDK exports cumulative (unrun).

## The alert-delivery proof

Both legs. `run.sh` starts Alertmanager, generates the test-only rules and fixes the sink's port (`OBS_SINK_PORT`,
9199). The test serves the sink itself, before any traffic, from a `std::net::TcpListener` thread. It owns what it
asserts on, with no file handoff. It reads `Content-Length` and chunked bodies, and fails the test on a request it
cannot read or a body that is not JSON. Phase B of the scenario already drives conflicts. So before the proof, the test
waits until the alert is no longer firing in Prometheus or active in Alertmanager. The sink's last word on it must also
be `resolved`, for longer than the 10 s window. Then the test takes a marker. It then drives 409 conflicts until
Alertmanager delivers `TreasuryHttp4xxCritical` as `firing` after the marker. It checks the proof alert's labels, and
that none of the identities or amounts the test sent reached the webhook (parsed or raw). Then it stops, and waits (at
most 90 s) for a `resolved` after a second marker and for Prometheus to stop listing it. The shipped rule of the same
name stays `pending` for its 10 minutes, so the test reads only `firing`. `test-thresholds.toml` keeps the Warning level
in a band (0.199 to 0.2) too narrow to fire. Locally, twice per leg: firing after 4 to 6 s, and resolved 10 to 12 s
after the traffic stops. The whole test: 52 to 58 s. Alertmanager's flags and routing fields: *verified 2026-11-28* by
running the pinned binary.

The test makes no other leg-specific assertion. The one difference is that this leg has no scrape `up` series.

## What it does not cover

OpenObserve, Mimir and VictoriaMetrics; receivers other than a webhook; the shipped thresholds' minutes-long windows on a live service
(that is `promtool test rules`; the live proof uses test thresholds); and Grafana's rendering in a browser. See ADR 0007, *Still open*.
