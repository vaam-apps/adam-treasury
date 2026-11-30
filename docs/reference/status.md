# Status of the service

The state of the service as the agent guide recorded it on 2026-11-28. The text is moved here with its sentences split
and nothing added. The table for people is in [features.md](../features.md); the README holds a short copy.

## What it is

An open-source usage billing service in Rust on PostgreSQL alone: intake of usage events, rating against a price book,
and a double-entry ledger.

**Status: the ledger (slice 2), the price book (slice 3), the API, the release pipeline and OpenTelemetry.**
[ADR 0001](../adr/0001-postgres-is-the-queue.md), [ADR 0002](../adr/0002-an-owner-holds-several-accounts.md) and
[ADR 0004](../adr/0004-a-versioned-price-book-in-sql.md) are the design.

## The ledger and the price book

Built:

- Owners with several accounts, one currency and label each. A currency and a label are numbers in the database that the
  deployer's file names ([ADR 0013](../adr/0013-currencies-and-labels-are-numbers-the-file-names-them.md), 2026-11-30); no
  API call configures them. Every setting of the service is a key of that file.
- Credits by source: payment, promotion, adjustment.
- Refunds and chargebacks, capped at the payment.
- The monthly allowance.
- The partitioned usage queue with once-only intake.
- The drain into the ledger with the configured draw order.
- Debt and debt limits. Usage is always booked as debt. The limit refuses new calls through `allowed` and flags the
  owner (the owner's decision of 2026-11-27).
- Member caps.
- The reads. `allowed` reports its numbers. It compares them as the deployer's YAML configuration file says
  (`allowed:` in the file `serve --config` names). There is no special case (the owner's decision of 2026-11-27, ADR 0001 amended F1 to F4).
- A versioned price book loaded from YAML, once per content, never changed or back-dated.
- Raw events rated at intake by the version in force at their time, half to even, once per event. Unpriced meters and
  dimensions are refused. Each event is kept with its version.

Every rule is SQL in `crates/openbilling-pg/migrations/`. `PgLedger` calls it through the `LedgerStore` and `PriceBook`
ports. `openbilling-testkit` holds the conformance suites. Every suite ran against PostgreSQL 19.0 (the image CI pins)
outside CI on 2026-11-27.

## Slice ANR-1143

([ADR 0003](../adr/0003-credits-from-a-payment-provider.md)) A `PaymentProvider` port with its conformance suite and
the vpay adapter. The external API in CrateStack (`openbilling-http`), with policies and bearer authentication.
`openbilling serve` with the drain.

## ANR-1142

- A JWT verifier against one issuer's keys (`openbilling-jwt`, ADR 0003 amended).
- Raw usage, the price list, debt limits and member caps through the API.
- The end-to-end suite (`e2e/`).
- Old usage partitions are detached and dropped after the window plus a margin. This is the owner's decision of
  2026-11-28: `retention.margin`, default 90 days (ADR 0001 amended, G1 to G5).

## ANR-1332

ADR 0003 amended 2026-11-28. The vpay adapter mints its own `vpay:v1` token:

- It uses `client_credentials` with an RS256 `private_key_jwt`, signed by ring.
- The token is refreshed before expiry, one mint at a time, with bounded retries.
- The client's identity, key and endpoints are the file's `vpay.client` (`id`, `key_file`, `key_id`, `token_url`, `assertion_audience`).
- Its tunables are the YAML file's `vpay.token`.

**Proven against the stand-in only.** The gated workflow `vpay-sandbox.yml` (manual, needs a sandbox) has never run,
so the Payments row is not ✅.

## ANR-1405

ADR 0003 amended 2026-11-28.

- `startTopUp` records the top-up (`ob_top_up`).
- A payment read back is compared in SQL with it and credited from the recorded terms.
- A payment that differs (owner, label, currency or amount) credits nothing, stays refused and is counted in
  `openbilling.payments.mismatches`.
- A succeeded payment with no recorded top-up follows `payments.unrecorded` (default `refuse`).
- `serve` reads the pending top-ups back on a timer (`reconcile:` in the configuration file,
  `openbilling.topups.reconciled`).
- A late record upgrades a payment that a webhook refused as `unrecorded`, when its terms agree.
- A pending top-up that reaches `stop_after` is read back one last time (ANR-1473). If paid, it is credited. Only one
  still pending at the provider, or one it says does not exist, becomes `expired`. Any other failed read leaves it
  pending, still settled by a webhook. The counter is `openbilling.topups.expired`. The backstop is at
  `stop_after + last_read_for`.

**Proven against the stand-in only.** The stand-in can change a payment after it was asked for. vpay has not been
asked.

## ANR-1474

ADR 0003 amended 2026-11-28.

- The operator's `resolveTopUp` closes a mismatched top-up once, by `credit_recorded` (the recorded terms through
  `ob_credit`) or `dismiss`.
- It is recorded with who decided (`ob_top_up.resolved_by`, never logged).
- A mismatch no top-up was recorded for can only be dismissed.
- It is counted in `openbilling.topups.resolved`.

## Slice ANR-1144: the release pipeline

([ADR 0005](../adr/0005-release-fixed-versions-image-and-chart.md))

- release-please: versions from the commits, a GitHub App token.
- The image, `docker/openbilling`: since 0.4.0 a static musl binary on `distroless/static`
  ([ADR 0006](../adr/0006-a-static-musl-binary-on-distroless-static.md)), with a smoke stage.
- The Helm chart, `deploy/openbilling`, on the bjw-s common library 5.3.0.
- `release.yml`: `X.Y.Z` and `X.Y` on a tag, `sha-<7>` and `edge` on `main`, never `latest`. It signs, and pins the
  chart to its release's digest.

It has run. v0.1.1, v0.2.0, v0.3.0 and v0.4.0 are published GitHub releases. The 0.3.0 image and chart resolved
anonymously (*verified 2026-11-27*).

v0.4.0, the first static image, was releasing on 2026-11-27 and its packages did not resolve yet. The chart has not
been installed in a cluster. No signature has been verified by hand. `serve` stops on `SIGTERM`.

## Observability

([ADR 0007](../adr/0007-opentelemetry-through-a-layer-over-cratestacks-spans.md))

- Traces, metrics and logs over OTLP/HTTP through the OpenTelemetry SDK, off unless an endpoint is set.
- Grafana dashboards and alert rules generated by Python, from one thresholds file.

**Run against a real OpenTelemetry Collector, Prometheus and Grafana on 2026-11-28**, locally and in CI
(`sh tools/observability/run.sh`, ANR-1333; observability.yml run 46097502499, job 140832142178, at 14fd8e1). The
names, the dashboards' queries and the rules' evaluation held.

An alert *firing* is proven by `promtool test rules`. With Alertmanager in the stack, it is proven end to end for one
alert at test thresholds (ANR-1477). Firing and resolved were delivered to a webhook, locally 2026-11-28, and in CI
(observability.yml run 46140332223, jobs 140964619890 (scrape) and 140964620123 (otlp), at 5a2473f).
