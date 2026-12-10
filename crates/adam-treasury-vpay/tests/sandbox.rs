//! The payment conformance cases that need no payer, against a real vpay (a sandbox), through a minted token.
//!
//! **Skipped unless** `VPAY_SANDBOX_URL`, `VPAY_SANDBOX_CLIENT_ID`, `VPAY_SANDBOX_CLIENT_KEY` (the PEM text of the
//! client's RSA private key) and `VPAY_SANDBOX_PAYMENT_METHOD_TYPE` are all set; fails instead when
//! `VPAY_SANDBOX_REQUIRE=1`. Optional: `VPAY_SANDBOX_CURRENCY` (`CODE:EXPONENT`, default `EUR:2`),
//! `VPAY_SANDBOX_WEBHOOK_SECRET` (without it the webhook case is skipped, or fails under `VPAY_SANDBOX_REQUIRE=1`), `VPAY_SANDBOX_KEY_ID`,
//! `VPAY_SANDBOX_TOKEN_URL`, `VPAY_SANDBOX_ASSERTION_AUDIENCE`.
//!
//! Three of the suite's nine cases run: a payment created once per key and read back pending, objects vpay does
//! not know and an amount it cannot hold, and forged, stale and tampered webhooks (when the secret is given). The
//! other four need the payer or the rail to act (`pay`, `cancel`, `refund`, a payment adam-treasury did not ask for),
//! which no client of vpay can do, so they stay on the stand-in. This file is run by the gated workflow
//! `.github/workflows/vpay-sandbox.yml`; until it has run green once, nothing here has been proven against vpay.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use adam_treasury_core::{Amount, CreditId, CurrencyCode, RefundStatus, Timestamp};
use adam_treasury_testkit::payments::{self, ProviderFixture, SignedWebhook};
use adam_treasury_vpay::stand_in::{self, CLIENT_ID, CLIENT_KEY_PEM, SECRET, event, signed};
use adam_treasury_vpay::{
    ClientCredentials, Credential, CurrencyUnit, KeySource, VpayConfig, VpayProvider,
    WebhookSecret, webhook,
};
use serde_json::json;

struct Sandbox {
    provider: VpayProvider,
    currency: CurrencyUnit,
    secret: Option<String>,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// The settings of a run, read through `get` so that a test can give them without touching the process environment.
struct Settings {
    url: String,
    client_id: String,
    key: String,
    method: String,
    currency: String,
    key_id: Option<String>,
    token_url: Option<String>,
    assertion_audience: Option<String>,
    webhook_secret: Option<String>,
}

/// The settings every run needs. `tools/vpay-sandbox.sh` holds the same list and fails before it builds anything.
const REQUIRED: [&str; 4] = [
    "VPAY_SANDBOX_URL",
    "VPAY_SANDBOX_CLIENT_ID",
    "VPAY_SANDBOX_CLIENT_KEY",
    "VPAY_SANDBOX_PAYMENT_METHOD_TYPE",
];

/// The names, never the values, of the required settings that `get` does not give.
fn missing(get: &dyn Fn(&str) -> Option<String>) -> Vec<&'static str> {
    REQUIRED.into_iter().filter(|n| get(n).is_none()).collect()
}

fn settings(get: &dyn Fn(&str) -> Option<String>) -> Option<Settings> {
    let [Some(url), Some(client_id), Some(key), Some(method)] = REQUIRED.map(get) else {
        return None;
    };
    Some(Settings {
        url,
        client_id,
        key,
        method,
        currency: get("VPAY_SANDBOX_CURRENCY").unwrap_or_else(|| "EUR:2".to_owned()),
        key_id: get("VPAY_SANDBOX_KEY_ID"),
        token_url: get("VPAY_SANDBOX_TOKEN_URL"),
        assertion_audience: get("VPAY_SANDBOX_ASSERTION_AUDIENCE"),
        webhook_secret: get("VPAY_SANDBOX_WEBHOOK_SECRET"),
    })
}

