# openbilling

The openbilling-rs service. A binary only composes the crates (agent guide, rule 4); it uses `anyhow` for its
errors and clap for its command line.

```sh
cargo run -p openbilling -- --help
cargo run -p openbilling -- serve --config /etc/openbilling/config.yaml
```

| Command | What |
|---|---|
| `serve` | Connects to PostgreSQL 19 or later, applies the migrations, prepares partitions and CrateStack's idempotency table, then serves the API and the payment provider's webhook ([`openbilling-http`](../../crates/openbilling-http/README.md)) and runs the drain (on `LISTEN/NOTIFY`, polling every 5 s), the partition job (hourly: it makes partitions ahead, then drops the expired ones, see below) the idempotency clean-up (hourly: it deletes CrateStack's `Idempotency-Key` records past their 24 hours, which its request path never does) and, with a payment provider, the top-up reconciler (see `reconcile` below) until Ctrl-C (`SIGINT`) or `SIGTERM`, the signal Kubernetes stops a pod with; then it stops accepting connections and finishes the requests in flight |
| `--help`, `-h`; `--version`, `-V` | Answer and exit 0 |

No command, or an unknown one, is a usage error: exit 2. A refusal of `serve` (a missing or bad configuration file, a database that
does not answer) is exit 1, printed as `error: …`.

**Configuration** is one YAML file, and nothing else. No setting is read from the environment (ADR 0014; the owner's
decision of 2026-11-30). `serve --config <FILE>` names the file. So does the variable `OPENBILLING_CONFIG`, which holds only
that path. With neither, `serve` stops with exit 1.

The file is checked at start, before any connection. An unknown key or value stops `serve` with exit 1. So does an empty
file or one over 64 KiB. The message names the line and the key, never what the file holds.

**A secret is never in the file.** A key ending in `_file` names a file that holds it, which a deployment mounts from a
Secret. These are the database URLs, the vpay token, the client key, the webhook secrets and the OpenTelemetry headers.

```yaml
listen: 0.0.0.0:8080        # default 127.0.0.1:8080, this machine only
database:
  url_file: /run/secrets/database/url            # the PostgreSQL 19 URL; never printed; a pooler is allowed (below)
  direct_url_file: /run/secrets/database/direct  # optional: the database itself; never the same URL as above
  pool:                     # the pool (ADR 0010); each key optional
    maxConnections: 10      # the pool's upper bound; 1 to 1000
    minConnections: 0       # connections kept open when idle; 0 to maxConnections
    acquireTimeoutMs: 5000  # how long a request waits for a connection before it fails; 1 to 3600000
    idleTimeoutMs: 600000   # an idle connection above minConnections is closed after this; 0 is never, else up to 604800000
    maxLifetimeMs: 1800000  # a connection is replaced after this; 0 is never, else up to 604800000
  statementTimeoutMs: 0     # each ledger statement, SET LOCAL in its transaction (never a startup option); 0 is none, else up to 86400000
currencies:                 # ADR 0013: a currency is a number in the database; the file says which number is which code;
                            # ADR 0017: the list's order is the order a spend with no currency tries them in
  - {id: 1, code: EUR, exponent: 2}   # exponent: the decimal places of the minor unit, 0 to 6
  - {id: 2, code: USD, exponent: 2}
labels:                     # an account label is a number too; the list is the draw order, the first label first
  - {id: 1, name: promo}
  - {id: 2, name: main}
lots:                       # optional: the order lots are drawn in within an account; this is the default
  - {kind: allowance, within: soonest_expiry_first}
  - {kind: promotion, within: soonest_expiry_first}
  - {kind: adjustment, within: oldest_first}
  - {kind: payment, within: oldest_first}
auth:                       # the token verifier (ADR 0003); with neither issuer nor audience every /v1 call is a 401
  mode: token               # the default; `headers` verifies no token (ADR 0016), see below
  issuer: https://idp.example
  audience: billing
  issuer_internal: http://idp.ns.svc:8080   # where the issuer is reached in the cluster; never the public issuer
  jwks_url: https://idp.example/keys
  roles_claim: roles                        # a dotted path
  role_map: {admin: operator, meter: producer}
allowed:
  debt_limit: at_or_above   # refuse when debt >= limit; above: debt > limit; never: report only
  balance: at_or_above      # refuse when debt >= the drawable credit (net <= 0); above: net < 0; never
  member_cap: at_or_above   # refuse when the member's usage this month >= cap; above; never
retention:
  margin: 90d               # drop a day's usage partition this long after the intake window (7 days); 1d to 3650d
  timeout: 5m               # the longest a retention run waits for a lock or runs a statement; 1s to 1h
payments:
  unrecorded: refuse        # a succeeded payment no top-up was recorded for: refuse (the default), or credit it as before
reconcile:                  # reading back the pending top-ups whose webhook did not come; only with a payment provider
  pending_after: 15m        # a top-up is not read before it is this old; 1s to 7d
  read_again_after: 15m     # read again after this long while still pending; 1s to 1d
  stop_after: 7d            # no longer read when older than this; 1m to 90d, longer than pending_after
  last_read_for: 1d         # after stop_after, how long a failing last read is retried; 1m to 30d, at least read_again_after
  every: 1m                 # how often a pass runs; 1s to 1h
  batch: 100                # the most top-ups a pass reads; 1 to 1000
vpay:                       # the payment provider; left out: top-ups and webhooks answer 503
  base_url: https://vpay.example
  token_file: /run/secrets/vpay/token      # a bearer token something else keeps fresh; or `client`, never both
  client:                                  # mint it: client_credentials with an RS256 private_key_jwt
    id: merchant
    key_file: /run/secrets/vpay/key.pem    # PKCS#8 or PKCS#1, read at each mint
    key_id: k1                             # optional kid
    token_url: https://vpay.example/v1/oauth/token   # default <base_url>/v1/oauth/token
    assertion_audience: https://vpay.example         # default the token endpoint
  token:                    # tunables of a minted token; each optional
    audience: vpay:v1
    scope: payments:write   # default none: vpay grants the client's registered scopes
    refresh_skew_secs: 30   # at most half the token's life, at most 600
    retries: 2              # at most 10
    retry_backoff_ms: 200   # doubling, at most 5000
  webhook_secrets_file: /run/secrets/vpay/webhook   # one secret per line
  webhook_tolerance_secs: 300
  payment_method_types: [card]
telemetry:                  # OpenTelemetry (below); off without an endpoint
  endpoint: http://collector:4318
```

**Currencies and labels** (ADR 0013). The database holds a currency and an account label as a small integer, 1 to 32767.
The file says which number means which ISO 4217 code and which label name. The API keeps speaking codes and names.

There is no `configure` call. A currency or a label exists because the file lists it. The service never writes the mapping
to the database. A number never changes meaning and is never reused, so **the file only ever adds entries**.

`serve` refuses a number, a code or a name that appears twice. It also refuses an `exponent` past 6, an empty list, and a lot order that does not name each kind once. Once connected, it refuses a database that holds a currency or label number the file no
longer lists, and it names the numbers. It cannot see a number whose meaning was changed in the file. Review that change as
the data change it is.

The `exponent` says how a payment provider's minor units become micro-units: a euro cent is `10000` micro-units. Every
configured currency can be paid. An amount that is not a whole number of minor units is refused before the provider is asked.

The first start after the upgrade that introduced this converts the rows the old `configure` call left. The migration reads
the file's numbers. A code it does not number stops the start, naming it, and changes nothing.

`retention.margin` is how long a day's usage partition outlives the intake window before `serve` detaches and drops it
(the owner's decision of 2026-11-28, ADR 0001, amended, G1 to G5: "drop after W plus a margin, default 90 days,
configurable"); it is written as digits and a `d`, and anything else, `0d`, `3651d`, `90` or `1.5d` included, stops
`serve` at start (no leading zero: `010d` is refused). `timeout` is the `lock_timeout` and `statement_timeout` of the job's connection, because a detach waits for every transaction on the table; a run that times out is logged and retried at the next hour. The job has no interval of its own: it runs in the background, at once and then hourly (so the service never waits for it to listen), with the job that makes
partitions ahead, and two instances take turns through an advisory lock. It logs how many partitions it dropped, never
their names, and counts them in `openbilling.partitions.dropped`. A failure of the job is logged by class and counted
in `openbilling.errors` (`source=retention`); it does not stop the service.

**The pool and a pooler** ([ADR 0010](../../docs/adr/0010-the-database-pool-is-configured-and-pooler-ready.md)). Each `database` key left out is what the service always did. That is 10 connections, none kept idle, a 5 s wait, 10 minutes idle, 30 minutes of life and no statement timeout. A bad value stops `serve` at start, naming the key and never the value. A
`minConnections` above `maxConnections` (10 when left out) is refused.

`database.url_file` may hold a PgBouncer URL in transaction mode. That needs PgBouncer 1.21 or later with
`max_prepared_statements` above 0, which sqlx's named prepared statements need. Then `database.direct_url_file` names the
database itself. The migrations, the retention job's session advisory lock and the drain's `LISTEN` use it, through a pool
of at most four connections. Everything else uses the pooled URL. Without it, one URL carries everything, as before, and
`serve` says so at start.

The store sends no startup option, not even `extra_float_digits`, which PgBouncer refuses. A statement timeout is `SET LOCAL`
in the transaction each statement runs in. While it is on, that costs a `BEGIN` and a `COMMIT` around each statement.

`payments.unrecorded` decides what happens to a succeeded payment that no top-up was recorded for (ADR 0003, amended
2026-11-28): one started before top-ups were recorded, or one openbilling never asked for. **`refuse` is the default**
(fail closed: nothing is credited, and the payment is kept as a `mismatched` top-up of the field `unrecorded`, with the
values read back, so an operator can list it; it is counted once in `openbilling.payments.mismatches` with
`field=unrecorded`, however often it is read again. Read values that could not be stored, such as an id outside its
alphabet, are refused and counted on every read); `credit` books it from what the provider reports, as before, for a
deployment with top-ups in flight from an earlier version. A payment with no owner reference is not ours either way.

**Upgrading a deployment that has top-ups in flight:** top-ups started before this version have no record. Set
`payments.unrecorded: credit` for the upgrade, keep it until every top-up started before it has finished (at most
`reconcile.stop_after`, 7 days by default, plus the time a payer takes to pay), then set `refuse`. A top-up marked
mismatched that an operator has checked at the provider and finds right is recovered today by hand, with an operator
adjustment credit of the recorded amount to the recorded account; a procedure that closes a mismatched top-up and credits
its recorded terms is a follow-up.

`reconcile` is the timer that finds a paid top-up whose webhook never came (ADR 0003, amended 2026-11-28). It runs only when
a payment provider is configured, first after one `every`, and reads back the pending top-ups that are at least
`pending_after` old and less than `stop_after` old, not read in the last `read_again_after`, at most `batch` a pass.
Several instances share the work (a claim takes each top-up for one of them), and a webhook racing a pass books once. A top-up
that reaches `stop_after` is read back one last time: paid, it is credited; canceled or different, it is closed; only one still pending at the provider becomes `expired` (counted in `openbilling.topups.expired`, and as the outcome `expired` of `openbilling.topups.reconciled`) and is not read again; a webhook or the operator's `reconcilePayment` still settles it. A last read that fails in any way (the provider unavailable or failing, a ledger error) leaves the top-up pending and is tried again after `read_again_after`; only the provider's explicit "no such payment" expires it unread. The backstop at `stop_after + last_read_for` expires a top-up only when at least one last read was attempted (`last_read_at >= created_at + stop_after`), and the last reads are claimed before it, so a paid top-up is never expired unread because a read failed; `last_read_for` must be at least `read_again_after`. A pass reads at most twice `batch` payments, the last reads first; the due ones least recently read first. Stopping the service cancels a running pass. Every
value has the default shown; a value outside its range, or a `stop_after` not longer than `pending_after`, stops `serve`
at start. It logs counts only (credited, differed, failed) and counts the outcomes in `openbilling.topups.reconciled` (`credited`, `replayed` for one found credited already, `pending`, `expired` for a last read that found it still pending, `not_ours`, `canceled`, `mismatch`, `error`, which a pass that panicked also counts; the next pass runs); a
failed pass is logged by class and counted in `openbilling.errors` (`source=reconcile`). A payment that differs from its top-up in
any field is never credited and stays refused: the webhook acknowledges it, `reconcilePayment` answers `409`, and it is
counted in `openbilling.payments.mismatches` and logged as a warning that names the field. An operator resolves it with `resolveTopUp` (credit the recorded terms, or dismiss); a mismatch no top-up was recorded for can only be dismissed.

Each `allowed` key may be left out (`at_or_above`). Every comparison is plain, so under `at_or_above` a limit or cap of
zero refuses even with nothing used. `serve` prints the policy it runs with.

The token verifier is [`openbilling-jwt`](../../crates/openbilling-jwt/README.md)'s. `auth.issuer` and `auth.audience` come
both or neither, and an empty value is unset. The other `auth` keys need both.

`auth.mode: headers` ([ADR 0016](../../docs/adr/0016-an-auth-mode-that-trusts-headers.md)) verifies no token. Every caller
that reaches `/v1` is a trusted service, so run it only behind a NetworkPolicy or mTLS; `serve` warns at start. The
person a call is for comes from two headers, `auth.owner_header` (default `x-account-id`) and `auth.subject_header`
(default `x-edge-sub`):

```yaml
auth:
  mode: headers
  owner_header: x-account-id
  subject_header: x-edge-sub
```

The headers mode takes no issuer key, and the token mode no header key. The service refuses a file that mixes them. It
also refuses a name that is not a lower-case header name, one the service reads (`authorization`, `idempotency-key`, …),
and the same name twice.

`database.url_file` may hold a PgBouncer or CloudNativePG `Pooler` URL in transaction mode, when `database.direct_url_file`
names the database itself ([ADR 0010](../../docs/adr/0010-the-database-pool-is-configured-and-pooler-ready.md)).

The vpay adapter is `vpay`. Set all of `base_url`, a token, `webhook_secrets_file` and `payment_method_types`, or none of
it.

The token is a file somebody else keeps fresh (`token_file`), or the service mints it (`client`). A client has an `id` and a
`key_file`, and may have a `key_id`, a `token_url` and an `assertion_audience`. The key `token` says how a minted token is
asked for and kept fresh.

`serve` refuses these at start and prints no value. They are both ways at once, a `client` with half its pair, a `token` with a token file, and any `vpay` key without a `base_url`.

OpenTelemetry is the file's `telemetry`. It is **off unless an endpoint is set**. The
[crate's README](../../crates/openbilling-telemetry/README.md) lists the keys and what is refused.

`serve` starts the exporter first, so the start-up work is traced. It reads the queue and pool gauges every 15 s. It wraps each drain pass and partition run in a span and counts the loops' errors by class. It flushes the exporter for up to 5 s when it stops.

**Colour.** The help is coloured by clap's `Styles` (headers bold, literals cyan, placeholders dimmed), and the
status lines and refusals by `anstream` and `anstyle`. Both write plain text when the stream is not a terminal,
honour `NO_COLOR`, and colour a pipe under `CLICOLOR_FORCE=1`; `tests/cli.rs` holds all three.

## The API catalogue

`catalog` is optional ([ADR 0015](../../docs/adr/0015-every-backend-serves-an-api-catalogue.md)). It sets what
`GET /.well-known/api-catalog` lists: `baseUrl` (the public origin), `apis` (each with `anchor`, `title`, `serviceDesc`,
`serviceDoc`, `status` and `serviceMeta`), `catalogs` and `maxAgeSecs`. Without it the service lists `/v1` at
`http://<listen>` (`localhost` for `0.0.0.0` or `::`), with `status` `/readyz` and this repository's API contract as the
`serviceDoc`. A rule that fails stops `serve` and names the key, never the value. The whole shape is in
[the reference](../../docs/reference/api-catalog.md).

## Tests

`cargo test -p openbilling` runs three groups.

- The command line: clap's own check, `serve`, usage errors and exit codes.
- The configuration, from a YAML text and a fake file reader. It covers the database URL as a file, needed once and never shown. It covers the currencies and labels, with each fault naming a number. It covers the issuer and the audience, together or not at all, the headers mode and its refusals, and vpay, whole or not at all. It covers the comparisons and ranges with their refusals. No message quotes the file.
- The built binary run as a process (`tests/cli.rs`). It covers `--version`, `--help`, colour, usage errors and `serve` without a file. It shows the old variables are not read. It covers `serve` refusing a file it does not understand and stopping with exit 0 on `SIGTERM`. The last needs `OPENBILLING_TEST_DATABASE_URL` and makes its own database.

The end-to-end suite is this package's `e2e` target ([`e2e/`](../../e2e/README.md)): `serve` against a fresh PostgreSQL 19
database, driven through its API. It needs `OPENBILLING_TEST_DATABASE_URL` and skips without it.