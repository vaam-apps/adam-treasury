# Run what CI runs

The commands of CI (`.github/workflows/ci.yml`), and a database for the tests.

What CI runs (`.github/workflows/ci.yml`). The `changes` job runs first and decides which of these a pull
request needs (`tools/ci-changes.sh`: the areas `rust`, `contract`, `docs`, `chart`, `dashboards`, `image`). It
fails open: no usable base, or a change to `Cargo.toml`, `Cargo.lock`, the toolchain, `clippy.toml`, `deny.toml`
or `.github/`, runs everything. A docs-only change runs the docs check alone.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked        # CI sets TREASURY_TEST_DATABASE_URL and TREASURY_TEST_REQUIRE_DB=1
cargo test -p adam-treasury --test e2e   # the end-to-end suite alone (e2e/README.md; a database as below)
cargo deny check                       # deny.toml: advisories, licences, bans, sources
cargo +1.98 check --workspace --all-targets --locked   # MSRV: rust-version of Cargo.toml (CrateStack 0.21.2's)
CRATESTACK_REQUIRE_VERSION=0.21.2 cratestack check --schema crates/adam-treasury-http/schema/treasury.cstack
CRATESTACK_REQUIRE_VERSION=0.21.2 cratestack contract check --schema crates/adam-treasury-http/schema/treasury.cstack --lock crates/adam-treasury-http/schema/treasury.contracts.lock
docker build -f docker/adam-treasury/Dockerfile --target smoke .   # pull requests: the image builds, --version and --help run
bash tools/image-scan.sh IMAGE.tar|REF                            # Trivy 0.70.0 on a built image: a fixable HIGH or CRITICAL finding fails (pull requests and release.yml)
sh examples/end-to-end/run.sh                                   # the end-to-end example: containers if Docker answers, else processes (README there)
sh deploy/adam-treasury/tests/check.sh                            # the chart (helm v4.3.2 and kubeconform v0.8.0 on PATH)
actionlint                                                      # not in CI; run it on any workflow change
sh tools/dashboards/generate.sh && git diff --exit-code -- deploy tools/dashboards/tests   # the dashboards' and alerts' drift check
sh tools/bench/usage.sh --smoke        # the usage benchmark, small (job `bench-smoke`; needs `cargo build -p adam-treasury -p adam-treasury-bench --locked`, TREASURY_BIN and BENCH_BIN for the debug build, and a database); no speed threshold
BENCH_POOLER=session sh tools/bench/usage.sh --smoke   # the same, through PgBouncer in session pool mode (also in `bench-smoke`; needs `pgbouncer` on PATH)
sh tools/observability/routing-check.sh # the shipped Alertmanager routing example against a real Alertmanager and two local receivers (job `routing`; fetches Alertmanager once)
sh tools/observability/run.sh          # the real Collector, Prometheus and Grafana against `serve` (a database as below; fetches ~700 MB once); OBS_LEG=otlp for Prometheus's native OTLP receiver
```

A database for the tests (PostgreSQL 19; the store refuses an older one). Its user must be allowed to create
databases: each test makes its own.

```sh
docker run --rm -d --name adam-treasury-pg -p 127.0.0.1:5432:5432 -e POSTGRES_HOST_AUTH_METHOD=trust postgres:19.0
export TREASURY_TEST_DATABASE_URL=postgres://postgres@127.0.0.1:5432/postgres
```

## Commits and releases

Conventional Commits: `<type>[(scope)][!]: <description>`. They are the release notes. release-please turns `feat`,
`fix` and the other types into the changelog and the next version (ADR 0005). A commit's type and description are
what a reader of the release sees.

### Releases

Never edit a version line, tag by hand or push `latest`. Merging release-please's pull request tags `vX.Y.Z`;
`release.yml` refuses a tag whose `Cargo.toml` or `Chart.yaml` version differs. A change to the image or the chart runs
`sh deploy/adam-treasury/tests/check.sh` and, where a daemon exists, the smoke build. Pin a new base image or chart
dependency by version and digest. Read the digest from its registry and mark it *verified* with the date.

## The vpay sandbox run

The workflow `vpay-sandbox.yml` runs three payment conformance cases against a real vpay sandbox. It starts only by hand
and has never run. Without every required setting it fails at its first step and names what is missing.

The owner supplies these as repository variables and secrets. Use exactly these names. No value belongs in the repository.

| Name | Kind | What it is |
|---|---|---|
| `VPAY_SANDBOX_URL` | Variable | The base URL of the vpay sandbox |
| `VPAY_SANDBOX_PAYMENT_METHOD_TYPE` | Variable | A payment method type the sandbox accepts |
| `VPAY_SANDBOX_CLIENT_ID` | Secret | The client the adapter mints its token as |
| `VPAY_SANDBOX_CLIENT_KEY` | Secret | The PEM text of that client's RSA private key |
| `VPAY_SANDBOX_WEBHOOK_SECRET` | Secret | The secret that signs the sandbox's webhooks |
| `VPAY_SANDBOX_CURRENCY` | Variable, optional | `CODE:EXPONENT`, default `EUR:2` |
| `VPAY_SANDBOX_KEY_ID`, `VPAY_SANDBOX_TOKEN_URL`, `VPAY_SANDBOX_ASSERTION_AUDIENCE` | Variables, optional | Set only if the sandbox needs them |

Check a set of values without a build: `sh tools/vpay-sandbox.sh check`. Run the same three cases against the in-process
stand-in, with no setting: `sh tools/vpay-sandbox.sh local`. Every CI run does that last one too. A green run proves
the script and its wiring, not vpay.
