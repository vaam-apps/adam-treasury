# 0016. An auth mode that trusts headers

Status: **Accepted** (2026-12-02), the owner's decision of that day. Written as Proposed and accepted by the owner the
same day, before the build.

**Decision:** the service gets a second way to decide who may call it, `auth.mode: headers`. In that mode it verifies no
token. The network decides who reaches it, and the person a call is for comes from two request headers that a trusted
caller forwards. The token mode stays the default.

> "Remove auth from OpenBilling. We'll do auth from auth headers."

## Context

Until now every call to `/v1` needed a bearer token from an OpenID Connect issuer (ADR 0003, amended 2026-11-27). Roles
in the token decided who may call what. Some deployments already authenticate every request at the edge.
Only their own services can reach the billing service: a NetworkPolicy admits them, and mTLS may follow. For them, a token
per service adds an identity provider client and a key to every caller, and protects nothing the network does not.

## Decision

1. **A configuration choice**: `auth.mode` is `token` (the default) or `headers`. The headers mode takes no issuer key,
   and the token mode takes no header key. The service refuses a file that mixes them.
2. **No token in the headers mode.** Every request that reaches `/v1` is a trusted service. It has both roles,
   `operator` and `producer`, so every procedure's policy passes. Who may connect is the network's job: run this mode
   only behind a NetworkPolicy, mTLS, or both. The service logs a warning at start in this mode.
3. **Two headers name the person**, by names the deployer may change:
   - `auth.owner_header`, default `x-account-id`: the owner whose accounts pay;
   - `auth.subject_header`, default `x-edge-sub`: the person acting, who is the member of usage and of `getAllowed`,
     and who resolves a top-up.

   A name is a lower-case HTTP header name. The two names differ, and neither is a header the service reads for
   something else, such as `authorization` or `idempotency-key`.
4. **Where a procedure acts for a person, the headers bind it.** A field that the arguments leave out is filled from
   its header. A field that the arguments give must equal its header when the header is sent, or the call is `403`. A
   field that neither gives is `400`, and the message names the field and the header.
5. **Per procedure:**

   | Procedure | Token mode | Headers mode |
   |---|---|---|
   | `getBalance`, `listCredits`, `getStatement`, `getUsageSeries` | the owner's own token, or `operator` | allowed; `owner` from the owner header |
   | `getAllowed` | the owner's own token, `operator` or `producer` | allowed; `owner` and `member` from the two headers |
   | `startTopUp` | the owner's own token, or `operator` | allowed; `owner` from the owner header |
   | `recordUsage`, `recordRawUsage` | `producer` or `operator` | allowed; each event's `owner` and `member` from the two headers |
   | `resolveTopUp` | `operator` | allowed; the subject header is required (`401` without it): the ledger records who resolved |
   | `openAccount`, `grantCredit`, `setDebtLimit`, `setMemberCap`, `loadPriceList`, `reconcilePayment`, `reconcileRefund` | `operator` | allowed; the arguments name the owner, and no header is read |
   | the models (`/v1/accounts`, `/v1/lots`, `/v1/usage_outcomes`) | the owner's own rows, or `operator` | allowed; every row, as for an operator |

6. **A malformed header is `400`.** A header sent twice, empty, longer than 255 characters or not visible ASCII is
   refused. The message names the header, never its value.
7. **Idempotency keys** are scoped as CrateStack scopes them: by the `Authorization` header when one is sent, else by
   the caller's address. A retry under the same key from another address runs again, and the operation's own once-only
   id makes it a replay in the ledger.

## Options

| Option | Why not |
|---|---|
| Keep the token, with one client and key per service | The owner's decision: the network already decides who may call |
| Remove the token mode | Other users of the project rely on it |
| Trust a signed edge assertion instead of plain headers | Needs a key in every caller; the network is the boundary chosen |
| Give header-mode callers a configurable set of roles | Every caller the network admits is a trusted service; the table above is the rule |

## Consequences

- A caller needs no identity provider client to call the service.
- Anything that reaches the pod can act for any owner. The deployment's network rules are now the only boundary of
  the API. A NetworkPolicy that admits too much exposes every account.
- The headers are not checked against anything: a trusted caller that forwards the wrong header acts for the wrong
  owner. The callers are trusted by definition of this mode.
- The model reads show every row: a caller that serves one person filters by its owner.

## Confirmation

`crates/openbilling-http/tests/headers.rs` holds the table to the schema's procedures. It also shows that no token is
asked for, that the headers fill or refuse the fields, and that `resolveTopUp` needs the subject. The token mode's own
tests are unchanged. `bin/openbilling/src/config.rs` tests the keys and their refusals. The chart's `check.sh` renders
the mode and refuses the mixes.
