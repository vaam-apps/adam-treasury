//! The stand-ins of the end-to-end example, in one process: an identity provider that issues JWTs, a payment provider
//! that speaks vpay's API, and a control API that plays the payer and the tokens' requester.
//!
//! Both doubles are the ones the repository's own tests use (`adam_treasury_jwt::test_issuer`,
//! `adam_treasury_vpay::stand_in`), unchanged but for the address they listen on. **Test code**: it signs with keys that
//! are public, and no shipping binary links it.
//!
//! Three listeners:
//!
//! - the issuer (`--issuer-port`): the discovery document and the JWKS the service verifies tokens against;
//! - vpay (`--vpay-port`): `/v1` as the adapter calls it;
//! - the control API (`--control-port`), for the example's script:
//!   - `GET /token?sub=<subject>&roles=<a,b>`: a token the issuer signs, as plain text;
//!   - `POST /pay {"payment": id}`: the payer pays; vpay sends its signed webhook to `--webhook-url`;
//!   - `POST /alter {"payment": id, "amountMinor": n}`: the payer changes the amount at the provider;
//!   - `POST /refund {"payment": id, "amountMinor": n, "status": "succeeded"}`: the provider refunds; its webhook is sent;
//!   - `GET /seen`: what the service asked vpay, one line per call, without a body or a token.
//!
//! Both URLs the service is told (`auth.issuer`, `vpay.base_url`) are loopback addresses: the service refuses plain
//! `http` to anything else.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use adam_treasury_core::Timestamp;
use adam_treasury_jwt::test_issuer::TestIssuer;
use adam_treasury_vpay::stand_in::{self, Intent, RefundRow, SECRET, Shared};
use anyhow::{Context, Result};
use axum::Json;
use axum::Router;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use clap::Parser;
use serde::Deserialize;
use serde_json::{Value, json};

/// The stand-ins of the end-to-end example.
#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// The address to listen on: 127.0.0.1 on one machine, 0.0.0.0 in a container whose ports are published.
    #[arg(long, default_value = "127.0.0.1")]
    bind: String,
    /// The identity provider's port.
    #[arg(long, default_value_t = 9100)]
    issuer_port: u16,
    /// The payment provider's port.
    #[arg(long, default_value_t = 9200)]
    vpay_port: u16,
    /// The control API's port.
    #[arg(long, default_value_t = 9300)]
    control_port: u16,
    /// Where vpay sends its webhooks: the service's `POST /webhooks/payments`.
    #[arg(long, default_value = "http://127.0.0.1:8080/webhooks/payments")]
    webhook_url: String,
}

struct App {
    issuer: TestIssuer,
    vpay: Shared,
    http: reqwest::Client,
    webhook_url: String,
    refunds: AtomicU32,
}

/// A refusal of the control API: a status and a sentence.
struct Refusal(StatusCode, String);

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

