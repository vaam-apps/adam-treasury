# 1. Introduction and goals

adam-treasury is open-source usage billing in Rust, on PostgreSQL alone. It takes usage events from your services,
rates them against a price book you define, and records the result in a double-entry ledger. PostgreSQL is the queue,
the once-only record and the ledger, so there is no broker to run.

## Quality goals

| Goal | What it means | Where it is held |
|---|---|---|
| Once-only | Every write is once-only, by a caller-given id. A replay gets the same answer | [Rules](../rules.md), rule 2; the store's conformance suites |
| Exact money | Money is integer micro-units, never a float. Time is UTC | Rule 3; `adam-treasury-core`'s `Amount` |
| One piece of infrastructure | PostgreSQL is the only infrastructure: no broker, no cache in the write path | Rule 1; ADR 0001 |
| Fast answers | Every API call answers in under a second, at the 99th percentile on the server | ADR 0009; the alert rules in [deploy/alerts](../../deploy/alerts/README.md) |
| Fail closed | No valid token, no call; a payment that differs from its top-up is never credited | [Authentication](../auth.md); ADR 0003 |

## Stakeholders

| Who | What they need |
|---|---|
| A producer service | To record usage once, and to ask whether an owner may spend |
| An operator | To open accounts, load price lists, grant credit and resolve a mismatched top-up |
| An owner | To read balances, credits, statements and usage, and to top up |
| A deployer | One YAML file, a signed image and a chart, with telemetry, dashboards and alert rules |
