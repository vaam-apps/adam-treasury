# Skills to use

Which skill to load for which work. The skills sit in `.agents/skills/`, symlinked into `.claude/skills/`,
`.goose/skills/` and `.kiro/skills/`, installed with the skills CLI and pinned in `skills-lock.json`. Update them
with `npx skills update -p -y`, never by hand-editing their files.

| When you are… | Use |
|---|---|
| Starting any change; opening a change record; the gates and risk tiers | `aa-ssdlc` first; it routes to the other `aa-*` skills |
| Writing a schema, a server, procedures, migrations or clients | `cratestack` first; it routes to the `cratestack-*` skills |
| Authentication, tokens, the identity provider | `authkestra-quickstart`, then `authkestra-features`, `authkestra-op`, `authkestra-store` |
| Money, ledgers, idempotency | `domain-fintech`, `cratestack-data-integrity` |
| The payment provider (vpay): its API, webhooks, statuses | `vpay` first; it routes to `vpay-merchant-api`, `vpay-webhooks`, `vpay-payments` and the rest |
| The ledger's SQL, migrations | `cratestack-migrations` (the applier's rules), and the PostgreSQL 19 documentation: verify every claim |
| A decision | `documentation-and-adrs`, `doubt-driven-development` |
| Rust | `rust-router`, `rust-skills`, `coding-guidelines` |
| Implementing | `spec-driven-development`, `incremental-implementation`, `test-driven-development` |
| Images and compose | `docker-build-strategies`, `docker-compose-patterns` |
