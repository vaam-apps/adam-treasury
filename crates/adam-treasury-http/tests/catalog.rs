//! The API catalogue (ADR 0015, RFC 9727) as the service mounts it, in process, with no database: the headers, the
//! methods, the cache, and that the route needs no credential while the real API stays closed. The rules of the
//! `catalog` block and the ETag's stability are `cratestack-catalog`'s own tests.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use cratestack::axum::Router;
use cratestack::axum::http::{Method, StatusCode};
use cratestack::catalog::{Catalog, CatalogSection, WELL_KNOWN_PATH};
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
