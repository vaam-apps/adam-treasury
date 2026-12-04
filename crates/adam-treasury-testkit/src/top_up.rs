//! The conformance cases of top-ups ([`TopUpLedger`], ADR 0003 amended 2026-11-28): a top-up is recorded once, a payment
//! read back is compared with it, the credit is booked from the recorded terms once, and the pending ones that are due
//! are claimed once.
//!
//! The cases build the provider's answer themselves, as a [`PaymentView`], so they need no provider. A store gives them
//! a factory that takes the policy for a payment no top-up was recorded for.

use std::time::Duration;

use adam_treasury_core::{
    IdempotencyKey, LedgerStore, MismatchField, PaymentStatus, PaymentTarget, PaymentView,
    ReconcileSettings, Resolution, Rule, TopUp, TopUpLedger, TopUpSettled, UnrecordedTopUps,
};

use crate::fixtures::{credit_id, eur, label, micros, net, open, owner, rule_of, usd};

/// What a store gives the cases: the two ports.
pub trait TopUpStore: LedgerStore + TopUpLedger + Clone + 'static {}
impl<T: LedgerStore + TopUpLedger + Clone + 'static> TopUpStore for T {}

const AMOUNT: i64 = 5_000_000;

fn top_up(payment: &str) -> TopUp {
    TopUp {
        payment: credit_id(payment),
        key: IdempotencyKey::new(format!("key-{payment}")).expect("a key"),
        to: PaymentTarget {
            owner: owner("o1"),
            label: label("main"),
        },
        currency: eur(),
        amount: micros(AMOUNT),
    }
}

/// The payment as the provider reports it when it agrees with [`top_up`].
fn view(payment: &str, status: PaymentStatus) -> PaymentView {
    PaymentView {
        id: credit_id(payment),
        status,
        amount: micros(AMOUNT),
        currency: eur(),
        to: Some(PaymentTarget {
            owner: owner("o1"),
            label: label("main"),
        }),
    }
}

async fn ready<S: TopUpStore>(store: &S) {
    open(store, "a1", "o1", eur(), "main").await;
    open(store, "a2", "o2", eur(), "main").await;
}

/// Settings that claim at once and never claim twice.
fn due_now() -> ReconcileSettings {
    ReconcileSettings {
        pending_after: Duration::ZERO,
        read_again_after: Duration::from_secs(3600),
        stop_after: Duration::from_secs(3600),
        last_read_for: Duration::from_secs(3600),
        batch: 100,
    }
}

/// A top-up is recorded once by its payment id: the same terms again are a replay, other terms are a conflict, and an
/// account that does not exist is refused.
pub async fn a_top_up_is_recorded_once_and_other_terms_conflict<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    assert!(!store.record_top_up(&top_up("p1")).await.unwrap());
    assert!(
        store.record_top_up(&top_up("p1")).await.unwrap(),
        "a replay"
    );
    let mut other = top_up("p1");
    other.amount = micros(AMOUNT + 1);
    assert_eq!(
        rule_of(store.record_top_up(&other).await),
        Rule::TopUpConflict
    );
    open(&store, "a3", "o1", eur(), "promo").await;
    let mut other = top_up("p1");
    other.to.label = label("promo");
    assert_eq!(
        rule_of(store.record_top_up(&other).await),
        Rule::TopUpConflict
    );
    let mut nobody = top_up("p2");
    nobody.to.owner = owner("nobody");
    assert_eq!(
        rule_of(store.record_top_up(&nobody).await),
        Rule::UnknownAccount
    );
}

