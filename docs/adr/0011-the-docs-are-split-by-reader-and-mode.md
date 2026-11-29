# 0011. The docs are split by reader and mode

Status: **Accepted** (2026-11-29), by the repository owner, `stephane-segning`. Made by the `aa-docs-revamp` procedure.

**Decision:** the agent guide (`CLAUDE.md`) moves from 3,226 to 333 words, within the 400-word budget of
`aa-context-budget`, and its text lands on pages by mode. A docs check in CI keeps it there.

## Decision

1. Move the guide's text to these pages, unchanged but for splitting long sentences. Each fact lands on one page.

   | From the guide | To | Mode |
   |---|---|---|
   | What this is (status) | `docs/reference/status.md` | Reference |
   | Layout | `docs/reference/layout.md` | Reference |
   | Rules, in full | `docs/reference/rules.md` | Reference |
   | Skills | `docs/reference/skills.md` | Reference |
   | Commands, commits, releases | `docs/how-to/run-the-checks.md` | How-to |

2. The guide keeps:
   - one paragraph on what the repository is;
   - its overrides of the skills;
   - a one-line form of each rule;
   - the commands that differ from the defaults;
   - a link to `docs/README.md`.
3. `docs/README.md` indexes the pages by mode. Tutorial: none yet.
4. `tools/docs-check.sh`, called by CI's `docs` job, runs the budget check, `prose-check --strict --diff` on
   changed Markdown pages, and `tools/docs-links.mjs` (a broken relative link fails).
5. `CONTRIBUTING.md` points to the rules page.

## Deferred

Mixed pages that cost more to split than they return, each cited from outside its folder:

| Page | Reason |
|---|---|
| `README.md` (1,446 words) | Its tables mirror `docs/features.md`; a status change updates both |
| Crate and service READMEs | Rule 8 requires them; splitting without the code to check adds claims |
| `deploy/openbilling`, `e2e`, `tools/observability` READMEs | Same reason; other repositories cite the chart's README |
| ADRs 0001 to 0010 | Dated amendments, never rewritten (Rule 5) |

## Consequences

- The guide stays under budget while status and layout go to their pages.
- A change that moves a row in `docs/features.md` still updates the README's copy.
- Stale claims were not checked against the code in this pass.

## Alternatives rejected

| Option | Why not |
|---|---|
| Keep the status in the guide and trim it | It changes with every slice and grows back |
| Run the prose check on every page | It fails on pages nobody touches |
