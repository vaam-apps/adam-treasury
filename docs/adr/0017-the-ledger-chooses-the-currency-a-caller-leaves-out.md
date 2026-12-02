# 0017. The ledger chooses the currency a caller leaves out

Status: **Accepted** (2026-12-02), the owner's decision of that day. Written as Proposed and accepted by the owner the
same day, before the build. Amends ADR 0002, points 12 and 14.

**Decision:** `getAllowed` and raw usage may leave the currency out. The ledger then chooses it from the owner's
accounts by one rule, answers for that currency, and charges the usage there. With a currency given, nothing changes.

The owner decided that the billing service chooses the currency, and not its callers. A caller asks only whether an owner
may spend. The ledger checks the owner's accounts and charges the account it chose.

## Context

An owner can hold accounts in several currencies (ADR 0002). It tops up in the currency of its payment, and that currency
can differ from one owner to the next. Until now every `getAllowed` and every usage event named a currency, so a caller
had to know which currency each owner holds money in. The ledger already knows: it holds the accounts.

## Decision

1. **The rule.** The owner's currencies are the currencies of its accounts. The ledger picks:
   1. the first currency, in the order of the file's `currencies` list, where the owner has money to spend. That is, its
      drawable credit there is greater than its debt;
   2. else the first currency, in that order, in which the owner has an account. Usage there becomes debt, as all usage
      does when no credit is left (ADR 0001, amended 2026-11-27).

   The rule is SQL (`ob_spend_account`, migration `20261202000001_spend_currency.sql`), as every ledger rule is.
2. **The draw inside the currency is unchanged** (ADR 0002, point 12): accounts by label rank, lots by kind rank.
3. **`getAllowed` names its choice.** The answer has two new fields: `currency`, the currency checked, and `accountId`,
   the account the draw would start from. That is the first account, by label rank, that holds drawable credit, or
   else the first by label rank. `accountId` is null when the owner has no account in a currency given. With no
   currency given and no account at all, the call is refused `unknown_account`.
4. **Raw usage with no currency** (`recordRawUsage`) takes the currency when it is taken in, by the same rule at that
   moment, and keeps it. The drain charges it there by the same draw, so the check and the charge agree. A copy of an
   event already taken in keeps the first copy's currency, so a replay stays a replay when the balances have moved.
5. **The chosen currency needs a price.** Intake refuses a meter with no price in that currency, as it refuses any event
   with no price. The refusal is `unpriced_meter`, or `unpriced_dimension` when the meter has other prices in that
   currency. Nothing is charged, and never zero. The price book holds a price per currency, and no price is set for the operator.
6. **An owner with no account** cannot have its raw usage with no currency taken in: the batch is refused
   `unknown_account`, naming its events (SQLSTATE `OB112`).
7. **Pre-priced usage keeps its currency.** `recordUsage` carries an amount, and an amount means nothing without its
   currency. Every other read and write keeps its currency too.
8. **A deployer orders the currencies** by the order of the file's `currencies` list. That order was already kept; it
   now has a meaning. It travels to the SQL as `currency_order` in the configuration argument.

## Options

| Option | Why not |
|---|---|
| The caller keeps choosing the currency | The owner's decision: the ledger holds the accounts, so it chooses |
| Choose the currency with the most money | Amounts in two currencies cannot be compared without a rate, and the ledger never converts |
| Draw across currencies in one event | One event in two currencies would need a rate. An event is charged in one currency |
| Choose a currency that has a price for the meter | It would hide a missing price behind another currency. A missing price is the operator's to fix |
| Allow no currency on pre-priced usage too | An amount means nothing without its currency |

## Consequences

- A caller with one question, "may this owner spend?", needs no knowledge of currencies.
- The answer can change between the check and the charge if the balances change in between: the rule is the same,
  applied at each moment. In practice this happens only when money is added or used up between the two calls.
- The order of the `currencies` list now matters. Reordering it changes the choice for an owner who holds money in
  two currencies.
- A model must have a price in every currency an owner may hold money in, or that owner's usage is refused.

## Confirmation

The price book's conformance cases (`openbilling-testkit`, `price_cases.rs`) cover one currency, money in one of two
currencies, both empty, and debt in one currency. They cover a model with no price in the chosen currency and an owner
with no account. They cover a replay after the balances moved, and a currency given. `crates/openbilling-http/tests/flow.rs` shows
`getAllowed` naming the currency and the account, with and without a currency. The end-to-end scenario
`e2e/headers_mode.rs` asks without a currency. The SQL tests list the new functions, and `sqlstate.rs` maps `OB112`.