/// A payment that reads back differently from its top-up in any field credits nothing, and the refusal is final: the
/// payment agreeing later does not credit it.
pub async fn a_payment_that_differs_credits_nothing_and_stays_refused<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Credit).await else {
        return;
    };
    ready(&store).await;
    type Alter = fn(&mut PaymentView);
    let cases: [(&str, MismatchField, Alter); 6] = [
        ("p-owner", MismatchField::Owner, |v| {
            v.to.as_mut().unwrap().owner = owner("o2");
        }),
        ("p-no-owner", MismatchField::Owner, |v| v.to = None),
        ("p-label", MismatchField::Label, |v| {
            v.to.as_mut().unwrap().label = label("promo");
        }),
        ("p-currency", MismatchField::Currency, |v| {
            v.currency = usd()
        }),
        ("p-amount", MismatchField::Amount, |v| {
            v.amount = micros(AMOUNT * 100);
        }),
        // Even a pending payment that already differs is refused for good.
        ("p-pending", MismatchField::Amount, |v| {
            v.status = PaymentStatus::Pending;
            v.amount = micros(1);
        }),
    ];
    for (id, field, alter) in cases {
        assert!(!store.record_top_up(&top_up(id)).await.unwrap());
        let mut altered = view(id, PaymentStatus::Succeeded);
        alter(&mut altered);
        assert_eq!(
            store.settle_top_up(&altered).await.unwrap(),
            TopUpSettled::Mismatch(field),
            "{id}"
        );
        // Final, whatever the provider says next, even when it now agrees.
        assert_eq!(
            store
                .settle_top_up(&view(id, PaymentStatus::Succeeded))
                .await
                .unwrap(),
            TopUpSettled::Mismatch(field),
            "{id}: sticky"
        );
    }
    assert_eq!(net(&store, "o1").await, 0, "nothing was credited");
    assert_eq!(net(&store, "o2").await, 0);
}

/// A payment no top-up was recorded for follows the policy: refused (the default) or credited from what the provider
/// reports; one with no owner reference is not ours either way.
pub async fn an_unrecorded_payment_follows_the_policy<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let (Some(refuse), Some(credit)) = (
        make(UnrecordedTopUps::Refuse).await,
        make(UnrecordedTopUps::Credit).await,
    ) else {
        return;
    };
    for store in [&refuse, &credit] {
        ready(store).await;
    }
    let paid = view("u1", PaymentStatus::Succeeded);
    assert_eq!(
        refuse.settle_top_up(&paid).await.unwrap(),
        TopUpSettled::Mismatch(MismatchField::Unrecorded)
    );
    assert_eq!(net(&refuse, "o1").await, 0);
    let TopUpSettled::Credited(first) = credit.settle_top_up(&paid).await.unwrap() else {
        panic!("credited")
    };
    assert!(!first.replayed);
    let TopUpSettled::Credited(again) = credit.settle_top_up(&paid).await.unwrap() else {
        panic!("credited")
    };
    assert!(again.replayed);
    assert_eq!(net(&credit, "o1").await, AMOUNT);

    let mut foreign = view("u2", PaymentStatus::Succeeded);
    foreign.to = None;
    for store in [&refuse, &credit] {
        assert_eq!(
            store.settle_top_up(&foreign).await.unwrap(),
            TopUpSettled::NotOurs
        );
        // A payment still under way, or canceled, is just that, whatever the policy.
        assert_eq!(
            store
                .settle_top_up(&view("u3", PaymentStatus::Pending))
                .await
                .unwrap(),
            TopUpSettled::Pending
        );
        assert_eq!(
            store
                .settle_top_up(&view("u4", PaymentStatus::Canceled))
                .await
                .unwrap(),
            TopUpSettled::Canceled
        );
    }
}

/// A succeeded payment that agrees credits the recorded terms once, however many settle it at once.
pub async fn a_succeeded_payment_credits_the_recorded_terms_once<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    store.record_top_up(&top_up("p1")).await.unwrap();
    assert_eq!(
        store
            .settle_top_up(&view("p1", PaymentStatus::Pending))
            .await
            .unwrap(),
        TopUpSettled::Pending
    );
    assert_eq!(net(&store, "o1").await, 0);

    let mut tasks = Vec::new();
    for _ in 0..8 {
        let store = store.clone();
        tasks.push(tokio::spawn(async move {
            store
                .settle_top_up(&view("p1", PaymentStatus::Succeeded))
                .await
                .unwrap()
        }));
    }
    let mut booked = 0;
    for task in tasks {
        let TopUpSettled::Credited(credited) = task.await.unwrap() else {
            panic!("credited")
        };
        booked += i32::from(!credited.replayed);
    }
    assert_eq!(booked, 1, "one booking, the rest replays");
    assert_eq!(net(&store, "o1").await, AMOUNT);
}

