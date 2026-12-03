# Agent guide — openbilling-rs

`AGENTS.md` is a symlink to this file. Edit `CLAUDE.md` only.

## What this is

An open-source usage billing service in Rust on PostgreSQL alone: usage intake, rating against a price book, and a
double-entry ledger. The architecture is in [docs/architecture/](docs/architecture/README.md); the pages, skills, full rules and commands are in [docs/README.md](docs/README.md).

## How we work

This repository follows AA-SSDLC. Load the `aa-ssdlc` skill before any change. It holds the
gates, the risk tiers and the documentation rules. Install or update the skills with
`npx skills add vaam-apps/aa-ssdlc`, pinned in `skills-lock.json`.

Rules of this repository that override the skills:

- Decisions are ADRs with dated *Amended* notes (Rule 5). The maintainers keep them in their private context repository; `docs/architecture/09-architecture-decisions.md` lists them. Use that numbering instead of `aa-madr`'s; the MADR sections still apply.
- Public repository (Rule 7): no customer, deployment, price list or market in a change record, threat note or KPI.
- SQL first (Rule 12): a guardrail or ADR never moves a ledger rule out of PostgreSQL.

## Rules

Full text: [docs/rules.md](docs/rules.md).

1. PostgreSQL is the only infrastructure: no broker, no cache in the write path.
2. Every write is once-only, by a caller-given id.
3. Money is integer micro-units, never a float. Time is UTC.
4. Storage and identity are traits with a conformance testkit.
5. A decision is an ADR; change one with a dated *Amended* note.
6. Mark third-party facts *verified* (date, source) or *unverified*.
7. This repository is public: no customer, deployment, price list or market.
8. Every crate has a `README.md`, updated with its API.
9. Errors carry a class; callers decide from the class.
10. Database tests skip without `OPENBILLING_TEST_DATABASE_URL`; CI sets `OPENBILLING_TEST_REQUIRE_DB=1`.
11. PostgreSQL 19 is the minimum.
12. SQL first: ledger rules live in PostgreSQL migrations. Never edit an applied migration.
13. Only `tokio::sync`: no `std::sync` lock, once-cell or channel, no `parking_lot`. Use `openbilling_cell::Cell`.

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
sh tools/docs-check.sh        # the docs check CI runs
```

The rest of CI, and the database for tests: [docs/run-the-checks.md](docs/run-the-checks.md).

## Commits

Conventional Commits. Never edit a version line, tag by hand or push `latest`.
