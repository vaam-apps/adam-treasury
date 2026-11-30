#!/bin/sh
# The end-to-end example: start PostgreSQL 19, the service and two stand-ins (an identity provider and a vpay), run a
# top-up, a promotion, usage and a refund through the real API, and assert every balance.
#
#   sh examples/end-to-end/run.sh              containers if a Docker daemon answers, else processes on this machine
#   sh examples/end-to-end/run.sh --compose    containers (compose.yaml)
#   sh examples/end-to-end/run.sh --local      processes on this machine (see README.md for what they need)
#   sh examples/end-to-end/run.sh --keep       leave everything running at the end
#
# Exit status: 0 when every check passed, 1 when one failed, 2 when it could not start. Needs curl and jq.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
API=http://127.0.0.1:8080
CONTROL=http://127.0.0.1:9300
MODE=auto
KEEP=0
for arg in "$@"; do
  case "$arg" in
    --compose) MODE=compose ;;
    --local) MODE=local ;;
    --keep) KEEP=1 ;;
    -h | --help) sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done

for tool in curl jq; do
  command -v "$tool" >/dev/null 2>&1 || { echo "$tool is needed and not on PATH" >&2; exit 2; }
done
if [ "$MODE" = auto ]; then
  if docker info >/dev/null 2>&1; then MODE=compose; else MODE=local; echo "no Docker daemon answers: running the processes on this machine"; fi
fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/openbilling-example.XXXXXX")
PIDS=""
PG_STARTED=""
PG_ADMIN_URL=""
DB_NAME=""
CHECKS=0
FAILED=0

# ---- cleanup: whatever happens, what this script started is stopped --------------------------------------------------

