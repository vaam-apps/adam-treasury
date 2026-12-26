//! The whole API on a real ledger: configure, open, credit, take usage in, drain, and read it back through the
//! models and the read procedures as the owner, another owner and the operator; a top-up through the vpay
//! stand-in, its webhook, a refund. Needs `TREASURY_TEST_DATABASE_URL`; skips without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use adam_treasury_core::{AllowedPolicy, RefuseWhen};
use adam_treasury_core::{Amount, CreditId, LedgerStore, RefundStatus};
use adam_treasury_testkit::payments::{ProviderFixture, SignedWebhook};
use adam_treasury_vpay::stand_in;
use cratestack::axum::body::Body;
use cratestack::axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use support::{
    OPERATOR, OPERATOR_SUBJECT, OWNER_1, OWNER_2, PRODUCER, app, app_with, call, fresh,
    headers_app, headers_procedure, procedure, raw,
};

fn ok(answer: &support::Answer) {
    assert!(
        answer.status.is_success(),
        "{}: {}",
        answer.status,
        answer.text
    );
}

fn now_text() -> String {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros();
    adam_treasury_core::Timestamp::from_unix_micros(i64::try_from(micros).unwrap())
        .unwrap()
        .to_rfc3339_micros()
}

async fn setup(app: &cratestack::axum::Router) {
    for (id, owner, label) in [
        ("a1", "o1", "main"),
        ("b1", "o1", "promo"),
        ("x1", "o2", "main"),
    ] {
        let account = json!({"accountId": id, "owner": owner, "currency": "EUR", "label": label});
        let answer = procedure(
            app,
            "openAccount",
            Some(OPERATOR),
            Some(&format!("open-{id}")),
            account,
        )
        .await;
        ok(&answer);
        assert_eq!(answer.body["replayed"], false);
    }
}

