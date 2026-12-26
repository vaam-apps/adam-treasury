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
  operator_subjects: [ops-alice, ops-bob]
  budget_subjects: [svc-gateway]
```

- Every request gets the role `producer`: it may send usage and ask `getAllowed`.
- A request also gets the role `operator` only when its subject header names a subject listed in
  `auth.operator_subjects`. No list means no operator, and every operator procedure answers `403`.
- `setBudget` is only for a subject in `auth.budget_subjects`, or an operator. Every person has a stamp, and a budget's id is
  nobody's until it is set. No list means that only an operator sets one. Name no subject there that a person can have.
- A caller that is not an operator reads only the owner its owner header names. With no owner header it reads no owner.
- Every caller that reaches `/v1` is a trusted service. Run this mode only behind a NetworkPolicy or mTLS; `serve` warns
  at start.
- The trusted edge must set the subject header from the identity it verified, and replace any value a client sent. A
  caller that reaches the service directly can send any subject. So the list does not replace the network control.
- A layer outside the generated router binds the person. The reads and `startTopUp` take `owner` from the owner
  header. `getAllowed` and each usage event take `owner` and `member` from the two headers.

### Move to the operator list

Before this change, every request in the headers mode was an operator. Now none is, until you list it.

1. Pick the subjects that run operator procedures: opening accounts, granting credit, loading prices, reconciling,
   `listMismatchedTopUps` and `resolveTopUp`.
2. Put them in `auth.operator_subjects` (the chart's `treasury.auth.operatorSubjects`).
3. Check that the edge sets the subject header for them, and for no one else.
4. A service that only sends usage or asks `getAllowed` needs no change.

## Limits and gotchas

- `auth.operator_subjects` and `auth.budget_subjects` are for the headers mode only. Each entry is 1 to 255 visible ASCII characters.
- The headers mode takes no issuer key, and the token mode no header key. The service refuses a file that mixes them.
- A header name must be lower case, two different names, and never one the service reads for something else.
- A malformed subject header is a `400`.

## Related

- [The configuration keys](configuration.md) · [The API contract](api/README.md)
- [Architecture decisions](architecture/09-architecture-decisions.md): ADR 0003, ADR 0016 and ADR 0018 (accepted 2026-12-12).
