# adam-treasury-http

The external API of adam-treasury ([ADR 0003](../../docs/architecture/09-architecture-decisions.md)). It is a
CrateStack 0.21.2 schema, [`schema/treasury.cstack`](schema/treasury.cstack). The router CrateStack generates from
it serves the API under `/v1`, over REST and JSON. Beside it, plain axum routes serve the payment provider's webhook and
the probes.

## Routes

| Route | Who | What |
|---|---|---|
| `GET /v1/accounts`, `/v1/accounts/{id}` | the owner, `operator` | The `Account` model over `ob_account`: filters, `fields`, `sort`, paging (`@@paged`: `items`, `totalCount`, `pageInfo`) |
| `GET /v1/lots`, `/v1/lots/{id}` | the owner (through the account), `operator` | The `Lot` model over `ob_lot` |
| `GET /v1/usage_outcomes`, `/v1/usage_outcomes/{id}` | the owner, `operator` | The `UsageOutcome` model over `ob_event_outcome`, with a raw event's `meter`, `quantity`, `dimensions` and `priceVersion` |
| `POST /v1/$procs/getBalance` | the owner, `operator` | Each account's drawable credit now, the owner's total, debt and net, its debt limit and whether its debt is past it (`pastLimit`, the view `ob_past_debt_limit`) (`query balanceRows`, over the ledger's read `ob_balance_of`) |
| `POST /v1/$procs/getAllowed` | the owner, `operator`, `producer` | May a member spend now: refused `debt_limit`, `balance` or `member_cap`, compared as the service's configuration file says (`Services::allowed`; a caller cannot choose it), and the numbers whatever the verdict: `balanceMicros`, `availableMicros`, `debtMicros`, `debtLimitMicros`, `pastLimit`, `memberSpentMicros`, `memberCapMicros`, `memberRemainingMicros`. A caller with a rule of its own reads them and ignores `allowed` and `refused` (`query allowedRow`, over `ob_allowed`). `currency` may be left out: the ledger chooses it (`ob_spend_account`, ADR 0017), and the answer names the `currency` checked and the `accountId` the draw starts from; with no currency and no account, `unknown_account` |
| `POST /v1/$procs/listCredits` | the owner, `operator` | Every credit on the owner's accounts in a currency (`query creditRows`, plain SQL) |
| `POST /v1/$procs/getStatement` | the owner, `operator` | A UTC month: usage per day and meter (the meter is the line's `reference`; null for pre-priced events), credits, reversals, allowances, signed, and a total per kind (`query statementLines`, plain SQL) |
| `POST /v1/$procs/getUsageSeries` | the owner, `operator` | Applied usage per UTC day between two instants (`query usageDays`, plain SQL) |
| `POST /v1/$procs/listMismatchedTopUps` | `operator` | The open mismatches of top-ups, oldest first, in keyset pages of 50 by default and 200 at most (ADR 0019, proposed; `query mismatchedTopUpRows` over the ledger's read `ob_open_mismatches`). Optional `field`, `owner`, `fromTime`, `toTime`, `after` and `limit`. Answers `{"items", "next"}`, never an idempotency key or a resolver. A bad cursor is `422`. [The runbook](../../docs/resolve-a-payment-mismatch.md) shows its use |
| `POST /v1/$procs/openAccount` | `operator` | `ob_open_account`, once by account id |
| `POST /v1/$procs/grantCredit` | `operator` | `ob_credit`, a `promotion` or an `adjustment` only; once by source and id |
| `POST /v1/$procs/recordUsage` | `producer`, `operator` | `ob_intake`, pre-priced events, once by id and day (the body is `intake.rs`'s) |
| `POST /v1/$procs/recordRawUsage` | `producer`, `operator` | `ob_intake` through `PriceBook::intake_raw`: raw events (a meter, a quantity, dimensions as `{key, value}` pairs, each key once), rated at intake by the version in force at their time |
| `POST /v1/$procs/setDebtLimit`, `setMemberCap` | `operator` | `ob_set_debt_limit`, `ob_set_member_cap`; no amount removes it |
| `…/getBudgetAllowed`, `getBudgetUsage`, `setBudget` | `producer`, `operator`, [owner reads](../../docs/ledger.md) | Budgets |
| `POST /v1/$procs/loadPriceList` | `operator` | `ob_load_price_list`: a YAML price list (ADR 0004) as a new version, or the one already loaded with that content (`replayed`) |
| `POST /v1/$procs/startTopUp` | the owner, `operator` | Checks the account exists first (`unknown_account`, nothing is asked of the provider), then asks the payment provider for a payment and its checkout, and records the top-up (owner, label, currency, amount) before answering: what the provider reports back is compared with it. A failure to record is the ledger's error and the caller retries with the same key |
| `POST /v1/$procs/reconcilePayment`, `reconcileRefund` | `operator` | Reads a payment or a refund back and books it if it succeeded; a payment that differs from its top-up is `409` `read_back_mismatch`, naming the field and no value |
| `POST /v1/$procs/resolveTopUp` | `operator` | `ob_resolve_top_up` (ANR-1474): closes a mismatched top-up once. `{"payment", "outcome"}`, `outcome` `credit_recorded` (only for a payment the provider reads back as `succeeded`, else `409`; the RECORDED terms are credited through `ob_credit`; refused with `no_recorded_terms`, `422`, for a mismatch no top-up was recorded for) or `dismiss`; answers the outcome, the mismatched field, the credit's account and transaction and `replayed`. The same outcome again is a replay, the other is `409` `resolution_conflict`, a top-up that is not mismatched `409` `top_up_not_mismatched`, an unknown payment `422`. The token's `sub` is kept on the top-up and nowhere else |
| `POST /webhooks/payments` | the provider, by its signature | Verifies, reads back, books (`ob_credit` or `ob_reverse`) |
| `GET /healthz`, `GET /readyz` | anyone | The process answers; the database answers |

A procedure takes `{"args": {…}}`. Amounts are `BigInt` micro-units, decimal strings in JSON, beside their currency
code. Times are RFC 3339.

**Status codes.** `200` (a model read, a procedure), `400` (a body CrateStack cannot decode; a write with no
`Idempotency-Key`), `401` (no bearer token, or one the verifier refuses: with `WWW-Authenticate: Bearer`), `403` (a
procedure's policy), `404` (a model row the caller may not see, or that does not exist: the same answer), `405` (a
write to a model), `409` (a ledger or provider conflict; an idempotency key still in flight), `422` (a ledger or
provider refusal, a validator, a key reused with another body), `503` (the database or the provider unavailable, or
no provider configured), `500` (a fault; the message is fixed). A ledger refusal's message starts with the rule's
name (`unknown_account: …`) and names the events it refused. The webhook answers `200` with the outcome (`mismatch` for a payment that differs from its top-up: the refusal is final, so the provider is not asked to retry), `401` for a
signature that does not verify, `400` for a body that is not an event, and the class's status otherwise, so the
provider retries.

## API catalogue

This crate does not serve the catalogue. `GET` and `HEAD /.well-known/api-catalog` (RFC 9727) come from
`cratestack::catalog` (`cratestack-catalog`, the `catalog` feature of the `cratestack` dependency). The `adam-treasury`
binary builds it from the `catalog:` block of its file and merges it beside `router`, outside the bearer check
([ADR 0015](../../docs/architecture/09-architecture-decisions.md)). The shape is in
[the reference](../../docs/api-catalog.md). `tests/catalog.rs` mounts it beside `router` to prove the route needs no
credential while `/v1` answers `401`.

## Currencies and labels by name

The database holds a currency and an account label as a number (ADR 0013). The API speaks ISO 4217 codes and label names,
as it always did, and nothing in a request or an answer changes. The deployer's configuration file maps them
(`Services::config`).

The procedures map in their own bodies. `getBalance`, `getAllowed`, `listCredits`, `getStatement` and `getUsageSeries` turn
the request's code into its number before their SQL runs. A code the file does not list finds nothing, as before.
`getBalance` and `listCredits` turn each row's label number into its name.

The models `Account` and `UsageOutcome` read the views `ob_account_api` and `ob_usage_outcome_api`, which show a number as
text. `named.rs` is a layer around the models' routes. A `GET`'s `currency` and `label` query parameters (equality
filters) become their numbers. The `currency` and `label` fields of the JSON answer become names, wherever they sit.

There is no `configure` procedure: the configuration is not an API call. A `POST /v1/$procs/configure` is a `404`.

## Authentication

`auth::BearerAuth<V: TokenVerifier>` is CrateStack's `AuthProvider`: no bearer token, or one `V` refuses, is a `401`
before anything runs (a `503` when `V` cannot decide now). A `Principal` is the token's `sub` (an owner) and `roles`.
The service's verifier is [`adam-treasury-jwt`](../adam-treasury-jwt/README.md)'s `JwtVerifier`, a JWT against one
issuer's keys, when you configure an issuer and an audience. Without them it is `auth::RefuseAll`, which refuses every
token, so every `/v1` call is a `401`. `auth::StaticTokens` is a fixed table for tests only.

### The headers mode

`router_trusting_headers(services, pool, names, operators)` serves the same surface with no token (ADR 0016, ADR 0018).
`headers::HeaderAuth` gives every request the role `producer`. It adds `operator` only when the subject header names a
subject in `headers::OperatorSubjects`, which is empty by default; then `auth().sub` is that subject. For any other
request `auth().sub` is the owner header, so the caller reads only that owner. A malformed header is `400`. `headers::HeaderNames` holds the owner and subject header names, `x-account-id` and
`x-edge-sub` by default. They are lower case, two different names, and never one the service reads for something else. A layer
outside the generated router binds the person, by the table `headers::PERSON_FIELDS`:

| Procedures | What the headers do |
|---|---|
| `getBalance`, `listCredits`, `getStatement`, `getUsageSeries`, `startTopUp` | `owner` from the owner header |
| `getAllowed` | `owner` and `member` from the two headers |
| `recordUsage`, `recordRawUsage` | each event's `owner` and `member` from the two headers |
| `resolveTopUp` | the subject header is required: `401` without it |
| `listMismatchedTopUps` | nothing: an operator's call, and the filters are in the arguments |
| `openAccount`, `grantCredit`, `setDebtLimit`, `setMemberCap`, `loadPriceList`, `reconcilePayment`, `reconcileRefund` | nothing: the arguments name the owner |

A field the arguments leave out comes from its header. A field they give must equal the header when the header is sent,
or the call is `403`. A field named nowhere is `400`, and the message names the field and the header. The models answer every row. Serve this mode only
behind a NetworkPolicy or mTLS.

## The ledger's tables are not CrateStack's

The models are `@@map`ped onto tables `adam-treasury-pg`'s migrations create. Nothing runs `cratestack migrate` on this
schema or keeps a snapshot of it. Every model is read-only: `@@internal` removes its write routes, and no policy allows
a write. `prepare(pool)` creates CrateStack's own idempotency table, `cratestack_idempotency`, which is CrateStack's
bookkeeping. `garbage_collect_idempotency(pool)` deletes the records past `IDEMPOTENCY_TTL` (CrateStack never does;
`serve` runs it hourly).

## API

`router(services, pool, auth)` builds the whole surface in the token mode. `router_trusting_headers(services, pool,
names)` builds it in the headers mode. `Services { ledger, provider, allowed, config }` holds a
`LedgerStore` (`PgLedger` in the service), an optional `PaymentProvider`, and the configuration file's policy and
currencies. `getAllowed` passes the `AllowedPolicy` to `ob_allowed`. `MUTATIONS` and `READS` name the procedures, held equal
to the schema by a test. `generated::cratestack_schema` is what CrateStack generates.

## Telemetry

`router` wraps the whole surface in one layer. It opens an `http.server.request` span per request, except for `/healthz`
and `/readyz`, which are metrics only. It also records the request duration by method, route, procedure and status
class. The route and the procedure use fixed names (`/v1/$procs/{name}`, `recordUsage`, never a path with an id).
CrateStack's own procedure and list spans are children of the request span. `getAllowed` counts its verdict by the check
that decided. Every error the API answers has a count by class. Nothing a caller sent is a label or an attribute. The
list is in [`adam-treasury-telemetry`](../adam-treasury-telemetry/README.md).

## The contract

CrateStack 0.21.2 produces no OpenAPI document. The contract is CrateStack's: `schema/treasury.contracts.lock`
(`cratestack contract lock`) and [`docs/api/ops.json`](../../docs/api/ops.json) (`cratestack contract ops --json`:
every operation, its rules, the roles they name and whether it needs a caller). CI's `API contract` job checks the
schema, the lock and that `ops.json` is current, and refuses an operation a caller with no principal could reach.

```sh
export CRATESTACK_REQUIRE_VERSION=0.21.2     # npm install --global @cratestack/cli@0.21.2
cratestack check --schema crates/adam-treasury-http/schema/treasury.cstack
cratestack contract check --schema crates/adam-treasury-http/schema/treasury.cstack \
  --lock crates/adam-treasury-http/schema/treasury.contracts.lock
cratestack contract ops --schema crates/adam-treasury-http/schema/treasury.cstack --json > docs/api/ops.json
```

A change to the contract that breaks a locked one fails `contract check`; `contract lock` records a new generation.

## Tests

| Test | Needs |
|---|---|
| Unit tests in `src/` (bearer parsing, the default verifier, error classes, the header names, a person header, filling and checking the person fields) | nothing |
| `tests/headers.rs`: the headers mode: the table names every procedure; no token is asked for; the owner and the member come from the headers, a header that differs is `403`, a person named nowhere `400`, a malformed header `400` that echoes nothing; an operator's procedure reads no header; `resolveTopUp` needs the subject header (`401`); the token mode refuses the same calls with no token | nothing |
| `tests/api.rs`: the procedure lists are the schema's; health, and readiness following the database; nothing served without an accepted token, on every model and read; every write needs a key; another owner and a producer refused by the policies; the webhook verifies, reads back (a "succeeded" event for a pending payment books nothing, and what the read-back means for the top-up is the ledger's to say) and answers `503` when the ledger is down | nothing: a ledger that is down and a pool to nowhere |
| `tests/catalog.rs`: the catalogue as the service mounts it: its document, `Content-Type` with the profile, `Link`, `HEAD`, `304`, `405`, and that no credential is needed while `/v1` answers `401` (the block's rules are tested in `cratestack-catalog`) | nothing |
| `tests/otel.rs`: one scripted flow (open, credit, intake, a refused batch, the drain, `getAllowed` twice, a bad token, partitions) exported to a collector in the process: the spans of the routes, procedures and database calls, the metrics by value, a log, and a scan of every byte received for the tokens, owner, account, member, event and credit ids, idempotency keys and amounts the flow sent | `TREASURY_TEST_DATABASE_URL` as below |
| `tests/flow.rs`: an operator lists the open mismatches; open, credit (replayed by the key and by the ledger), a payment credit refused, usage refused to an owner, intake and a refused batch naming its event, the drain, then balance, `allowed`, credits, the statement and the usage series as the owner and the operator; the models owner-scoped, filtered and sorted; a top-up through the vpay stand-in, its webhook crediting once, reconciliation, a pending and a succeeded refund; the operator's settings (a debt limit and a member cap, refused to a producer and for an unknown owner), `getAllowed` under the deployer's policy (each check alone, a lenient policy, the numbers the same, a mode in the request ignored), a price list loaded and replayed and a malformed one refused, raw usage refused before the version, a dimension given twice refused, a raw event rated half to even and its outcome carrying its rating; `getAllowed` with no currency choosing the currency with money and naming it and the account, with a currency given naming its account, with no account refused `unknown_account`, and raw usage with no currency charged there; the headers mode on a real ledger | `TREASURY_TEST_DATABASE_URL` (skips without it; fails under `TREASURY_TEST_REQUIRE_DB=1`) |
