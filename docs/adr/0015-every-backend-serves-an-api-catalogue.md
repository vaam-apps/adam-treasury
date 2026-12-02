# 0015. The service serves a public API catalogue

Status: **Accepted** (2026-12-01), the owner's decision of that day.

*Amended 2026-12-02 (the implementation moved):* the catalogue is no longer code of this repository. CrateStack 0.21.1 ships it as `cratestack-catalog` (`cratestack::catalog`, the `catalog` feature of the `cratestack` dependency), built from this repository's module and two others. The decision and its points 1 to 5 stand. The `catalog:` block keeps its keys. The crate's rules add two refusals: an internal segment found only after percent-decoding (`/adm%69n`) and one with a `;param` suffix. The crate sends the same headers and the same ETag rule. *Verified 2026-12-02, `cratestack-catalog` 0.21.1 sources.*

**Decision:** the service answers `GET` and `HEAD /.well-known/api-catalog` with an RFC 9727 API catalogue, without
authentication, built from an optional `catalog:` block of its YAML file.

> "all backends need a /.well-known/api-catalog endpoint. OpenBilling, FoundYa, another-* (SaaS and OSS), anything that can matter."

## Decision

1. **The route** is `/.well-known/api-catalog`. It answers `GET` and `HEAD`, and `405` with `Allow: GET, HEAD` for the
   rest. It sits outside the bearer check: it lists links and never data.
2. **The document** is a Linkset in JSON ([RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html), with
   [RFC 9264](https://www.rfc-editor.org/rfc/rfc9264.html) arrays) under `application/linkset+json;
   profile="https://www.rfc-editor.org/info/rfc9727"`. The first context is the catalogue, with one `item` per API.
   Each API has a context with `status` and `service-doc` or `service-desc`, and `service-meta` when set.
3. **The answer** carries an `ETag` (a SHA-256 prefix of the body) with `304` on `If-None-Match`, `Cache-Control:
   public, max-age=300`, `X-Content-Type-Options: nosniff` and the `Link` header with `rel="api-catalog"`.
4. **The configuration is optional.** The `catalog:` block of the file (ADR 0014) sets `baseUrl`, the APIs and the
   other catalogues. Without it the service lists `/v1` at `http://<listen>`, with `localhost` for an unspecified
   address. A deployment behind a public host name sets `baseUrl`.
5. **The load check refuses** a link with a path segment named `admin`, `internal`, `metrics`, `debug`, `pprof` or
   `actuator`. It also refuses a link with credentials or a fragment, and an anchor with a query. A refusal names the
   key and never the value, and its class is `invalid`.

## Options

| Option | Why not |
|---|---|
| Require the `catalog:` block | A deployment that has none would stop at the upgrade, for a document it did not ask for |
| Derive nothing and serve an empty catalogue | RFC 9727 asks the catalogue to link to the API endpoints |
| Serve a relative `anchor` | RFC 9264 says an anchor SHOULD NOT be relative, so a client would need a base |
| Generate a `service-desc` | The service has no OpenAPI document. It lists one only when a deployment names one |

## Consequences

- A client finds the API, its documentation and its health endpoint from the origin.
- The default origin follows the bind address. It is right on a developer's machine. It is wrong behind a public host
  name, so the chart's `config.catalog.baseUrl` is the one value a public deployment sets.
- The route is outside the API's request span and histogram: the catalogue adds no metric series.

## Confirmation

`crates/openbilling-http/tests/catalog.rs` holds the document, the headers, `HEAD`, `304`, `405` and that
no credential is needed while `/v1` answers `401`. The refusals of each rule are tested in `cratestack-catalog`. `bin/openbilling/src/config.rs` tests the default and the refusals
in the file. The shape is in [the reference](../reference/api-catalog.md).
