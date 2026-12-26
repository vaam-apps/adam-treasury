//! The headers mode (ADR 0016) in process, where no database is needed: no token is asked for, the person comes from
//! the headers, a header that disagrees with the arguments is `403`, a person named nowhere is `400`, and resolving a
//! top-up without the subject header is `401`. A call that passes reaches the ledger, which is down here: `503`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use adam_treasury_http::headers::{PERSON_FIELDS, PersonFields};
use adam_treasury_http::{MUTATIONS, READS};
use cratestack::axum::http::{Method, StatusCode};
use serde_json::json;
use support::{
    BUDGET_SUBJECT, DownLedger, OPERATOR, OPERATOR_SUBJECT, call, headers_app, headers_procedure,
    unreachable_pool,
};

const OWNER: (&str, &str) = ("x-account-id", "o1");
const SUBJECT: (&str, &str) = ("x-edge-sub", "u1");
const OPERATOR_HEADER: (&str, &str) = ("x-edge-sub", OPERATOR_SUBJECT);

fn app() -> cratestack::axum::Router {
    headers_app(DownLedger, None, unreachable_pool())
}

#[test]
fn every_procedure_has_a_row_in_the_table() {
    let mut table: Vec<&str> = PERSON_FIELDS.iter().map(|(name, _)| *name).collect();
    table.sort_unstable();
    let mut procedures: Vec<&str> = MUTATIONS.iter().chain(READS.iter()).copied().collect();
    procedures.sort_unstable();
    assert_eq!(table, procedures);
}

#[tokio::test]
async fn no_token_is_asked_for() {
    let app = app();
    // The model reads and the procedures pass authentication with no token at all and reach the database, which is
    // down here.
    let read = call(&app, Method::GET, "/v1/accounts", None, None, None).await;
    assert_ne!(read.status, StatusCode::UNAUTHORIZED, "{}", read.text);
    let balance = headers_procedure(
        &app,
        "getBalance",
        None,
        &[OWNER],
        json!({"owner": "o1", "currency": "EUR"}),
    )
    .await;
    assert_eq!(
        balance.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        balance.text
    );
    // A bearer token is not read: a token that would be refused in the token mode is no `401` here. With no owner
    // header the caller reads no owner (ADR 0018), so it is `403`, not a role it was given by default.
    let bearer = call(
        &app,
        Method::POST,
        "/v1/$procs/getBalance",
        Some("not-a-token"),
        None,
        Some(json!({"args": {"owner": "o1", "currency": "EUR"}})),
    )
    .await;
    assert_eq!(bearer.status, StatusCode::FORBIDDEN, "{}", bearer.text);
}