fn required() -> bool {
    env("VPAY_SANDBOX_REQUIRE").as_deref() == Some("1")
}

async fn sandbox() -> Option<Sandbox> {
    let Some(settings) = settings(&|n| env(n)) else {
        let names = missing(&|n| env(n)).join(", ");
        assert!(
            !required(),
            "VPAY_SANDBOX_REQUIRE=1 and these settings are missing: {names}"
        );
        eprintln!("skipped: these settings are missing: {names}");
        return None;
    };
    Some(Sandbox::new(settings))
}

impl Sandbox {
    fn new(settings: Settings) -> Self {
        let (code, exponent) = settings
            .currency
            .split_once(':')
            .expect("VPAY_SANDBOX_CURRENCY is CODE:EXPONENT");
        let currency = CurrencyUnit {
            currency: CurrencyCode::new(code).expect("a currency"),
            exponent: exponent.parse().expect("an exponent"),
        };
        let mut credentials =
            ClientCredentials::new(settings.client_id, KeySource::Pem(settings.key));
        credentials.key_id = settings.key_id;
        credentials.token_url = settings.token_url;
        credentials.assertion_audience = settings.assertion_audience;
        let secret = settings.webhook_secret;
        let config = VpayConfig {
            base_url: settings.url,
            credential: Credential::ClientCredentials(credentials),
            webhook_secrets: vec![
                WebhookSecret::new(
                    secret
                        .clone()
                        .unwrap_or_else(|| "whsec_not_given".to_owned()),
                )
                .unwrap(),
            ],
            webhook_tolerance_secs: webhook::DEFAULT_TOLERANCE_SECS,
            currencies: vec![currency.clone()],
            payment_method_types: vec![settings.method],
            timeout: Duration::from_secs(30),
        };
        Self {
            provider: VpayProvider::new(config).expect("a usable configuration"),
            currency,
            secret,
        }
    }
}

const NEEDS_A_PAYER: &str = "needs the payer or the rail to act: not available against a sandbox";

impl ProviderFixture for Sandbox {
    type Provider = VpayProvider;

    fn provider(&self) -> &VpayProvider {
        &self.provider
    }

    fn currency(&self) -> CurrencyCode {
        self.currency.currency.clone()
    }

    fn amount(&self) -> Amount {
        // 12.34 major units, as micro-units; a currency of exponent below 2 holds 12 instead.
        Amount::from_micros(if self.currency.exponent >= 2 {
            12_340_000
        } else {
            12_000_000
        })
        .unwrap()
    }

    fn inexact_amount(&self) -> Option<Amount> {
        (self.currency.exponent < 6).then(|| Amount::from_micros(12_000_001).unwrap())
    }

    fn tolerance_micros(&self) -> i64 {
        i64::from(webhook::DEFAULT_TOLERANCE_SECS) * 1_000_000
    }

    async fn pay(&self, _: &CreditId) {
        panic!("{NEEDS_A_PAYER}");
    }

    async fn cancel(&self, _: &CreditId) {
        panic!("{NEEDS_A_PAYER}");
    }

    async fn alter(&self, _: &CreditId, _: payments::Alteration) {
        panic!("{NEEDS_A_PAYER}");
    }

    async fn refund(&self, _: &CreditId, _: Amount, _: RefundStatus) -> CreditId {
        panic!("{NEEDS_A_PAYER}");
    }

    async fn foreign_payment(&self) -> CreditId {
        panic!("{NEEDS_A_PAYER}");
    }

    fn payment_webhook(&self, payment: &CreditId, at: Timestamp) -> SignedWebhook {
        let body = event(
            "payment_intent.succeeded",
            json!({"id": payment.as_str(), "object": "payment_intent", "status": "succeeded"}),
        );
        signed(body, at, self.secret.as_deref().expect("a webhook secret"))
    }

