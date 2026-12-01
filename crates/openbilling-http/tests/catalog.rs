//! The API catalogue (ADR 0015, RFC 9727), in process, with no database: the headers, the methods, the cache, the
//! rules of the `catalog` block, and that the route needs no credential while the real API stays closed.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use cratestack::axum::Router;
use cratestack::axum::http::{Method, StatusCode};
use openbilling_core::{Classify, ErrorClass};
use openbilling_http::catalog::{Catalog, CatalogSection, WELL_KNOWN_PATH};
use serde_json::{Value, json};
use support::{DownLedger, app, call, unreachable_pool};

fn section(value: Value) -> CatalogSection {
    serde_json::from_value(value).expect("the block has the catalogue's shape")
}

fn example() -> Value {
    json!({
        "baseUrl": "https://api.example.test",
        "apis": [{
            "anchor": "/v1/responses",
            "title": "Responses API",
            "serviceDoc": [{"href": "https://docs.example.test/responses", "type": "text/html"}],
            "status": [{"href": "/readyz"}],
            "serviceMeta": [{"href": "/v1/models", "type": "application/json", "title": "Model list"}],
        }],
    })
}

fn catalog() -> Catalog {
    Catalog::from_section(&section(example())).expect("the example is sound")
}

/// The API as the service mounts it, with the catalogue merged beside it as `serve` does.
fn served() -> Router {
    app(DownLedger, None, unreachable_pool()).merge(catalog().router())
}

