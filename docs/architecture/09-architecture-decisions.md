# 9. Architecture decisions

The maintainers keep the architecture decision records (ADRs) of adam-treasury in their private context repository.
This page lists their titles and states. A code comment or a page that cites "ADR NNNN" means the row with that number.

| ADR | Decision | Status |
|---|---|---|
| 0001 | PostgreSQL is the queue, the once-only record and the ledger | Accepted, amended |
| 0002 | An owner holds several accounts | Accepted, amended |
| 0003 | Credits come from a payment provider through a port, vpay first; the external API is CrateStack | Accepted, amended |
| 0004 | A versioned price book in SQL | Accepted |
| 0005 | Releases: release-please, fixed versions in production, a signed image and a chart on bjw-s common v5 | Accepted |
| 0006 | A static musl binary on distroless/static | Accepted |
| 0007 | OpenTelemetry through the OpenTelemetry SDK over CrateStack's spans, and dashboards as code | Accepted |
| 0008 | A Rust SDK, generated from the schema and published to crates.io | Proposed |
| 0009 | Every API call answers in under a second: p99 on the server, a test, an alert, and the indexes that hold it | Proposed |
| 0010 | The database pool is configured, and the service is ready for a transaction-mode pooler | Proposed |
| 0011 | The docs are split by reader and mode | Accepted |
| 0012 | Only `tokio::sync`: no lock, once-cell or channel of `std` anywhere | Accepted |
| 0013 | Currencies and labels are numbers in the database; the deployer's file names them | Accepted |
| 0014 | Every setting is a key of one YAML file, secrets as paths | Accepted |
| 0015 | The service serves a public API catalogue at `/.well-known/api-catalog` | Accepted |
| 0016 | An auth mode that trusts headers: no token, the network decides who calls, the person comes from two headers | Accepted |
| 0017 | The ledger chooses the currency a caller leaves out, by one rule for the check and the charge | Accepted |
| 0018 | In the headers mode the role `operator` is never a default: only a subject on `auth.operator_subjects` has it, and every other caller is a producer for its own owner | Accepted (2026-12-12) |
| 0019 | An operator lists the open payment mismatches through the API: the procedure `listMismatchedTopUps`, read-only, operator only, keyset pages | Proposed |
| 0020 | A budget: one owner pays for what several members spend, up to a cap a month, set once per revision by the service that checked the consent | Accepted (2026-12-26) |
