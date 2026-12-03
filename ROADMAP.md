# Roadmap

What openbilling-rs has not proven yet. What is proven so far is proven on one machine or one CI runner, against
stand-ins and test issuers. Each row below is not proven anywhere real.

Legend: ⚠️ built, but partial or not yet proven end to end · ❌ not built or not done.

| Question | Status | Where it stands |
|---|---|---|
| Deployed on a real cluster | ❌ | Not yet. The published chart installs in a kind cluster against PostgreSQL 19.0 (`release-check.yml`, 0.4.0 and 0.5.0), and the service answers `/readyz`. Nothing has run it in a cluster with real traffic, a real database service or a real ingress. The chart's `PrometheusRule` and dashboards ConfigMap are rendered, never applied to a cluster |
| A real payment provider (vpay) | ❌ | `vpay-sandbox.yml` has never run: it is manual, with three conformance cases against a vpay sandbox. The whole payment path is proven against the vpay stand-in only, which we wrote: webhooks, the token, top-ups, the read-back and its refusal, reconciliation, a resolution |
| A real identity provider | ❌ | Only `openbilling-jwt`'s test issuer on a loopback port has signed a token the service accepted. The verifier is tested against one issuer's JWKS, with `RS256`, `ES256` and `EdDSA`. No external issuer has been tried, nor key rotation against one |
| An operator procedure for payment mismatches | ⚠️ | The mechanism exists: `resolveTopUp`, counted in `openbilling.topups.resolved` and `openbilling.payments.mismatches`, with an alert and panels. Their README lines still say "settle it by hand", from before `resolveTopUp`. No written runbook says how an operator finds a mismatch. Nor does it say what to check at the provider before choosing `credit_recorded` or `dismiss`, or who holds the `operator` role |
| Alert routing and paging | ❌ | The rules fire and resolve against a real Alertmanager on a runner. No receiver, route or on-call integration is shipped |
| Backups and restore of the database | ❌ | Nothing in this repository takes, tests or documents them |
| Load and capacity | ⚠️ | The end-to-end suite drives 10 000 events over three services on PostgreSQL 19.0. No benchmark or sizing guide exists |