#[tokio::test]
async fn the_person_comes_from_the_headers() {
    let app = app();
    // Owner and member left out: filled from the headers, so the arguments are complete and the call reaches the
    // ledger.
    let filled = headers_procedure(
        &app,
        "getAllowed",
        None,
        &[OWNER, SUBJECT],
        json!({"currency": "EUR"}),
    )
    .await;
    assert_eq!(
        filled.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        filled.text
    );

    // The arguments name another owner than the header: refused before anything runs.
    let other = headers_procedure(
        &app,
        "getAllowed",
        None,
        &[OWNER, SUBJECT],
        json!({"owner": "o2", "currency": "EUR", "member": "u1"}),
    )
    .await;
    assert_eq!(other.status, StatusCode::FORBIDDEN, "{}", other.text);
    assert!(other.text.contains("x-account-id"), "{}", other.text);

    // Nowhere: neither the arguments nor a header names the owner.
    let nowhere =
        headers_procedure(&app, "getBalance", None, &[], json!({"currency": "EUR"})).await;
    assert_eq!(nowhere.status, StatusCode::BAD_REQUEST, "{}", nowhere.text);
    assert!(nowhere.text.contains("x-account-id"), "{}", nowhere.text);

    // A header sent twice, or with a space, is no person.
    let bad = headers_procedure(
        &app,
        "getBalance",
        None,
        &[("x-account-id", "o 1")],
        json!({"currency": "EUR"}),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
    assert!(
        !bad.text.contains("o 1"),
        "the value is never echoed: {}",
        bad.text
    );

    // Usage events: each event's owner and member, from the headers.
    let usage = headers_procedure(
        &app,
        "recordUsage",
        Some("k-usage"),
        &[OWNER, SUBJECT],
        json!({"events": [{"eventId": "e1", "currency": "EUR", "amountMicros": 1, "occurredAt": "2026-12-01T00:00:00Z"}]}),
    )
    .await;
    assert_eq!(
        usage.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        usage.text
    );
    let usage_other = headers_procedure(
        &app,
        "recordUsage",
        Some("k-usage-2"),
        &[OWNER],
        json!({"events": [{"eventId": "e1", "owner": "o2", "member": "u1", "currency": "EUR", "amountMicros": 1, "occurredAt": "2026-12-01T00:00:00Z"}]}),
    )
    .await;
    assert_eq!(
        usage_other.status,
        StatusCode::FORBIDDEN,
        "{}",
        usage_other.text
    );
}

#[tokio::test]
async fn an_operators_procedure_reads_no_header() {
    let app = app();
    // `openAccount` names its owner in the arguments; an owner header for someone else does not refuse it (an
    // operator acts for every owner). The ledger is down: 503, past every check.
    let opened = headers_procedure(
        &app,
        "openAccount",
        Some("k-open"),
        &[OWNER, OPERATOR_HEADER],
        json!({"accountId": "a2", "owner": "o2", "currency": "EUR", "label": "main"}),
    )
    .await;
    assert_eq!(
        opened.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        opened.text
    );
    assert_eq!(
        PERSON_FIELDS
            .iter()
            .find(|(n, _)| *n == "openAccount")
            .map(|(_, f)| *f),
        Some(PersonFields::None)
    );
}

#[tokio::test]
async fn resolving_a_top_up_needs_the_subject_header() {
    let app = app();
    let args = json!({"payment": "pay-1", "outcome": "dismiss"});
    let anonymous = headers_procedure(&app, "resolveTopUp", Some("k-r"), &[], args.clone()).await;
    assert_eq!(
        anonymous.status,
        StatusCode::UNAUTHORIZED,
        "{}",
        anonymous.text
    );
    assert!(anonymous.text.contains("x-edge-sub"), "{}", anonymous.text);
    // A listed subject passes the role check. The refusal of an unlisted one needs the database: `flow.rs` and the
    // end-to-end headers test hold it.
    let named =
        headers_procedure(&app, "resolveTopUp", Some("k-r2"), &[OPERATOR_HEADER], args).await;
    assert_eq!(
        named.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        named.text
    );
}

#[tokio::test]
async fn listing_mismatched_top_ups_is_for_a_listed_operator_only() {
    let app = app();
    // In the headers mode every caller is a producer for its own owner, and only a listed subject is an operator
    // (ADR 0018): neither an owner header nor an unlisted subject lists the mismatches.
    for headers in [&[][..], &[OWNER][..], &[OWNER, SUBJECT][..], &[SUBJECT][..]] {
        let refused =
            headers_procedure(&app, "listMismatchedTopUps", None, headers, json!({})).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    }
    // A listed subject passes the role check and reaches the database, which is down here.
    let named = headers_procedure(
        &app,
        "listMismatchedTopUps",
        None,
        &[OPERATOR_HEADER],
        json!({}),
    )
    .await;
    assert_eq!(
        named.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        named.text
    );
    assert_eq!(
        PERSON_FIELDS
            .iter()
            .find(|(n, _)| *n == "listMismatchedTopUps")
            .map(|(_, f)| *f),
        Some(PersonFields::None)
    );
}

/// Every person has a stamp, and a budget's id is nobody's until it is set: with a plain stamp anybody could take the id of a
/// shared purse, at a revision its owner can never pass.
#[tokio::test]
async fn setting_a_budget_is_for_a_listed_subject_only() {
    let app = app();
    let args = json!({"budget": "shared-1", "owner": "o1", "currency": "EUR", "revision": "9223372036854775807",
                      "capMicros": "1", "reference": "r"});
    let setter = ("x-edge-sub", BUDGET_SUBJECT);
    for headers in [&[][..], &[OWNER][..], &[OWNER, SUBJECT][..], &[SUBJECT][..]] {
        let refused =
            headers_procedure(&app, "setBudget", Some("k-b"), headers, args.clone()).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    }
    // A listed one reaches the database, which is down here; and it names the owner its header names.
    for named in [&[OWNER, setter][..], &[OWNER, OPERATOR_HEADER][..]] {
        let answer = headers_procedure(&app, "setBudget", Some("k-b2"), named, args.clone()).await;
        assert_eq!(
            answer.status,
            StatusCode::SERVICE_UNAVAILABLE,
            "{}",
            answer.text
        );
    }
    let other = headers_procedure(
        &app,
        "setBudget",
        Some("k-b3"),
        &[("x-account-id", "o2"), setter],
        args,
    )
    .await;
    assert_eq!(other.status, StatusCode::FORBIDDEN, "{}", other.text);
    // It is no operator.
    let grant = headers_procedure(&app, "listMismatchedTopUps", None, &[setter], json!({})).await;
    assert_eq!(grant.status, StatusCode::FORBIDDEN, "{}", grant.text);
}

#[tokio::test]
async fn the_token_mode_is_unchanged() {
    // The same calls with no token on the token mode's router are 401, as they always were.
    let app = support::app(DownLedger, None, unreachable_pool());
    let answer = headers_procedure(
        &app,
        "getAllowed",
        None,
        &[OWNER, SUBJECT],
        json!({"currency": "EUR"}),
    )
    .await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{}", answer.text);
    let operator = call(
        &app,
        Method::POST,
        "/v1/$procs/getAllowed",
        Some(OPERATOR),
        None,
        Some(json!({"args": {"owner": "o1", "currency": "EUR", "member": "m1"}})),
    )
    .await;
    assert_eq!(
        operator.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        operator.text
    );
}

#[tokio::test]
async fn a_caller_with_no_role_header_is_a_producer_for_its_owner_only() {
    let app = app();
    // A producer sends usage and asks whether a member may spend.
    let allowed = headers_procedure(
        &app,
        "getAllowed",
        None,
        &[OWNER, SUBJECT],
        json!({"currency": "EUR"}),
    )
    .await;
    assert_eq!(
        allowed.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        allowed.text
    );
    // It reads the owner its owner header names ...
    let own = headers_procedure(
        &app,
        "getBalance",
        None,
        &[OWNER],
        json!({"currency": "EUR"}),
    )
    .await;
    assert_eq!(own.status, StatusCode::SERVICE_UNAVAILABLE, "{}", own.text);
    // ... never another owner, and nothing when no owner is named.
    let other = headers_procedure(
        &app,
        "getBalance",
        None,
        &[("x-account-id", "o2")],
        json!({"owner": "o1", "currency": "EUR"}),
    )
    .await;
    assert_eq!(other.status, StatusCode::FORBIDDEN, "{}", other.text);
}