#[tokio::test]
async fn credit_usage_and_the_reads_through_the_api() {
    let Some((store, ledger)) = fresh().await else {
        return;
    };
    let app = app(ledger.clone(), None, store.pool().clone());
    setup(&app).await;

    let grant = json!({
        "creditId": "g1", "source": "promotion", "owner": "o1", "currency": "EUR", "label": "promo",
        "amountMicros": "50000000"
    });
    let first = procedure(
        &app,
        "grantCredit",
        Some(OPERATOR),
        Some("grant-g1"),
        grant.clone(),
    )
    .await;
    ok(&first);
    assert_eq!(first.body["accountId"], "b1");
    // The same key: the first answer, replayed by CrateStack's idempotency layer.
    let again = procedure(
        &app,
        "grantCredit",
        Some(OPERATOR),
        Some("grant-g1"),
        grant.clone(),
    )
    .await;
    ok(&again);
    assert_eq!(
        again
            .headers
            .get("idempotency-replayed")
            .map(|v| v.to_str().unwrap()),
        Some("true")
    );
    // Another key, the same credit id: the ledger's once-only record answers a replay.
    let other_key = procedure(
        &app,
        "grantCredit",
        Some(OPERATOR),
        Some("grant-g1-retry"),
        grant,
    )
    .await;
    ok(&other_key);
    assert_eq!(other_key.body["replayed"], true);

    // A payment is not on offer to the operator: it comes only from the provider.
    let payment = json!({
        "creditId": "p1", "source": "payment", "owner": "o1", "currency": "EUR", "label": "main",
        "amountMicros": "1"
    });
    let refused = procedure(&app, "grantCredit", Some(OPERATOR), Some("pay-p1"), payment).await;
    assert!(refused.status.is_client_error(), "{}", refused.text);

    // Only an operator writes credit; only a producer or an operator sends usage.
    let as_owner = procedure(
        &app,
        "recordUsage",
        Some(OWNER_1),
        Some("u-owner"),
        json!({"events": []}),
    )
    .await;
    assert_eq!(as_owner.status, StatusCode::FORBIDDEN);

    let at = now_text();
    let events = json!({"events": [
        {"eventId": "e1", "owner": "o1", "member": "m1", "currency": "EUR", "amountMicros": "15000000", "occurredAt": at},
        {"eventId": "e2", "owner": "o1", "member": "m2", "currency": "EUR", "amountMicros": "5000000", "occurredAt": at},
        {"eventId": "e3", "owner": "o2", "member": "m1", "currency": "EUR", "amountMicros": "1000000", "occurredAt": at}
    ]});
    let taken = procedure(&app, "recordUsage", Some(PRODUCER), Some("batch-1"), events).await;
    ok(&taken);
    assert_eq!(taken.body["accepted"], 3);
    let bad = json!({"events": [
        {"eventId": "e4", "owner": "o1", "member": "m1", "currency": "GBP", "amountMicros": "1", "occurredAt": at}
    ]});
    let refused = procedure(&app, "recordUsage", Some(PRODUCER), Some("batch-2"), bad).await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        refused.text
    );
    assert!(
        refused.text.contains("unknown_currency") && refused.text.contains("e4"),
        "{}",
        refused.text
    );
    while !ledger.drain(100).await.unwrap().decided.is_empty() {}

    // The owner's balance: 50 promotional, 20 drawn.
    let balance = procedure(
        &app,
        "getBalance",
        Some(OWNER_1),
        None,
        json!({"owner": "o1", "currency": "EUR"}),
    )
    .await;
    ok(&balance);
    let rows = balance.body.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["accountId"], "b1");
    // The answer names the label and the currency, not their numbers, in the file's draw order.
    assert_eq!(
        (rows[0]["label"].as_str(), rows[0]["currency"].as_str()),
        (Some("promo"), Some("EUR"))
    );
    assert_eq!(rows[1]["label"], "main");
    assert_eq!(rows[0]["availableMicros"], "30000000");
    assert_eq!(rows[0]["netMicros"], "30000000");
    assert_eq!(rows[0]["debtLimitMicros"], Value::Null);
    assert_eq!(rows[0]["pastLimit"], false);
    let operator = procedure(
        &app,
        "getBalance",
        Some(OPERATOR),
        None,
        json!({"owner": "o1", "currency": "EUR"}),
    )
    .await;
    assert_eq!(operator.body, balance.body);

    let allowed = procedure(
        &app,
        "getAllowed",
        Some(PRODUCER),
        None,
        json!({"owner": "o1", "currency": "EUR", "member": "m1"}),
    )
    .await;
    ok(&allowed);
    assert_eq!(allowed.body["allowed"], true);
    let broke = procedure(
        &app,
        "getAllowed",
        Some(PRODUCER),
        None,
        json!({"owner": "o2", "currency": "EUR", "member": "m1"}),
    )
    .await;
    assert_eq!(broke.body["allowed"], false);
    assert_eq!(broke.body["refused"], "balance");
    // The numbers the verdict was made from: nothing held, 1 owed (m1's usage this month), no limit, no cap.
    assert_eq!(
        broke.body,
        json!({
            "allowed": false, "refused": "balance", "balanceMicros": "-1000000", "availableMicros": "0",
            "debtMicros": "1000000", "debtLimitMicros": null, "pastLimit": false,
            "memberSpentMicros": "1000000", "memberCapMicros": null, "memberRemainingMicros": null,
            "currency": "EUR", "accountId": "x1"
        })
    );

    let credits = procedure(
        &app,
        "listCredits",
        Some(OWNER_1),
        None,
        json!({"owner": "o1", "currency": "EUR"}),
    )
    .await;
    ok(&credits);
    assert_eq!(credits.body.as_array().unwrap().len(), 1);
    assert_eq!(credits.body[0]["creditId"], "g1");

    let today = &at[..10];
    let (year, month) = (
        at[..4].parse::<i64>().unwrap(),
        at[5..7].parse::<i64>().unwrap(),
    );
    let statement = procedure(
        &app,
        "getStatement",
        Some(OWNER_1),
        None,
        json!({"owner": "o1", "currency": "EUR", "year": year, "month": month}),
    )
    .await;
    ok(&statement);
    let lines: Vec<(String, String, Value, String)> = statement
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["line"].as_str().unwrap().to_owned(),
                l["kind"].as_str().unwrap().to_owned(),
                l["day"].clone(),
                l["amountMicros"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            (
                "line".into(),
                "promotion".into(),
                json!(today),
                "50000000".into()
            ),
            (
                "line".into(),
                "usage".into(),
                json!(today),
                "-20000000".into()
            ),
            (
                "total".into(),
                "promotion".into(),
                Value::Null,
                "50000000".into()
            ),
            (
                "total".into(),
                "usage".into(),
                Value::Null,
                "-20000000".into()
            ),
        ]
    );

    let series = procedure(
        &app,
        "getUsageSeries",
        Some(OWNER_1),
        None,
        json!({"owner": "o1", "currency": "EUR", "fromTime": at, "toTime": at}),
    )
    .await;
    ok(&series);
    assert_eq!(
        series.body,
        json!([{"day": today, "amountMicros": "20000000"}])
    );

    // The models: each caller sees their own rows, the operator every row, and filters work on demand.
    let mine = call(
        &app,
        Method::GET,
        "/v1/accounts?sort=accountId",
        Some(OWNER_1),
        None,
        None,
    )
    .await;
    ok(&mine);
    let ids: Vec<&str> = mine.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["accountId"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["a1", "b1"]);
    let theirs = call(
        &app,
        Method::GET,
        "/v1/accounts/a1",
        Some(OWNER_2),
        None,
        None,
    )
    .await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND);
    let all = call(
        &app,
        Method::GET,
        "/v1/accounts",
        Some(OPERATOR),
        None,
        None,
    )
    .await;
    assert_eq!(all.body["totalCount"], 3);
    // The models speak ISO codes and label names, though the database holds numbers (ADR 0013): in the rows, and in the
    // filters. A name the file does not list matches nothing.
    let first = &all.body["items"][0];
    assert!(
        ["EUR"].contains(&first["currency"].as_str().unwrap())
            && ["main", "promo"].contains(&first["label"].as_str().unwrap()),
        "{first}"
    );
    let promo = call(
        &app,
        Method::GET,
        "/v1/accounts?currency=EUR&label=promo",
        Some(OPERATOR),
        None,
        None,
    )
    .await;
    ok(&promo);
    assert_eq!(promo.body["totalCount"], 1);
    assert_eq!(promo.body["items"][0]["accountId"], "b1");
    assert_eq!(promo.body["items"][0]["label"], "promo");
    let gbp = call(
        &app,
        Method::GET,
        "/v1/accounts?currency=GBP",
        Some(OPERATOR),
        None,
        None,
    )
    .await;
    ok(&gbp);
    assert_eq!(gbp.body["totalCount"], 0);
    // `configure` is gone: the configuration is the deployer's file and no call sets it.
    let configure = procedure(
        &app,
        "configure",
        Some(OPERATOR),
        Some("cfg-1"),
        json!({"currencies": ["EUR"], "labels": ["main"], "lotOrder": []}),
    )
    .await;
    assert_eq!(
        configure.status,
        StatusCode::NOT_FOUND,
        "{}",
        configure.text
    );
    let outcomes = call(
        &app,
        Method::GET,
        "/v1/usage_outcomes?state=applied&sort=eventId",
        Some(OWNER_1),
        None,
        None,
    )
    .await;
    ok(&outcomes);
    let events: Vec<&str> = outcomes.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["eventId"].as_str().unwrap())
        .collect();
    assert_eq!(events, ["e1", "e2"]);
    let lots = call(
        &app,
        Method::GET,
        "/v1/lots?kind=promotion",
        Some(OWNER_1),
        None,
        None,
    )
    .await;
    ok(&lots);
    assert_eq!(lots.body["items"][0]["remaining"], "30000000");
    let none = call(&app, Method::GET, "/v1/lots", Some(OWNER_2), None, None).await;
    assert_eq!(none.body["totalCount"], 0);
    // No write route is mounted on a model.
    let post = call(
        &app,
        Method::POST,
        "/v1/accounts",
        Some(OPERATOR),
        Some("w"),
        Some(json!({})),
    )
    .await;
    assert!(post.status.is_client_error(), "{}", post.status);
}

