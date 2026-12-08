# Roadmap

What adam-treasury has not proven yet. What is proven so far is proven on one machine or one CI runner, against
stand-ins and test issuers. Each row below is not proven anywhere real.

Legend: ⚠️ built, but partial or not yet proven end to end · ❌ not built or not done.

| Question | Status | Where it stands |
|---|---|---|
| Deployed on a real cluster | ❌ | Not yet. The published chart installs in a kind cluster against PostgreSQL 19.0 (`release-check.yml`, 0.4.0 and 0.5.0), and the service answers `/readyz`. Nothing has run it in a cluster with real traffic, a real database service or a real ingress. The chart's `PrometheusRule` and dashboards ConfigMap are rendered, never applied to a cluster |
| A real payment provider (vpay) | ❌ | `vpay-sandbox.yml` has never run: it is manual, with three conformance cases against a vpay sandbox. The whole payment path is proven against the vpay stand-in only, which we wrote: webhooks, the token, top-ups, the read-back and its refusal, reconciliation, a resolution |
| A real identity provider | ❌ | Only `adam-treasury-jwt`'s test issuer on a loopback port has signed a token the service accepted. The verifier is tested against one issuer's JWKS, with `RS256`, `ES256` and `EdDSA`. No external issuer has been tried, nor key rotation against one |
| An operator procedure for payment mismatches | ⚠️ | The mechanism is `resolveTopUp`, counted in `treasury.topups.resolved` and `treasury.payments.mismatches`, with an alert and panels. [A runbook](docs/resolve-a-payment-mismatch.md) says how an operator finds a mismatch, what to check at the provider, how to choose `credit_recorded` or `dismiss`, who may do it and how to confirm. Not proven: no operator has run it against the real provider, and the provider-side checks are *unverified*. No API call lists open mismatches: the operator reads the `ob_top_up` table. No panel or alert reads `treasury.topups.resolved` |
| Alert routing and paging | ❌ | The rules fire and resolve against a real Alertmanager on a runner. No receiver, route or on-call integration is shipped |
| Backups and restore of the database | ⚠️ | [A guide](docs/back-up-and-restore-the-database.md) says how to dump with `pg_dump`, restore with `pg_restore` and check the ledger. The CI job `backup-restore` runs it against a stand-in PostgreSQL 19: it seeds a ledger, restores it into a new database, compares every table and replays booked ids. Not proven: no real deployment has been backed up or restored, the seed has no top-up or refund, and point-in-time recovery is not shipped (it is the operator's platform concern) |
| Load and capacity | ⚠️ | The end-to-end suite drives 10 000 events over three services on PostgreSQL 19.0. No benchmark or sizing guide exists |
