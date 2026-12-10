#!/bin/sh
# Runs the vpay sandbox conformance cases (crates/adam-treasury-vpay/tests/sandbox.rs). It never skips quietly.
#
#   sh tools/vpay-sandbox.sh check   # exit 1 and name every missing setting; builds nothing
#   sh tools/vpay-sandbox.sh run     # check, then the three cases against the vpay at VPAY_SANDBOX_URL
#   sh tools/vpay-sandbox.sh local   # the same cases against the in-process stand-in: no setting, no network
#
# Settings (names only; the values come from the environment, in CI from repository variables and secrets):
#   required   VPAY_SANDBOX_URL, VPAY_SANDBOX_PAYMENT_METHOD_TYPE, VPAY_SANDBOX_CLIENT_ID, VPAY_SANDBOX_CLIENT_KEY
#              (the PEM text of the client's RSA private key), VPAY_SANDBOX_WEBHOOK_SECRET
#   optional   VPAY_SANDBOX_CURRENCY (CODE:EXPONENT, default EUR:2), VPAY_SANDBOX_KEY_ID, VPAY_SANDBOX_TOKEN_URL,
#              VPAY_SANDBOX_ASSERTION_AUDIENCE
# The first four are the list in sandbox.rs (REQUIRED); the webhook secret is required here so that the third case is
# never skipped. docs/run-the-checks.md says where each one comes from.
set -eu

mode=${1:-run}
missing=""
check() {
  missing=""
  for name in VPAY_SANDBOX_URL VPAY_SANDBOX_PAYMENT_METHOD_TYPE VPAY_SANDBOX_CLIENT_ID VPAY_SANDBOX_CLIENT_KEY \
    VPAY_SANDBOX_WEBHOOK_SECRET; do
    eval "value=\${$name:-}"
    [ -n "$value" ] || missing="$missing $name"
  done
  if [ -n "$missing" ]; then
    echo "vpay sandbox: not run, these settings are missing:$missing" >&2
    echo "vpay sandbox: a run that cannot start is a failure, not a pass. See docs/run-the-checks.md." >&2
    return 1
  fi
}

case "$mode" in
  check) check && echo "vpay sandbox: every required setting is present" ;;
  run)
    check
    VPAY_SANDBOX_REQUIRE=1 cargo test -p adam-treasury-vpay --features stand-in --locked --test sandbox -- --nocapture
    ;;
  local)
    cargo test -p adam-treasury-vpay --features stand-in --locked --test sandbox the_three_sandbox_cases_pass_against_the_stand_in -- --nocapture
    ;;
  *) echo "usage: sh tools/vpay-sandbox.sh check|run|local" >&2; exit 2 ;;
esac
