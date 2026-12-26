# How the configuration file works

The service reads one YAML file. The example and the commands are in [the binary's README](../bin/adam-treasury/README.md); this page explains the keys.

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

`retention.margin` is how long a day's usage partition outlives the intake window before `serve` detaches and drops it.
The owner decided it on 2026-11-28 (ADR 0001, amended, G1 to G5): "drop after W plus a margin, default 90 days,
configurable". You write it as digits and a `d`. Anything else, `0d`, `3651d`, `90` or `1.5d` included, stops `serve` at
start (no leading zero: `serve` refuses `010d`). `timeout` is the `lock_timeout` and `statement_timeout` of the job's
connection, because a detach waits for every transaction on the table. A run that times out ends in a log line and runs
again at the next hour. The job has no interval of its own. It runs in the background with the job that makes partitions
ahead, at once and then hourly. So the service never waits for it to listen. Two instances take turns through an
advisory lock. The job logs how many partitions it dropped, never their names, and counts them in
`treasury.partitions.dropped`. A failure of the job is a log line by class and a count in `treasury.errors`
(`source=retention`); it does not stop the service.

**The pool and a pooler** ([ADR 0010](architecture/09-architecture-decisions.md)). Each `database` key left out is what the service always did. That is 10 connections, none kept idle, a 5 s wait, 10 minutes idle, 30 minutes of life and no statement timeout. A bad value stops `serve` at start, naming the key and never the value. A
`minConnections` above `maxConnections` (10 when left out) is refused.

`database.url_file` may hold a PgBouncer URL in transaction mode. That needs PgBouncer 1.21 or later with
`max_prepared_statements` above 0, which sqlx's named prepared statements need. Then `database.direct_url_file` names the
database itself. The migrations, the retention job's session advisory lock and the drain's `LISTEN` use it, through a pool
of at most four connections. Everything else uses the pooled URL. Without it, one URL carries everything, as before, and
`serve` says so at start.

The store sends no startup option, not even `extra_float_digits`, which PgBouncer refuses. A statement timeout is `SET LOCAL`
in the transaction each statement runs in. While it is on, that costs a `BEGIN` and a `COMMIT` around each statement.

`payments.unrecorded` decides what happens to a succeeded payment with no recorded top-up (ADR 0003, amended
2026-11-28). Such a payment started before adam-treasury recorded top-ups, or adam-treasury never asked for it.
**`refuse` is the default** (fail closed). It credits nothing. It keeps the payment as a `mismatched` top-up of the
field `unrecorded`, with the values read back, so an operator can list it. `treasury.payments.mismatches` counts it once
with `field=unrecorded`, however often the service reads it again. The service refuses read values it could not store,
such as an id outside its alphabet, and counts them on every read. `credit` books the payment from what the provider
reports, as before, for a deployment with top-ups in flight from an earlier version. A payment with no owner reference
is not ours either way.

**Upgrading a deployment that has top-ups in flight:** top-ups started before this version have no record. Set
`payments.unrecorded: credit` for the upgrade, keep it until every earlier top-up has finished. That takes at most
`reconcile.stop_after` (7 days by default) plus the time a payer takes to pay. Then set `refuse`. An
operator closes a mismatched top-up with `resolveTopUp`, as [the runbook](resolve-a-payment-mismatch.md) says.

`reconcile` is the timer that finds a paid top-up whose webhook never came (ADR 0003, amended 2026-11-28). It runs only
with a payment provider configured, first after one `every`. Each pass reads back at most `batch` pending top-ups that
are at least `pending_after` old and less than `stop_after` old. It skips those read in the last `read_again_after`.
Several instances share the work (a claim takes each top-up for one of them), and a webhook racing a pass books once. A
top-up that reaches `stop_after` gets one last read. If the provider reports it paid, the pass credits it; canceled or
different, the pass closes it. Only one still pending at the provider becomes `expired`, and the pass does not read it
again. `treasury.topups.expired` counts it, and so does `treasury.topups.reconciled`, as the outcome `expired`. A
webhook or the operator's `reconcilePayment` still settles it. A last read that fails in any way (the provider
unavailable or failing, a ledger error) leaves the top-up pending. The next try comes after `read_again_after`. Only the
provider's explicit "no such payment" expires it unread. The backstop at `stop_after + last_read_for` expires a top-up
only after at least one attempted last read (`last_read_at >= created_at + stop_after`). A claim takes the last reads
before it, so a paid top-up never expires unread because a read failed. `last_read_for` must be at least
`read_again_after`. A pass reads at most twice `batch` payments, the last reads first; the due ones least recently read
first. Stopping the service cancels a running pass. Every value has the default shown; a value outside its range, or a
`stop_after` not longer than `pending_after`, stops `serve` at start. It logs counts only (credited, differed, failed).
It counts the outcomes in `treasury.topups.reconciled`: `credited`, `replayed`, `pending`, `expired`, `not_ours`,
`canceled`, `mismatch` and `error`. `replayed` is for one found credited already, and `expired` for a last read that
found it still pending. A pass that panicked also counts `error`, and the next pass runs. A failed pass is a log line by
class and a count in `treasury.errors` (`source=reconcile`). The service never credits a payment that differs from its
top-up in any field, and the payment stays refused. The webhook acknowledges it and `reconcilePayment` answers `409`.
`treasury.payments.mismatches` counts it, and a warning in the log names the field. An operator resolves it with
`resolveTopUp` (credit the recorded terms, or dismiss). An operator can only dismiss a mismatch with no recorded top-up.

