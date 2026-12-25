//! The conformance cases of budgets (ADR 0020), over the [`BudgetLedger`] port.

use adam_treasury_core::{
    AllowedPolicy, Amount, Budget, BudgetAllowed, BudgetId, BudgetLedger, BudgetQuestion,
    BudgetReference, BudgetRefused, CurrencyCode, NotAllowed, PriceBook, RefuseWhen, Rule,
    Timestamp, UsageEvent, UtcMonth,
};

use crate::fixtures::{
    MINUTE, debt, drain_all, eur, event, member, micros, now, open, owner, pay, plus, rule_of,
    take, usd,
};

/// The budget `b1` of `who` at `revision`, with a cap and a cap for each member.
fn budget(who: &str, revision: i64, cap: i64, each: Option<i64>) -> Budget {
    Budget {
        id: BudgetId::new("b1").expect("a budget id"),
        owner: owner(who),
        currency: eur(),
        revision,
        cap: micros(cap),
        member_cap: each.map(micros),
        reference: BudgetReference::new(format!("ref-{who}-{revision}")).expect("a reference"),
    }
}

/// Sets `budget`, which must be new.
async fn set<S: BudgetLedger>(store: &S, budget: &Budget) {
    assert!(!store.set_budget(budget).await.expect("set a budget"));
}

/// The question a caller that knows `budget` asks for `who`.
fn question(budget: &Budget, who: &str) -> BudgetQuestion {
    BudgetQuestion {
        id: budget.id.clone(),
        owner: budget.owner.clone(),
        currency: budget.currency.clone(),
        revision: budget.revision,
        reference: budget.reference.clone(),
        member: member(who),
    }
}

/// Whether `who` may spend on `budget` at `at`, under the default policy.
async fn ask<S: BudgetLedger>(
    store: &S,
    budget: &Budget,
    who: &str,
    at: Timestamp,
) -> BudgetAllowed {
    store
        .budget_allowed(&question(budget, who), at, AllowedPolicy::default())
        .await
        .expect("an answer")
}

/// An event of `who` by `by` on the budget `b1`.
fn on_budget(id: &str, who: &str, by: &str, amount: i64, at: Timestamp) -> UsageEvent {
    UsageEvent {
        budget: Some(BudgetId::new("b1").expect("a budget id")),
        ..event(id, who, by, amount, at)
    }
}

/// Takes `events` in and applies them.
async fn spend<S: BudgetLedger>(store: &S, events: &[UsageEvent]) {
    take(store, events).await;
    assert_eq!(drain_all(store, 100).await.applied(), events.len());
}

/// What each member spent on `b1` in `month`, debited from `who`.
async fn usage<S: BudgetLedger>(
    store: &S,
    who: &str,
    currency: &CurrencyCode,
    month: UtcMonth,
) -> Vec<(String, i64)> {
    store
        .budget_usage(
            &BudgetId::new("b1").expect("a budget id"),
            &owner(who),
            currency,
            month,
        )
        .await
        .expect("the usage")
        .into_iter()
        .map(|(member, amount)| (member.as_str().to_owned(), amount.micros()))
        .collect()
}