/// A canceled top-up is final: a later success is not credited.
pub async fn a_canceled_top_up_is_final<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Credit).await else {
        return;
    };
    ready(&store).await;
    store.record_top_up(&top_up("p1")).await.unwrap();
    assert_eq!(
        store
            .settle_top_up(&view("p1", PaymentStatus::Canceled))
            .await
            .unwrap(),
        TopUpSettled::Canceled
    );
    assert_eq!(
        store
            .settle_top_up(&view("p1", PaymentStatus::Succeeded))
            .await
            .unwrap(),
        TopUpSettled::Canceled
    );
    assert_eq!(net(&store, "o1").await, 0);
}

/// Claims take the pending top-ups that are due, once: not before `pending_after`, not after `stop_after`, not again
/// before `read_again_after`, and never the same top-up to two callers at once. A settled one is not claimed.
pub async fn claims_respect_the_windows_and_are_disjoint<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    for i in 0..30 {
        store
            .record_top_up(&top_up(&format!("c{i}")))
            .await
            .unwrap();
    }
    // Too young.
    let young = ReconcileSettings {
        pending_after: Duration::from_secs(3600),
        ..due_now()
    };
    assert!(
        store
            .claim_pending_top_ups(&young)
            .await
            .unwrap()
            .is_empty()
    );

    // Two callers at once take disjoint sets that together are everything.
    let (a, b) = {
        let (s1, s2) = (store.clone(), store.clone());
        let one = tokio::spawn(async move {
            s1.claim_pending_top_ups(&ReconcileSettings {
                batch: 20,
                ..due_now()
            })
            .await
            .unwrap()
        });
        let two = tokio::spawn(async move {
            s2.claim_pending_top_ups(&ReconcileSettings {
                batch: 20,
                ..due_now()
            })
            .await
            .unwrap()
        });
        (one.await.unwrap(), two.await.unwrap())
    };
    let mut all: Vec<_> = a
        .iter()
        .chain(b.iter())
        .map(|id| id.as_str().to_owned())
        .collect();
    all.sort_unstable();
    let before = all.len();
    all.dedup();
    assert_eq!(before, all.len(), "no top-up was claimed twice");
    assert_eq!(all.len(), 30, "together, every due top-up");
    // Read again only after the window.
    assert!(
        store
            .claim_pending_top_ups(&due_now())
            .await
            .unwrap()
            .is_empty()
    );
    let again = ReconcileSettings {
        read_again_after: Duration::ZERO,
        ..due_now()
    };
    assert_eq!(store.claim_pending_top_ups(&again).await.unwrap().len(), 30);

    // A settled top-up is no longer claimed; an abandoned one (older than `stop_after`) is not either.
    store
        .settle_top_up(&view("c0", PaymentStatus::Canceled))
        .await
        .unwrap();
    assert_eq!(store.claim_pending_top_ups(&again).await.unwrap().len(), 29);
    // Old by a margin that a stall can only widen: nothing here asserts that anything is still young.
    tokio::time::sleep(OLD).await;
    let abandoned = ReconcileSettings {
        stop_after: SHORT_STOP,
        ..again
    };
    assert!(
        store
            .claim_pending_top_ups(&abandoned)
            .await
            .unwrap()
            .is_empty()
    );
    // The limit holds.
    assert_eq!(
        store
            .claim_pending_top_ups(&ReconcileSettings { batch: 3, ..again })
            .await
            .unwrap()
            .len(),
        3
    );
}

/// A payment settled before its top-up was recorded (`refuse`: kept as `unrecorded`, uncredited) is not lost when the
/// record arrives late with the very terms read back: it becomes a recorded, pending top-up, and the next settle
/// credits it once. Other terms stay refused (`TopUpConflict`) and the row stays mismatched.
pub async fn a_late_record_upgrades_an_unrecorded_payment_only_when_the_terms_agree<
    S: TopUpStore,