fn webhook(hook: &SignedWebhook) -> cratestack::axum::http::Request<cratestack::axum::body::Body> {
    let mut request = cratestack::axum::http::Request::builder()
        .method(Method::POST)
        .uri(adam_treasury_http::WEBHOOK_PATH);
    if let Some(value) = hook.headers.all("vpay-signature").next() {
        request = request.header("vpay-signature", value);
    }
    request
        .body(cratestack::axum::body::Body::from(hook.body.clone()))
        .unwrap()
}

fn now() -> adam_treasury_core::Timestamp {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros();
    adam_treasury_core::Timestamp::from_unix_micros(i64::try_from(micros).unwrap()).unwrap()
}

#[tokio::test]
async fn a_top_up_through_vpay_credits_once_and_a_refund_reverses_it() {
    let Some((store, ledger)) = fresh().await else {
        return;
    };
    let fixture = stand_in::fixture().await;
    let app = app(
        ledger.clone(),
        Some(fixture.provider.clone()),
        store.pool().clone(),
    );
    setup(&app).await;

    let top_up = json!({
        "key": "top-1", "owner": "o1", "currency": "EUR", "label": "main", "amountMicros": "12340000",
        "successUrl": "https://shop.example/paid", "cancelUrl": "https://shop.example/cancel"
    });
    let other = procedure(
        &app,
        "startTopUp",
        Some(OWNER_2),
        Some("t1"),
        top_up.clone(),
    )
    .await;
    assert_eq!(
        other.status,
        StatusCode::FORBIDDEN,
        "o2 tops up only their own accounts"
    );
    let started = procedure(&app, "startTopUp", Some(OWNER_1), Some("t1"), top_up).await;
    ok(&started);
    assert_eq!(started.body["status"], "pending");
    assert!(
        started.body["checkoutUrl"]
            .as_str()
            .unwrap()
            .starts_with("http://checkout.invalid/c/cs_")
    );
    let payment = CreditId::new(started.body["payment"].as_str().unwrap()).unwrap();

    // Paid at vpay; the webhook credits once, and a second delivery replays.
    fixture.pay(&payment).await;
    let first = raw(&app, webhook(&fixture.payment_webhook(&payment, now()))).await;
    ok(&first);
    assert_eq!(
        (
            first.body["outcome"].as_str(),
            first.body["replayed"].as_bool()
        ),
        (Some("credited"), Some(false))
    );
    let second = raw(&app, webhook(&fixture.payment_webhook(&payment, now()))).await;
    assert_eq!(
        (
            second.body["outcome"].as_str(),
            second.body["replayed"].as_bool()
        ),
        (Some("credited"), Some(true))
    );
    // The operator's reconciliation reads it back and books nothing more.
    let reconciled = procedure(
        &app,
        "reconcilePayment",
        Some(OPERATOR),
        Some("r-1"),
        json!({"id": payment.as_str()}),
    )
    .await;
    assert_eq!(reconciled.body["replayed"], true);

    let at = ledger.now().await.unwrap();
    let held = |b: adam_treasury_core::Balance| b.net().micros();
    assert_eq!(
        held(
            ledger
                .balance(
                    &adam_treasury_testkit::fixtures::owner("o1"),
                    &adam_treasury_testkit::fixtures::eur(),
                    at
                )
                .await
                .unwrap()
        ),
        12_340_000
    );

    // A pending refund books nothing; a succeeded one reverses, once.
    let part = Amount::from_micros(2_000_000).unwrap();
    let pending = fixture.refund(&payment, part, RefundStatus::Pending).await;
    let answer = raw(&app, webhook(&fixture.refund_webhook(&pending, now()))).await;
    assert_eq!(answer.body["outcome"], "refund_not_settled");
    let done = fixture
        .refund(&payment, part, RefundStatus::Succeeded)
        .await;
    let answer = raw(&app, webhook(&fixture.refund_webhook(&done, now()))).await;
    assert_eq!(
        (
            answer.body["outcome"].as_str(),
            answer.body["replayed"].as_bool()
        ),
        (Some("reversed"), Some(false))
    );
    let again = procedure(
        &app,
        "reconcileRefund",
        Some(OPERATOR),
        Some("r-2"),
        json!({"id": done.as_str()}),
    )
    .await;
    assert_eq!(again.body["replayed"], true);
    let at = ledger.now().await.unwrap();
    assert_eq!(
        held(
            ledger
                .balance(
                    &adam_treasury_testkit::fixtures::owner("o1"),
                    &adam_treasury_testkit::fixtures::eur(),
                    at
                )
                .await
                .unwrap()
        ),
        10_340_000
    );

    let credits = procedure(
        &app,
        "listCredits",
        Some(OWNER_1),
        None,
        json!({"owner": "o1", "currency": "EUR"}),
    )
    .await;
    assert_eq!(credits.body[0]["source"], "payment");
    assert_eq!(credits.body[0]["creditId"], payment.as_str());
}