/// A budget's cap counts what every member spent on it, and nothing else its owner paid. The owner is debited.
pub async fn a_budget_counts_every_member_and_refuses_at_its_cap<S: BudgetLedger>(store: S) {
    open(&store, "a1", "o1", eur(), "main").await;
    pay(&store, "p1", "a1", 1_000).await;
    let at = now(&store).await;
    let terms = budget("o1", 1, 100, None);
    set(&store, &terms).await;
    let before = ask(&store, &terms, "m1", at).await;
    assert_eq!(
        before,
        BudgetAllowed {
            refused: None,
            spent: Amount::ZERO,
            cap: Some(micros(100)),
            member_spent: Amount::ZERO,
            member_cap: None,
        }
    );
    spend(
        &store,
        &[
            on_budget("e1", "o1", "m1", 60, at),
            on_budget("e2", "o1", "m2", 39, at),
            // The owner's own usage, on no budget.
            event("e3", "o1", "o1", 500, at),
        ],
    )
    .await;
    let below = ask(&store, &terms, "m1", at).await;
    assert_eq!(
        (below.refused, below.spent, below.member_spent),
        (None, micros(99), micros(60))
    );
    spend(&store, &[on_budget("e4", "o1", "m2", 1, at)]).await;
    for who in ["m1", "m2", "never-spent"] {
        assert_eq!(
            ask(&store, &terms, who, at).await.refused,
            Some(BudgetRefused::Cap)
        );
    }
    assert_eq!(
        usage(&store, "o1", &eur(), at.utc_month()).await,
        [("m1".to_owned(), 60), ("m2".to_owned(), 40)]
    );
    let balance = store.balance(&owner("o1"), &eur(), at).await.expect("one");
    assert_eq!(balance.accounts[0].available, micros(400));
    // The deployer's comparison decides, and the numbers stay facts.
    for (mode, refused) in [
        (RefuseWhen::Above, None),
        (RefuseWhen::Never, None),
        (RefuseWhen::AtOrAbove, Some(BudgetRefused::Cap)),
    ] {
        let policy = AllowedPolicy {
            budget_cap: mode,
            ..AllowedPolicy::default()
        };
        let answer = store
            .budget_allowed(&question(&terms, "m1"), at, policy)
            .await
            .expect("an answer");
        assert_eq!((answer.refused, answer.spent), (refused, micros(100)));
    }
}

/// The cap for each member stops one member and no other.
pub async fn a_budgets_member_cap_stops_that_member_only<S: BudgetLedger>(store: S) {
    open(&store, "a1", "o1", eur(), "main").await;
    pay(&store, "p1", "a1", 1_000).await;
    let at = now(&store).await;
    let terms = budget("o1", 1, 100, Some(30));
    set(&store, &terms).await;
    spend(
        &store,
        &[
            on_budget("e1", "o1", "m1", 30, at),
            on_budget("e2", "o1", "m2", 29, at),
        ],
    )
    .await;
    let stopped = ask(&store, &terms, "m1", at).await;
    assert_eq!(stopped.refused, Some(BudgetRefused::MemberCap));
    assert_eq!(stopped.member_cap, Some(micros(30)));
    assert_eq!(ask(&store, &terms, "m2", at).await.refused, None);
}

/// A budget is set once per revision: the same terms again are a replay, a lower revision or other terms are refused
/// and change nothing.
pub async fn a_budget_is_set_once_per_revision<S: BudgetLedger>(store: S) {
    open(&store, "a1", "o1", eur(), "main").await;
    pay(&store, "p1", "a1", 10).await;
    let at = now(&store).await;
    let kept = budget("o1", 5, 100, Some(30));
    set(&store, &kept).await;
    assert!(store.set_budget(&kept).await.expect("a replay"));
    for other in [
        budget("o1", 4, 100, Some(30)),
        Budget {
            cap: micros(101),
            ..kept.clone()
        },
        Budget {
            member_cap: None,
            ..kept.clone()
        },
        Budget {
            owner: owner("o2"),
            ..kept.clone()
        },
        Budget {
            currency: usd(),
            ..kept.clone()
        },
        Budget {
            reference: BudgetReference::new("another").expect("a reference"),
            ..kept.clone()
        },
    ] {
        assert_eq!(
            rule_of(store.set_budget(&other).await),
            Rule::BudgetRevision,
            "{other:?}"
        );
    }
    assert_eq!(ask(&store, &kept, "m1", at).await.cap, Some(micros(100)));
    // A higher revision is a refill: the cap reached before allows again.
    spend(&store, &[on_budget("e1", "o1", "m2", 100, at)]).await;
    pay(&store, "p2", "a1", 1_000).await;
    assert_eq!(
        ask(&store, &kept, "m1", at).await.refused,
        Some(BudgetRefused::Cap)
    );
    let raised = budget("o1", 6, 200, Some(30));
    set(&store, &raised).await;
    assert_eq!(ask(&store, &raised, "m1", at).await.refused, None);
}

