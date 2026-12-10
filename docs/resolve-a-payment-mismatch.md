# Resolve a payment mismatch

To close a mismatched top-up, list it with `listMismatchedTopUps`, check the payment at the provider, and call
`resolveTopUp` with `credit_recorded` or `dismiss`. Each choice is final.

A mismatch is a payment whose read-back from the provider differs from the top-up recorded for it. It is also a
succeeded payment that no top-up was recorded for, under `payments.unrecorded: refuse`. The service credits nothing and
keeps the top-up in the state `mismatched`. Nothing the provider reports later changes that.

## Before you start

- You need the role `operator`. In the token mode, the issuer's token must carry a role that `auth.role_map` maps to
  `operator`. In the headers mode, the subject header must name a subject listed in `auth.operator_subjects`. See
  [authentication](auth.md).
- The token needs a `sub` (the headers mode needs the subject header). The ledger keeps it as `resolved_by`, in the
  top-up table only. Without it the call is `401` or `400`.
- You need access to the payment provider's records for the payment. You need no access to the database: the service
  lists the mismatches ([ADR 0019](architecture/09-architecture-decisions.md), proposed).
- The service must have a payment provider configured. `credit_recorded` reads the payment back before it credits.

## Find the mismatch

1. The alert `TreasuryPaymentMismatchesWarning` (1 to 9) or `TreasuryPaymentMismatchesCritical` (10 or more) fires.
   Both read the counter `treasury.payments.mismatches` over one hour. See [the alerts](../deploy/alerts/README.md), which also shows [how they route to a pager](../deploy/alerts/README.md#routing-and-paging).
2. Open the dashboard panels `Payment mismatches (1 h)` and `Payment mismatches by field`. The `field` label is
   `owner`, `label`, `currency`, `amount` or `unrecorded`. See [the dashboards](../deploy/dashboards/README.md).
3. List the open mismatches with `listMismatchedTopUps`, as an `operator`. Replace the host and token with yours.

   ```sh
   curl -sS -X POST "$TREASURY_URL/v1/\$procs/listMismatchedTopUps" \
     -H "Authorization: Bearer $OPERATOR_TOKEN" -H "Content-Type: application/json" \
     -d '{"args": {}}'
   ```

   The answer is `{"items": [...], "next": ...}`, the oldest mismatch first. Each item holds `payment`, `owner`,
   `currency`, `label`, `amountMicros`, `field`, `recorded`, `createdAt` and `lastReadAt`. `currency` and `label` are
   the code and the name the [configuration file](configuration.md) gives. For a mismatch of a recorded top-up, the item
   holds the terms the service recorded, not what the provider reported. For an `unrecorded` one, `recorded` is false
   and the item holds the values read back. The answer never holds the idempotency key or who resolved a top-up.

   Narrow the list with these optional arguments:

   | Argument | Effect |
   |---|---|
   | `field` | Only this kind: `owner`, `label`, `currency`, `amount` or `unrecorded` |
   | `owner` | Only this owner's top-ups |
   | `fromTime`, `toTime` | Only top-ups created at or after `fromTime` and before `toTime` |
   | `limit` | The most items a page holds, 1 to 200. The default is 50 |
   | `after` | The `next` of the page before |

   A full page has a `next`. Send it as `after`, with the same filters, to read the following page. The last page has
   `next` null. A top-up resolved between two pages never makes the walk skip or repeat another one. A resolved top-up
   is no longer open, so it is not listed.

   If you cannot call the API, this query reads the same rows. Use it as a fallback only: it needs read access to the
   database, and it shows the currency and the label as numbers.

   ```sql
   SELECT payment_id, owner, currency, label, amount, mismatch_field,
          idem_key IS NULL AS unrecorded, created_at, last_read_at
   FROM ob_top_up
   WHERE state = 'mismatched'
   ORDER BY created_at, payment_id;
   ```

## Check the payment at the provider

Look the payment up by its `payment_id` in the provider's records. Check these four facts:

1. **Status.** The provider reports the payment as succeeded. The service enforces this for `credit_recorded` only.
2. **Amount paid.** The money the payer paid equals the recorded `amount`. Both choices ignore what the provider reports.
   `credit_recorded` credits the recorded amount, so a payer who paid less is credited too much.
3. **Owner and label.** The payment's `owner` and `label` metadata name the owner and label in the row.
4. **Currency.** The payment's currency is the recorded one.

The service reads status, amount, currency, and the `owner` and `label` metadata through `GET /v1/payment_intents/{id}`
of the provider. Where to see the same facts in the provider's own dashboard is *unverified*: no run against the real
provider has happened (see the [roadmap](../ROADMAP.md)).

## Choose the outcome

| Choose | When | What it writes |
|---|---|---|
| `credit_recorded` | The payment succeeded, the money received matches the recorded amount, and the recorded owner, label and currency are right | One credit of the recorded terms through `ob_credit`, once by the payment id. It repays the owner's debt first. The state becomes `resolved_credited` |
| `dismiss` | The payment did not succeed, the payer changed the terms and paid something else, or you cannot confirm it | No credit. The state becomes `resolved_dismissed` |

Two rules the service enforces:

- A mismatch with the field `unrecorded` has no recorded terms. You can only dismiss it. `credit_recorded` is
  `422` `no_recorded_terms`.
- `credit_recorded` for a payment the provider does not report as succeeded is `409`.

For an `unrecorded` payment that you confirmed, `grantCredit` with the source `adjustment` books a separate credit.
That choice is yours.

## Resolve it

Send the call as an `operator`. Replace the host and token with yours.

```sh
curl -sS -X POST "$TREASURY_URL/v1/\$procs/resolveTopUp" \
  -H "Authorization: Bearer $OPERATOR_TOKEN" -H "Content-Type: application/json" \
  -d '{"payment": "<payment_id>", "outcome": "credit_recorded"}'
```

Set `outcome` to `dismiss` to close it with no credit. The answer holds `outcome`, `field`, `accountId`, `transaction`
and `replayed`. `accountId` and `transaction` are null for a dismissal.

| Answer | Meaning |
|---|---|
| `200`, `replayed: false` | This call took the decision |
| `200`, `replayed: true` | Someone took the same decision before. Nothing changed. A credit returns its first transaction |
| `409` `resolution_conflict` | Someone took the other decision |
| `409` `top_up_not_mismatched` | The top-up is pending, credited, canceled or expired. Nothing to resolve |
| `409` (provider status) | `credit_recorded` and the provider does not report the payment as succeeded |
| `422` `no_recorded_terms` | `credit_recorded` on an `unrecorded` mismatch |
| `422` | No top-up for that payment id |
| `401` or `403` | The caller is not an `operator` (in the headers mode: its subject is not in `auth.operator_subjects`), or it sent no subject header |

```mermaid
sequenceDiagram
    actor Op as Operator
    participant S as adam-treasury (resolveTopUp)
    participant P as Payment provider (read_payment)
    participant L as Ledger (ob_resolve_top_up)
    Op->>S: POST resolveTopUp {payment, outcome}
    alt caller lacks the operator role, or no subject
        S-->>Op: 401 or 403, nothing written
    else outcome is credit_recorded
        S->>P: read the payment back
        alt provider does not report succeeded
            S-->>Op: 409, only dismiss is allowed
        else succeeded
            S->>L: resolve(payment, credit_recorded, subject)
        end
    else outcome is dismiss
        S->>L: resolve(payment, dismiss, subject)
    end
    alt no such payment
        L-->>S: unknown payment (422)
    else not mismatched
        L-->>S: top_up_not_mismatched (409)
    else resolved the other way already
        L-->>S: resolution_conflict (409)
    else credit_recorded on unrecorded
        L-->>S: no_recorded_terms (422)
    else decision taken
        L-->>S: outcome, field, credit, replayed
        S-->>Op: 200
    end
```

## Confirm it

1. List the mismatches again. The payment is gone from the list. To see its state, `resolved_at` and `resolved_by`, read
   the row:

   ```sql
   SELECT state, mismatch_field, resolved_at, resolved_by FROM ob_top_up WHERE payment_id = '<payment_id>';
   ```

2. Check the counter `treasury.topups.resolved`, with the labels `outcome` (`credit_recorded` or `dismiss`) and `result`
   (`resolved` or `replayed`). The panel `Resolved top-ups by outcome` shows it, below the payment mismatch panels.
   No alert reads it. The log line is "an operator resolved a mismatched
   top-up", with the field and the outcome, and no payment id.
3. For a credit, read the owner's credits with `listCredits`, or the balance with `getBalance`. They show the credit
   from the payment.

`treasury.payments.mismatches` does not go down. The alert clears when the mismatch leaves its one-hour window.

A webhook or a reconciliation that arrives after you resolve changes nothing. After `credit_recorded` it answers
`credited` as a replay. After `dismiss` it answers `mismatch` and does not count it again.

## The life of a top-up

```mermaid
stateDiagram-v2
    [*] --> pending: startTopUp records the terms
    [*] --> mismatched: succeeded payment with no record (unrecorded, under refuse)
    pending --> credited: provider succeeded and terms agree
    pending --> canceled: provider canceled
    pending --> mismatched: owner, label, currency or amount differs
    pending --> expired: older than stop_after and still pending
    expired --> credited: late webhook or reconcilePayment
    expired --> canceled: late webhook or reconcilePayment
    expired --> mismatched: late read differs
    mismatched --> pending: unrecorded, and startTopUp then records the same terms
    mismatched --> resolved_credited: operator credit_recorded, with a recorded key and a succeeded payment
    mismatched --> resolved_dismissed: operator dismiss
    credited --> [*]
    canceled --> [*]
    resolved_credited --> [*]
    resolved_dismissed --> [*]
```

Every other move is refused by the table's guard with the code `OB901`. A resolved top-up is never changed again.

## Related

- [The configuration keys](configuration.md): `payments.unrecorded`, `reconcile` and `auth.role_map`.
- [How authentication works](auth.md) · [The API routes](../crates/adam-treasury-http/README.md)
- [The alerts](../deploy/alerts/README.md) · [The dashboards](../deploy/dashboards/README.md)
