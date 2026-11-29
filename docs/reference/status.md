# Status of the service

The state of the service as the agent guide recorded it on 2026-11-28, moved here unchanged. The people's
table is in [features.md](../features.md); the README holds a short copy.

An open-source usage billing service in Rust on PostgreSQL alone: intake of usage events, rating against a price book,
and a double-entry ledger. **Status: the ledger (slice 2), the price book (slice 3), the API, the release pipeline and OpenTelemetry.** [ADR 0001](docs/adr/0001-postgres-is-the-queue.md),
[ADR 0002](docs/adr/0002-an-owner-holds-several-accounts.md) and
[ADR 0004](docs/adr/0004-a-versioned-price-book-in-sql.md) are the design. Built: owners with several accounts
(one currency and label each), credits by source (payment, promotion, adjustment), refunds and chargebacks capped at
the payment, the monthly allowance, the partitioned usage queue with once-only intake, the drain into the ledger with
the configured draw order, debt and debt limits (usage is always booked as debt; the limit refuses new calls
through `allowed` and flags the owner: the owner's decision of 2026-11-27), member caps, and the reads (`allowed`
reports its numbers and compares them as the deployer's YAML configuration file says, `OPENBILLING_CONFIG`, with no
special case: the owner's decision of 2026-11-27, ADR 0001 amended F1 to F4); a versioned price book loaded from YAML
(once per content, never changed or back-dated), raw events rated at intake by the version in force at their time
(half to even, once per event; unpriced meters and dimensions refused) and kept with their version. Every rule is SQL
in `crates/openbilling-pg/migrations/`; `PgLedger` calls it through the `LedgerStore` and `PriceBook` ports, and
`openbilling-testkit` holds the conformance suites. Every suite ran against PostgreSQL 19.0 (the image CI pins) outside CI on 2026-11-27. **Slice ANR-1143** ([ADR 0003](docs/adr/0003-credits-from-a-payment-provider.md)): a `PaymentProvider` port with its
conformance suite and the vpay adapter; the external API in CrateStack (`openbilling-http`), with policies and
bearer authentication; `openbilling serve` with the drain. **ANR-1142**: a JWT verifier against one issuer's keys
(`openbilling-jwt`, ADR 0003 amended), raw usage, the price list, debt limits and member caps through the API, and
the end-to-end suite (`e2e/`). Old usage partitions are detached and dropped after the window plus a margin (the owner's decision of 2026-11-28: `retention.margin`, default 90 days; ADR 0001 amended, G1 to G5).
**ANR-1332** (ADR 0003 amended 2026-11-28): the vpay adapter mints its own `vpay:v1` token (`client_credentials` with an
RS256 `private_key_jwt`, signed by ring; refreshed before expiry, one mint at a time, bounded retries; the client's
identity, key and endpoints are `OPENBILLING_VPAY_CLIENT_*`, `_TOKEN_URL` and `_ASSERTION_AUDIENCE`; its tunables are the
YAML file's `vpay.token`), **proven against the stand-in only**; the gated workflow
`vpay-sandbox.yml` (manual, needs a sandbox) has never run, so the Payments row is not ✅.
**ANR-1405** (ADR 0003 amended 2026-11-28): `startTopUp` records the top-up (`ob_top_up`); a payment read back is compared in
SQL with it and credited from the recorded terms, and one that differs (owner, label, currency or amount) credits nothing, stays
refused and is counted in `openbilling.payments.mismatches`; a succeeded payment with no recorded top-up follows
`payments.unrecorded` (default `refuse`); `serve` reads the pending top-ups back on a timer (`reconcile:` in the configuration
file, `openbilling.topups.reconciled`); a late record upgrades a payment a webhook refused as `unrecorded` when its terms agree, and a pending top-up that reaches `stop_after` is read back one last time (ANR-1473): paid, it is credited; only one still pending at the provider (or one it says does not exist) becomes `expired`; any other failed read leaves it pending (still settled by a webhook; `openbilling.topups.expired`; the backstop at `stop_after + last_read_for`). **Proven against the stand-in only**, which can change a payment after it was asked
for; vpay has not been asked. **ANR-1474** (ADR 0003 amended 2026-11-28): the operator's `resolveTopUp` closes a mismatched top-up once, by
`credit_recorded` (the recorded terms through `ob_credit`) or `dismiss`, recorded with who decided (`ob_top_up.resolved_by`, never logged); a mismatch no top-up was
recorded for can only be dismissed; counted in `openbilling.topups.resolved`.
**Slice ANR-1144** ([ADR 0005](docs/adr/0005-release-fixed-versions-image-and-chart.md)): the release pipeline:
release-please (versions from the commits, a GitHub App token), the image (`docker/openbilling`: since 0.4.0 a static
musl binary on `distroless/static`, [ADR 0006](docs/adr/0006-a-static-musl-binary-on-distroless-static.md); a smoke
stage), the Helm chart (`deploy/openbilling`, the bjw-s common library 5.3.0) and `release.yml` (`X.Y.Z` and `X.Y` on
a tag, `sha-<7>` and `edge` on `main`, never `latest`; signed; the chart pinned to its release's digest). It has run:
v0.1.1, v0.2.0, v0.3.0 and v0.4.0 are published GitHub releases, and the 0.3.0 image and chart resolved anonymously
(*verified 2026-11-27*). v0.4.0, the first static image, was releasing on 2026-11-27 and its packages did not resolve
yet; the chart has not been installed in a cluster, and no signature has been verified by hand. `serve` stops on
`SIGTERM`. **Observability** ([ADR 0007](docs/adr/0007-opentelemetry-through-a-layer-over-cratestacks-spans.md)):
traces, metrics and logs over OTLP/HTTP through the OpenTelemetry SDK, off unless an endpoint is set, and Grafana
dashboards and alert rules generated by Python, from one thresholds file. **Run against a real OpenTelemetry Collector,
Prometheus and Grafana on 2026-11-28**, locally and in CI (`sh tools/observability/run.sh`, ANR-1333; observability.yml run 46097502499, job 140832142178, at 14fd8e1); the names, the dashboards' queries and the rules'
evaluation held; an alert *firing* is proven by `promtool test rules`, and, with Alertmanager in the stack, end to end for one alert at test thresholds (ANR-1477: firing and resolved delivered to a webhook, locally 2026-11-28; and in CI, observability.yml run 46140332223, jobs 140964619890 (scrape) and 140964620123 (otlp), at 5a2473f).
