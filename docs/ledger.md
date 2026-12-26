# How the ledger works

The ledger books usage against credit. It is a double-entry ledger in PostgreSQL, and every rule of it is SQL. It sits
in the store, [`adam-treasury-pg`](../crates/adam-treasury-pg/README.md), behind the `LedgerStore` port of
[`adam-treasury-core`](../crates/adam-treasury-core/README.md) (see the [building blocks](architecture/05-building-block-view.md)).

## Owners, accounts and credit

- An **owner** is the external subject that pays, for example the `sub` an identity provider gives.
- An owner holds several **accounts**. Each account has exactly one currency and one label, such as `main` or `promo`.
- Credit comes from one of three **sources**: a payment, a promotion or an adjustment. Each is once-only by its id.
- Only a payment can be refunded or charged back, and never by more than it was.

A usage event names the owner and the currency. The debit draws that owner's accounts in that currency in a configured
order of labels. Within each account it draws the lots in a configured order of lot kinds. What finds no credit is the
owner's debt. When a caller leaves the currency out, the ledger chooses it from the owner's accounts by one rule.

## From usage to a posting

```mermaid
sequenceDiagram
  participant P as Producer
  participant API as adam-treasury-http
  participant PG as PostgreSQL (adam-treasury-pg)
  participant W as Drain (adam-treasury serve)
  P->>API: recordUsage or recordRawUsage
  API->>PG: ob_intake: once by event id and day
  Note over PG: a raw event is rated at intake by the price book version in force
  PG-->>API: accepted, or the same answer for a replay
  PG-->>W: NOTIFY after commit (no data)
  W->>PG: ob_drain: claim each event id, lock balances, decide
  Note over PG: applied (a debit posting) or refused
```

1. **Intake** takes an event once by its id. A replay of the same payload gets the same answer.
2. A **raw event** carries a meter, a quantity and its dimensions instead of an amount. Intake rates it by the price
   book version in force at its occurrence time. An unpriced meter or dimension is refused at intake.
3. The usage **queue** is a table partitioned by occurrence day. Intake notifies the drain after it commits.
4. The **drain** decides each event once: `applied`, or `refused` with a reason. Usage is booked as debt past the
   debt limit; the limit refuses new calls instead.

## Money and time

Money is an integer number of **micro-units** (10^-6 of the currency's major unit), never a float. One usage event is
often worth less than one minor unit, so the minor unit is too coarse. An `Amount` is an `i64`, PostgreSQL's
`bigint`. It carries no currency: each account has one, and nothing converts between them. Time is UTC.

## May an owner spend?

`getAllowed` answers whether a member may spend now. It refuses on `debt_limit`, `balance` or `member_cap`, compared
as the service's configuration file says, and it reports the numbers whatever the verdict.

## Who pays for what several members share?

A **budget** lets one owner pay for what several members spend on one thing, such as a shared project
([ADR 0020](architecture/09-architecture-decisions.md), proposed). A producer sets it with `setBudget`: the owner, a cap
a UTC month for everybody together, an optional cap for each member, and a revision. The highest revision wins. The
service that sets it checks the owner's consent and gives its proof as `reference`, which the ledger only compares.

- A usage event that names a budget is debited from its owner like any other, and counts against the budget.
- `getBudgetAllowed` checks the budget first, then the owner's own debt limit, balance and member cap.
- `getBudgetUsage` answers what each member spent in a month.
- **Refill:** a payment, a higher cap in a higher revision, or a new month allows again.
- **Hand over:** a higher revision with another owner. The new owner starts at zero; the old one keeps what was spent.
- **End:** a cap of zero refuses always.

```mermaid
sequenceDiagram
    participant P as Producer
    participant L as Ledger
    P->>L: getBudgetAllowed(budget, owner, revision, reference, member)
    alt the ledger does not know this revision
        L-->>P: refused budget_unset
        P->>P: check the owner's consent
        P->>L: setBudget(revision, caps, reference)
        P->>L: getBudgetAllowed again
    end
    L-->>P: allowed, or refused budget_cap, budget_member_cap, balance
    P->>L: recordRawUsage(owner, member, budget)
```

```mermaid
stateDiagram-v2
    [*] --> Open: setBudget, revision 1
    Open --> AtCap: usage this month reaches the cap
    AtCap --> Open: a higher cap, or a new month
    Open --> Open: a higher revision, or another owner
    Open --> Ended: a higher revision with a cap of 0
    AtCap --> Ended: a higher revision with a cap of 0
    Ended --> Open: a higher revision with a cap
    Open --> Open: a lower revision (409 budget_revision, nothing changes)
```

The rules: `ob_set_budget`, `ob_budget_allowed` and `ob_budget_usage` in
[`20261226000001_budgets.sql`](../crates/adam-treasury-pg/migrations/20261226000001_budgets.sql).

A cap refuses new calls; it does not undo usage. Three things pass it:

- Calls already running when it is reached, and usage taken in but not yet booked. Watch the queue's age.
- Usage that is refused, such as a meter with no price in the budget's currency. It costs nothing and counts for nothing.
- `allowed.budget_cap: never`, which only reports. `serve` warns at start.

After a hand over, usage that occurred for the old owner's calls is still debited from the old owner.

## Limits and gotchas

- A currency and an account label are numbers in the database. The configuration file names them, and only ever adds
  entries.
- A day's usage partition is dropped after the intake window plus a configurable margin, 90 days by default.
- Never edit an applied migration: a rule changes in a new one.

## Related

- [The migrations, one row each](migrations.md) · [The configuration keys](configuration.md)
- [Architecture decisions](architecture/09-architecture-decisions.md): ADR 0001, 0002, 0004, 0013, 0017 and 0020.
