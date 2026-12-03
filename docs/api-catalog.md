# API catalogue reference

The service serves a public API catalogue at `/.well-known/api-catalog`, as [RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html) defines it. A client finds the API, its documentation and its health endpoint from the origin alone. The decision record is [ADR 0015](../adr/0015-every-backend-serves-an-api-catalogue.md). Since 2026-12-02 the code is `cratestack-catalog` (CrateStack 0.21.1), not this repository's.

## 🌐 The endpoint

| Item | Value |
|---|---|
| Path | `/.well-known/api-catalog`, at the root of the origin |
| Methods | `GET` and `HEAD`. Any other method gets `405` with `Allow: GET, HEAD` |
| Authentication | None. The route sits outside every token, signature and certificate check |
| `Content-Type` | `application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"` |
| `Accept` | Ignored. The linkset is the only format |
| Status codes | `200`, `304` when `If-None-Match` names the current `ETag`, `405` |

## 📨 Response headers

| Header | Value | Why |
|---|---|---|
| `Content-Type` | See above | [RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html) section 4.2 |
| `Link` | `<{origin}/.well-known/api-catalog>; rel="api-catalog"` | RFC 9727 section 2 requires it on `HEAD`. The service sends it on `GET` too |
| `Cache-Control` | `public, max-age=300` | A catalogue changes with a release, not with a request. `maxAgeSecs` changes it, up to 86400 |
| `ETag` | A quoted SHA-256 prefix of the body | Replicas of one build answer with the same value |
| `Content-Length` | The body's length, on `GET` and on `HEAD` | A client can size the answer from `HEAD` |
| `X-Content-Type-Options` | `nosniff` | The body is data |

A `HEAD` answer has the headers of `GET` and no body. A `304` answer has the `Link`, `Cache-Control` and `ETag` headers and no body.

## 📄 The document

