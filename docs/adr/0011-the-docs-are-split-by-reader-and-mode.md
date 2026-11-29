# 0011. The docs are split by reader and mode

Status: **Proposed** (2026-11-29). Made by the `aa-docs-revamp` procedure; the owner confirms it.

## Summary

The agent guide (`CLAUDE.md`, 3,226 words) held the status, the layout, the full rules, the skills table and the
commands. It is now 333 words and points to pages that hold the moved text. A docs check in CI keeps it within budget
and keeps the prose and the links of changed pages clean.

## Context

The guide is read on every turn, and its budget is 400 words (`aa-context-budget`). Most of its size was status
prose and a layout table, which grow with every slice. Nothing was lost by moving them: each fact lands on one page.

Before, measured on 2026-11-29: 31 pages that readers or agents open, not counting generated READMEs
(`deploy/dashboards`, `deploy/alerts`) and `CHANGELOG.md`. The guide did not pass `context-budget --strict`
(over budget, plus 8 evidence lines). `prose-check` found 28 problems in `README.md`, `CLAUDE.md`, `docs/features.md`
and `CONTRIBUTING.md`.

## Decision

1. Move the guide's text to pages by mode, unchanged but for splitting long sentences:

   | From the guide | To | Mode |
   |---|---|---|
   | What this is (status) | `docs/reference/status.md` | Reference |
   | Layout | `docs/reference/layout.md` | Reference |
   | Rules, in full | `docs/reference/rules.md` | Reference |
   | Skills | `docs/reference/skills.md` | Reference |
   | Commands, commits, releases | `docs/how-to/run-the-checks.md` | How-to |

2. The guide keeps:
   - one paragraph on what the repository is;
   - the repository's overrides of the skills;
   - a one-line form of each rule;
   - the commands that differ from the defaults;
   - a link to `docs/README.md`.
3. `docs/README.md` indexes the pages by mode. Tutorial: none yet.
4. `tools/docs-check.sh` runs the budget check, `prose-check --strict --diff` on the Markdown pages a change touches,
   and `tools/docs-links.mjs`, which fails on a broken relative link. CI's `docs` job calls it.
5. `CONTRIBUTING.md` points to the rules page instead of the guide.

## Deferred

Each of these is a mixed page that costs more to split than it returns now, and each is cited from outside its
folder. The next pass can pick them up.

| Page | Words | Reason |
|---|---|---|
| `README.md` | 1,446 | Status, a feature table, build steps, releases and a layout table in one page. Its tables mirror `docs/features.md`, and the repository's rules say a status change updates both. |
| Crate and service READMEs (`crates/*`, `bin/openbilling`) | 196 to 2,554 each | Rule 8 requires them and they hold reference and explanation together. Splitting ten pages without the code to check them adds claims. |
| `deploy/openbilling/README.md`, `e2e/README.md`, `tools/observability/README.md` | 1,098 to 1,908 | The same reason, and other repositories cite the chart's README. |
| ADRs 0001 to 0010 | 438 to 6,342 | Decisions with dated amendments (Rule 5). They are never rewritten. |

## Consequences

- The guide stays under budget as long as status and layout go to their pages.
- A change that moves a row in `docs/features.md` still updates the README's copy (unchanged rule).
- Stale claims found and not fixed: none checked against the code in this pass.

## Alternatives rejected

- Keep the status in the guide and trim it. The status changes with every slice, so it would grow back.
- Run the prose check on every page. It fails on pages nobody touched.
