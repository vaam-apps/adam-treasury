# openbilling

The openbilling-rs service. A binary only composes the crates (agent guide, rule 4); it uses `anyhow` for its
errors and clap for its command line.

```sh
cargo run -p openbilling -- --help
OPENBILLING_DATABASE_URL=postgres://… cargo run -p openbilling -- serve
```

| Command | What |
|---|---|
| `serve` | Connects to PostgreSQL 19 or later, applies the migrations, prepares partitions and CrateStack's idempotency table, then serves the API and the payment provider's webhook ([`openbilling-http`](../../crates/openbilling-http/README.md)) and runs the drain (on `LISTEN/NOTIFY`, polling every 5 s), the partition job (hourly: it makes partitions ahead, then drops the expired ones, see below) the idempotency clean-up (hourly: it deletes CrateStack's `Idempotency-Key` records past their 24 hours, which its request path never does) and, with a payment provider, the top-up reconciler (see `reconcile` below) until Ctrl-C (`SIGINT`) or `SIGTERM`, the signal Kubernetes stops a pod with; then it stops accepting connections and finishes the requests in flight |
| `--help`, `-h`; `--version`, `-V` | Answer and exit 0 |

No command, or an unknown one, is a usage error: exit 2. A refusal of `serve` (a missing variable, a database that
does not answer) is exit 1, printed as `error: …`.

**Configuration** is one optional YAML file for policy and the environment for secrets and endpoints, both listed in
`--help`. No setting is read from both, so neither overrides the other.

`OPENBILLING_CONFIG` names the file (unset or empty: the defaults). It is checked at start, before any connection:
an unknown key or value, an empty file or one over 64 KiB stops `serve` with exit 1, naming the variable and the
line, never what the file holds. It holds the policy of `getAllowed` (the owner's decision of 2026-11-27,
ADR 0001, amended, F1 to F4: the service reports the numbers and the deployer decides how they are judged), the
the database pool and a statement timeout, the
retention margin and timeout, what to do with a payment no top-up was recorded for, the top-up reconciler, and the tunables of a minted vpay token (below):

```yaml
allowed:
  debt_limit: at_or_above   # refuse when debt >= limit; above: debt > limit; never: report only
  balance: at_or_above      # refuse when debt >= the drawable credit (net <= 0); above: net < 0; never
  member_cap: at_or_above   # refuse when the member's usage this month >= cap; above; never
database:                   # the pool (ADR 0010); the URLs are environment variables, never here
  pool:
    maxConnections: 10      # the pool's upper bound; 1 to 1000
    minConnections: 0       # connections kept open when idle; 0 to maxConnections
    acquireTimeoutMs: 5000  # how long a request waits for a connection before it fails; 1 to 3600000
    idleTimeoutMs: 600000   # an idle connection above minConnections is closed after this; 0 is never, else up to 604800000
    maxLifetimeMs: 1800000  # a connection is replaced after this; 0 is never, else up to 604800000
  statementTimeoutMs: 0     # each ledger statement, SET LOCAL in its transaction (never a startup option); 0 is none, else up to 86400000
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
vpay:
  token:                    # only with a client key (OPENBILLING_VPAY_CLIENT_*); each key optional
    audience: vpay:v1
    scope: payments:write   # default none: vpay grants the client's registered scopes
    refresh_skew_secs: 30   # at most half the token's life, at most 600
    retries: 2              # at most 10
    retry_backoff_ms: 200   # doubling, at most 5000
```

`retention.margin` is how long a day's usage partition outlives the intake window before `serve` detaches and drops it
(the owner's decision of 2026-11-28, ADR 0001, amended, G1 to G5: "drop after W plus a margin, default 90 days,
configurable"); it is written as digits and a `d`, and anything else, `0d`, `3651d`, `90` or `1.5d` included, stops
`serve` at start (no leading zero: `010d` is refused). `timeout` is the `lock_timeout` and `statement_timeout` of the job's connection, because a detach waits for every transaction on the table; a run that times out is logged and retried at the next hour. The job has no interval of its own: it runs in the background, at once and then hourly (so the service never waits for it to listen), with the job that makes
partitions ahead, and two instances take turns through an advisory lock. It logs how many partitions it dropped, never
their names, and counts them in `openbilling.partitions.dropped`. A failure of the job is logged by class and counted
in `openbilling.errors` (`source=retention`); it does not stop the service.

**The pool and a pooler** ([ADR 0010](../../docs/adr/0010-the-database-pool-is-configured-and-pooler-ready.md)). Each `database`
key left out is what the service always did (10 connections, none kept idle, a 5 s wait, 10 minutes idle, 30 minutes of life, no
statement timeout); a bad value stops `serve` at start, naming the key and never the value, and `minConnections` above
`maxConnections` (10 when left out) is refused. The keys are the file's alone: there is no variable for them, because no
setting is read from both. `OPENBILLING_DATABASE_URL` may be a PgBouncer in transaction mode (1.21 or later,
`max_prepared_statements` above 0, which sqlx's named prepared statements need) when `OPENBILLING_DATABASE_DIRECT_URL` names the
database itself: the migrations, the retention job's session advisory lock and the drain's `LISTEN` use it (a pool of at most
four connections), and everything else the pooled URL. Without it, one URL carries everything, as before, and `serve` says
so at start. The store sends no startup option (not `extra_float_digits`, which PgBouncer refuses), and a statement timeout
is `SET LOCAL` in the transaction each statement runs in, which costs a `BEGIN` and a `COMMIT` around each one while it is on.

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

Each key may be left out (`at_or_above`); every comparison is plain, so under `at_or_above` a limit or cap of zero
refuses even with nothing used. `serve` prints the policy it runs with. The environment: `OPENBILLING_DATABASE_URL` or
`OPENBILLING_DATABASE_URL_FILE` (never printed; the pooled URL, which may be a PgBouncer or CloudNativePG `Pooler` in
transaction mode, PgBouncer 1.21 or later with `max_prepared_statements` above 0), `OPENBILLING_DATABASE_DIRECT_URL` or
`OPENBILLING_DATABASE_DIRECT_URL_FILE` (optional, never printed, never equal to the pooled one: the database itself, for the
migrations, the retention job's session advisory lock and `LISTEN`; left out, the first serves them and must not be a
transaction-mode pooler; [ADR 0010](../../docs/adr/0010-the-database-pool-is-configured-and-pooler-ready.md)), `OPENBILLING_LISTEN` (default `127.0.0.1:8080`, this machine
only), the token verifier's `OPENBILLING_AUTH_ISSUER` and `OPENBILLING_AUTH_AUDIENCE` (both or neither; neither:
every `/v1` call is a `401`, and `serve` says so on start; an empty value is unset) with the optional `OPENBILLING_AUTH_ISSUER_INTERNAL` (where the issuer is reached in the cluster; its discovery and keys are read there, never from the public issuer, and `iss` is still the public one), `OPENBILLING_AUTH_JWKS_URL`,
`OPENBILLING_AUTH_ROLES_CLAIM` and `OPENBILLING_AUTH_ROLE_MAP` ([`openbilling-jwt`](../../crates/openbilling-jwt/README.md)),
and the vpay adapter's `OPENBILLING_VPAY_*` (all of them, or none: without them top-ups and webhooks answer `503`).
The vpay token is either a file somebody else keeps fresh (`OPENBILLING_VPAY_TOKEN_FILE`) or minted by the service:
`OPENBILLING_VPAY_CLIENT_ID` and `OPENBILLING_VPAY_CLIENT_KEY_FILE` (a PEM file, read at each mint), with the optional
`OPENBILLING_VPAY_CLIENT_KEY_ID`, `_TOKEN_URL` (default `<base URL>/v1/oauth/token`) and `_ASSERTION_AUDIENCE` (default the
token URL): the client's identity, its key and the places it talks to, which are the environment's. How the token is
asked for and kept fresh is the configuration file's `vpay.token` (`audience` `vpay:v1`, `scope` none, `refresh_skew_secs`
30, at most 600, `retries` 2, at most 10, and `retry_backoff_ms` 200, at most 5000), and it has no variable. Both ways at
once, minting settings without a client id and key, and `vpay.token` with a token file or without vpay are refused at
start; no value is printed.

OpenTelemetry is configured by the standard `OTEL_*` variables (**off unless `OTEL_EXPORTER_OTLP_ENDPOINT` is set**; the
[crate's README](../../crates/openbilling-telemetry/README.md) lists them and what is refused). `serve` starts the
exporter first, so the start-up work is traced, reads the queue and pool gauges every 15 s, wraps each drain pass and
partition run in a span, counts the loops' errors by class, and flushes the exporter for up to 5 s when it stops.

**Colour.** The help is coloured by clap's `Styles` (headers bold, literals cyan, placeholders dimmed), and the
status lines and refusals by `anstream` and `anstyle`. Both write plain text when the stream is not a terminal,
honour `NO_COLOR`, and colour a pipe under `CLICOLOR_FORCE=1`; `tests/cli.rs` holds all three.

## Tests

`cargo test -p openbilling`: the command line (clap's own check, `serve`, usage errors, exit codes), the
configuration from a lookup (the database URL needed once and never shown, the issuer and the audience together or
not at all, vpay whole or not at all, the configuration file's comparisons and its refusals, none quoting the file),
and the built binary run as a process (`tests/cli.rs`: `--version`, `--help`, colour, usage errors, `serve` without a
database, `serve` refusing a configuration file it does not understand, and `serve` stopping with exit 0 on `SIGTERM`, which needs `OPENBILLING_TEST_DATABASE_URL` and makes its own
database), and the end-to-end suite, this package's `e2e` target ([`e2e/`](../../e2e/README.md)): `serve` against a
fresh PostgreSQL 19 database, driven through its API. It needs `OPENBILLING_TEST_DATABASE_URL` and skips without it.
