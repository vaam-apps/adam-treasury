# adam-treasury

Open-source usage billing in Rust, on PostgreSQL alone.

adam-treasury is an open alternative to hosted metering-and-credits services. It takes usage events from your
services, rates them against a price book you define, and records the result in a double-entry ledger. PostgreSQL is
the queue, the once-only record and the ledger, so a write is one insert and every step is a transaction. There is no
broker to run.

## Install

| What | Where |
|---|---|
| The service image | `ghcr.io/vaam-apps/adam-treasury`, tag `X.Y.Z` |
| The Helm chart | `oci://ghcr.io/vaam-apps/charts/adam-treasury`; see [its README](deploy/adam-treasury/README.md) |
| The Rust SDK | [`adam-treasury-sdk` on crates.io](https://crates.io/crates/adam-treasury-sdk) |

There is no `latest`: production runs fixed versions only. To build from source, you need Rust 1.98 or later and
PostgreSQL 19 or later:

```sh
cargo build --workspace
cargo test --workspace     # the database tests skip: TREASURY_TEST_DATABASE_URL is unset
```

## Use it

The service reads one YAML file. The database URL is in a file it names. A minimal run against a local PostgreSQL:

```sh
docker run --rm -d --name adam-treasury-pg -p 127.0.0.1:5432:5432 -e POSTGRES_HOST_AUTH_METHOD=trust postgres:19.0
mkdir -p /tmp/adam-treasury && printf 'postgres://postgres@127.0.0.1:5432/postgres' > /tmp/adam-treasury/database-url
cat > /tmp/adam-treasury/config.yaml <<'YAML'
database: {url_file: /tmp/adam-treasury/database-url}
currencies: [{id: 1, code: EUR, exponent: 2}, {id: 2, code: USD, exponent: 2}]
labels: [{id: 1, name: main}]
YAML
cargo run -p adam-treasury -- serve --config /tmp/adam-treasury/config.yaml
```

A top-up, usage and a refund in one command: [examples/end-to-end](examples/end-to-end/README.md).

## How it works

- [Architecture](docs/architecture/README.md): the arc42 of the service.
- [The ledger](docs/ledger.md): usage, the queue, the double-entry ledger and the `allowed` check.
- [SQL migrations](docs/migrations.md): where each rule of the ledger lives.
- [The configuration file](docs/configuration.md): what each key means.
- [Authentication](docs/auth.md): the token mode and the headers mode.
- [The API contract](docs/api/README.md) and [the API catalogue](docs/api-catalog.md).
- [Releases](docs/releases.md): versions, the signed image and the chart.
- [Roadmap](ROADMAP.md): what is not proven yet.
- More pages: [docs/README.md](docs/README.md). Each crate has its own README.

## Contributing · Security · Licence

- [CONTRIBUTING.md](CONTRIBUTING.md), and [run what CI runs](docs/run-the-checks.md).
- Report a vulnerability privately as [SECURITY.md](SECURITY.md) says, never in a public issue.
- Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