fn now() -> Result<Timestamp, Refusal> {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| Refusal(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .as_micros();
    i64::try_from(micros)
        .ok()
        .and_then(|m| Timestamp::from_unix_micros(m).ok())
        .ok_or_else(|| Refusal(StatusCode::INTERNAL_SERVER_ERROR, "the clock".to_owned()))
}

#[derive(Deserialize)]
struct TokenQuery {
    sub: String,
    #[serde(default)]
    roles: String,
}

/// A token the issuer signs: the identity provider's job.
async fn token(State(app): State<Arc<App>>, Query(q): Query<TokenQuery>) -> String {
    let roles: Vec<&str> = q.roles.split(',').filter(|r| !r.is_empty()).collect();
    app.issuer.token(&q.sub, &roles)
}

/// Sends vpay's signed webhook for `kind` and `object` to the service, as vpay would, and reports its answer.
async fn deliver(app: &App, kind: &str, object: Value) -> Result<Value, Refusal> {
    let hook = stand_in::signed(stand_in::event(kind, object), now()?, SECRET);
    let mut request = app
        .http
        .post(&app.webhook_url)
        .header("content-type", "application/json")
        .body(hook.body);
    if let Some(signature) = hook.headers.all("vpay-signature").next() {
        request = request.header("vpay-signature", signature);
    }
    let response = request
        .send()
        .await
        .map_err(|e| Refusal(StatusCode::BAD_GATEWAY, format!("the service: {e}")))?;
    let status = response.status().as_u16();
    let text = response
        .text()
        .await
        .map_err(|e| Refusal(StatusCode::BAD_GATEWAY, e.to_string()))?;
    let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
    Ok(json!({ "status": status, "body": body }))
}

#[derive(Deserialize)]
struct PayBody {
    payment: String,
    /// Send the webhook too (the default). `false` is a payer who paid and a provider whose webhook never came.
    #[serde(default = "yes")]
    webhook: bool,
}

const fn yes() -> bool {
    true
}

/// The payer pays at vpay: the payment succeeds, and vpay sends its webhook.
async fn pay(
    State(app): State<Arc<App>>,
    Json(body): Json<PayBody>,
) -> Result<Json<Value>, Refusal> {
    let known = app.vpay.with(|vpay| {
        vpay.intents.get_mut(&body.payment).map(|intent| {
            intent.status = "succeeded";
        })
    });
    if known.is_none() {
        return Err(Refusal(StatusCode::NOT_FOUND, "no such payment".to_owned()));
    }
    let webhook = if body.webhook {
        Some(
            deliver(
                &app,
                "payment_intent.succeeded",
                json!({"id": body.payment, "object": "payment_intent", "status": "succeeded"}),
            )
            .await?,
        )
    } else {
        None
    };
    Ok(Json(
        json!({ "payment": body.payment, "status": "succeeded", "webhook": webhook }),
    ))
}

#[derive(Deserialize)]
struct AlterBody {
    payment: String,
    #[serde(rename = "amountMinor")]
    amount_minor: i64,
}

/// The payer changes what the payment is for, at the provider.
async fn alter(
    State(app): State<Arc<App>>,
    Json(body): Json<AlterBody>,
) -> Result<Json<Value>, Refusal> {
    let known = app.vpay.with(|vpay| {
        vpay.intents
            .get_mut(&body.payment)
            .map(|intent: &mut Intent| {
                intent.amount = body.amount_minor;
            })
    });
    known.ok_or_else(|| Refusal(StatusCode::NOT_FOUND, "no such payment".to_owned()))?;
    Ok(Json(
        json!({ "payment": body.payment, "amountMinor": body.amount_minor }),
    ))
}

#[derive(Deserialize)]
struct RefundBody {
    payment: String,
    #[serde(rename = "amountMinor")]
    amount_minor: i64,
    #[serde(default = "succeeded")]
    status: String,
}

fn succeeded() -> String {
    "succeeded".to_owned()
}

/// The provider refunds part of a payment, and sends its webhook.
async fn refund(
    State(app): State<Arc<App>>,
    Json(body): Json<RefundBody>,
) -> Result<Json<Value>, Refusal> {
    let status = match body.status.as_str() {
        "pending" => "pending",
        "succeeded" => "succeeded",
        "failed" => "failed",
        other => {
            return Err(Refusal(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("a refund is pending, succeeded or failed, not {other}"),
            ));
        }
    };
    let id = format!(
        "re_example_{:04}",
        app.refunds.fetch_add(1, Ordering::Relaxed) + 1
    );
    let created = app.vpay.with(|vpay| {
        let currency = vpay.intents.get(&body.payment)?.currency.clone();
        vpay.refunds.insert(
            id.clone(),
            RefundRow {
                id: id.clone(),
                payment_intent: body.payment.clone(),
                amount: body.amount_minor,
                currency,
                status,
            },
        );
        Some(())
    });
    created.ok_or_else(|| Refusal(StatusCode::NOT_FOUND, "no such payment".to_owned()))?;
    let webhook = deliver(
        &app,
        "charge.refunded",
        json!({"id": id, "object": "refund", "status": status}),
    )
    .await?;
    Ok(Json(
        json!({ "refund": id, "status": status, "webhook": webhook }),
    ))
}

/// What the service asked vpay: method and path, the order it asked in. No body, no token.
async fn seen(State(app): State<Arc<App>>) -> Json<Value> {
    let calls = app.vpay.read(|vpay| {
        vpay.seen
            .iter()
            .map(|s| format!("{} {}", s.method, s.path))
            .collect::<Vec<_>>()
    });
    Json(json!(calls))
}

async fn healthz() -> &'static str {
    "ok"
}

#[tokio::main]
async fn main() -> Result<()> {
    // reqwest is built without a crypto provider of its own; rustls uses ring.
    // rustls 0.23.48 deprecates the ring provider for lacking post-quantum key exchange. ring is the one provider this
    // workspace allows (no aws-lc-rs, see Cargo.toml), and rustls has no other public way to build it.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let args = Args::parse();
    let bind = |port: u16| format!("{}:{port}", args.bind);
    let issuer = TestIssuer::start_at(
        &bind(args.issuer_port),
        Some(&format!("http://127.0.0.1:{}", args.issuer_port)),
    )
    .await;
    let vpay = stand_in::start_at(
        &bind(args.vpay_port),
        Some(&format!("http://127.0.0.1:{}", args.vpay_port)),
    )
    .await;
    println!("issuer {}", issuer.issuer);
    println!("vpay {}", vpay.base_url);
    let app = Arc::new(App {
        issuer,
        vpay: vpay.state,
        http: reqwest::Client::new(),
        webhook_url: args.webhook_url,
        refunds: AtomicU32::new(0),
    });
    let router = Router::new()
        .route("/healthz", get(healthz))
        .route("/token", get(token))
        .route("/pay", post(pay))
        .route("/alter", post(alter))
        .route("/refund", post(refund))
        .route("/seen", get(seen))
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(bind(args.control_port))
        .await
        .context("the control port")?;
    println!("control http://{}", listener.local_addr()?);
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    /// The two files the example's compose mounts hold the stand-in's public test constants.
    #[test]
    fn the_mounted_files_are_the_stand_ins_constants() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/files");
        let token = std::fs::read_to_string(format!("{dir}/vpay-token")).unwrap();
        let secrets = std::fs::read_to_string(format!("{dir}/vpay-webhook-secrets")).unwrap();
        assert_eq!(token.trim(), adam_treasury_vpay::stand_in::TOKEN);
        assert_eq!(secrets.trim(), adam_treasury_vpay::stand_in::SECRET);
    }
}
