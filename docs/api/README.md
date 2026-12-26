# The API contract

The external API is a CrateStack schema,
[`crates/adam-treasury-http/schema/treasury.cstack`](../../crates/adam-treasury-http/schema/treasury.cstack)
([ADR 0003](../architecture/09-architecture-decisions.md)). CrateStack 0.21.2 generates no OpenAPI document; this
repository checks in what it offers instead:

| File | What | Made by |
|---|---|---|
| [`ops.json`](ops.json) | Every operation: its route, kind, `@allow` and `@deny` rules, the roles they name, whether it needs a caller, and its contract digest | `cratestack contract ops --schema … --json` |
| [`treasury.contracts.lock`](../../crates/adam-treasury-http/schema/treasury.contracts.lock) | The locked contract generations; a change that breaks one fails `cratestack contract check` | `cratestack contract lock` |

CI's `API contract` job runs `cratestack check`, `cratestack contract check`, regenerates `ops.json` and fails on a
difference, and fails on any operation a caller with no principal could reach. The routes, status codes and
authentication are in [`crates/adam-treasury-http/README.md`](../../crates/adam-treasury-http/README.md).

**`getAllowed` reports, the deployer judges.** Its answer carries the numbers the verdict was made from, whatever the
verdict. They are `balanceMicros` (drawable credit less debt), `availableMicros`, `debtMicros` and `debtLimitMicros`. They are also `pastLimit` (debt above the limit), `memberSpentMicros` (the member's applied usage this UTC month), `memberCapMicros` and `memberRemainingMicros`. `allowed` and `refused` are the verdict of the comparisons the deployment's configuration file
chooses (`allowed:`; `at_or_above` for every check by default), never the caller's. A caller with a rule of its own, an external policy engine for example, reads the numbers and ignores the verdict. This is the owner's decision of 2026-11-27 ([ADR 0001](../architecture/09-architecture-decisions.md), amended, F1 to F4).

**The ledger chooses a currency a caller leaves out.** `getAllowed` and `recordRawUsage` may leave `currency` out. The
ledger then takes the first currency, in the configuration's order, where the owner has money to spend. Else it takes
the first currency where the owner has an account. `getAllowed` answers for it and names it (`currency`) and the account
the draw starts from (`accountId`); raw usage is charged there. A model with no price in that currency is refused,
never charged zero ([ADR 0017](../architecture/09-architecture-decisions.md)).

**A budget has one owner and several members.** `setBudget`, `getBudgetAllowed` and `getBudgetUsage` are for a producer
or an operator ([ADR 0020](../architecture/09-architecture-decisions.md), proposed). The two reads are also for the
budget's owner. An owner may not set one with a token of its own: a budget's id belongs to the service that checks the
consent. In the headers mode every caller is a producer, so `setBudget` also needs a subject in `auth.budget_subjects`. A usage event names its budget in `budget`, and a raw one must then name its currency. [The
ledger](../ledger.md) explains the rules.

**An operator lists the open payment mismatches.** `listMismatchedTopUps` is read-only and for the role `operator`
([ADR 0019](../architecture/09-architecture-decisions.md), proposed). It lists the top-ups whose state is `mismatched`,
oldest first. It pages by keyset: the answer's `next` is the `after` of the following page, and a page holds at most 200
items. It filters by kind, owner and creation time. Its items never hold an idempotency key or the name of whoever
resolved a top-up. [The runbook](../resolve-a-payment-mismatch.md) shows its use.

**Two ways to authenticate.** By default every call carries a bearer token. In the headers mode
([ADR 0016](../architecture/09-architecture-decisions.md)) no token is read. The owner and the subject come from two
request headers. `ops.json` lists the token mode's rules. The headers mode applies them to the roles it gives: every caller is a producer.
Only a subject in `auth.operator_subjects` is an operator ([ADR 0018](../architecture/09-architecture-decisions.md), accepted 2026-12-12).

Typed clients come from the same schema. **Rust:** [`adam-treasury-sdk`](../../crates/adam-treasury-sdk/README.md),
which generates its client from a copy of the schema with `include_client_schema!`. A release publishes it to crates.io
([ADR 0008](../architecture/09-architecture-decisions.md); not yet published). **Other languages:**
`cratestack generate-typescript` and `generate-dart` on the same schema; this repository generates none.
