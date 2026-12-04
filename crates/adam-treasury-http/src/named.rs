//! The models' currencies and labels, by name (ADR 0013).
//!
//! The database holds a currency and an account label as a number. The API speaks ISO 4217 codes and label names. The
//! procedures map them in their own bodies. The models `Account`, `Lot` and `UsageOutcome` are served by CrateStack's
//! generated routes straight from SQL (`ob_account_api` and `ob_usage_outcome_api` show a number as text), so the
//! mapping for them is this layer, outside the generated router:
//!
//! - a `GET`'s `currency` and `label` query parameters are names; they become the numbers the views hold, and a name the
//!   configuration does not list becomes `0`, which no row has, so the answer is empty, as it was for an unknown name;
//! - the JSON answer's `currency` and `label` fields, wherever they are, hold numbers as text; they become names.
//!
//! It holds no rule of the ledger. It only turns what the configuration says one way or the other.

use std::sync::Arc;

use adam_treasury_core::{AccountLabel, CurrencyCode, CurrencyNumber, LabelNumber, LedgerConfig};
use cratestack::axum::body::{Body, to_bytes};
use cratestack::axum::extract::{Request, State};
use cratestack::axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use cratestack::axum::http::{Method, Uri};
use cratestack::axum::middleware::Next;
use cratestack::axum::response::Response;
use serde_json::Value;

/// The largest answer the layer reads to rewrite. A page of rows is far below it; a larger answer goes out as it is.
const MAX_ANSWER_BYTES: usize = 8 * 1024 * 1024;

/// The route prefixes, inside `/v1`, of the models whose rows carry a currency or a label.
const MODELS: [&str; 3] = ["/accounts", "/usage_outcomes", "/lots"];

fn is_model(path: &str) -> bool {
    MODELS.iter().any(|m| {
        path == *m
            || path
                .strip_prefix(m)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// A `currency` or `label` parameter's name as the text of its number; `0` for what the configuration does not list.
fn number_of(config: &LedgerConfig, key: &str, value: &str) -> String {
    let number = match key {
        "currency" => CurrencyCode::new(value)
            .ok()
            .and_then(|code| config.currency_number(&code))
            .map_or(0, CurrencyNumber::get),
        _ => AccountLabel::new(value)
            .ok()
            .and_then(|name| config.label_number(&name))
            .map_or(0, LabelNumber::get),
    };
    number.to_string()
}

/// `query` with each `currency` and `label` value turned into its number.
fn query_numbers(config: &LedgerConfig, query: &str) -> String {
    query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((key @ ("currency" | "label"), value)) => {
                format!("{key}={}", number_of(config, key, value))
            }
            _ => pair.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// `value` with every `currency` and `label` string that holds a number turned into its name. A number the
/// configuration does not list is left as it is: it cannot be one the service wrote.
fn name_numbers_in(config: &LedgerConfig, value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                let named = match (key.as_str(), &*field) {
                    ("currency", Value::String(text)) => text
                        .parse::<i16>()
                        .ok()
                        .and_then(CurrencyNumber::from_smallint)
                        .and_then(|number| config.currency_code(number))
                        .map(|code| code.as_str().to_owned()),
                    ("label", Value::String(text)) => text
                        .parse::<i16>()
                        .ok()
                        .and_then(LabelNumber::from_smallint)
                        .and_then(|number| config.label_name(number))
                        .map(|name| name.as_str().to_owned()),
                    _ => None,
                };
                match named {
                    Some(name) => *field = Value::String(name),
                    None => name_numbers_in(config, field),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                name_numbers_in(config, item);
            }
        }
        _ => {}
    }
}

/// The JSON `body` with its numbers named, or `None` when it is not JSON.
fn named_body(config: &LedgerConfig, body: &[u8]) -> Option<Vec<u8>> {
    let mut value: Value = serde_json::from_slice(body).ok()?;
    name_numbers_in(config, &mut value);
    serde_json::to_vec(&value).ok()
}

/// The layer: names in, numbers to the models' SQL; numbers out, names to the caller.
pub(crate) async fn name_numbers(
    State(config): State<Arc<LedgerConfig>>,
    mut request: Request,
    next: Next,
) -> Response {
    if request.method() != Method::GET || !is_model(request.uri().path()) {
        return next.run(request).await;
    }
    if let Some(query) = request.uri().query() {
        let target = format!("{}?{}", request.uri().path(), query_numbers(&config, query));
        if let Ok(uri) = target.parse::<Uri>() {
            *request.uri_mut() = uri;
        }
    }
    let response = next.run(request).await;
    let json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("json"));
    if !json || !response.status().is_success() {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, MAX_ANSWER_BYTES).await else {
        // Too large to rewrite, or unreadable: nothing of it can be sent.
        return Response::builder()
            .status(cratestack::axum::http::StatusCode::INTERNAL_SERVER_ERROR)
            .body(Body::empty())
            .unwrap_or_default();
    };
    let out = named_body(&config, &bytes).unwrap_or_else(|| bytes.to_vec());
    parts.headers.remove(CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(out))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use adam_treasury_core::{CurrencyEntry, LabelEntry, LotOrder};

    use super::*;

    fn config() -> LedgerConfig {
        let eur = CurrencyEntry {
            number: CurrencyNumber::new(1).unwrap(),
            code: CurrencyCode::new("EUR").unwrap(),
            exponent: 2,
        };
        let main = LabelEntry {
            number: LabelNumber::new(7).unwrap(),
            name: AccountLabel::new("main").unwrap(),
        };
        LedgerConfig::new(vec![eur], vec![main], LotOrder::default()).unwrap()
    }

    #[test]
    fn only_the_models_are_rewritten() {
        for path in ["/accounts", "/accounts/a1", "/usage_outcomes", "/lots/x"] {
            assert!(is_model(path), "{path}");
        }
        for path in ["/$procs/getBalance", "/accountsx", "/"] {
            assert!(!is_model(path), "{path}");
        }
    }

    #[test]
    fn a_name_in_a_query_becomes_its_number_and_an_unknown_one_becomes_zero() {
        let config = config();
        assert_eq!(
            query_numbers(&config, "owner=o1&currency=EUR&label=main&limit=5"),
            "owner=o1&currency=1&label=7&limit=5"
        );
        assert_eq!(
            query_numbers(&config, "currency=GBP&label=gone"),
            "currency=0&label=0"
        );
        assert_eq!(query_numbers(&config, "fields=currency"), "fields=currency");
    }

    #[test]
    fn a_number_in_an_answer_becomes_its_name_wherever_it_is() {
        let config = config();
        let mut value: Value = serde_json::from_str(
            r#"{"items":[{"owner":"o1","currency":"1","label":"7","amount":"5"},
                {"currency":"9","account":{"label":"7"}}],"totalCount":2}"#,
        )
        .unwrap();
        name_numbers_in(&config, &mut value);
        assert_eq!(value["items"][0]["currency"], "EUR");
        assert_eq!(value["items"][0]["label"], "main");
        assert_eq!(value["items"][0]["amount"], "5");
        // A number the file does not list, or one nested in a relation.
        assert_eq!(value["items"][1]["currency"], "9");
        assert_eq!(value["items"][1]["account"]["label"], "main");
    }
}