/// A caller that knows other terms than the ledger's is told which side is behind, and reads no cap.
pub async fn a_budget_answers_only_a_caller_that_knows_it<S: BudgetLedger>(store: S) {
    open(&store, "a1", "o1", eur(), "main").await;
    pay(&store, "p1", "a1", 1_000).await;
    let at = now(&store).await;
    let kept = budget("o1", 5, 100, Some(30));
    let refused = |answer: BudgetAllowed| {
        assert_eq!((answer.cap, answer.member_cap), (None, None));
        answer.refused
    };
    assert_eq!(
        refused(ask(&store, &kept, "m1", at).await),
        Some(BudgetRefused::Unset)
    );
    set(&store, &kept).await;
    let newer = budget("o1", 6, 100, Some(30));
    assert_eq!(
        refused(ask(&store, &newer, "m1", at).await),
        Some(BudgetRefused::Unset)
    );
    for behind in [
        budget("o1", 4, 100, Some(30)),
        Budget {
            owner: owner("o2"),
            ..kept.clone()
        },
        Budget {
            currency: usd(),
            ..kept.clone()
        },
        Budget {
            reference: BudgetReference::new("another").expect("a reference"),
            ..kept.clone()
        },
    ] {
        assert_eq!(
            refused(ask(&store, &behind, "m1", at).await),
            Some(BudgetRefused::Superseded),
            "{behind:?}"
        );
    }
}

/// A cap of zero ends a budget whatever the deployer's comparison.
pub async fn a_budget_of_zero_always_refuses<S: BudgetLedger>(store: S) {
    open(&store, "a1", "o1", eur(), "main").await;
    pay(&store, "p1", "a1", 1_000).await;
    let at = now(&store).await;
    let ended = budget("o1", 2, 0, None);
    set(&store, &ended).await;
    let policy = AllowedPolicy {
        debt_limit: RefuseWhen::Never,
        balance: RefuseWhen::Never,
        member_cap: RefuseWhen::Never,
        budget_cap: RefuseWhen::Never,
    };
    let answer = store
        .budget_allowed(&question(&ended, "m1"), at, policy)
        .await
        .expect("an answer");
    assert_eq!(answer.refused, Some(BudgetRefused::Cap));
}

/// Handing a budget over: the new owner starts at zero and is debited; the old one keeps what was spent on it.
pub async fn a_budget_handed_over_starts_at_zero<S: BudgetLedger>(store: S) {
    open(&store, "a1", "o1", eur(), "main").await;
    open(&store, "a2", "o2", eur(), "main").await;
    pay(&store, "p1", "a1", 100).await;
    pay(&store, "p2", "a2", 100).await;
    let at = now(&store).await;
    let first = budget("o1", 1, 50, None);
    set(&store, &first).await;
    spend(&store, &[on_budget("e1", "o1", "m1", 50, at)]).await;
    let second = budget("o2", 2, 50, None);
    set(&store, &second).await;
    assert_eq!(
        ask(&store, &first, "m1", at).await.refused,
        Some(BudgetRefused::Superseded)
    );
    let answer = ask(&store, &second, "m1", at).await;
    assert_eq!((answer.refused, answer.spent), (None, Amount::ZERO));
    spend(&store, &[on_budget("e2", "o2", "m1", 20, at)]).await;
    assert_eq!(ask(&store, &second, "m1", at).await.spent, micros(20));
    let month = at.utc_month();
    assert_eq!(
        usage(&store, "o1", &eur(), month).await,
        [("m1".to_owned(), 50)]
    );
    assert_eq!(
        usage(&store, "o2", &eur(), month).await,
        [("m1".to_owned(), 20)]
    );
    assert_eq!(debt(&store, "o1").await, 0);
}

/// A budget counts one UTC month: the next one starts at zero.
pub async fn a_budget_starts_again_each_month<S: BudgetLedger>(store: S) {
    open(&store, "a1", "o1", eur(), "main").await;
    pay(&store, "p1", "a1", 1_000).await;
    let at = now(&store).await;
    let terms = budget("o1", 1, 100, None);
    set(&store, &terms).await;
    spend(&store, &[on_budget("e1", "o1", "m1", 100, at)]).await;
    assert_eq!(
        ask(&store, &terms, "m1", at).await.refused,
        Some(BudgetRefused::Cap)
    );
    let next = at.utc_month().next().expect("a next month");
    let answer = ask(&store, &terms, "m1", next.start()).await;
    assert_eq!((answer.refused, answer.spent), (None, Amount::ZERO));
    let last = ask(&store, &terms, "m1", plus(next.start(), -1)).await;
    assert_eq!(last.spent, micros(100));
    assert!(usage(&store, "o1", &eur(), next).await.is_empty());
}