    fn refund_webhook(&self, refund: &CreditId, at: Timestamp) -> SignedWebhook {
        let body = event(
            "charge.refunded",
            json!({"id": refund.as_str(), "object": "refund", "status": "pending"}),
        );
        signed(body, at, self.secret.as_deref().expect("a webhook secret"))
    }

    fn other_webhook(&self, at: Timestamp) -> SignedWebhook {
        let body = event(
            "customer.created",
            json!({"id": "cus_1", "object": "customer"}),
        );
        signed(body, at, self.secret.as_deref().expect("a webhook secret"))
    }

    fn forged_webhook(&self, payment: &CreditId, at: Timestamp) -> SignedWebhook {
        let body = event(
            "payment_intent.succeeded",
            json!({"id": payment.as_str(), "object": "payment_intent"}),
        );
        signed(body, at, "whsec_someone_else")
    }

    fn sign(&self, body: &[u8], at: Timestamp) -> SignedWebhook {
        signed(
            body.to_vec(),
            at,
            self.secret.as_deref().expect("a webhook secret"),
        )
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_payment_is_created_once_per_key_and_read_back_pending() {
    if let Some(fixture) = sandbox().await {
        payments::a_payment_is_created_once_per_key_and_read_back_pending(fixture).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_objects_and_inexact_amounts_are_refused() {
    if let Some(fixture) = sandbox().await {
        payments::unknown_objects_and_inexact_amounts_are_refused(fixture).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forged_stale_or_tampered_webhook_is_refused() {
    match sandbox().await {
        Some(fixture) if fixture.secret.is_some() => {
            payments::a_forged_stale_or_tampered_webhook_is_refused(fixture).await;
        }
        Some(_) => {
            assert!(
                !required(),
                "VPAY_SANDBOX_REQUIRE=1 and VPAY_SANDBOX_WEBHOOK_SECRET is missing"
            );
            eprintln!("skipped: VPAY_SANDBOX_WEBHOOK_SECRET is not set");
        }
        None => {}
    }
}

// The cases above, and the settings they read, run in normal CI against the stand-in: the same three functions
// through the same `Sandbox`, with the settings the stand-in registers. This proves the script and its wiring, not
// vpay.

async fn on_the_stand_in() -> Sandbox {
    let stand_in = stand_in::start().await;
    let values = [
        ("VPAY_SANDBOX_URL", stand_in.base_url.clone()),
        ("VPAY_SANDBOX_CLIENT_ID", CLIENT_ID.to_owned()),
        ("VPAY_SANDBOX_CLIENT_KEY", CLIENT_KEY_PEM.to_owned()),
        ("VPAY_SANDBOX_PAYMENT_METHOD_TYPE", "test_rail".to_owned()),
        ("VPAY_SANDBOX_WEBHOOK_SECRET", SECRET.to_owned()),
    ];
    let given = settings(&|n| values.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone()))
        .expect("every required setting is given");
    Sandbox::new(given)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_three_sandbox_cases_pass_against_the_stand_in() {
    payments::a_payment_is_created_once_per_key_and_read_back_pending(on_the_stand_in().await)
        .await;
    payments::unknown_objects_and_inexact_amounts_are_refused(on_the_stand_in().await).await;
    payments::a_forged_stale_or_tampered_webhook_is_refused(on_the_stand_in().await).await;
}

#[test]
fn the_missing_settings_are_named_and_never_their_values() {
    let none = |_: &str| None;
    assert_eq!(missing(&none), REQUIRED.to_vec());
    assert!(settings(&none).is_none());
    let some = |n: &str| (n == "VPAY_SANDBOX_URL").then(|| "http://x.invalid".to_owned());
    assert_eq!(
        missing(&some),
        vec![
            "VPAY_SANDBOX_CLIENT_ID",
            "VPAY_SANDBOX_CLIENT_KEY",
            "VPAY_SANDBOX_PAYMENT_METHOD_TYPE"
        ]
    );
}
