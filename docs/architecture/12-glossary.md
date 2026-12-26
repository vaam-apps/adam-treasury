# 12. Glossary

| Term | Definition |
|---|---|
| Owner | The external subject that pays, such as the `sub` an identity provider gives. It holds accounts |
| Account | One currency and one label of an owner, such as `main` or `promo` |
| Label | The name of an account kind. The list of labels in the configuration file is the draw order |
| Lot | A part of an account's credit, of one kind: `allowance`, `promotion`, `adjustment` or `payment` |
| Credit source | Where credit comes from: a payment, a promotion or an adjustment. Each is once-only by its id |
| Reversal | A refund or a chargeback of a payment, never more than the payment |
| Debt | What a debit finds no credit for. Usage is booked as debt past the debt limit |
| Debt limit | The debt per owner and currency past which `getAllowed` refuses new calls; none by default |
| Member cap | The most a member of an owner may use in a month |
| Budget | What several members spend on together and one owner pays for, up to a cap a UTC month (ADR 0020) |
| Budget reference | What proves the owner agreed to a budget, such as a digest. The ledger compares it and never reads it |
| Micro-unit | 10^-6 of a currency's major unit. Every amount is an integer number of them |
| Pre-priced event | A usage event that carries its amount |
| Raw event | A usage event that carries a meter, a quantity and its dimensions, rated at intake |
| Price book | A list of versions. Each version takes effect at one instant and never changes |
| Meter | What a raw event counts, such as `tokens.input` |
| Dimension | A key and a value a meter is priced by, such as `model` |
| Intake | Taking a usage event once by its id, and rating a raw one |
| Intake window | How far back an event may be dated: seven days and five minutes by default |
| Drain | The loop that decides each queued event once: `applied`, or `refused` with a reason |
| Top-up | A payment an owner starts through the service, recorded before the provider answers |
| Read-back | Reading a payment or a refund from the provider, instead of trusting a webhook's content |
| Mismatched top-up | A payment that differs from its recorded top-up in a field. It is never credited; an operator resolves it |
| `allowed` | The check of whether a member may spend now: `debt_limit`, `balance` and `member_cap` |
| Operator, producer | The two roles of the API. An operator manages accounts, prices and credit; a producer records usage |