fn at_offset(secs: i64) -> String {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros();
    let base = i64::try_from(micros).unwrap() + secs * 1_000_000;
    adam_treasury_core::Timestamp::from_unix_micros(base)
        .unwrap()
        .to_rfc3339_micros()
}

#[tokio::test]
async fn raw_usage_a_price_list_and_the_operators_settings_through_the_api() {
    let Some((store, ledger)) = fresh().await else {
        return;
    };
    let app = app(ledger.clone(), None, store.pool().clone());
    setup(&app).await;

    // Only the operator sets limits, caps and prices.
    let limit = json!({"owner": "o1", "currency": "EUR", "limitMicros": "1000"});
    let as_producer = procedure(
        &app,
        "setDebtLimit",
        Some(PRODUCER),
        Some("l0"),
        limit.clone(),
    )
    .await;
    assert_eq!(as_producer.status, StatusCode::FORBIDDEN);
    ok(&procedure(&app, "setDebtLimit", Some(OPERATOR), Some("l1"), limit).await);
    let cap = json!({"owner": "o1", "currency": "EUR", "member": "m1", "capMicros": "500"});
    ok(&procedure(&app, "setMemberCap", Some(OPERATOR), Some("c1"), cap).await);
    let unknown = json!({"owner": "nobody", "currency": "EUR", "limitMicros": null});
    let refused = procedure(&app, "setDebtLimit", Some(OPERATOR), Some("l2"), unknown).await;
    assert!(refused.text.contains("unknown_account"), "{}", refused.text);

    let from = at_offset(60);
    let yaml = format!(
        "effective_from: \"{from}\"\nmeters:\n  - name: tokens.input\n    unit: token\n    dimensions: [model]\n\
         prices:\n  - meter: tokens.input\n    currency: EUR\n    dimensions: {{ model: example-small }}\n    \
         price_micros: 3\n    per: 2\n"
    );
    let loaded = procedure(
        &app,
        "loadPriceList",
        Some(OPERATOR),
        Some("p1"),
        json!({"yaml": yaml}),
    )
    .await;
    ok(&loaded);
    assert_eq!(loaded.body["replayed"], false);
    let version = loaded.body["version"].as_str().unwrap().to_owned();
    let again = procedure(
        &app,
        "loadPriceList",
        Some(OPERATOR),
        Some("p2"),
        json!({"yaml": yaml}),
    )
    .await;
    assert_eq!(
        (
            again.body["version"].as_str(),
            again.body["replayed"].as_bool()
        ),
        (Some(version.as_str()), Some(true))
    );
    let malformed = procedure(
        &app,
        "loadPriceList",
        Some(OPERATOR),
        Some("p3"),
        json!({"yaml": "prices: ["}),
    )
    .await;
    assert_eq!(
        malformed.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        malformed.text
    );
    assert!(
        malformed.text.contains("malformed_price_list"),
        "{}",
        malformed.text
    );

    let raw = |id: &str, at: &str, dims: Value| {
        json!({"eventId": id, "owner": "o1", "member": "m1", "currency": "EUR", "meter": "tokens.input",
               "quantity": "7", "dimensions": dims, "occurredAt": at})
    };
    let small = json!([{"key": "model", "value": "example-small"}]);
    let before = procedure(
        &app,
        "recordRawUsage",
        Some(PRODUCER),
        Some("r0"),
        json!({"events": [raw("r-early", &at_offset(0), small.clone())]}),
    )
    .await;
    assert!(
        before.text.contains("unpriced_meter") && before.text.contains("r-early"),
        "{}",
        before.text
    );
    let twice = json!([{"key": "model", "value": "example-small"}, {"key": "model", "value": "x"}]);
    let dup = procedure(
        &app,
        "recordRawUsage",
        Some(PRODUCER),
        Some("r1"),
        json!({"events": [raw("r-dup", &at_offset(90), twice)]}),
    )
    .await;
    assert_eq!(dup.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", dup.text);
    let taken = procedure(
        &app,
        "recordRawUsage",
        Some(PRODUCER),
        Some("r2"),
        json!({"events": [raw("r1", &at_offset(90), small)]}),
    )
    .await;
    ok(&taken);
    assert_eq!(taken.body["accepted"], 1);
    while !ledger.drain(100).await.unwrap().decided.is_empty() {}

    // 7 × 3 ÷ 2 = 10.5, half to even: 10. The outcome keeps the rating.
    let outcome = call(
        &app,
        Method::GET,
        "/v1/usage_outcomes/r1",
        Some(OWNER_1),
        None,
        None,
    )
    .await;
    ok(&outcome);
    assert_eq!(outcome.body["amount"], "10");
    assert_eq!(outcome.body["meter"], "tokens.input");
    assert_eq!(outcome.body["quantity"], "7");
    assert_eq!(outcome.body["priceVersion"], version.as_str());
    assert_eq!(
        outcome.body["dimensions"],
        json!({"model": "example-small"})
    );
    let balance = procedure(
        &app,
        "getBalance",
        Some(OWNER_1),
        None,
        json!({"owner": "o1", "currency": "EUR"}),
    )
    .await;
    assert_eq!(balance.body[0]["debtLimitMicros"], "1000");
    assert_eq!(balance.body[0]["debtMicros"], "10");
    assert_eq!(balance.body[0]["pastLimit"], false);
}

/// The owner's decision of 2026-11-27 (ADR 0001, amended, F1 to F4): the deployer's policy decides the verdict of
/// `getAllowed`, a caller cannot choose it, and the numbers are the same whatever it is.
#[tokio::test]
async fn the_deployers_policy_decides_get_allowed_and_not_its_numbers() {
    let Some((store, ledger)) = fresh().await else {
        return;
    };
    let strict = app(ledger.clone(), None, store.pool().clone());
    setup(&strict).await;
    let lenient = app_with(
        ledger.clone(),
        None,
        store.pool().clone(),
        AllowedPolicy {
            debt_limit: RefuseWhen::Above,
            balance: RefuseWhen::Never,
            member_cap: RefuseWhen::Never,
            budget_cap: RefuseWhen::Never,
        },
    );
    // o2 holds nothing, owes nothing, and has a limit of zero and a cap of zero for m1.
    let limit = json!({"owner": "o2", "currency": "EUR", "limitMicros": "0"});
    ok(&procedure(
        &strict,
        "setDebtLimit",
        Some(OPERATOR),
        Some("limit-o2"),
        limit,
    )
    .await);
    let cap = json!({"owner": "o2", "currency": "EUR", "member": "m1", "capMicros": "0"});
    ok(&procedure(&strict, "setMemberCap", Some(OPERATOR), Some("cap-o2"), cap).await);

    let ask = json!({"owner": "o2", "currency": "EUR", "member": "m1"});
    let refused = procedure(&strict, "getAllowed", Some(PRODUCER), None, ask.clone()).await;
    ok(&refused);
    assert_eq!(
        (&refused.body["allowed"], &refused.body["refused"]),
        (&json!(false), &json!("debt_limit")),
        "at_or_above: debt 0 >= limit 0, no special case"
    );
    let allowed = procedure(&lenient, "getAllowed", Some(PRODUCER), None, ask.clone()).await;
    ok(&allowed);
    assert_eq!(
        (&allowed.body["allowed"], &allowed.body["refused"]),
        (&json!(true), &Value::Null),
        "above: 0 is not above 0; balance and member_cap: never"
    );
    // Each check alone, the others `never`: each mode reaches the check it names, and only that one.
    use RefuseWhen::{AtOrAbove, Never};
    for (policy, reason) in [
        ((AtOrAbove, Never, Never), "debt_limit"),
        ((Never, AtOrAbove, Never), "balance"),
        ((Never, Never, AtOrAbove), "member_cap"),
    ] {
        let alone = app_with(
            ledger.clone(),
            None,
            store.pool().clone(),
            AllowedPolicy {
                debt_limit: policy.0,
                balance: policy.1,
                member_cap: policy.2,
                budget_cap: RefuseWhen::Never,
            },
        );
        let answer = procedure(&alone, "getAllowed", Some(PRODUCER), None, ask.clone()).await;
        ok(&answer);
        assert_eq!(
            answer.body["refused"], reason,
            "{policy:?}: {}",
            answer.text
        );
    }
    let facts = |body: &Value| {
        let mut body = body.clone();
        body.as_object_mut().unwrap().remove("allowed");
        body.as_object_mut().unwrap().remove("refused");
        body
    };
    assert_eq!(facts(&refused.body), facts(&allowed.body));
    assert_eq!(
        facts(&allowed.body),
        json!({
            "balanceMicros": "0", "availableMicros": "0", "debtMicros": "0", "debtLimitMicros": "0",
            "pastLimit": false, "memberSpentMicros": "0", "memberCapMicros": "0", "memberRemainingMicros": "0",
            "currency": "EUR", "accountId": "x1"
        })
    );
    // A mode in the request is not an argument of the procedure: never obeyed.
    let mut chosen = ask.clone();
    chosen["debtLimitMode"] = json!("never");
    let answer = procedure(&strict, "getAllowed", Some(PRODUCER), None, chosen).await;
    ok(&answer);
    assert_eq!(answer.body, refused.body, "the caller's choice is ignored");
}

/// `getAllowed` with no currency answers for the currency the ledger would charge (ADR 0017), and names it and the
/// account the draw starts from; raw usage with no currency is charged there. With a currency given, nothing changes
/// but the two names in the answer.
#[tokio::test]
async fn with_no_currency_the_ledger_chooses_and_says_which() {
    let Some((store, ledger)) = fresh().await else {
        return;
    };
    let app = app(ledger.clone(), None, store.pool().clone());
    for (id, owner, currency, label) in [
        ("c-eur", "c1", "EUR", "main"),
        ("c-usd-promo", "c1", "USD", "promo"),
        ("c-usd-main", "c1", "USD", "main"),
    ] {
        ok(&procedure(
            &app,
            "openAccount",
            Some(OPERATOR),
            Some(&format!("open-{id}")),
            json!({"accountId": id, "owner": owner, "currency": currency, "label": label}),
        )
        .await);
    }
    // Money in USD only, on the `main` account: the draw starts there, though `promo` is drawn first when it holds any.
    ok(&procedure(
        &app,
        "grantCredit",
        Some(OPERATOR),
        Some("grant-c-usd"),
        json!({"creditId": "g-c", "source": "promotion", "owner": "c1", "currency": "USD", "label": "main",
               "amountMicros": "100"}),
    )
    .await);
    let chosen = procedure(
        &app,
        "getAllowed",
        Some(PRODUCER),
        None,
        json!({"owner": "c1", "member": "m1"}),
    )
    .await;
    ok(&chosen);
    assert_eq!(
        (
            &chosen.body["allowed"],
            &chosen.body["currency"],
            &chosen.body["accountId"]
        ),
        (&json!(true), &json!("USD"), &json!("c-usd-main")),
        "{}",
        chosen.text
    );
    assert_eq!(chosen.body["availableMicros"], "100");
    // Given EUR: the answer for EUR, as before, refused for its empty balance, and named.
    let given = procedure(
        &app,
        "getAllowed",
        Some(PRODUCER),
        None,
        json!({"owner": "c1", "currency": "EUR", "member": "m1"}),
    )
    .await;
    ok(&given);
    assert_eq!(
        (
            &given.body["refused"],
            &given.body["currency"],
            &given.body["accountId"]
        ),
        (&json!("balance"), &json!("EUR"), &json!("c-eur"))
    );
    // A currency given that the owner has no account in: the numbers are zero, as they always were, and no account.
    let none = procedure(
        &app,
        "getAllowed",
        Some(PRODUCER),
        None,
        json!({"owner": "c2", "currency": "EUR", "member": "m1"}),
    )
    .await;
    ok(&none);
    assert_eq!(
        (&none.body["currency"], &none.body["accountId"]),
        (&json!("EUR"), &Value::Null)
    );
    // No currency and no account at all: nothing to choose, refused.
    let nobody = procedure(
        &app,
        "getAllowed",
        Some(PRODUCER),
        None,
        json!({"owner": "c2", "member": "m1"}),
    )
    .await;
    assert!(nobody.status.is_client_error(), "{}", nobody.text);
    assert!(nobody.text.contains("unknown_account"), "{}", nobody.text);

    // Raw usage with no currency is charged where getAllowed said: USD, at the USD price.
    let list = format!(
        "effective_from: \"{}\"\nmeters:\n  - name: calls\nprices:\n  - {{meter: calls, currency: EUR, price_micros: 2, per: 1}}\n  - {{meter: calls, currency: USD, price_micros: 3, per: 1}}\n",
        at_offset(60)
    );
    ok(&procedure(
        &app,
        "loadPriceList",
        Some(OPERATOR),
        Some("list-c"),
        json!({"yaml": list}),
    )
    .await);
    let occurred = at_offset(90);
    let usage = procedure(
        &app,
        "recordRawUsage",
        Some(PRODUCER),
        Some("raw-c"),
        json!({"events": [{"eventId": "rc1", "owner": "c1", "member": "m1", "meter": "calls", "quantity": "10",
                           "dimensions": [], "occurredAt": occurred}]}),
    )
    .await;
    ok(&usage);
    assert_eq!(usage.body["accepted"], 1);
    while !ledger.drain(100).await.unwrap().decided.is_empty() {}
    let after = procedure(
        &app,
        "getBalance",
        Some(OPERATOR),
        None,
        json!({"owner": "c1", "currency": "USD"}),
    )
    .await;
    ok(&after);
    assert_eq!(
        after.body[0]["ownerAvailableMicros"], "70",
        "{}",
        after.text
    );
}

/// The headers mode on a real ledger (ADR 0016): no token, the owner and the member from the headers, and the same
/// answers as the token mode gives, with the operator named by subject (ADR 0018).
#[tokio::test]
async fn the_headers_mode_serves_the_same_ledger() {
    let Some((store, ledger)) = fresh().await else {
        return;
    };
    let app = headers_app(ledger.clone(), None, store.pool().clone());
    let operator = [("x-edge-sub", OPERATOR_SUBJECT)];
    for (id, owner, label) in [
        ("a1", "o1", "main"),
        ("b1", "o1", "promo"),
        ("x1", "o2", "main"),
    ] {
        ok(&headers_procedure(
            &app,
            "openAccount",
            Some(&format!("h-open-{id}")),
            &operator,
            json!({"accountId": id, "owner": owner, "currency": "EUR", "label": label}),
        )
        .await);
    }
    let person = [("x-account-id", "o1"), ("x-edge-sub", "m1")];
    ok(&headers_procedure(
        &app,
        "grantCredit",
        Some("h-grant"),
        &operator,
        json!({"creditId": "h1", "source": "promotion", "owner": "o1", "currency": "EUR", "label": "main",
               "amountMicros": "5000000"}),
    )
    .await);
    let allowed = headers_procedure(&app, "getAllowed", None, &person, json!({})).await;
    ok(&allowed);
    assert_eq!(
        (
            &allowed.body["allowed"],
            &allowed.body["currency"],
            &allowed.body["accountId"]
        ),
        (&json!(true), &json!("EUR"), &json!("a1"))
    );
    let usage = headers_procedure(
        &app,
        "recordUsage",
        Some("h-usage"),
        &person,
        json!({"events": [{"eventId": "h-e1", "currency": "EUR", "amountMicros": "2000000", "occurredAt": now_text()}]}),
    )
    .await;
    ok(&usage);
    while !ledger.drain(100).await.unwrap().decided.is_empty() {}
    let balance = headers_procedure(
        &app,
        "getBalance",
        None,
        &person,
        json!({"currency": "EUR"}),
    )
    .await;
    ok(&balance);
    let held: i64 = balance.body[0]["ownerAvailableMicros"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(held, 3_000_000, "{}", balance.text);
    // The member the usage was booked to is the subject header's.
    let outcomes = raw(
        &app,
        Request::builder()
            .method(Method::GET)
            .uri("/v1/usage_outcomes/h-e1")
            .header("x-edge-sub", OPERATOR_SUBJECT)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    ok(&outcomes);
    assert_eq!(outcomes.body["member"], "m1", "{}", outcomes.text);
    // The member is not an operator: no operator procedure, and no read of the outcome.
    let refused = headers_procedure(
        &app,
        "grantCredit",
        Some("h-grant-2"),
        &person,
        json!({"creditId": "h2", "source": "promotion", "owner": "o1", "currency": "EUR", "label": "main",
               "amountMicros": "5000000"}),
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    // A caller that names owner o2 reads nothing of o1's.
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

/// The operator lists the open mismatches of top-ups through the API (ADR 0019): two recorded top-ups whose payer
/// altered the amount, and a payment nobody recorded. Only an operator may; the pages are keyset pages that skip and
/// repeat nothing, the filters narrow them, a bad cursor is `422`, and a resolved mismatch leaves the list.
#[tokio::test]
async fn an_operator_lists_the_open_mismatches_a_page_at_a_time() {
    use adam_treasury_core::PaymentProvider;
    use adam_treasury_testkit::payments::{Alteration, request};
    let Some((store, ledger)) = fresh().await else {
        return;
    };
    let fixture = stand_in::fixture().await;
    let app = app(
        ledger.clone(),
        Some(fixture.provider.clone()),
        store.pool().clone(),
    );
    setup(&app).await;
    let list = |token: Option<&'static str>, args: Value| {
        let app = app.clone();
        async move { procedure(&app, "listMismatchedTopUps", token, None, args).await }
    };

    // Nothing is open yet.
    let empty = list(Some(OPERATOR), json!({})).await;
    ok(&empty);
    assert_eq!(empty.body, json!({"items": [], "next": null}));

    // Two recorded top-ups the payer altered before paying, and one payment no top-up was recorded for.
    let mut altered = Vec::new();
    for key in ["list-1", "list-2"] {
        let started = procedure(
            &app,
            "startTopUp",
            Some(OWNER_1),
            Some(key),
            json!({"key": key, "owner": "o1", "currency": "EUR", "label": "main", "amountMicros": "12340000",
                   "successUrl": "https://shop.example/paid", "cancelUrl": "https://shop.example/cancel"}),
        )
        .await;
        ok(&started);
        let payment = CreditId::new(started.body["payment"].as_str().unwrap()).unwrap();
        fixture.alter(&payment, Alteration::Amount).await;
        fixture.pay(&payment).await;
        let hook = raw(&app, webhook(&fixture.payment_webhook(&payment, now()))).await;
        assert_eq!(hook.body["outcome"], "mismatch", "{}", hook.text);
        altered.push(payment);
    }
    let unrecorded = fixture
        .provider
        .create_payment(&request(
            &fixture,
            "never-recorded",
            Amount::from_micros(5_000_000).unwrap(),
        ))
        .await
        .unwrap()
        .payment;
    fixture.pay(&unrecorded).await;
    let hook = raw(&app, webhook(&fixture.payment_webhook(&unrecorded, now()))).await;
    assert_eq!(hook.body["outcome"], "mismatch", "{}", hook.text);

    // Only the operator lists them.
    for token in [Some(OWNER_1), Some(OWNER_2), Some(PRODUCER), None] {
        let refused = list(token, json!({"owner": "o1"})).await;
        assert!(
            matches!(refused.status.as_u16(), 401 | 403),
            "{token:?}: {} {}",
            refused.status,
            refused.text
        );
    }

    let all = list(Some(OPERATOR), json!({})).await;
    ok(&all);
    let items = all.body["items"].as_array().unwrap();
    assert_eq!(all.body["next"], Value::Null);
    let payments: Vec<&str> = items
        .iter()
        .map(|i| i["payment"].as_str().unwrap())
        .collect();
    // Oldest first: the recorded ones in the order they were recorded, then the one marked unrecorded.
    assert_eq!(
        payments,
        [
            altered[0].as_str(),
            altered[1].as_str(),
            unrecorded.as_str()
        ]
    );
    assert_eq!(items[0]["owner"], "o1");
    assert_eq!(items[0]["currency"], "EUR");
    assert_eq!(items[0]["label"], "main");
    // The recorded terms, not what the payer changed it to.
    assert_eq!(items[0]["amountMicros"], "12340000");
    assert_eq!(items[0]["field"], "amount");
    assert_eq!(items[0]["recorded"], true);
    assert_eq!(items[2]["field"], "unrecorded");
    assert_eq!(items[2]["recorded"], false);
    assert!(items[0]["createdAt"].is_string() && items[0]["lastReadAt"].is_string());
    // No key, no resolver, no cursor leaves in a row.
    let mut names: Vec<&str> = items[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "amountMicros",
            "createdAt",
            "currency",
            "field",
            "label",
            "lastReadAt",
            "owner",
            "payment",
            "recorded"
        ]
    );

    // Pages of one: each row once, the cursor of one page is the start of the next, the last page has none.
    let mut seen = Vec::new();
    let mut after = Value::Null;
    for _ in 0..4 {
        let page = list(Some(OPERATOR), json!({"limit": 1, "after": after})).await;
        ok(&page);
        let rows = page.body["items"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{}", page.text);
        seen.push(rows[0]["payment"].as_str().unwrap().to_owned());
        after = page.body["next"].clone();
        if after.is_null() {
            break;
        }
    }
    assert_eq!(seen, payments);
    assert!(after.is_null(), "the third page is the last");

    // Filters: the kind, the owner and the creation window.
    let kind = list(Some(OPERATOR), json!({"field": "unrecorded"})).await;
    ok(&kind);
    assert_eq!(kind.body["items"].as_array().unwrap().len(), 1);
    let owner = list(Some(OPERATOR), json!({"owner": "o2"})).await;
    ok(&owner);
    assert!(owner.body["items"].as_array().unwrap().is_empty());
    let future = list(Some(OPERATOR), json!({"fromTime": at_offset(3600)})).await;
    ok(&future);
    assert!(future.body["items"].as_array().unwrap().is_empty());
    let past = list(Some(OPERATOR), json!({"toTime": at_offset(-3600)})).await;
    ok(&past);
    assert!(past.body["items"].as_array().unwrap().is_empty());
    let window = list(
        Some(OPERATOR),
        json!({"fromTime": at_offset(-3600), "toTime": at_offset(3600)}),
    )
    .await;
    ok(&window);
    assert_eq!(window.body["items"].as_array().unwrap().len(), 3);

    // A bad argument is refused before the database: a cursor nobody answered, an unknown kind, a limit out of range.
    for args in [
        json!({"after": "not-a-cursor"}),
        json!({"after": "12:"}),
        json!({"after": "x:pay"}),
        json!({"field": "price"}),
        json!({"limit": 0}),
        json!({"limit": 201}),
    ] {
        let bad = list(Some(OPERATOR), args.clone()).await;
        assert!(
            matches!(bad.status.as_u16(), 400 | 422),
            "{args}: {} {}",
            bad.status,
            bad.text
        );
    }

    // A resolved mismatch is no longer open.
    let resolved = procedure(
        &app,
        "resolveTopUp",
        Some(OPERATOR),
        Some("list-resolve"),
        json!({"payment": unrecorded.as_str(), "outcome": "dismiss"}),
    )
    .await;
    ok(&resolved);
    let after_resolve = list(Some(OPERATOR), json!({})).await;
    ok(&after_resolve);
    assert_eq!(after_resolve.body["items"].as_array().unwrap().len(), 2);
}

/// A budget over the API (ADR 0020): only a producer or an operator sets one, its owner pays for the members who spend
/// on it, and at its cap the answer says so and names what each member spent.
#[tokio::test]
async fn a_budget_through_the_api() {
    let Some((store, ledger)) = fresh().await else {
        return;
    };
    let app = app(ledger.clone(), None, store.pool().clone());
    setup(&app).await;
    let grant = json!({
        "creditId": "g1", "source": "promotion", "owner": "o1", "currency": "EUR", "label": "promo",
        "amountMicros": "50000000"
    });
    ok(&procedure(&app, "grantCredit", Some(OPERATOR), Some("g1"), grant).await);

    let ask = json!({
        "budget": "shared-1", "owner": "o1", "currency": "EUR", "revision": "1", "reference": "digest-1",
        "member": "m1"
    });
    let unset = procedure(&app, "getBudgetAllowed", Some(PRODUCER), None, ask.clone()).await;
    ok(&unset);
    assert_eq!(
        unset.body,
        json!({"allowed": false, "refused": "budget_unset", "spentMicros": "0", "capMicros": null,
               "memberSpentMicros": "0", "memberCapMicros": null})
    );

    let terms = json!({
        "budget": "shared-1", "owner": "o1", "currency": "EUR", "revision": "1", "reference": "digest-1",
        "capMicros": "10000000", "memberCapMicros": "8000000"
    });
    // Its owner cannot set one: the id is the service's that checked the consent.
    let by_owner = procedure(&app, "setBudget", Some(OWNER_1), Some("s0"), terms.clone()).await;
    assert_eq!(by_owner.status, StatusCode::FORBIDDEN);
    let set = procedure(&app, "setBudget", Some(PRODUCER), Some("s1"), terms.clone()).await;
    ok(&set);
    assert_eq!(set.body, json!({"replayed": false}));
    let again = procedure(&app, "setBudget", Some(PRODUCER), Some("s2"), terms.clone()).await;
    assert_eq!(again.body, json!({"replayed": true}));
    let mut other = terms.clone();
    other["capMicros"] = json!("99000000");
    let conflict = procedure(&app, "setBudget", Some(PRODUCER), Some("s3"), other).await;
    assert_eq!(conflict.status, StatusCode::CONFLICT, "{}", conflict.text);
    assert!(
        conflict.text.contains("budget_revision"),
        "{}",
        conflict.text
    );
    let mut zero = terms;
    zero["revision"] = json!("0");
    let invalid = procedure(&app, "setBudget", Some(PRODUCER), Some("s4"), zero).await;
    assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);

    let at = now_text();
    let events = json!({"events": [
        {"eventId": "e1", "owner": "o1", "member": "m1", "budget": "shared-1", "currency": "EUR",
         "amountMicros": "4000000", "occurredAt": at},
        {"eventId": "e2", "owner": "o1", "member": "m2", "budget": "shared-1", "currency": "EUR",
         "amountMicros": "6000000", "occurredAt": at}
    ]});
    ok(&procedure(&app, "recordUsage", Some(PRODUCER), Some("u1"), events).await);
    while !ledger.drain(100).await.unwrap().decided.is_empty() {}
    let full = procedure(&app, "getBudgetAllowed", Some(PRODUCER), None, ask).await;
    assert_eq!(
        full.body,
        json!({"allowed": false, "refused": "budget_cap", "spentMicros": "10000000",
               "capMicros": "10000000", "memberSpentMicros": "4000000", "memberCapMicros": "8000000"})
    );
    let month = ledger.now().await.unwrap().utc_month();
    let usage = procedure(
        &app,
        "getBudgetUsage",
        Some(OWNER_1),
        None,
        json!({"budget": "shared-1", "owner": "o1", "currency": "EUR", "year": month.year(), "month": month.month()}),
    )
    .await;
    ok(&usage);
    assert_eq!(
        usage.body,
        json!([{"member": "m2", "amountMicros": "6000000"}, {"member": "m1", "amountMicros": "4000000"}])
    );

    // A raw event with a budget names its currency: the ledger must not choose one the budget does not count.
    let raw = json!({"events": [
        {"eventId": "r1", "owner": "o1", "member": "m1", "budget": "shared-1", "meter": "tokens.input",
         "quantity": "1", "dimensions": [], "occurredAt": at}
    ]});
    let refused = procedure(&app, "recordRawUsage", Some(PRODUCER), Some("u2"), raw).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(refused.text.contains("currency"), "{}", refused.text);
}