`price_book` loads the price book from a file ([the how-to](load-the-price-book-from-a-file.md)). It is optional.
Without it, only `loadPriceList` loads the price book, as before. With it, you must set `file`, and `every`
is `5s` to `1h`, 30 seconds by default. `serve` reads the file at start and then at each `every`. It loads the content
when it differs from the content it last tried. The load is `loadPriceList`'s own, so the API call keeps working, and
the database loads each content once across restarts and replicas. A list a rule refuses, such as a back-dated one, is not
tried again until the file changes. A file that is missing, over 1 MiB or not UTF-8 is read again at the next tick.
So is a list the database could not take because it did not answer. The service keeps serving in each case.
`treasury.price_book.loads` counts the outcomes. The log names the version, the time it takes effect, the class and
the rule, and never a price.

Each `allowed` key may be left out (`at_or_above`). Every comparison is plain, so under `at_or_above` a limit or cap of
zero refuses even with nothing used. `serve` prints the policy it runs with.

The token verifier is [`adam-treasury-jwt`](../crates/adam-treasury-jwt/README.md)'s. `auth.issuer` and `auth.audience` come
both or neither, and an empty value is unset. The other `auth` keys need both.

`auth.mode: headers` ([ADR 0016](architecture/09-architecture-decisions.md)) verifies no token. Every caller
that reaches `/v1` is a trusted service, so run it only behind a NetworkPolicy or mTLS; `serve` warns at start. The
person a call is for comes from two headers, `auth.owner_header` (default `x-account-id`) and `auth.subject_header`
(default `x-edge-sub`):

```yaml
auth:
  mode: headers
  owner_header: x-account-id
  subject_header: x-edge-sub
  operator_subjects: [ops-alice]
```

`auth.operator_subjects` (ADR 0018, accepted 2026-12-12) lists the subjects that get the role `operator`. Every other caller is a
producer for the owner its owner header names. The default is an empty list, so no caller is an operator and every
operator procedure answers `403`. An entry is 1 to 255 visible ASCII characters, and the key is for the headers mode
only. [Authentication](auth.md) says how to move to it.

`auth.budget_subjects` (ADR 0020, proposed) lists the subjects that may call `setBudget` in the headers mode, by the same rules. The
default is an empty list, so only an operator sets a budget.

A number in the file is a number, not text. The service refuses a number written as a quoted string, for example
`maxConnections: "20"`: it names the line and column and starts nothing. Write `20`. This follows the YAML parser,
serde-saphyr 3, which does not turn a quoted string into a number.

The headers mode takes no issuer key, and the token mode no header key. The service refuses a file that mixes them. It
also refuses a name that is not a lower-case header name, one the service reads (`authorization`, `idempotency-key`, …),
and the same name twice.

`database.url_file` may hold a PgBouncer or CloudNativePG `Pooler` URL in transaction mode, when `database.direct_url_file`
names the database itself ([ADR 0010](architecture/09-architecture-decisions.md)).

The vpay adapter is `vpay`. Set all of `base_url`, a token, `webhook_secrets_file` and `payment_method_types`, or none of
it.

The token is a file somebody else keeps fresh (`token_file`), or the service mints it (`client`). A client has an `id` and a
`key_file`, and may have a `key_id`, a `token_url` and an `assertion_audience`. The key `token` says how a minted token is
asked for and kept fresh.

`serve` refuses these at start and prints no value. They are both ways at once, a `client` with half its pair, a `token` with a token file, and any `vpay` key without a `base_url`.

OpenTelemetry is the file's `telemetry`. It is **off unless an endpoint is set**. The
[crate's README](../crates/adam-treasury-telemetry/README.md) lists the keys and what is refused.

`serve` starts the exporter first, so the start-up work is traced. It reads the queue and pool gauges every 15 s. It wraps each drain pass and partition run in a span and counts the loops' errors by class. It flushes the exporter for up to 5 s when it stops.

**Colour.** The help is coloured by clap's `Styles` (headers bold, literals cyan, placeholders dimmed), and the
status lines and refusals by `anstream` and `anstyle`. Both write plain text when the stream is not a terminal,
honour `NO_COLOR`, and colour a pipe under `CLICOLOR_FORCE=1`; `tests/cli.rs` holds all three.
