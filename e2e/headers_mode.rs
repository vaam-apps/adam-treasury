//! A deployment in the headers mode (ADR 0016): the service verifies no token. A trusted service behind the same
//! network policy forwards the edge's stamp: the owner in `x-account-id`, the person in `x-edge-sub`. It asks
//! whether the person may spend without naming a currency (ADR 0017), sends the usage, and reads the balance back.

use std::time::Duration;

use serde_json::{Value, json};

use crate::support::{
    Answer, EUR, Extra, Service, client, database_url, fresh_database, send, slot,
};

const OWNER: &str = "tenant-hd-0";
const PERSON: &str = "user-hd-0";

async fn call(
    service: &Service,
    name: &str,
    key: Option<&str>,
    stamp: bool,
    args: Value,
) -> Answer {
    let mut request = client()
        .post(format!("{}/v1/$procs/{name}", service.base))
        .header("content-type", "application/json")
        .body(serde_json::to_vec(&json!({ "args": args })).unwrap());
    if let Some(key) = key {
        request = request.header("idempotency-key", key);
    }
    if stamp {
        request = request
            .header("x-account-id", OWNER)
            .header("x-edge-sub", PERSON);
    }
    send(request).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trusted_service_forwards_the_person_and_needs_no_token() {
    let Some(admin) = database_url() else {
        return;
    };
    let _slot = slot().await;
    let url = fresh_database(&admin).await;
    let service = Service::start_trusting_headers(&url, &Extra::default()).await;
    assert!(
        service.log().contains("verifies no token"),
        "the mode is announced: {}",
        service.log()
    );

    // An operator's procedures name their owner in the arguments, with no token.
    call(
        &service,
        "openAccount",
        Some("hd-open"),
        false,
        json!({"accountId": "hd-main", "owner": OWNER, "currency": EUR, "label": "main"}),
    )
    .await
    .ok();
    call(
        &service,
        "grantCredit",
        Some("hd-grant"),
        false,
        json!({"creditId": "hd-g", "source": "promotion", "owner": OWNER, "currency": EUR, "label": "main",
               "amountMicros": "5000000"}),
    )
    .await
    .ok();

    // The gateway's question: the owner and the member come from the stamp, the currency from the ledger.
    let allowed = call(&service, "getAllowed", None, true, json!({}))
        .await
        .ok();
    assert_eq!(allowed.body["allowed"], true, "{}", allowed.text);
    assert_eq!(allowed.body["currency"], EUR);
    assert_eq!(allowed.body["accountId"], "hd-main");

    // Without the stamp and without an owner in the arguments: a clear 400.
    let unnamed = call(
        &service,
        "getAllowed",
        None,
        false,
        json!({"member": PERSON}),
    )
    .await;
    assert_eq!(unnamed.status, 400, "{}", unnamed.text);
    assert!(unnamed.text.contains("x-account-id"), "{}", unnamed.text);
    // The stamp and the arguments disagree: 403.
    let other = call(
        &service,
        "getBalance",
        None,
        true,
        json!({"owner": "someone-else", "currency": EUR}),
    )
    .await;
    assert_eq!(other.status, 403, "{}", other.text);

    // The usage, its owner and member from the stamp.
    let occurred = {
        let micros = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros();
        adam_treasury_core::Timestamp::from_unix_micros(i64::try_from(micros).unwrap())
            .unwrap()
            .to_rfc3339_micros()
    };
    call(
        &service,
        "recordUsage",
        Some("hd-usage"),
        true,
        json!({"events": [{"eventId": "hd-e1", "currency": EUR, "amountMicros": "2000000", "occurredAt": occurred}]}),
    )
    .await
    .ok();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let balance = call(&service, "getBalance", None, true, json!({"currency": EUR}))
            .await
            .ok();
        if balance.body[0]["ownerAvailableMicros"] == "3000000" {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the usage was not drained: {}",
            balance.text
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // Resolving a top-up records who decided: without the subject header, 401.
    let anonymous = call(
        &service,
        "resolveTopUp",
        Some("hd-resolve"),
        false,
        json!({"payment": "pay-none", "outcome": "dismiss"}),
    )
    .await;
    assert_eq!(anonymous.status, 401, "{}", anonymous.text);
}