/// The messages of the refusals `value` earns, one for each broken rule.
fn refusals(value: Value) -> Vec<String> {
    Catalog::from_section(&section(value))
        .expect_err("the block breaks a rule")
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[tokio::test]
async fn the_catalogue_is_a_linkset_with_the_profile_and_the_headers_of_the_reference() {
    let answer = call(&served(), Method::GET, WELL_KNOWN_PATH, None, None, None).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(
        answer.headers["content-type"],
        "application/linkset+json; profile=\"https://www.rfc-editor.org/info/rfc9727\""
    );
    assert_eq!(
        answer.headers["link"],
        "<https://api.example.test/.well-known/api-catalog>; rel=\"api-catalog\""
    );
    assert_eq!(answer.headers["cache-control"], "public, max-age=300");
    assert_eq!(answer.headers["x-content-type-options"], "nosniff");
    assert!(answer.headers["etag"].to_str().unwrap().starts_with('"'));
    assert_eq!(
        answer.headers["content-length"].to_str().unwrap(),
        catalog().body().len().to_string()
    );
    let document: Value = serde_json::from_str(&answer.text).unwrap();
    assert_eq!(
        document,
        json!({"linkset": [
            {"anchor": "https://api.example.test/.well-known/api-catalog",
             "item": [{"href": "https://api.example.test/v1/responses", "title": "Responses API"}]},
            {"anchor": "https://api.example.test/v1/responses",
             "service-doc": [{"href": "https://docs.example.test/responses", "type": "text/html"}],
             "status": [{"href": "https://api.example.test/readyz"}],
             "service-meta": [{"href": "https://api.example.test/v1/models",
                               "type": "application/json", "title": "Model list"}]},
        ]})
    );
}

#[tokio::test]
async fn head_has_the_headers_of_get_and_no_body() {
    let app = served();
    let get = call(&app, Method::GET, WELL_KNOWN_PATH, None, None, None).await;
    let head = call(&app, Method::HEAD, WELL_KNOWN_PATH, None, None, None).await;
    assert_eq!(head.status, StatusCode::OK);
    assert!(head.text.is_empty());
    for name in [
        "content-type",
        "link",
        "cache-control",
        "etag",
        "content-length",
    ] {
        assert_eq!(head.headers[name], get.headers[name], "{name}");
    }
}

#[tokio::test]
async fn a_matching_etag_is_a_304_with_no_body_and_a_stale_one_is_a_200() {
    let app = served();
    let first = call(&app, Method::GET, WELL_KNOWN_PATH, None, None, None).await;
    let etag = first.headers["etag"].to_str().unwrap().to_owned();
    for header in [
        etag.clone(),
        format!("W/{etag}"),
        format!("\"other\", {etag}"),
        "*".to_owned(),
    ] {
        let request = cratestack::axum::http::Request::builder()
            .uri(WELL_KNOWN_PATH)
            .header("if-none-match", header.as_str())
            .body(cratestack::axum::body::Body::empty())
            .unwrap();
        let answer = tower::ServiceExt::oneshot(app.clone(), request)
            .await
            .unwrap();
        assert_eq!(answer.status(), StatusCode::NOT_MODIFIED, "{header}");
        assert_eq!(answer.headers()["etag"], etag.as_str());
        assert!(answer.headers().contains_key("link"));
        assert!(answer.headers().contains_key("cache-control"));
        let body = cratestack::axum::body::to_bytes(answer.into_body(), 1024)
            .await
            .unwrap();
        assert!(body.is_empty());
    }
    let request = cratestack::axum::http::Request::builder()
        .uri(WELL_KNOWN_PATH)
        .header("if-none-match", "\"stale\"")
        .body(cratestack::axum::body::Body::empty())
        .unwrap();
    let answer = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
}

#[tokio::test]
async fn any_other_method_is_a_405_that_names_get_and_head() {
    let app = served();
    for method in [
        Method::POST,
        Method::PUT,
        Method::PATCH,
        Method::DELETE,
        Method::OPTIONS,
    ] {
        let answer = call(&app, method.clone(), WELL_KNOWN_PATH, None, None, None).await;
        assert_eq!(answer.status, StatusCode::METHOD_NOT_ALLOWED, "{method}");
        assert_eq!(answer.headers["allow"], "GET, HEAD", "{method}");
    }
}

#[tokio::test]
async fn the_catalogue_needs_no_credential_while_the_api_stays_closed() {
    let app = served();
    let public = call(&app, Method::GET, WELL_KNOWN_PATH, None, None, None).await;
    assert_eq!(public.status, StatusCode::OK);
    let private = call(&app, Method::GET, "/v1/accounts", None, None, None).await;
    assert_eq!(private.status, StatusCode::UNAUTHORIZED);
    // A token changes nothing for the catalogue: it is the same answer.
    let with_token = call(
        &app,
        Method::GET,
        WELL_KNOWN_PATH,
        Some("not-a-token"),
        None,
        None,
    )
    .await;
    assert_eq!(with_token.status, StatusCode::OK);
    assert_eq!(with_token.text, public.text);
}

#[test]
fn the_same_block_gives_the_same_etag_and_a_change_gives_another() {
    let again = catalog();
    assert_eq!(again.body(), catalog().body());
    let mut changed = example();
    changed["apis"][0]["title"] = json!("Responses API v2");
    assert_ne!(
        Catalog::from_section(&section(changed)).unwrap().body(),
        again.body()
    );
}

#[test]
fn max_age_is_the_files_within_its_range() {
    let mut value = example();
    value["maxAgeSecs"] = json!(60);
    assert!(Catalog::from_section(&section(value)).is_ok());
    for bad in [0, 86_401] {
        let mut value = example();
        value["maxAgeSecs"] = json!(bad);
        assert_eq!(
            refusals(value),
            ["catalog.maxAgeSecs: expected a whole number of seconds between 1 and 86400"]
        );
    }
}

#[test]
fn an_operator_path_credentials_or_a_fragment_are_refused_naming_the_key_and_never_the_value() {
    let cases = [
        ("/admin/status", "names an internal path"),
        ("/v1/Internal/health", "names an internal path"),
        ("/metrics", "names an internal path"),
        ("/debug/vars", "names an internal path"),
        ("/pprof/heap", "names an internal path"),
        ("/actuator/health", "names an internal path"),
        (
            "https://user:secret@host.example.test/readyz",
            "must not carry credentials",
        ),
        ("/readyz#zzfrag", "must not carry a fragment"),
        (
            "ftp://host.example.test/readyz",
            "expected an absolute http(s) URL or a /path",
        ),
        ("", "must not be empty"),
    ];
    for (href, reason) in cases {
        let mut value = example();
        value["apis"][0]["status"] = json!([{"href": href}]);
        let messages = refusals(value);
        assert_eq!(messages.len(), 1, "{href}: {messages:?}");
        assert!(
            messages[0].starts_with("catalog.apis[0].status[0].href: "),
            "{messages:?}"
        );
        assert!(messages[0].contains(reason), "{href}: {messages:?}");
        for secret in ["secret", "zzfrag", "admin", "Internal"] {
            assert!(
                !messages[0].contains(secret),
                "the value leaked: {messages:?}"
            );
        }
    }
}

#[test]
fn the_anchor_the_origin_and_the_required_relations_are_checked() {
    let mut value = example();
    value["apis"][0]["anchor"] = json!("/v1?x=1");
    assert_eq!(
        refusals(value),
        ["catalog.apis[0].anchor: must not carry a query"]
    );

    let mut value = example();
    value["apis"][0]["anchor"] = json!("/internal/v1");
    assert!(refusals(value)[0].starts_with("catalog.apis[0].anchor: names an internal path"));

    for base in [
        "https://host.example.test/path",
        "https://u:p@host.example.test",
        "not a url",
    ] {
        let mut value = example();
        value["baseUrl"] = json!(base);
        let messages = refusals(value);
        assert_eq!(messages.len(), 1);
        assert!(messages[0].starts_with("catalog.baseUrl: "), "{messages:?}");
        assert!(!messages[0].contains("host.example.test"), "{messages:?}");
    }

    let mut value = example();
    value["apis"][0]
        .as_object_mut()
        .unwrap()
        .remove("serviceDoc");
    assert_eq!(
        refusals(value),
        ["catalog.apis[0]: needs a serviceDesc or a serviceDoc link"]
    );

    let mut value = example();
    value["apis"][0]["status"] = json!([]);
    assert_eq!(
        refusals(value),
        ["catalog.apis[0].status: needs a status link"]
    );

    let mut value = example();
    value["apis"] = json!([]);
    assert_eq!(refusals(value), ["catalog.apis: name at least one API"]);

    let mut value = example();
    let api = value["apis"][0].clone();
    value["apis"] = json!([api.clone(), api]);
    assert_eq!(refusals(value), ["catalog.apis[1].anchor: is listed twice"]);
}

#[test]
fn a_service_desc_and_other_catalogues_are_listed_as_arrays() {
    let mut value = example();
    value["apis"][0]["serviceDesc"] =
        json!([{"href": "/openapi.json", "type": "application/openapi+json"}]);
    value["catalogs"] = json!(["https://other.example.test/.well-known/api-catalog"]);
    let catalog = Catalog::from_section(&section(value)).unwrap();
    let document: Value = serde_json::from_slice(catalog.body()).unwrap();
    assert_eq!(
        document["linkset"][0]["api-catalog"],
        json!([{"href": "https://other.example.test/.well-known/api-catalog"}])
    );
    assert_eq!(
        document["linkset"][1]["service-desc"],
        json!([{"href": "https://api.example.test/openapi.json", "type": "application/openapi+json"}])
    );
}

#[test]
fn a_refusal_is_invalid_by_class() {
    let errors = Catalog::from_section(&section(json!({"baseUrl": "x", "apis": []}))).unwrap_err();
    assert!(
        errors
            .iter()
            .all(|error| error.class() == ErrorClass::Invalid)
    );
}
