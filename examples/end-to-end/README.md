# End-to-end example

A top-up, a promotion, usage and a refund, run for real against the service. One command starts everything, runs the
flow, checks every balance and cleans up.

```sh
sh examples/end-to-end/run.sh
```

The run takes a few seconds once the binaries exist. It exits with 0 when every check passed, 1 when a check failed
and 2 when it could not start.

## What starts

| Part | What it is |
|---|---|
| PostgreSQL 19 | The one database. The service refuses an older server |
| `openbilling serve` | The service, read from `config.yaml`: its currencies (EUR and USD), its label (`main`), its lot order, its token verifier and its payment provider. Nothing else is configured |
| The identity stand-in | The test issuer the repository's tests use. It serves its keys and, on request, signs a token for an operator, a producer or an owner |
| The payment stand-in | The vpay stand-in the repository's tests use. The service reaches it over HTTP as it reaches vpay |
| The control API | A few routes on the stand-ins' process that play the payer and the provider: pay, change an amount, refund. It also sends the signed webhooks |

The stand-ins are the test doubles in `crates/openbilling-jwt` (feature `test-issuer`) and `crates/openbilling-vpay`
(feature `stand-in`). The example adds no fake of its own. Its Rust code, `src/main.rs`, only starts them on fixed
ports and adds the control API.

## What you need

- `curl` and `jq`.
- Either Docker with the compose plugin, or no Docker and a toolchain:
  - Rust, to build the service and the stand-ins;
  - PostgreSQL 19 on this machine, or the URL of a server you can create a database on.

`run.sh` picks containers when a Docker daemon answers, and processes on your machine when none does. Force one with
`--compose` or `--local`.

### With containers

```sh
sh examples/end-to-end/run.sh --compose
```

`compose.yaml` builds the service's image and the stand-ins' image from this repository. The first build compiles Rust
twice and takes minutes. The service shares the stand-ins' network, so it reaches them at `127.0.0.1`: it refuses plain
`http` to any other address, as a real deployment does. `run.sh` takes everything down with `docker compose down -v`
at the end. Pass `--keep` to leave it running, then run that command yourself.

### Without containers

```sh
sh examples/end-to-end/run.sh --local
```

`run.sh` builds both binaries with `cargo build` and starts a throwaway PostgreSQL 19 in a temporary directory. It
then starts the processes. At the end it stops and removes all of it. These variables change that:

| Variable | Effect |
|---|---|
| `EXAMPLE_DATABASE_URL` | Use this server, for example `postgres://postgres@127.0.0.1:5432/postgres`. The script creates a database and drops it at the end |
| `PG_BIN` | The `bin` directory of a PostgreSQL 19, when `pg_config` does not name it. When you are root, the script starts it as the `postgres` user |
| `OPENBILLING_BIN`, `STAND_INS_BIN` | Paths of binaries you built, to skip `cargo build` |

The script always uses these ports: 8080 for the API, 9100 for the identity stand-in, 9200 for the payment stand-in and 9300 for the
control API. Stop whatever uses them first.

## What each step proves

The script is `curl` and `jq` calls. Each step prints the request (who calls which procedure), the short answer, and
one `ok` line per check. Money is in micro-units: 1 EUR is 1 000 000.

| Step | What it shows |
|---|---|
| 1 | An operator's token opens an account for owner `alice`: currency EUR, label `main` |
| 2 | `startTopUp` asks the provider for a payment of 20.00 EUR and returns the checkout |
| 3 | `reconcilePayment` before the payer pays reads the payment back and books nothing |
| 4 | The payer pays. The provider sends a webhook signed as vpay signs it. The service reads the payment back from the provider and credits 20.00 EUR once. The stand-in lists the service's calls: it asked for the payment twice |
| 5 | `reconcilePayment` twice, and the same webhook again, are all replays of that one credit. The balance stays 20.00 EUR |
| 6 | A second top-up of 5.00 EUR whose amount the payer changed at the provider. The read-back differs from what the service recorded, so the webhook is a `mismatch`, `reconcilePayment` is a `409` that names the field, and nothing is credited |
| 7 | The operator grants a promotion of 5.00 EUR. The balance is 25.00 EUR in two lots |
| 8 | A producer records 8.00 EUR of usage. The lot order of `config.yaml` draws the promotion first (all 5.00 EUR) and then the payment (3.00 EUR of 20.00). `getAllowed` and the balance show 17.00 EUR. Sending the same events again is a replay and costs nothing |
| 9 | The provider refunds 2.00 EUR. The webhook books a reversal, `reconcileRefund` repeats it as a replay, and the payment's lot gives back 2.00 EUR: 15.00 EUR |
| 10 | A refund of 19.00 EUR would take the refunds to 21.00 EUR of a 20.00 EUR payment. The ledger refuses it: a `409` named `reversal_cap`. The balance stays 15.00 EUR |
| 11 | The month's statement adds up: payments 20.00, promotions 5.00, usage -8.00 and refunds -2.00 make the 15.00 EUR balance |

## Read the output

```text
== 8. The metering service records 8.00 EUR of usage ...
  -> producer calls recordUsage {"events":[...]}
  <- 200 {"accepted":2,"replayed":0,...}
  ok   both events were taken in (2,0)
       lot payment: 17 left of 20 EUR
       lot promotion: 0 left of 5 EUR
  ok   the promotion went first: nothing of it is left (0)
```

- `->` is what a caller sends and `<-` is the status and the start of the answer.
- `ok` is a check that passed. The value in brackets is what the run saw.
- `FAIL` stops the run, and the script prints the last lines of each process's log. The exit status is 1.
- A `lot` line is read from `GET /v1/lots`.

## Limits of the stand-ins

- **The payer's checkout page does not exist.** The checkout URL ends in `.invalid`. The control API's `POST /pay`
  stands in for the payer.
- **The stand-in accepts a fixed bearer token** (`token_file`), not vpay's OAuth client assertion. The adapter's token
  minting has its own tests against the stand-in. This example does not exercise it.
- **Only EUR is payable at the stand-in.** The file lists USD too, to show the ledger holds several currencies, but the
  stand-in refuses any other currency than EUR, as its tests need.
- **One payment method, `test_rail`, and no fees, no disputes and no expiry.** Real vpay has a lifecycle the stand-in
  does not copy. `e2e/payments.rs` tests the service's own reconciler.
- **The keys are public.** The issuer signs with keys from an RFC and from the test code. Never point a real
  deployment at these stand-ins.

## In CI

The `example` job of `ci.yml` builds the service and runs `run.sh --local` against the job's PostgreSQL 19, then runs
`run.sh --compose`. A change that breaks the flow, the configuration file or either image fails it.
