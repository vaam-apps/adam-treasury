# openbilling Helm chart

The chart of openbilling-rs: one Deployment running `openbilling serve`, its Service, and, off by default, a
NetworkPolicy and a ServiceMonitor. It is values for the [bjw-s common library](https://bjw-s-labs.github.io/helm-charts/docs/app-template/)
**5.3.0**, the library app-template is, rendered with app-template's loader. The decision is
[ADR 0005](../../docs/adr/0005-release-fixed-versions-image-and-chart.md).

**Status: published, not yet run in a cluster.** The chart is linted, rendered over a values matrix and checked against
the Kubernetes schemas in CI. Releases v0.1.1 to v0.4.0 are published and the 0.3.0 chart pulled anonymously
(*verified 2026-11-27*); v0.4.0 was releasing that day. Nothing here has been installed in a cluster, and the
signatures were not verified by hand.

## Install

Each release publishes the chart, signed, at `oci://ghcr.io/vaam-apps/charts/openbilling`, at the release's version.
Its default image is that release, **by tag and digest**. There is no `latest`.

```sh
helm install billing oci://ghcr.io/vaam-apps/charts/openbilling --version X.Y.Z \
  --namespace billing --set openbilling.database.existingSecret=billing-db-app
```

The chart holds no secret. It needs an existing Secret with the PostgreSQL 19 database URL under a key
(`postgres://…` or `postgresql://…`), named by `openbilling.database.existingSecret` (default `openbilling-database`)
and `openbilling.database.key` (default `uri`, the key a CloudNativePG cluster's `<cluster>-app` Secret uses).

Verify a release's chart and image before trusting them:

```sh
cosign verify ghcr.io/vaam-apps/charts/openbilling:X.Y.Z \
  --certificate-identity-regexp '^https://github.com/vaam-apps/openbilling-rs/\.github/workflows/release\.yml@refs/tags/v' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
cosign verify ghcr.io/vaam-apps/openbilling-rs:X.Y.Z \
  --certificate-identity-regexp '^https://github.com/vaam-apps/openbilling-rs/\.github/workflows/release\.yml@refs/tags/v' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

From a clone (development), build the dependency first: `helm dependency build deploy/openbilling`.

## What it runs

| Object | What |
|---|---|
| ConfigMap | The whole configuration file (ADR 0014), rendered from `openbilling.*` (`templates/_config.tpl`) and mounted into the Deployment; the pod has no environment variable of the service |
| Deployment | `openbilling serve` as uid 65532, read-only root, no capabilities, `RuntimeDefault` seccomp, no service account token. It applies the migrations at start (they are in the binary, under sqlx's advisory lock), then listens on `0.0.0.0:8080` |
| Probes | startup and liveness on `/healthz` (the process answers; the startup probe allows 5 minutes for the migrations), readiness on `/readyz` (the database answers) |
| Service | `ClusterIP`, port `8080`, named `http` |
| ServiceAccount | Its own, with no token mounted |
| NetworkPolicy | Off. When on: ingress from the namespace on 8080; egress to DNS, PostgreSQL (5432) and HTTPS (443, the payment provider). Narrow it to your cluster |
| OpenTelemetry | Off. `openbilling.otel.endpoint` turns it on (the collector's base URL); see *OpenTelemetry* below |
| Dashboards | Off. `configMaps.dashboards.enabled: true` ships the two Grafana dashboards as a ConfigMap labelled `grafana_dashboard: "1"`, for Grafana's sidecar |
| ServiceMonitor | Off, and of no use: openbilling serves no `/metrics`, it pushes OTLP (above). Needs the Prometheus Operator's CRDs |

There is no migration Job: the binary has no command that only migrates, and `serve` does it safely at start with any
number of replicas. Without `openbilling.auth` every `/v1` call answers `401`
([ADR 0003](../../docs/adr/0003-credits-from-a-payment-provider.md)). With an issuer and an audience, `/v1` takes the
bearer JWTs that issuer signs for that audience. With `openbilling.auth.mode: headers`
([ADR 0016](../../docs/adr/0016-an-auth-mode-that-trusts-headers.md)), `/v1` verifies no token. Every caller that
reaches the pod is trusted, and the person a call is for comes from two request headers. Turn the NetworkPolicy on, or
run mTLS, before you choose it. `/healthz`, `/readyz` and the payment provider's webhook answer either way.

## Values

Everything is the common library's own values (`controllers`, `service`, `networkpolicies`, `serviceMonitor`, …;
see [values.yaml](values.yaml)), plus:

| Value | Default | What |
|---|---|---|
| `openbilling.database.existingSecret` | `openbilling-database` | The existing Secret with the database URL, mounted as the file `/etc/openbilling/secrets/database/url` (`database.url_file`). Required |
| `openbilling.database.key` | `uri` | Its key. The pooled URL: it may be a PgBouncer or CloudNativePG `Pooler` in transaction mode (PgBouncer 1.21 or later, `max_prepared_statements` above 0) |
| `openbilling.database.directKey` | empty | Optional ([ADR 0010](../../docs/adr/0010-the-database-pool-is-configured-and-pooler-ready.md)). The key of the database's own URL (mounted as `/etc/openbilling/secrets/database-direct/url`, `database.direct_url_file`), for the migrations, the retention job's advisory lock and `LISTEN`, which a transaction-mode pooler cannot carry. Empty: the pooled URL serves them and must not be a pooler. Never the same key as `key` in the same Secret |
| `openbilling.database.directExistingSecret` | empty (`existingSecret`) | The Secret that holds `directKey`, when it is another one |
| `openbilling.currencies` | `[{id: 1, code: EUR, exponent: 2}]` | The currencies (ADR 0013): the number the database stores, the ISO 4217 code the API speaks, and the exponent (0 to 6). **A number never changes meaning and is never reused: only add entries.** Required; no API call sets it |
| `openbilling.labels` | `[{id: 1, name: main}]` | The account labels, in draw order, each with its number. Required; same rules as the currencies |
| `openbilling.lots` | empty (the service's order) | Optional: the order lots are drawn in within an account, each of `allowance`, `promotion`, `adjustment` and `payment` once, with `within: soonest_expiry_first` or `oldest_first` |
| `openbilling.auth.mode` | empty (`token`) | `token`: a bearer token of `issuer`. `headers`: no token is verified, and the person comes from the two headers below (ADR 0016). Takes no issuer key |
| `openbilling.auth.ownerHeader` | empty (`x-account-id`) | In the headers mode, the header that names the owner |
| `openbilling.auth.subjectHeader` | empty (`x-edge-sub`) | In the headers mode, the header that names the subject: the member, and who resolves a top-up |
| `openbilling.auth.issuer` | empty | The token issuer, exactly as `iss` names it (`https`, or `http` to a loopback address). Empty: every `/v1` call is a `401` |
| `openbilling.auth.audience` | empty | The audience a token's `aud` must hold. Set with `issuer`, or neither |
| `openbilling.auth.issuerInternal` | empty | Where the issuer is reached inside the cluster (`http://another-idp.<namespace>.svc:8080`): discovery and the keys are read there, never from the public `issuer`, which `iss` must still equal. `https`, or `http` to a loopback or cluster-local host. Not with `jwksUrl` |
| `openbilling.auth.jwksUrl` | empty | The issuer's JWKS URL, in place of its discovery document |
| `openbilling.auth.rolesClaim` | empty (`roles`) | The claim with the roles, a dotted path (`realm_access.roles`) |
| `openbilling.auth.roleMap` | empty | `{admin: operator, meter: producer}`: the issuer's role values for openbilling's two roles |
| `openbilling.config` | `allowed:` with `debt_limit`, `balance` and `member_cap` all `at_or_above`, and `retention:` with `margin: 90d` and `timeout: 5m` | The rest of the configuration file: the policy, the pool, the reconciler, `vpay` and `telemetry`'s other keys. A `*_file` key names a file you mount from a Secret of your own; never a secret itself |
| `openbilling.config.database` | unset (the defaults below) | The pool, in the configuration file: `pool.maxConnections` (10; 1 to 1000), `pool.minConnections` (0; at most `maxConnections`), `pool.acquireTimeoutMs` (5000; 1 to 3600000), `pool.idleTimeoutMs` (600000; 0 is never), `pool.maxLifetimeMs` (1800000; 0 is never) and `statementTimeoutMs` (0 is none; at most 86400000), whole numbers; a statement timeout is set `LOCAL` to each statement's transaction. The URLs are never here: they are secrets |
| `openbilling.otel.endpoint` | empty (off) | The OTLP/HTTP collector's base URL: `http(s)://host[:port][/path]`, no user or password |
| `openbilling.otel.environment` | empty | `deployment.environment.name` of every signal |
| `controllers.main.containers.main.image.tag` | `{{ .Chart.AppVersion }}` | A fixed version |
| `controllers.main.containers.main.image.digest` | empty in git; the release's digest in a published chart | `sha256:…` |

The vpay adapter's settings are keys of the configuration file: `openbilling.config.vpay` holds `base_url`, `token_file` or
`client`, `webhook_secrets_file` and `payment_method_types` (see `bin/openbilling/README.md`). Each `*_file` names a file you
mount from a Secret of your own with `persistence`; `tests/values/vpay.yaml` shows one. The files are the webhook secrets
and either the token file or, for a token the service mints, the client's private key. Every configured currency may be
paid, with its exponent. The chart checks the keys it knows. It leaves the rest to the binary, which refuses what it does
not understand at start.

**Upgrading from a release that took `configure` and environment variables.** Set `openbilling.currencies` and
`openbilling.labels` to the codes and names the deployment already uses, with the numbers you choose. The migration at start
converts the rows through them. When a code has no number, it stops and names the code.

Move every `OPENBILLING_*` setting you set under `controllers.main.containers.main.env` into the file, through
`openbilling.auth`, `openbilling.otel` and `openbilling.config`. The service reads none of them now. A deployment that still
sets one is not refused: the setting is ignored.

Run one replica for the upgrade. The previous release's replica fails on its first call after the migration.

## OpenTelemetry

`openbilling.otel.endpoint` sets `telemetry.endpoint`. Empty leaves OpenTelemetry off. A collector that needs a credential
gets it as a header **from a file**. Mount a Secret of your own with `persistence` (`type: secret`) and set
`openbilling.config.telemetry.headers_file`. The chart never holds a credential, and headers in the file itself are not a key.

With the NetworkPolicy on, the collector's port needs a rule of its own in `networkpolicies.main.rules.egress`. The render
is refused when no rule allows the endpoint's port; `tests/values/otel.yaml` shows one. What is exported, and what never is,
is in [`openbilling-telemetry`](../../crates/openbilling-telemetry/README.md).

## Dashboards

`deploy/dashboards/` is the canonical copy ([its README](../dashboards/README.md) explains each panel); `dashboards/`
in this chart is a copy a chart can read (Helm cannot read outside the chart). Both are **generated** by
`tools/dashboards/generate.sh` (Python, standard library only), which writes the two copies identically; CI runs it and
fails on any difference, and `crates/openbilling-telemetry/tests/dashboards.rs` fails when they differ. Edit
`tools/dashboards/`, never the JSON. The ConfigMap reads them with `.Files.Get`; its first
render is CI's (*unverified*: no Helm was available when it was written).

## Alert rules

`prometheusRule.enabled: true` renders [`deploy/alerts`](../alerts/README.md) as a `PrometheusRule` for the Prometheus Operator (its CRDs are the cluster's); `prometheusRule.labels` are added to the object for a Prometheus whose `ruleSelector` asks for some. Off by default. `alerts/` in this chart is a copy a chart can read, **generated** with the dashboards by `tools/dashboards/generate.sh` from `tools/dashboards/thresholds.toml`; a test and CI hold it equal. A deployer's own thresholds: `python3 tools/dashboards/alerts.py --thresholds mine.toml --out DIR`, then ship that file instead. The render is checked by `tests/check.sh` (`tests/values/alerts.yaml`; kubeconform on the vendored `PrometheusRule` schema).

**Refused** (the render fails, naming the value):

- `openbilling.database`: an empty `existingSecret` or `key`; a `directKey` equal to `key` in the same Secret; a
  `directExistingSecret` with no `directKey`.
- `openbilling.otel.endpoint`: a value that is not an http(s) URL, or that holds a credential. With the NetworkPolicy on,
  a port that no egress rule allows.
- `openbilling.auth`: a `mode` other than `token` or `headers`. In the headers mode: any issuer key, or the same header
  name twice. A header name that is not a lower-case header name, or that the service reads itself (`authorization`,
  `idempotency-key`, …). An `ownerHeader` or `subjectHeader` without the headers mode. An `issuer` without an `audience`, or the reverse. An `issuerInternal`, `jwksUrl`, `rolesClaim` or
  `roleMap` without both. A `roleMap` value that is not `operator` or `producer`. An `issuer` that is not `https` or
  loopback `http`. An `issuerInternal` that is not `https` or loopback or cluster-local `http`, or that is set with
  `jwksUrl`.
- `currencies`, `labels` and `lots`: a number, a code or a name twice. A number outside 1 to 32767. An exponent past 6. An empty list. A lot order that does not name each kind once.
- `openbilling.config`: a key other than `allowed`, `database`, `retention`, `vpay`, `payments`, `reconcile`, `telemetry` and
  `catalog`. A `database` key other than `pool` and `statementTimeoutMs`, since the URLs are files of the Secrets
  `openbilling.database` names. A pool value that is not a whole number in its range, or a `minConnections` above
  `maxConnections`. A `payments` key other than `unrecorded`, or a value other than `refuse` and `credit`.
- `reconcile`: a key other than its five. A span outside its range or not written like `15m`, `2h` or `7d`. A `batch` outside 1 to 1000. A `stop_after` not longer than `pending_after`.
- `retention`: a key other than `margin` and `timeout`. A margin that is not days written like `90d`, from `1d` to `3650d` with no leading zero. A timeout outside `1s` to `1h`.
- `allowed`: a check other than `debt_limit`, `balance` and `member_cap`, or a mode other than `at_or_above`, `above` and
  `never`. The binary refuses the same at start.
- The image: a tag of `latest`. A tag that is not a fixed version without a digest; a fixed version is `X.Y.Z`, a pre-release of one, or `sha-<7>`. A digest that is not `sha256:` and 64 hex digits.

## Checks

```sh
sh deploy/openbilling/tests/check.sh    # helm (v4) and kubeconform on PATH; the network once
```

| File | What |
|---|---|
| `tests/check.sh` | The versions of `Cargo.toml` and `Chart.yaml` agree; the common library's archive is the pinned sha256; `helm lint --strict`; `helm template` of each accepted values file, then `render-check.sh` and kubeconform (strict, Kubernetes 1.35.0) on it; the defaults render no `auth` section (the service refuses every `/v1` call); the configuration file of the defaults is the listen address, the database file, one currency, one label, every check `at_or_above` and a retention margin of `90d` with a timeout of `5m`, and `full.yaml`'s its own (`payments.yaml` and `accounts.yaml` are accepted too, and handed to the binary), each started with `--config` on the file the ConfigMap mounts, with the ConfigMap's checksum on the pod and no variable of the service, and, with `OPENBILLING_BIN` naming a built binary, accepted by `openbilling serve`; each refused file
refused with its message. CI's `chart` job runs it |
| `tests/render-check.sh` | On a render: no Secret, no credential in a URL, no `OPENBILLING_` variable, `serve --config`, the database URL a file from a Secret volume, every image a fixed version or a digest, `--require-digest` for a digest on every image |
| `tests/values/` | `accounts.yaml` (numbered currencies and labels, a lot order and a role map), `vpay.yaml` (the payment provider's keys and a Secret mounted for it), `full.yaml` (everything on, the token verifier and a configuration file that is not the defaults included), `edge-with-digest.yaml`, `otel.yaml` (OpenTelemetry and the dashboards' ConfigMap on), `alerts.yaml` (the PrometheusRule on), and `refused-*.yaml`, each with the message it must be refused with on its `# expect:` line |
| `tests/schemas/` | The ServiceMonitor and PrometheusRule JSON schemas, vendored from datreeio/CRDs-catalog at `b50f3fb` (ADR 0005, *Agent notes*) |

`Chart.yaml`'s `version` and `appVersion` are written by release-please. Never edit them by hand.