/// An owner with no account is refused, and the owner's own checks still hold inside a budget.
pub async fn a_budget_keeps_the_owners_own_checks<S: BudgetLedger>(store: S) {
    let at = now(&store).await;
    let terms = budget("o1", 1, 100, None);
    set(&store, &terms).await;
    assert_eq!(
        ask(&store, &terms, "m1", at).await.refused,
        Some(BudgetRefused::UnknownAccount)
    );
    open(&store, "a1", "o1", eur(), "main").await;
    // No credit: the balance check refuses, and a payment allows.
    assert_eq!(
        ask(&store, &terms, "m1", at).await.refused,
        Some(BudgetRefused::Owner(NotAllowed::Balance))
    );
    pay(&store, "p1", "a1", 1_000).await;
    assert_eq!(ask(&store, &terms, "m1", at).await.refused, None);
    store
        .set_member_cap(&owner("o1"), &eur(), &member("m1"), Some(micros(10)))
        .await
        .expect("a member cap");
    spend(&store, &[event("e1", "o1", "m1", 10, at)]).await;
    assert_eq!(
        ask(&store, &terms, "m1", at).await.refused,
        Some(BudgetRefused::Owner(NotAllowed::MemberCap))
    );
}

/// The budget is part of an event's payload: the same event again is a replay, with another budget or none a conflict.
pub async fn an_events_budget_is_part_of_its_payload<S: BudgetLedger>(store: S) {
    open(&store, "a1", "o1", eur(), "main").await;
    let at = now(&store).await;
    let sent = on_budget("e1", "o1", "m1", 5, at);
    take(&store, std::slice::from_ref(&sent)).await;
    assert_eq!(
        take(&store, std::slice::from_ref(&sent)).await.replayed(),
        1
    );
    let without = UsageEvent {
        budget: None,
        ..sent.clone()
    };
    let other = UsageEvent {
        budget: Some(BudgetId::new("b2").expect("a budget id")),
        ..sent
    };
    for differing in [without, other] {
        assert_eq!(
            rule_of(store.intake(&[differing]).await),
            Rule::PayloadConflict
        );
    }
}

/// Usage in another currency is not counted against the cap.
pub async fn a_budget_counts_its_own_currency<S: BudgetLedger>(store: S) {
    open(&store, "a1", "o1", eur(), "main").await;
    open(&store, "a2", "o1", usd(), "main").await;
    pay(&store, "p1", "a1", 1_000).await;
    let at = now(&store).await;
    let terms = budget("o1", 1, 100, None);
    set(&store, &terms).await;
    let dollars = UsageEvent {
        currency: usd(),
        ..on_budget("e1", "o1", "m1", 100, at)
    };
    spend(&store, &[dollars]).await;
    assert_eq!(ask(&store, &terms, "m1", at).await.spent, Amount::ZERO);
    assert_eq!(
        usage(&store, "o1", &usd(), at.utc_month()).await,
        [("m1".to_owned(), 100)]
    );
}

/// A raw event carries its budget through rating to the debit.
pub async fn a_raw_event_counts_against_its_budget<S: BudgetLedger + PriceBook>(store: S) {
    let (t, _) = crate::price_cases::with_a_version(&store).await;
    let at = plus(t, 2 * MINUTE);
    let terms = budget("o1", 1, 1_000_000_000, None);
    set(&store, &terms).await;
    let mut raw = crate::price_cases::raw(
        "e1",
        "tokens.input",
        1_000_000,
        &[("model", "example-small")],
        at,
    );
    raw.budget = Some(terms.id.clone());
    store.intake_raw(&[raw]).await.expect("intake");
    assert_eq!(drain_all(&store, 10).await.applied(), 1);
    let answer = ask(&store, &terms, "m1", at).await;
    assert!(answer.spent > Amount::ZERO);
    assert_eq!(answer.spent, answer.member_spent);
}
