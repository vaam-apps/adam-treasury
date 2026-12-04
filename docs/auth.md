# How authentication works

The service decides who may call `/v1` in one of two modes: `auth.mode: token`, the default, or `auth.mode: headers`.
Both live in the external API, [`adam-treasury-http`](../crates/adam-treasury-http/README.md) (see the
[building blocks](architecture/05-building-block-view.md)).

## The token mode

Every call carries a bearer token from an OpenID Connect issuer.

- The verifier is [`adam-treasury-jwt`](../crates/adam-treasury-jwt/README.md)'s `JwtVerifier`: a JWT against one
  issuer's keys. The service uses it when you set `auth.issuer` and `auth.audience`.
- Without an issuer and an audience, the service keeps `RefuseAll`, so every `/v1` call is a `401`.
- It fails closed. A token is accepted only when every check holds. A refusal is a `401`, or a `503` when the issuer's
  keys cannot be read. A refusal never holds the token or a claim.
- A `Principal` is the token's `sub`, which is an owner, and its `roles`. `auth.role_map` maps the issuer's roles to
  the service's roles, `operator` and `producer`.

## The headers mode

The service verifies no token. The network decides who reaches it, and a trusted caller forwards the person a call is
for in two headers.

```yaml
auth:
  mode: headers
  owner_header: x-account-id
  subject_header: x-edge-sub
```

- Every request gets the roles `operator` and `producer`.
- Every caller that reaches `/v1` is a trusted service. Run this mode only behind a NetworkPolicy or mTLS; `serve` warns
  at start.
- A layer outside the generated router binds the person. The reads and `startTopUp` take `owner` from the owner
  header. `getAllowed` and each usage event take `owner` and `member` from the two headers.

## Limits and gotchas

- The headers mode takes no issuer key, and the token mode no header key. The service refuses a file that mixes them.
- A header name must be lower case, two different names, and never one the service reads for something else.
- A malformed subject header is a `400`.

## Related

- [The configuration keys](configuration.md) · [The API contract](api/README.md)
- [Architecture decisions](architecture/09-architecture-decisions.md): ADR 0003 and ADR 0016.
