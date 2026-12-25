# adam-treasury

The adam-treasury service. A binary only composes the crates (agent guide, rule 4); it uses `anyhow` for its
errors and clap for its command line.

```sh
cargo run -p adam-treasury -- --help
cargo run -p adam-treasury -- serve --config /etc/adam-treasury/config.yaml
```

| Command | What |
|---|---|
| `serve` | Connects to PostgreSQL 19 or later, applies the migrations, prepares partitions and CrateStack's idempotency table, then serves the API and the payment provider's webhook ([`adam-treasury-http`](../../crates/adam-treasury-http/README.md)) and runs the drain (on `LISTEN/NOTIFY`, polling every 5 s), the partition job (hourly: it makes partitions ahead, then drops the expired ones, see below) the idempotency clean-up (hourly: it deletes CrateStack's `Idempotency-Key` records past their 24 hours, which its request path never does), with a payment provider the top-up reconciler (see `reconcile` below) and, with `price_book`, the price book file's watch (see below) until Ctrl-C (`SIGINT`) or `SIGTERM`, the signal Kubernetes stops a pod with; then it stops accepting connections and finishes the requests in flight |
| `--help`, `-h`; `--version`, `-V` | Answer and exit 0 |

No command, or an unknown one, is a usage error: exit 2. A refusal of `serve` (a missing or bad configuration file, a database that
does not answer) is exit 1, printed as `error: …`.

**Configuration** is one YAML file, and nothing else. No setting is read from the environment (ADR 0014; the owner's
decision of 2026-11-30). `serve --config <FILE>` names the file. So does the variable `TREASURY_CONFIG`, which holds only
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
  budget_cap: at_or_above   # refuse when a budget's usage this month >= its cap, together or per member; above; never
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
price_book:                 # optional: load the price book from a file; left out, only loadPriceList loads it
  file: /etc/adam-treasury/price-book/price-book.yaml   # required here; the YAML loadPriceList takes, at most 1 MiB
  every: 30s                # how often the file is read; 5s to 1h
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

What each key means: [How the configuration file works](../../docs/configuration.md).

## The price book file

With `price_book`, `serve` loads the price book from `file` at start, then each time its content changes. It reads
the file every `every` and loads it through the same call as `loadPriceList`, which still works. A list a rule refuses
is not tried again until the file changes; the version in force stays. A missing or unreadable file and a database
that does not answer get another try at the next read. `treasury.price_book.loads` counts each outcome (`loaded`,
`replayed`, `refused`, `unreadable`, `failed`). The steps are in
[Load the price book from a mounted file](../../docs/load-the-price-book-from-a-file.md).

## The API catalogue

`catalog` is optional ([ADR 0015](../../docs/architecture/09-architecture-decisions.md)). It sets what
`GET /.well-known/api-catalog` lists: `baseUrl` (the public origin), `apis` (each with `anchor`, `title`, `serviceDesc`,
`serviceDoc`, `status` and `serviceMeta`), `catalogs` and `maxAgeSecs`. Without it the service lists `/v1` at
`http://<listen>` (`localhost` for `0.0.0.0` or `::`), with `status` `/readyz` and this repository's API contract as the
`serviceDoc`. A rule that fails stops `serve` and names the key, never the value. The whole shape is in
[the reference](../../docs/api-catalog.md).

## Tests

`cargo test -p adam-treasury` runs four groups.

- The command line: clap's own check, `serve`, usage errors and exit codes.
- The configuration, from a YAML text and a fake file reader. It covers the database URL as a file, needed once and never shown. It covers the currencies and labels, with each fault naming a number. It covers the issuer and the audience, together or not at all, the headers mode and its refusals, and vpay, whole or not at all. It covers the comparisons and ranges with their refusals, and `price_book`. No message quotes the file.
- The price book file's watch (`src/price_book.rs`), against a fake price book. The same content twice loads once,
  and a change loads again. A refused list counts once and waits for the file to change. A failing store gets the
  content again at the next tick. A missing, too large or non-UTF-8 file is unreadable.
- The built binary run as a process (`tests/cli.rs`). It covers `--version`, `--help`, colour, usage errors and `serve` without a file. It shows the old variables are not read. It covers `serve` refusing a file it does not understand and stopping with exit 0 on `SIGTERM`. The last needs `TREASURY_TEST_DATABASE_URL` and makes its own database.

The end-to-end suite is this package's `e2e` target ([`e2e/`](../../e2e/README.md)): `serve` against a fresh PostgreSQL 19
database, driven through its API. It needs `TREASURY_TEST_DATABASE_URL` and skips without it.