>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    // Differing terms: refused, and the row is still the refused one.
    let paid = view("late", PaymentStatus::Succeeded);
    assert_eq!(
        store.settle_top_up(&paid).await.unwrap(),
        TopUpSettled::Mismatch(MismatchField::Unrecorded)
    );
    for change in [
        (|t: &mut TopUp| t.amount = micros(AMOUNT + 1)) as fn(&mut TopUp),
        |t| t.to.owner = owner("o2"),
    ] {
        let mut other = top_up("late");
        change(&mut other);
        assert_eq!(
            rule_of(store.record_top_up(&other).await),
            Rule::TopUpConflict
        );
    }
    assert_eq!(
        store.settle_top_up(&paid).await.unwrap(),
        TopUpSettled::Mismatch(MismatchField::Unrecorded)
    );
    assert_eq!(net(&store, "o1").await, 0);
    // The same terms: recorded now, and the next settle credits once.
    assert!(
        !store.record_top_up(&top_up("late")).await.unwrap(),
        "this call recorded it"
    );
    assert!(
        store.record_top_up(&top_up("late")).await.unwrap(),
        "and the record is once-only from then on"
    );
    let TopUpSettled::Credited(first) = store.settle_top_up(&paid).await.unwrap() else {
        panic!("credited")
    };
    assert!(!first.replayed);
    let TopUpSettled::Credited(again) = store.settle_top_up(&paid).await.unwrap() else {
        panic!("credited")
    };
    assert!(again.replayed);
    assert_eq!(net(&store, "o1").await, AMOUNT, "credited once");
}

/// A top-up older than `stop_after` whose last read was attempted becomes `expired` by the backstop: it is not claimed any more, and a later settle (a webhook, an
/// operator's `reconcilePayment`) still credits it, or closes it as canceled or mismatched.
pub async fn an_expired_top_up_is_not_claimed_and_is_still_settled<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    for id in ["x1", "x2", "x3"] {
        store.record_top_up(&top_up(id)).await.unwrap();
    }
    tokio::time::sleep(OLD).await;
    let stale = ReconcileSettings {
        stop_after: SHORT_STOP,
        last_read_for: Duration::ZERO,
        read_again_after: Duration::ZERO,
        ..due_now()
    };
    assert_eq!(
        store.expire_stale_top_ups(&stale).await.unwrap(),
        0,
        "none was claimed for its last read yet"
    );
    assert_eq!(
        store.claim_expiring_top_ups(&stale).await.unwrap().len(),
        3,
        "the last reads come first"
    );
    assert_eq!(store.expire_stale_top_ups(&stale).await.unwrap(), 3);
    assert_eq!(store.expire_stale_top_ups(&stale).await.unwrap(), 0, "once");
    // Neither the narrow window nor a wide one claims an expired top-up.
    assert!(
        store
            .claim_pending_top_ups(&stale)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .claim_pending_top_ups(&ReconcileSettings {
                stop_after: Duration::from_secs(3600),
                read_again_after: Duration::ZERO,
                ..due_now()
            })
            .await
            .unwrap()
            .is_empty()
    );
    // Still settled: credited once, canceled, or refused on a difference.
    let TopUpSettled::Credited(first) = store
        .settle_top_up(&view("x1", PaymentStatus::Succeeded))
        .await
        .unwrap()
    else {
        panic!("credited")
    };
    assert!(!first.replayed);
    assert_eq!(
        store
            .settle_top_up(&view("x2", PaymentStatus::Canceled))
            .await
            .unwrap(),
        TopUpSettled::Canceled
    );
    let mut differs = view("x3", PaymentStatus::Succeeded);
    differs.amount = micros(AMOUNT + 1);
    assert_eq!(
        store.settle_top_up(&differs).await.unwrap(),
        TopUpSettled::Mismatch(MismatchField::Amount)
    );
    // An unpaid read of an expired one changes nothing.
    assert_eq!(net(&store, "o1").await, AMOUNT);
}

/// With more top-ups due than a batch, successive claims cover every one before any is read again: the least recently
/// read go first.
pub async fn successive_claims_cover_every_due_top_up_before_repeating<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    for i in 0..10 {
        store
            .record_top_up(&top_up(&format!("f{i}")))
            .await
            .unwrap();
    }
    let always = ReconcileSettings {
        read_again_after: Duration::ZERO,
        batch: 3,
        ..due_now()
    };
    let mut seen = std::collections::BTreeSet::new();
    for round in 0..4 {
        let claimed = store.claim_pending_top_ups(&always).await.unwrap();
        assert_eq!(claimed.len(), 3, "round {round}");
        for id in claimed {
            if round < 3 {
                assert!(
                    seen.insert(id.as_str().to_owned()),
                    "{id:?} was read again before every top-up was read once"
                );
            } else {
                // The fourth round takes the last unread one, then wraps to the least recently read.
                seen.insert(id.as_str().to_owned());
            }
        }
    }
    assert_eq!(seen.len(), 10, "every due top-up was claimed");
}

