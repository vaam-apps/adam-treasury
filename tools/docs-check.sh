#!/bin/sh
# The docs check CI runs (job `docs`): the agent guide's budget, the prose of the pages a change touches, every
# relative link in the Markdown pages, and the length of every page (2,400 words at most: a 10-minute read). Usage: sh tools/docs-check.sh [base-ref]   (default origin/main)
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
# Every Markdown page is 2,400 words or fewer (`wc -w`, code blocks included). The changelog, the licence and the
# vendored skills are exempt.
long=0
for f in $(git ls-files '*.md' | grep -v -e '^\.agents/' -e '^\.claude/' -e '^\.goose/' -e '^\.kiro/' -e '^\.opencode/' \
  -e '^CHANGELOG.md$' -e 'LICENSE'); do
  words=$(wc -w < "$f")
  if [ "$words" -gt 2400 ]; then
    echo "$f: $words words, over the 2,400-word limit" >&2
    long=1
  fi
done
[ "$long" -eq 0 ] || exit 1
echo "page length: every page is 2,400 words or fewer"