The body is a Linkset in JSON ([RFC 9264](https://www.rfc-editor.org/rfc/rfc9264.html)). It has one member, `linkset`, an array of link context objects.

| Context | `anchor` | Members |
|---|---|---|
| The catalogue itself (first) | `{origin}/.well-known/api-catalog` | `item`: one target per API, `href` is the API's anchor and `title` its name. `api-catalog`: other catalogues, when the configuration lists any |
| One for each API | The API's root URL, absolute | The relations below |

Every relation holds an array of link target objects, even for one target (RFC 9264 section 4.2.2). A target has `href` (required, absolute), `type` (a media type) and `title`. Each is left out when the configuration does not set it.

### Relations

| Relation | Required | Points to |
|---|---|---|
| `service-desc` | One of `service-desc` and `service-doc` | The machine-readable description of the API: an OpenAPI document |
| `service-doc` | One of `service-desc` and `service-doc` | The documentation a person reads |
| `status` | Yes | The API's health endpoint |
| `service-meta` | No | Other machine-readable metadata |
| `item`, `api-catalog` | No | Only in the catalogue's own context |

A link to a description is never invented: list a `service-desc` only when the document exists.

### Versions

A major version is its own API entry with its own anchor path (`/v1`, `/v2`). The version is in the path and in the `title`. The catalogue has no version member. A retired version leaves the catalogue in the release that retires it.

### Authentication

The catalogue says nothing about how to authenticate. A caller reads that from the API's documentation and from the `401` the API answers with. The catalogue is public: it lists links and never data.

### What it lists

The catalogue lists the APIs a caller reaches at this origin. It never lists an operator path. The load check refuses a link with a path segment named `admin`, `internal`, `metrics`, `debug`, `pprof` or `actuator`. The check reads the path after percent-decoding and ignores a `;param` suffix, so `/adm%69n` and `/admin;x=1` are refused too. It also refuses a link that carries credentials or a fragment. An anchor carries no query.

## ⚙️ Configuration

The service reads a `catalog:` block of its YAML file ([ADR 0014](../adr/0014-every-setting-is-a-key-of-one-yaml-file.md)). The block is **optional**. Without it the service lists its own API, `/v1`, at the origin it listens on: `http://<listen>`, with `localhost` for an unspecified address (`0.0.0.0`, `::`). Behind a public host name, set `catalog.baseUrl`. Unknown keys are refused.

| Key | Type | Default | Description |
|---|---|---|---|
| `baseUrl` | URL | `http://<listen>`; `localhost` when `listen` is unspecified | The public origin: `https://host[:port]`, no path, no credentials. It makes each `/path` below absolute |
| `apis` | list | one entry: `/v1`, `status` `/readyz`, `service-doc` the API contract in this repository | The APIs, at least one |
| `apis[].anchor` | URL or `/path` | none | The API's root. No query, no fragment. Unique in the list |
| `apis[].title` | text | none | A name a person reads, 1 to 120 characters |
| `apis[].serviceDesc` | list of links | empty | `service-desc` targets |
| `apis[].serviceDoc` | list of links | empty | `service-doc` targets |
| `apis[].status` | list of links | none | `status` targets, at least one |
| `apis[].serviceMeta` | list of links | empty | `service-meta` targets |
| `catalogs` | list of URL or `/path` | empty | Other catalogues, the `api-catalog` relation (RFC 9727 section 4.3) |
| `maxAgeSecs` | whole number | 300 | `max-age` in seconds, 1 to 86400 |

A link is `{ href, type, title }`. `href` is an absolute `http(s)` URL or a `/path` on `baseUrl`. `type` and `title` are optional.

A refusal names the key and never the value: `catalog.apis[1].status[0].href: names an internal path, which a public catalogue never lists`. The service stops at start when the block breaks a rule.

## 🧪 Example

The configuration:

```yaml
catalog:
  baseUrl: https://billing.example.test
  apis:
    - anchor: /v1
      title: OpenBilling API v1
      serviceDoc:
        - { href: "https://docs.example.test/billing", type: text/html }
      status:
        - { href: /readyz }
```

The answer to `GET /.well-known/api-catalog`:

```http
HTTP/1.1 200 OK
content-type: application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"
link: <https://billing.example.test/.well-known/api-catalog>; rel="api-catalog"
cache-control: public, max-age=300
etag: "9f2c0c1d5a7e44b0a1d6c3e8f7b2a490"
x-content-type-options: nosniff

{"linkset":[
  {"anchor":"https://billing.example.test/.well-known/api-catalog",
   "item":[{"href":"https://billing.example.test/v1","title":"OpenBilling API v1"}]},
  {"anchor":"https://billing.example.test/v1",
   "service-doc":[{"href":"https://docs.example.test/billing","type":"text/html"}],
   "status":[{"href":"https://billing.example.test/readyz"}]}
]}
```

## 📍 Where it is served

| Item | Value |
|---|---|
| Listener | The one listener `serve` binds (`listen`). The route is merged beside the CrateStack router, outside its bearer check |
| Code | `crates/openbilling-http/src/catalog.rs` (`Catalog`, `CatalogSection`); `serve` builds it from the file's `catalog` block |
| Metrics | The route is outside the request span and the request histogram of the API, so the catalogue adds no series |
| Tests | `crates/openbilling-http/tests/catalog.rs` (the document, the headers, `HEAD`, `304`, `405`, the refusals, no credential needed) and `bin/openbilling/src/config.rs` (the default and the refusals in the file) |

## ✅ What was checked

| Fact | Source | Status |
|---|---|---|
| `GET /.well-known/api-catalog` returns the catalogue. `HEAD` returns a `Link` header with the `api-catalog` relation | RFC 9727 section 2 | *Verified* 2026-12-01, https://www.rfc-editor.org/rfc/rfc9727.txt |
| The document MUST be `application/linkset+json`, and SHOULD carry the profile `https://www.rfc-editor.org/info/rfc9727` | RFC 9727 section 4.2 | *Verified* 2026-12-01, same source |
| `service-desc`, `service-doc`, `service-meta` and `status` are the relations of the RFC's example | RFC 9727 appendix A.1, defined in RFC 8631 | *Verified* 2026-12-01 in RFC 9727. RFC 8631 itself was not read |
| `linkset` is the only member of the top object. Every relation holds an array, even for one target. `anchor` SHOULD NOT be relative. A target MUST have `href` | RFC 9264 sections 4.2.1 to 4.2.3 | *Verified* 2026-12-01, https://www.rfc-editor.org/rfc/rfc9264.txt |
| The RFC 9727 example in section 5.1 writes the `api-catalog` member as a string. RFC 9264 requires an array | RFC 9727 section 5.1, RFC 9264 section 4.2.2 | *Verified* 2026-12-01. This service follows RFC 9264 |
| The RFC asks for no `Link` header on `GET`, no `Cache-Control` and no `ETag` | RFC 9727 | *Verified* 2026-12-01 by reading sections 2 to 5. They are this service's choice |