cleanup() {
  status=$?
  if [ "$status" -ne 0 ]; then show_logs; fi
  if [ "$KEEP" -eq 1 ] && [ "$status" -eq 0 ]; then
    echo "left running (--keep): the API on $API, the control API on $CONTROL"
    [ "$MODE" = compose ] && echo "stop it with: docker compose -f $HERE/compose.yaml down -v"
    return
  fi
  if [ "$MODE" = compose ]; then
    docker compose -f "$HERE/compose.yaml" down -v --remove-orphans >/dev/null 2>&1 || true
  else
    for pid in $PIDS; do kill "$pid" 2>/dev/null || true; done
    for pid in $PIDS; do wait "$pid" 2>/dev/null || true; done
    if [ -n "$DB_NAME" ] && [ -n "$PG_ADMIN_URL" ] && [ -z "$PG_STARTED" ]; then
      psql "$PG_ADMIN_URL" -qc "DROP DATABASE IF EXISTS $DB_NAME WITH (FORCE)" >/dev/null 2>&1 || true
    fi
    if [ -n "$PG_STARTED" ]; then
      pg_as "$PG_BIN/pg_ctl" -D "$WORK/pg/data" -m immediate stop >/dev/null 2>&1 || true
    fi
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

show_logs() {
  if [ "$MODE" = compose ]; then
    docker compose -f "$HERE/compose.yaml" logs --no-color --tail 40 2>&1 | sed 's/^/  | /' >&2 || true
  else
    for log in "$WORK"/*.log "$WORK"/pg/*.log; do
      [ -f "$log" ] || continue
      echo "--- $(basename "$log") (last 25 lines)" >&2
      tail -n 25 "$log" >&2
    done
  fi
}

# ---- starting everything ---------------------------------------------------------------------------------------------

# Runs a command as the postgres user when this script is root (PostgreSQL refuses to run as root).
pg_as() {
  if [ "$(id -u)" -eq 0 ]; then
    su postgres -s /bin/sh -c "$(printf '%s ' "$@")"
  else
    "$@"
  fi
}

wait_for() { # url, what, seconds: wait until the URL answers 200
  i=0
  until [ "$(curl -s -o /dev/null -m 2 -w '%{http_code}' "$1" 2>/dev/null)" = 200 ]; do
    i=$((i + 1))
    if [ "$i" -gt "$3" ]; then echo "$2 did not answer in $3 s" >&2; exit 2; fi
    sleep 1
  done
}

start_compose() {
  echo "Starting PostgreSQL 19, the stand-ins and the service in containers (the first build compiles Rust: minutes)"
  docker compose -f "$HERE/compose.yaml" up -d --build >&2
}

start_local() {
  mkdir -p "$WORK/files"
  cp "$HERE"/files/vpay-token "$HERE"/files/vpay-webhook-secrets "$WORK/files/"
  # A PostgreSQL 19 to use: the server `EXAMPLE_DATABASE_URL` names (a user who may create databases), or one this
  # script starts in a directory of its own and stops at the end.
  if [ -n "${EXAMPLE_DATABASE_URL:-}" ]; then
    PG_ADMIN_URL=$EXAMPLE_DATABASE_URL
    DB_NAME="openbilling_example_$$"
    psql "$PG_ADMIN_URL" -qc "CREATE DATABASE $DB_NAME" || { echo "cannot create a database on EXAMPLE_DATABASE_URL" >&2; exit 2; }
    DB_URL=$(printf '%s' "$PG_ADMIN_URL" | sed "s#/[^/]*\$#/$DB_NAME#")
    PG_STARTED=""
  else
    PG_BIN=${PG_BIN:-$(pg_config --bindir 2>/dev/null || echo /usr/lib/postgresql/19/bin)}
    [ -x "$PG_BIN/initdb" ] || { echo "no PostgreSQL 19 to start: set EXAMPLE_DATABASE_URL, or PG_BIN to its bin directory" >&2; exit 2; }
    "$PG_BIN/postgres" --version | grep -q ' 19\.' || { echo "$PG_BIN is not PostgreSQL 19, which the service needs" >&2; exit 2; }
    mkdir -p "$WORK/pg"
    chmod 755 "$WORK" "$WORK/pg"
    if [ "$(id -u)" -eq 0 ]; then chown postgres "$WORK/pg"; fi
    pg_as "$PG_BIN/initdb" -D "$WORK/pg/data" -A trust -U postgres >/dev/null
    pg_as "$PG_BIN/pg_ctl" -D "$WORK/pg/data" -o "'-p 54329 -k $WORK/pg -c listen_addresses=127.0.0.1'" -l "$WORK/pg/postgres.log" -w start >/dev/null
    PG_STARTED=1
    PG_ADMIN_URL="postgres://postgres@127.0.0.1:54329/postgres"
    DB_NAME=openbilling
    psql "$PG_ADMIN_URL" -qc "CREATE DATABASE $DB_NAME"
    DB_URL="postgres://postgres@127.0.0.1:54329/$DB_NAME"
  fi
  printf '%s\n' "$DB_URL" >"$WORK/files/database-url"
  # The same file the containers read, with its one mounted directory moved to where the files are.
  sed "s#/example/files#$WORK/files#" "$HERE/config.yaml" >"$WORK/config.yaml"

  if [ -z "${OPENBILLING_BIN:-}" ] || [ -z "${STAND_INS_BIN:-}" ]; then
    echo "Building the service and the stand-ins (cargo build; set OPENBILLING_BIN and STAND_INS_BIN to skip)"
    (cd "$ROOT" && cargo build --locked --package openbilling --package openbilling-example >&2)
    target=${CARGO_TARGET_DIR:-$ROOT/target}
    OPENBILLING_BIN=$target/debug/openbilling
    STAND_INS_BIN=$target/debug/stand-ins
  fi

  "$STAND_INS_BIN" >"$WORK/stand-ins.log" 2>&1 &
  PIDS="$PIDS $!"
  wait_for "$CONTROL/healthz" "the stand-ins" 30
  "$OPENBILLING_BIN" serve --config "$WORK/config.yaml" >"$WORK/openbilling.log" 2>&1 &
  PIDS="$PIDS $!"
}

if [ "$MODE" = compose ]; then start_compose; else start_local; fi
wait_for "$CONTROL/healthz" "the stand-ins" 60
wait_for "$API/readyz" "the service" 180

# ---- the helpers of the flow -----------------------------------------------------------------------------------------

BODY=""
STATUS=""

# A token the identity stand-in signs. Each call gets a fresh one: they live five minutes.
token() {
  case "$1" in
    operator) curl -s "$CONTROL/token?sub=ops-console&roles=operator" ;;
    producer) curl -s "$CONTROL/token?sub=metering-svc&roles=producer" ;;
    *) curl -s "$CONTROL/token?sub=$1" ;;
  esac
}

short() { printf '%s' "$1" | cut -c1-"${2:-230}"; }

step() { printf '\n== %s\n' "$*"; }

# call WHO PROCEDURE 'ARGS-JSON' [IDEMPOTENCY-KEY]: one procedure of the API. A write carries a key; a read does not.
call() {
  who=$1 name=$2 args=$3 key=${4:-}
  printf '  -> %s calls %s %s\n' "$who" "$name" "$(short "$args" 160)"
  if [ -n "$key" ]; then
    out=$(curl -s -m 30 -w '\n%{http_code}' -X POST "$API/v1/\$procs/$name" -H "authorization: Bearer $(token "$who")" \
      -H 'content-type: application/json' -H "idempotency-key: $key" -d "{\"args\":$args}")
  else
    out=$(curl -s -m 30 -w '\n%{http_code}' -X POST "$API/v1/\$procs/$name" -H "authorization: Bearer $(token "$who")" \
      -H 'content-type: application/json' -d "{\"args\":$args}")
  fi
  STATUS=$(printf '%s' "$out" | tail -n 1)
  BODY=$(printf '%s' "$out" | sed '$d')
  printf '  <- %s %s\n' "$STATUS" "$(short "$(printf '%s' "$BODY" | jq -c . 2>/dev/null || printf '%s' "$BODY")")"
}

# The payer's and the provider's side, through the stand-in's control API.
control() { # METHOD PATH [JSON]
  printf '  -> stand-in %s %s %s\n' "$1" "$2" "${3:-}"
  if [ -n "${3:-}" ]; then
    BODY=$(curl -s -m 30 -X "$1" "$CONTROL$2" -H 'content-type: application/json' -d "$3")
  else
    BODY=$(curl -s -m 30 -X "$1" "$CONTROL$2")
  fi
  printf '  <- %s\n' "$(short "$(printf '%s' "$BODY" | jq -c . 2>/dev/null || printf '%s' "$BODY")")"
}

field() { printf '%s' "$BODY" | jq -r "$1"; }

# check WHAT ACTUAL EXPECTED: one assertion. A mismatch is printed and ends the run once the logs are shown.
check() {
  CHECKS=$((CHECKS + 1))
  if [ "$2" = "$3" ]; then
    printf '  ok   %s (%s)\n' "$1" "$2"
  else
    printf '  FAIL %s: got %s, expected %s\n' "$1" "$2" "$3"
    FAILED=$((FAILED + 1))
    exit 1
  fi
}

eur() { awk -v m="$1" 'BEGIN { printf "%.2f EUR", m / 1000000 }'; }

# The owner's net balance in micro-units, and a lot's remaining amount, read as the owner reads them.
balance() {
  call alice getBalance '{"owner":"alice","currency":"EUR"}' >&2
  field '.[0].netMicros'
}

lot_remaining() { # KIND
  curl -s -m 30 "$API/v1/lots?limit=100" -H "authorization: Bearer $(token alice)" \
    | jq -r --arg kind "$1" '[.items[] | select(.kind == $kind) | .remaining | tonumber] | add // 0'
}

show_lots() {
  curl -s -m 30 "$API/v1/lots?limit=100" -H "authorization: Bearer $(token alice)" \
    | jq -r '.items | sort_by(.kind)[] | "       lot \(.kind): \((.remaining | tonumber) / 1000000) left of \((.amount | tonumber) / 1000000) EUR"'
}

# ---- the flow --------------------------------------------------------------------------------------------------------

M=1000000
printf 'openbilling end-to-end example, %s mode. Money is in micro-units: 1 EUR = %s.\n' "$MODE" "$M"

step "1. The operator opens an account: owner alice, currency EUR, label main"
call operator openAccount '{"accountId":"acct-alice-eur","owner":"alice","currency":"EUR","label":"main"}' open-1
check "the account is new" "$(field .replayed)" false

step "2. Alice asks for a top-up of 20.00 EUR; the payment provider answers with a checkout"
call alice startTopUp '{"key":"topup-1","owner":"alice","currency":"EUR","label":"main","amountMicros":"20000000","successUrl":"https://shop.example/paid","cancelUrl":"https://shop.example/cancel"}' topup-1
check "the payment is pending" "$(field .status)" pending
PAYMENT=$(field .payment)
echo "       checkout: $(field .checkoutUrl)   (the payer would pay here; the stand-in plays the payer below)"

step "3. Before the payer pays, the operator reconciles the payment: nothing to book"
call operator reconcilePayment "{\"id\":\"$PAYMENT\"}" reconcile-0
check "the payment is not settled at the provider" "$(field .outcome)" payment_not_settled
check "nothing was credited" "$(balance)" 0

step "4. The payer pays at the provider; the provider sends its signed webhook; the service reads the payment back"
control POST /pay "{\"payment\":\"$PAYMENT\"}"
check "the webhook was accepted" "$(field .webhook.status)" 200
check "the webhook credited the top-up" "$(field .webhook.body.outcome)" credited
check "it was the first time" "$(field .webhook.body.replayed)" false
check "alice has 20.00 EUR" "$(balance)" $((20 * M))
control GET /seen
reads=$(printf '%s' "$BODY" | jq "[.[] | select(. == \"GET /v1/payment_intents/$PAYMENT\")] | length")
check "the service asked the provider for the payment twice: when reconciling and when the webhook came" "$reads" 2

step "5. The operator reconciles it twice: the same credit, never a second one"
call operator reconcilePayment "{\"id\":\"$PAYMENT\"}" reconcile-1
check "the first reconcile is the credit's replay" "$(field .outcome),$(field .replayed)" credited,true
call operator reconcilePayment "{\"id\":\"$PAYMENT\"}" reconcile-2
check "the second reconcile is too" "$(field .outcome),$(field .replayed)" credited,true
control POST /pay "{\"payment\":\"$PAYMENT\"}"
check "the provider sending its webhook again changes nothing" "$(field .webhook.body.replayed)" true
check "alice still has 20.00 EUR" "$(balance)" $((20 * M))

step "6. A top-up the payer changed at the provider (5.00 EUR asked, 500.00 EUR paid) is refused"
call alice startTopUp '{"key":"topup-2","owner":"alice","currency":"EUR","label":"main","amountMicros":"5000000","successUrl":"https://shop.example/paid","cancelUrl":"https://shop.example/cancel"}' topup-2
ALTERED=$(field .payment)
control POST /alter "{\"payment\":\"$ALTERED\",\"amountMinor\":50000}"
control POST /pay "{\"payment\":\"$ALTERED\"}"
check "the webhook says the read-back differs" "$(field .webhook.body.outcome)" mismatch
call operator reconcilePayment "{\"id\":\"$ALTERED\"}" reconcile-3
check "the reconcile is refused with a conflict" "$STATUS" 409
check "and it names the field that differs" "$(printf '%s' "$BODY" | grep -c 'amount')" 1
check "nothing was credited: alice has 20.00 EUR" "$(balance)" $((20 * M))

step "7. The operator gives alice a promotion of 5.00 EUR"
call operator grantCredit '{"creditId":"welcome-promo","source":"promotion","owner":"alice","currency":"EUR","label":"main","amountMicros":"5000000"}' promo-1
check "the promotion is new" "$(field .replayed)" false
show_lots
check "alice has 25.00 EUR" "$(balance)" $((25 * M))
call producer getAllowed '{"owner":"alice","currency":"EUR","member":"dev-1"}'
check "the metering service may let alice's member spend" "$(field .allowed)" true
check "it sees the balance: $(eur $((25 * M)))" "$(field .balanceMicros)" $((25 * M))

step "8. The metering service records 8.00 EUR of usage (3.00 and 5.00); it is drawn in the configured lot order"
NOW=$(date -u +%Y-%m-%dT%H:%M:%S.000000Z)
EVENTS="{\"events\":[{\"eventId\":\"evt-1\",\"owner\":\"alice\",\"member\":\"dev-1\",\"currency\":\"EUR\",\"amountMicros\":\"3000000\",\"occurredAt\":\"$NOW\"},{\"eventId\":\"evt-2\",\"owner\":\"alice\",\"member\":\"dev-2\",\"currency\":\"EUR\",\"amountMicros\":\"5000000\",\"occurredAt\":\"$NOW\"}]}"
call producer recordUsage "$EVENTS" usage-1
check "both events were taken in" "$(field .accepted),$(field .replayed)" 2,0
i=0
until [ "$(curl -s -m 10 "$API/v1/usage_outcomes?owner=alice&limit=10" -H "authorization: Bearer $(token alice)" | jq -r '[.items[] | select(.state == "applied")] | length')" = 2 ]; do
  i=$((i + 1))
  [ "$i" -le 60 ] || { echo "the service did not apply the usage in 30 s" >&2; exit 1; }
  sleep 0.5
done
echo "       the service applied both events"
show_lots
check "the promotion went first: nothing of it is left" "$(lot_remaining promotion)" 0
check "then the payment: 3.00 of its 20.00 was drawn" "$(lot_remaining payment)" $((17 * M))
check "alice has 17.00 EUR" "$(balance)" $((17 * M))
call producer getAllowed '{"owner":"alice","currency":"EUR","member":"dev-1"}'
check "dev-1 has spent 3.00 EUR this month" "$(field .memberSpentMicros)" $((3 * M))
call producer recordUsage "$EVENTS" usage-2
check "the same events sent again are replays" "$(field .accepted),$(field .replayed)" 0,2
check "and cost nothing more: alice has 17.00 EUR" "$(balance)" $((17 * M))

step "9. The provider refunds 2.00 EUR of the payment; its webhook is signed and the service reads the refund back"
control POST /refund "{\"payment\":\"$PAYMENT\",\"amountMinor\":200}"
REFUND=$(field .refund)
check "the webhook booked a reversal" "$(field .webhook.body.outcome),$(field .webhook.body.replayed)" reversed,false
call operator reconcileRefund "{\"id\":\"$REFUND\"}" refund-1
check "reconciling it again is the same reversal" "$(field .outcome),$(field .replayed)" reversed,true
show_lots
check "the payment's lot gave back 2.00" "$(lot_remaining payment)" $((15 * M))
check "alice has 15.00 EUR" "$(balance)" $((15 * M))

step "10. A second refund of 19.00 EUR would take back more than the 20.00 EUR paid: refused"
control POST /refund "{\"payment\":\"$PAYMENT\",\"amountMinor\":1900}"
REFUND2=$(field .refund)
check "the webhook is a conflict" "$(field .webhook.status)" 409
call operator reconcileRefund "{\"id\":\"$REFUND2\"}" refund-2
check "so is the reconcile" "$STATUS" 409
check "and it says why" "$(printf '%s' "$BODY" | grep -c 'reversal_cap')" 1
check "alice still has 15.00 EUR" "$(balance)" $((15 * M))

step "11. The statement for the month adds up to the balance"
YEAR=$(date -u +%Y)
MONTH=$(($(date -u +%m | sed 's/^0*//')))
call alice getStatement "{\"owner\":\"alice\",\"currency\":\"EUR\",\"year\":$YEAR,\"month\":$MONTH}"
total() { printf '%s' "$BODY" | jq -r --arg kind "$1" '[.[] | select(.line == "total" and .kind == $kind) | .amountMicros | tonumber] | add // 0'; }
check "payments" "$(total payment)" $((20 * M))
check "promotions" "$(total promotion)" $((5 * M))
check "usage" "$(total usage)" $((-8 * M))
check "refunds" "$(total refund)" $((-2 * M))
check "and together they are the balance" "$(($(total payment) + $(total promotion) + $(total usage) + $(total refund)))" $((15 * M))

printf '\nAll %s checks passed.\n' "$CHECKS"