/// A short `stop_after`, and how long to wait before a top-up is past it. A stall in CI only makes a top-up older, so
/// every assertion that a top-up *is* past it holds; one that it is *not* uses an hour (`due_now`) and holds the same
/// way, and no case asserts anything about a top-up being young at a window of milliseconds.
const SHORT_STOP: Duration = Duration::from_millis(20);
const OLD: Duration = Duration::from_millis(100);

/// Settings under which a top-up is past `stop_after` once `OLD` has passed, and is claimed again only after an hour.
fn past_stop() -> ReconcileSettings {
    ReconcileSettings {
        stop_after: SHORT_STOP,
        read_again_after: Duration::from_secs(3600),
        ..due_now()
    }
}

/// A top-up that reached `stop_after` is claimed for a last read, once, by `claim_expiring_top_ups` and never by the
/// due claim; a younger one is not claimed; it is claimed again only after `read_again_after`.
pub async fn a_top_up_past_stop_after_is_claimed_once_for_a_last_read<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    for id in ["l1", "l2", "l3", "l4"] {
        store.record_top_up(&top_up(id)).await.unwrap();
    }
    assert!(
        store
            .claim_expiring_top_ups(&due_now())
            .await
            .unwrap()
            .is_empty(),
        "none is an hour old"
    );
    tokio::time::sleep(OLD).await;
    let settings = past_stop();
    assert!(
        store
            .claim_pending_top_ups(&settings)
            .await
            .unwrap()
            .is_empty(),
        "the due claim never takes what reached stop_after"
    );
    let mut claimed: Vec<String> = store
        .claim_expiring_top_ups(&settings)
        .await
        .unwrap()
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    claimed.sort();
    assert_eq!(claimed, ["l1", "l2", "l3", "l4"]);
    assert!(
        store
            .claim_expiring_top_ups(&settings)
            .await
            .unwrap()
            .is_empty(),
        "claimed once"
    );
    let again = ReconcileSettings {
        read_again_after: Duration::ZERO,
        batch: 2,
        ..settings
    };
    assert_eq!(
        store.claim_expiring_top_ups(&again).await.unwrap().len(),
        2,
        "claimed again after read_again_after, at most a batch"
    );
}

/// A top-up a last read found still pending is moved to `expired` once, and a later settle still credits it. One
/// that is not yet `stop_after` old is not moved.
pub async fn a_last_read_still_pending_expires_it_and_a_late_settle_still_credits<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    store.record_top_up(&top_up("e1")).await.unwrap();
    let settings = past_stop();
    assert!(
        !store
            .expire_top_up(&credit_id("e1"), &due_now())
            .await
            .unwrap(),
        "not an hour old"
    );
    tokio::time::sleep(OLD).await;
    assert!(
        store
            .expire_top_up(&credit_id("e1"), &settings)
            .await
            .unwrap()
    );
    assert!(
        !store
            .expire_top_up(&credit_id("e1"), &settings)
            .await
            .unwrap(),
        "once"
    );
    assert!(
        store
            .claim_expiring_top_ups(&ReconcileSettings {
                read_again_after: Duration::ZERO,
                ..settings
            })
            .await
            .unwrap()
            .is_empty(),
        "an expired top-up is not claimed"
    );
    let TopUpSettled::Credited(credited) = store
        .settle_top_up(&view("e1", PaymentStatus::Succeeded))
        .await
        .unwrap()
    else {
        panic!("credited")
    };
    assert!(!credited.replayed);
    assert_eq!(net(&store, "o1").await, AMOUNT);
}

