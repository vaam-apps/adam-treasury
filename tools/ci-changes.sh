#!/usr/bin/env bash
# What a change needs, before the jobs start: one boolean per area, as `key=true|false` lines (what the
# `changes` job writes to $GITHUB_OUTPUT).
#
#   tools/ci-changes.sh BASE HEAD   the commits between them (CI)
#   tools/ci-changes.sh BASE        BASE against the working tree, new files included (locally)
#   tools/ci-changes.sh             everything
#
# The areas and the jobs they gate:
#   rust        fmt, clippy, test, deny, msrv, example the crates, the binaries, the e2e suite, the example, the toolchain files
#   contract    api-contract, sdk                      the CrateStack schema, docs/api/ops.json, the SDK package
#   docs        docs                                   docs/, every Markdown page, the docs check, .agents/
#   chart       chart                                  deploy/ (the chart, its tests, its values)
#   dashboards  dashboards                             deploy/ and tools/ (the generator and its tests)
#   image       image                                  docker/, the crates it builds, deploy/, tools/image-scan.sh
#
# **Fails open**: no usable diff base, or a change to Cargo.toml, Cargo.lock, the toolchain, clippy.toml,
# deny.toml or `.github/` (this workflow included), runs every area.
set -euo pipefail

base=${1:-}
head=${2:-}
rust=true
contract=true
docs=true
chart=true
dashboards=true
image=true

# The files every area must answer for: a change to one of them can change how anything is built.
shared='Cargo\.(toml|lock)|rust-toolchain|clippy\.toml|deny\.toml|\.github/'

if [ -n "$base" ] && [ "$base" != 0000000000000000000000000000000000000000 ] \
  && changed="$(git diff --name-only "$base" ${head:+"$head"})"; then
  [ -n "$head" ] || changed+=$'\n'"$(git ls-files -o --exclude-standard)"
  printf 'Changed:\n%s\n' "$changed" >&2
  grep -qE "^(crates/|bin/|e2e/|examples/|tools/|docker/|${shared})" <<<"$changed" || rust=false
  grep -qE "^(crates/|docs/api/|LICENSE$|NOTICE$|${shared})" <<<"$changed" || contract=false
  grep -qE "^(docs/|.*\.md$|tools/docs-check|\.agents/|${shared})" <<<"$changed" || docs=false
  grep -qE "^(deploy/|${shared})" <<<"$changed" || chart=false
  grep -qE "^(deploy/|tools/|${shared})" <<<"$changed" || dashboards=false
  grep -qE "^(docker/|crates/|bin/|deploy/|tools/image-scan\.sh|${shared})" <<<"$changed" || image=false
else
  echo "No usable diff base: running everything." >&2
fi

# In CI the answers must reach `$GITHUB_OUTPUT` (the `changes` job's `outputs:` reads them from there);
# locally they are just printed. `tee -a` does both in CI, so the step log shows what the gate decided.
out=""
for area in rust contract docs chart dashboards image; do
  eval "value=\$$area"
  out+="$area=$value"$'\n'
done
if [ -n "${GITHUB_OUTPUT:-}" ]; then
  printf '%s' "$out" | tee -a "$GITHUB_OUTPUT"
else
  printf '%s' "$out"
fi
