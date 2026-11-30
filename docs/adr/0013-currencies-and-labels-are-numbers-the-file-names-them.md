# 0013. Currencies and labels are numbers; the deployer's file names them

Status: **Accepted** (2026-11-30), the owner's decisions of that day. Amends ADR 0002, point 3.

**Decision:** a currency and an account label are integers (1 to 32767) in every row. The deployer's file maps each to
its ISO 4217 code and exponent, or its name, and holds the draw order. The service never writes the mapping to the
database, and `configure` is gone. The API still speaks codes and names. The owner: *"A currency is a number in the db.
[…] No seeding tho. […] No configure needed."*

## Decision

1. **The file lists them** (`currencies`, `labels`, `lots`). A label's number is not its rank, so a reorder never
   changes what a number means.
2. **The mapping is at the edge.** A name the file does not list is sent as 0, which no row has, and the SQL refuses it
   with the same rules. The SDK's types do not change.
3. **Rule 12 holds**: a function that needs a name or the draw order takes `p_config jsonb`.
4. **The exponent (0 to 6)** is used by the payment adapter; ledger amounts are micro-units whatever the currency.
5. **Numbers are permanent.** At start the service refuses a number, code or name twice, and a database holding a
   number the file no longer lists.
6. **The price book and the payload hash keep the ISO code**, so earlier hashes match.
7. **A forward migration converts rows through the file's numbers.** A code with no number stops it, naming it. An empty
   database needs no mapping.

## Options

| Option | Why not |
|---|---|
| Seed `ob_currency` and `ob_label` from the file | The owner: no seeding |
| The mapping in a session setting | A transaction-mode pooler hands it to another client |

## Consequences

- **A number given another meaning in the file is not caught**; a dropped one is. Review it as a data change. A stored
  fingerprint would catch it: a write the owner did not ask for.
- `Rule::IncompleteConfig`, `InvalidConfig` and `Client::configure` are removed: a break.
- A replica of the previous release fails after the migration: upgrade with one replica.

## Confirmation

`crates/openbilling-pg/tests/numbering.rs`.