/// A top-up settled between the last read and the move is not touched: the move answers `false`, no error, and the
/// state stays final.
pub async fn expire_top_up_never_moves_a_settled_top_up<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    for id in ["s1", "s2"] {
        store.record_top_up(&top_up(id)).await.unwrap();
    }
    store
        .settle_top_up(&view("s1", PaymentStatus::Succeeded))
        .await
        .unwrap();
    store
        .settle_top_up(&view("s2", PaymentStatus::Canceled))
        .await
        .unwrap();
    tokio::time::sleep(OLD).await;
    let settings = past_stop();
    for id in ["s1", "s2"] {
        assert!(
            !store
                .expire_top_up(&credit_id(id), &settings)
                .await
                .unwrap(),
            "{id} is settled"
        );
    }
    assert!(
        store
            .claim_expiring_top_ups(&ReconcileSettings {
                read_again_after: Duration::ZERO,
                ..settings
            })
            .await
            .unwrap()
            .is_empty(),
        "a settled top-up is not claimed"
    );
    let TopUpSettled::Credited(again) = store
        .settle_top_up(&view("s1", PaymentStatus::Succeeded))
        .await
        .unwrap()
    else {
        panic!("credited")
    };
    assert!(again.replayed);
    assert_eq!(net(&store, "o1").await, AMOUNT, "credited once");
}

/// The backstop moves a top-up to `expired` only after `stop_after + last_read_for` **and** a last-read attempt
/// (`last_read_at >= created_at + stop_after`): one never claimed for its last read stays pending however old, and is
/// claimed for it.
pub async fn the_backstop_expires_only_what_had_a_last_read_attempt<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    for id in ["b1", "b2", "b3"] {
        store.record_top_up(&top_up(id)).await.unwrap();
    }
    tokio::time::sleep(OLD).await;
    let graced = ReconcileSettings {
        last_read_for: Duration::from_secs(3600),
        ..past_stop()
    };
    assert_eq!(
        store.expire_stale_top_ups(&graced).await.unwrap(),
        0,
        "still inside the time for its last read"
    );
    let over = ReconcileSettings {
        last_read_for: Duration::from_millis(10),
        batch: 2,
        ..past_stop()
    };
    assert_eq!(
        store.expire_stale_top_ups(&over).await.unwrap(),
        0,
        "old enough, but none has had a last read attempt"
    );
    // The two oldest are claimed for their last read (a batch of 2); the third never is.
    let claimed = store.claim_expiring_top_ups(&over).await.unwrap();
    assert_eq!(claimed.len(), 2);
    assert_eq!(
        store.expire_stale_top_ups(&over).await.unwrap(),
        2,
        "the two that had an attempt"
    );
    assert_eq!(store.expire_stale_top_ups(&over).await.unwrap(), 0, "once");
    let left: Vec<String> = store
        .claim_expiring_top_ups(&over)
        .await
        .unwrap()
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    assert_eq!(
        left,
        ["b3"],
        "the one never read is claimed for its last read, not expired"
    );
}

