# 0014. Every setting is a key of one YAML file

Status: **Accepted** (2026-11-30), the owner's decision of that day.

**Decision:** the service reads one YAML file, `serve --config <FILE>` (or the variable `OPENBILLING_CONFIG`, which
holds only the path), and nothing else from the environment.

> "And both should not use env for variables but .yaml instead."

## Decision

1. **Every `OPENBILLING_*` and `OTEL_*` setting becomes a key.** The database, the address, the token verifier, vpay,
   telemetry, the currencies and labels (ADR 0013) and the policy sit in the same file. The file is checked whole at
   start; an unknown key or value stops `serve`, naming the line and never the value.
2. **A secret is a path**: `database.url_file`, `database.direct_url_file`, `vpay.token_file`, `vpay.client.key_file`,
   `vpay.webhook_secrets_file`, `telemetry.headers_file`. The chart mounts each from a Secret.
3. **A clean break.** The old variables are not read, and a deployment that still sets them fails with "no
   configuration file". The repository is before 1.0 and has no compatibility rule: `feat!`.
4. **The chart renders the file** from its values into the ConfigMap it already had, and sets no variable.
5. **Every configured currency may be paid**, with its exponent; `OPENBILLING_VPAY_CURRENCIES` is gone.

## Options

| Option | Why not |
|---|---|
| Read the old variables for one release, with a warning | No compatibility rule; the file would not be the whole truth |
| Keep secrets and endpoints in the environment | The owner's decision |
| Secrets as values in the file | A file in a ConfigMap would hold them |

## Consequences

- One place to review a deployment, and one thing to mount.
- Amends ADR 0007 (the `OTEL_*` variables become `telemetry:`) and ADR 0010 (the two URLs become files).
- A deployment moves its variables into the chart's values at the upgrade.

## Confirmation

`bin/openbilling/src/config.rs` tests the file and its refusals. `tests/cli.rs` runs the binary and shows an old variable is not read. The chart's `check.sh` hands each rendered file to the binary and holds that no pod has a variable.
