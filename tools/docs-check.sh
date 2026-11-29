#!/bin/sh
# The docs check CI runs (job `docs`): the agent guide's budget, the prose of the pages a change touches, and every
# relative link in the Markdown pages. Usage: sh tools/docs-check.sh [base-ref]   (default origin/main)
set -eu
base="${1:-origin/main}"
skills=.agents/skills
node "$skills/aa-context-budget/scripts/context-budget.mjs" --strict
changed=$(git diff --name-only --diff-filter=AMR "$base"...HEAD -- '*.md' \
  | grep -v -e '^\.agents/' -e '^\.claude/' -e '^\.goose/' -e '^\.kiro/' -e '^\.opencode/' -e '^CHANGELOG.md$' \
      -e '^deploy/dashboards/README.md$' -e '^deploy/alerts/README.md$' || true)
if [ -n "$changed" ]; then
  # shellcheck disable=SC2086
  node "$skills/aa-plain-language/scripts/prose-check.mjs" --strict --diff "$base" $changed
fi
node tools/docs-links.mjs