/// An operator's choice closes a mismatched top-up once: `CreditRecorded` books the RECORDED terms (not what the
/// provider reported), `Dismiss` books nothing, the same choice again is its replay, the other one is a conflict, a
/// top-up that is not mismatched is refused, and neither a later webhook nor the provider's now agreeing view changes it.
pub async fn a_mismatch_is_resolved_once_by_the_operators_choice<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    let operator = owner("operator-1");
    for id in ["c1", "d1", "pend"] {
        assert!(!store.record_top_up(&top_up(id)).await.unwrap());
    }
    for id in ["c1", "d1"] {
        let mut altered = view(id, PaymentStatus::Succeeded);
        altered.amount = micros(AMOUNT * 100);
        assert_eq!(
            store.settle_top_up(&altered).await.unwrap(),
            TopUpSettled::Mismatch(MismatchField::Amount)
        );
    }
    // A pending top-up, and a payment nobody recorded, are not resolvable.
    assert_eq!(
        rule_of(
            store
                .resolve_top_up(&credit_id("pend"), Resolution::Dismiss, &operator)
                .await
        ),
        Rule::TopUpNotMismatched
    );
    assert_eq!(
        rule_of(
            store
                .resolve_top_up(&credit_id("nobody"), Resolution::Dismiss, &operator)
                .await
        ),
        Rule::UnknownPayment
    );

    // Credit: the recorded terms, once, and the same choice again is the first one's replay.
    let first = store
        .resolve_top_up(&credit_id("c1"), Resolution::CreditRecorded, &operator)
        .await
        .unwrap();
    assert_eq!(
        (first.resolution, first.field, first.replayed),
        (Resolution::CreditRecorded, MismatchField::Amount, false)
    );
    let booked = first.credited.expect("a credit");
    assert!(!booked.replayed);
    assert_eq!(
        net(&store, "o1").await,
        AMOUNT,
        "the recorded amount, not the read one"
    );
    let again = store
        .resolve_top_up(
            &credit_id("c1"),
            Resolution::CreditRecorded,
            &owner("operator-2"),
        )
        .await
        .unwrap();
    assert!(again.replayed);
    assert_eq!(
        again.credited.expect("a credit").transaction,
        booked.transaction
    );
    assert_eq!(
        rule_of(
            store
                .resolve_top_up(&credit_id("c1"), Resolution::Dismiss, &operator)
                .await
        ),
        Rule::ResolutionConflict
    );
    // A webhook or a read afterwards answers the credit as a replay, whatever it reports, and books nothing more.
    for amount in [AMOUNT, AMOUNT * 100] {
        let mut later = view("c1", PaymentStatus::Succeeded);
        later.amount = micros(amount);
        let TopUpSettled::Credited(replay) = store.settle_top_up(&later).await.unwrap() else {
            panic!("credited")
        };
        assert!(replay.replayed);
    }
    assert_eq!(net(&store, "o1").await, AMOUNT);

    // Dismiss: nothing is booked, and the choice is final the same way.
    let dismissed = store
        .resolve_top_up(&credit_id("d1"), Resolution::Dismiss, &operator)
        .await
        .unwrap();
    assert_eq!(
        (dismissed.resolution, dismissed.credited, dismissed.replayed),
        (Resolution::Dismiss, None, false)
    );
    assert!(
        store
            .resolve_top_up(&credit_id("d1"), Resolution::Dismiss, &operator)
            .await
            .unwrap()
            .replayed
    );
    assert_eq!(
        rule_of(
            store
                .resolve_top_up(&credit_id("d1"), Resolution::CreditRecorded, &operator)
                .await
        ),
        Rule::ResolutionConflict
    );
    assert_eq!(
        store
            .settle_top_up(&view("d1", PaymentStatus::Succeeded))
            .await
            .unwrap(),
        TopUpSettled::Mismatch(MismatchField::Amount),
        "still refused"
    );
    assert_eq!(net(&store, "o1").await, AMOUNT, "nothing was credited");
}

/// A mismatch no top-up was recorded for holds the terms the provider read back, which are not trusted: it can only be
/// dismissed, never credited.
pub async fn an_unrecorded_mismatch_can_only_be_dismissed<S: TopUpStore>(
    make: impl AsyncFn(UnrecordedTopUps) -> Option<S>,
) {
    let Some(store) = make(UnrecordedTopUps::Refuse).await else {
        return;
    };
    ready(&store).await;
    let operator = owner("operator-1");
    for id in ["u1", "u2"] {
        assert_eq!(
            store
                .settle_top_up(&view(id, PaymentStatus::Succeeded))
                .await
                .unwrap(),
            TopUpSettled::Mismatch(MismatchField::Unrecorded)
        );
    }
    assert_eq!(
        rule_of(
            store
                .resolve_top_up(&credit_id("u1"), Resolution::CreditRecorded, &operator)
                .await
        ),
        Rule::NoRecordedTerms
    );
    assert_eq!(net(&store, "o1").await, 0);
    let dismissed = store
        .resolve_top_up(&credit_id("u1"), Resolution::Dismiss, &operator)
        .await
        .unwrap();
    assert_eq!(
        (dismissed.field, dismissed.credited, dismissed.replayed),
        (MismatchField::Unrecorded, None, false)
    );
    // Dismissed for good: a late record with the very terms no longer upgrades it.
    assert_eq!(
        rule_of(store.record_top_up(&top_up("u1")).await),
        Rule::TopUpConflict
    );
    // The other one is untouched: a late record still upgrades it.
    assert!(!store.record_top_up(&top_up("u2")).await.unwrap());
    assert_eq!(net(&store, "o1").await, 0);
}
