# adam-treasury-testkit

The conformance suite of the storage port, [`LedgerStore`](../adam-treasury-core/README.md). An implementation runs every
case from one of its test files with one line:

```rust
adam_treasury_testkit::ledger_conformance!(support::fresh_ledger);
```

`fresh_ledger` is an `async fn() -> Option<S>`. It returns a fresh, empty store per case, made with `fixtures::config()`:
EUR and USD, labels `promo` then `main`, numbered 2 and 1. It returns `None` to skip the case, for a store that needs a
database it was not given. The case that needs a configuration of its own runs with
`adam_treasury_testkit::ledger_config_conformance!(support::fresh_ledger_with);`, a factory `async fn(LedgerConfig) ->
Option<S>`. Each case is a `#[tokio::test]` on the multi-threaded runtime, so the consumer needs `tokio` as a
dev-dependency with `macros` and `rt-multi-thread`. The cases drive the store only through the port, with the store's own
clock, and assume the default window (seven days, five minutes).

## The cases

| Case | Holds |
|---|---|
| `the_same_batch_twice_debits_once` | A replay changes nothing, before and after the drain; a mixed batch debits only the new id; a repeat in a batch counts once |
| `a_bad_event_refuses_the_whole_batch_and_writes_nothing` | A negative amount or an unknown currency refuses the batch, names the event, and writes nothing |
| `concurrent_intake_and_drains_sum_exactly` | 20 overlapping intakes at once, then 4 drains at once: every id applied once, the sums exact |
| `concurrent_drains_with_scarce_credit_split_credit_and_debt_exactly` | 8 drains at once past the credit: the lot ends at 0 and the debt is exactly the rest |
| `concurrent_drains_over_many_owners_neither_deadlock_nor_lose_money` | Overlapping ids over three owners, drained in small batches while payments arrive: no deadlock, nothing lost |
| `a_payment_credits_once` | Retries one after another and at once book once; another amount or account is a conflict |
| `a_payment_id_credits_once_by_either_route` | By account id or by owner, currency and label, one payment id credits once; ids are once-only within a source |
| `sources_reversals_and_debt_repayment` | A promotion opens a promotion lot; refunds, replays, an unknown payment; a chargeback after spend leaves debt; the next payment repays it |
| `reversals_are_capped_at_the_payment` | Refunds and chargebacks together never pass the payment; a refused one leaves nothing; a partial refund after spend is debt |
| `concurrent_reversals_never_pass_the_cap` | Eight refunds of 300 at once against 1 000: exactly three pass |
| `a_credit_replay_must_match_its_terms` | A replay must match the expiry, the amount and the payment reversed; refunds and chargebacks have ids of their own |
| `the_debit_draws_in_the_configured_order` | Allowance, promotions by soonest expiry, payments oldest first, then debt; across accounts, the label order first |
| `the_draw_order_is_configuration` | Run by `ledger_config_conformance!`, with a factory that takes the configuration (ADR 0013: the deployer's file is how a store is made, no call sets it): a store made with another label order, another lot order and numbers that are not the positions (`main` 40, `promo` 9; EUR 7, USD 3) draws in them, answers with the names, and refuses a currency or a label the file does not list |
| `allowed_refuses_at_zero_or_below` | Zero and below are refused, above is allowed; an unknown owner reads zero; an expired lot is not spendable |
| `the_member_cap_is_per_owner_currency_member_and_month` | The cap counts a member's applied usage in a UTC month, per currency; it can be removed |
| `an_event_outside_the_window_refuses_the_batch_naming_it` | Too old and too far ahead refuse the batch naming only that event; just inside both edges is accepted |
| `sums_that_overflow_are_refused_and_a_debt_never_overflows` | An owner's sum past the largest amount refuses the batch naming its events; a debit that would overflow the debt is `overflow` |
| `a_repeat_counts_once_and_a_differing_payload_is_refused` | A differing copy in a batch, or a stored id with another payload, refuses the batch naming it |
| `the_same_id_on_another_day_is_refused_as_id_reused` | The first received wins, in one drain or a later one |
| `an_owner_without_an_account_in_the_currency_is_refused` | `unknown_account`, and nothing moves |
| `a_debit_past_the_debt_limit_is_booked_as_debt_and_flags_the_owner` | "Always book as debt": every debit applied, the debt past the limit; `allowed` answers `debt_limit` at or past it under the default policy, `balance` under it; credit repays and lifts it; none means unlimited |
| `allowed_compares_as_the_policy_says` | Each check (debt limit, balance, member cap) under `at_or_above`, `above` and `never` at its boundaries: a bound of zero with nothing used, used equal to the bound, one over; the checks in their order; the numbers the same whatever the policy (the owner's decision of 2026-11-27, ADR 0001, amended, F1 to F3) |
| `the_allowance_is_granted_once_per_account_and_month` | Once per account and month; another month is not spendable now; it repays debt first |
| `adjustments_add_and_take_credit` | Positive opens a lot; negative takes from its account's lots in order, the rest is debt; both once-only |
| `accounts_are_once_only_and_one_per_owner_currency_and_label` | Replay, conflicts, unknown currency and label, a credit to no account |
| `daily_usage_sums_applied_debits_per_utc_day` | Per UTC day of occurrence; a refused event (`id_reused`) not counted |
| `invalid_amounts_are_refused` | Wrong signs per source and kind, more than 1 000 events |

## The price book's cases

A store that implements [`PriceBook`](../adam-treasury-core/README.md) also runs
`adam_treasury_testkit::price_book_conformance!(support::fresh_ledger);`
([ADR 0004](../../docs/architecture/09-architecture-decisions.md)). The meters and prices are fictional: an example AI
service with `tokens.input`, `tokens.output` and `tokens.cached` per model, and `compute.seconds`. Versions take effect
a minute or two after the store's clock, and the events rated occur between them, inside the default skew of five
minutes.

| Case | Holds |
|---|---|
| `the_same_event_rated_twice_gives_the_same_amount_and_version` | Rated twice, before and after its drain: one amount and one version; taken in, debited once, its outcome names the version |
| `a_new_version_rates_only_later_events` | An event before the new version keeps the old price; one at its instant and after has the new; the versions list in order |
| `an_unpriced_meter_or_dimension_is_refused` | An unknown meter, an unpriced currency, no version yet, an unpriced value, a missing or extra key: refused naming the event, by `rate` too; nothing written |
| `rounding_is_half_to_even_once_per_event` | Exact halves to the even neighbour, the rest to the nearest; two half micro-units are two zeros, not one |
| `a_huge_quantity_is_exact_or_refused` | `i64::MAX` tokens rated exactly; past the largest amount refused, alone or as a sum; zero costs nothing |
| `a_malformed_price_list_names_its_error` | A syntax error and an unknown key at the parser's line; each SQL check at its line and key; nothing loaded |
| `loading_the_same_list_twice_is_a_no_op` | The same content, however written, is one version; another price or time is another |
| `a_version_is_never_back_dated` | Not before now, not at or before an event already rated, not at another version's instant |
| `the_payload_of_a_raw_event_is_its_meter_quantity_and_dimensions` | Another quantity, meter or dimension, or a priced event with the same id and day, is a conflict; priced and raw events in one ledger |
| `a_raw_event_with_no_currency_is_charged_where_the_owner_has_money` | ADR 0017: with money in USD only, the USD account pays at the USD price; one currency with nothing in it, its debt; two empty currencies, the first listed, as debt; a copy of an event keeps its first currency after the balances move; a new one goes to the first currency listed once it has money; `rate` with no currency rates as the intake charges |
| `a_currency_in_debt_is_passed_over_for_one_with_money` | Debt in EUR and money in USD: USD pays; once USD is in debt too, the first currency listed is charged |
| `a_chosen_currency_with_no_price_is_refused_never_charged_zero` | A model with no price in the chosen currency is refused naming the event, nothing taken in; the same event with its currency given is charged there; an owner with no account is `unknown_account` |

`fixtures` holds the helpers the cases share, and `price_cases` the price book's (`example_list`, `raw`); a store's
own tests may use them too.

## The budgets' cases

`budget_conformance!(factory)` runs the cases of `BudgetLedger` (ADR 0020, proposed) on a store that is also a
`PriceBook`. Each case in `src/budgets.rs` says what it holds: the caps, revisions, hand-over, months, currencies and
replays.

## The partition retention suite

`retention` is the conformance suite of `PartitionRetention` (ADR 0001, point 10, amended 2026-11-28):
`retention_conformance!(factory)`, where `factory` is an `async fn() -> Option<F>` making a fresh `RetentionFixture`: the
store under test and a way to plant a record in its queue as an intake long ago would have left it (intake refuses an
event older than the window, so no port can age one), and to list the days that have a partition. Cases count days
before the store's clock; a margin of `m` keeps every day on or after `today - (window + m)`.

| Case | Holds |
|---|---|
| `an_event_replayed_inside_the_window_is_still_refused_after_a_drop` | After an old partition is dropped, a replay of an event inside the window is still a replay and moves nothing; one too old for the window is refused `too_old`; an id applied in the dropped partition is refused as `id_reused` by the outcome kept for good; a second run finds nothing |
| `a_partition_with_an_undecided_event_is_kept` | An event still `received` keeps its partition, however old; once decided, the next run drops it |
| `a_partition_inside_the_window_plus_the_margin_is_kept` | The cutoff day and every day inside it stay, the day before goes; a longer margin keeps what a shorter one drops |
| `the_window_and_the_current_partition_are_never_touched` | Even the shortest margin (one day) leaves today and every day of the window |
| `concurrent_runs_drop_each_partition_once` | Four runs at once: every expired partition is dropped exactly once, a run that finds another working does nothing |

## The top-up suite

`top_up` is the conformance suite of `TopUpLedger` ([ADR 0003](../../docs/architecture/09-architecture-decisions.md),
amended 2026-11-28): `top_up_conformance!(factory)`, where `factory` is an `async fn(UnrecordedTopUps) -> Option<S>` making a
fresh store (`LedgerStore` and `TopUpLedger`) that applies the given policy for a payment no top-up was recorded for. The
cases build the provider's answer themselves, as a `PaymentView`.

| Case | Holds |
|---|---|
| `a_top_up_is_recorded_once_and_other_terms_conflict` | The same terms again are a replay; another amount or label is `top_up_conflict`; an account that does not exist is `unknown_account` |
| `a_payment_that_differs_credits_nothing_and_stays_refused` | A changed owner, no owner, a changed label, currency or amount, or a pending payment that already differs: each is a mismatch naming its field, credits nothing, and is answered again even when the provider later agrees |
| `an_unrecorded_payment_follows_the_policy` | `Refuse`: a mismatch of `unrecorded` (kept as a mismatched top-up); `Credit`: credited once from the read-back; no owner reference is not ours; pending and canceled are just that |
| `a_succeeded_payment_credits_the_recorded_terms_once` | Eight settles at once book once, the rest are replays |
| `a_canceled_top_up_is_final` | A later success is not credited |
| `claims_respect_the_windows_and_are_disjoint` | Not before `pending_after`, not after `stop_after`, not again before `read_again_after`, never one top-up to two callers, a settled one is not claimed, the batch limit holds |
| `a_late_record_upgrades_an_unrecorded_payment_only_when_the_terms_agree` | A payment settled before its record (`refuse`) is upgraded by a late record with the very terms and then credited once; other terms stay `TopUpConflict` |
| `an_expired_top_up_is_not_claimed_and_is_still_settled` | `expire_stale_top_ups` moves rows older than `stop_after + last_read_for` that were claimed for their last read to expired once; they are never claimed; a settle still credits, cancels or refuses them |
| `a_top_up_past_stop_after_is_claimed_once_for_a_last_read` | `claim_expiring_top_ups` takes what reached `stop_after`, once, never a younger one, never through the due claim, again only after `read_again_after`, at most a batch |
| `a_last_read_still_pending_expires_it_and_a_late_settle_still_credits` | `expire_top_up` moves a pending, old enough top-up to expired once, not a young one; it is not claimed; a settle still credits it |
| `expire_top_up_never_moves_a_settled_top_up` | A credited or canceled top-up answers `false`, is not claimed, and stays credited once |
| `the_backstop_expires_only_what_had_a_last_read_attempt` | `expire_stale_top_ups` waits `stop_after + last_read_for` and moves only a top-up that was claimed for its last read; one never claimed stays pending and is claimed |
| `a_mismatch_is_resolved_once_by_the_operators_choice` | `resolve_top_up`: a pending top-up and an unknown payment are refused; `CreditRecorded` books the recorded amount once, again is a replay, `Dismiss` after it is `ResolutionConflict`; `Dismiss` books nothing and is final the same way; a later settle answers the credit as a replay or the dismissal as the mismatch |
| `an_unrecorded_mismatch_can_only_be_dismissed` | A mismatch no top-up was recorded for: `CreditRecorded` is `NoRecordedTerms` and books nothing; `Dismiss` closes it, and a record with its terms afterwards is `TopUpConflict` |
| `successive_claims_cover_every_due_top_up_before_repeating` | With more due than a batch, claims take the least recently read first and cover all before any repeats |

## The payment provider suite

`payments` is the conformance suite of `PaymentProvider`
([ADR 0003](../../docs/architecture/09-architecture-decisions.md)): `payment_conformance!(factory)`. `factory` is an
`async fn() -> F` making a fresh `ProviderFixture`. The fixture holds the adapter under test and a stand-in for its
provider. The stand-in can settle, cancel and refund a payment and sign webhooks as the provider does.
`adam-treasury-vpay`'s stand-in is the first.

| Case | Holds |
|---|---|
| `a_payment_is_created_once_per_key_and_read_back_pending` | One payment per key; read back pending with its amount, currency and target |
| `a_paid_payment_reads_succeeded_and_a_canceled_one_canceled` | The provider's word decides the status |
| `unknown_objects_and_inexact_amounts_are_refused` | `not_found` for a payment or a refund it does not know; `inexact_amount` before anything is asked |
| `a_read_back_reports_the_payment_as_the_provider_holds_it_now` | A payment changed at the provider after it was asked for (owner, label, amount, or its references removed) reads back as changed: the adapter compares and corrects nothing. `ProviderFixture::alter` does the changing; a fixture against a real provider panics there and leaves these two cases out |
| `a_pending_payment_reads_back_unchanged_until_the_provider_moves_it` | Two reads of a pending payment agree; paying it moves only its status |
| `a_foreign_payment_has_no_target` | A payment adam-treasury did not ask for credits nothing |
| `a_refund_is_read_back_with_its_payment_and_status` | All four refund statuses |
| `a_signed_webhook_names_its_object_and_nothing_else` | A payment, a refund, or nothing |
| `a_forged_stale_or_tampered_webhook_is_refused` | Forged, tampered, unsigned, outside the tolerance either way; the body read only after the signature |

## Tests

The suites run where an implementation runs them. `adam-treasury-pg` runs `tests/ledger.rs`, `tests/price_book.rs`,
`tests/retention.rs` and `tests/top_ups.rs`, which need a PostgreSQL 19. `adam-treasury-vpay` runs
`tests/conformance.rs` for the payment suite, which needs nothing. The crate has no tests of its own; there is no second
implementation of the rules to run it against (agent guide, rule 12).
