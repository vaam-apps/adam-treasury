#!/bin/sh
# The backup and restore check CI runs (job `backup-restore`): seed a small ledger through the service's API, take a
# logical backup with pg_dump (custom format), restore it into a fresh database with pg_restore, and assert that the
# restored database holds the same ledger. Guide: docs/back-up-and-restore-the-database.md.
#
#   sh tools/backup-restore/check.sh                    the check; exit 0 when the restored database matches
#   sh tools/backup-restore/check.sh --prove-it-fails   back up without the data of ob_entry: exit 0 only when the check
#                                                       notices (the guardrail's own test, aa-guardrails)
#
# Needs: PostgreSQL 19 you can create databases on, curl, jq, and the built service (`cargo build -p adam-treasury --locked`).
#   TREASURY_TEST_DATABASE_URL        an admin URL, without a query string (default postgres://postgres@127.0.0.1:5432/postgres)
#   BACKUP_CHECK_PG_CONTAINER         name of a running PostgreSQL container: psql, pg_dump and pg_restore run inside it
#                                     (their version then equals the server's). Unset: the ones on PATH, whose major
#                                     version must be at least the server's.
#   TREASURY_BIN                      the service binary (default target/debug/adam-treasury)
#   BACKUP_CHECK_PORT                 the service's port on 127.0.0.1 (default 18089)
#
# Exit status: 0 passed, 1 a check failed, 2 the check could not start. No URL is printed: it can hold a password.
set -eu

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
PROVE_FAIL=0
for arg in "$@"; do
  case "$arg" in
    --prove-it-fails) PROVE_FAIL=1 ;;
    -h | --help) sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done

ADMIN=${TREASURY_TEST_DATABASE_URL:-postgres://postgres@127.0.0.1:5432/postgres}
BIN=${TREASURY_BIN:-$ROOT/target/debug/adam-treasury}
PORT=${BACKUP_CHECK_PORT:-18089}
PG_CONTAINER=${BACKUP_CHECK_PG_CONTAINER:-}
API=http://127.0.0.1:$PORT
OWNER_A=tenant-bk-a
OWNER_B=tenant-bk-b
SRC=bkp_src_$$
DST=bkp_dst_$$

die() { echo "backup-restore: $*" >&2; exit 2; }
for tool in curl jq; do command -v "$tool" >/dev/null 2>&1 || die "$tool is needed and not on PATH"; done
[ -x "$BIN" ] || die "the service binary $BIN is missing: run cargo build -p adam-treasury --locked"
case "$ADMIN" in *\?*) die "TREASURY_TEST_DATABASE_URL must have no query string" ;; esac

# The URL of the databases as the service (on this machine) and as the PostgreSQL tools see them.
HOST_BASE=${ADMIN%/*}
if [ -n "$PG_CONTAINER" ]; then TOOL_BASE=postgres://postgres@127.0.0.1:5432; else TOOL_BASE=$HOST_BASE; fi

# Runs a PostgreSQL client tool: inside the container when one is named, else from PATH.
pg() {
  tool=$1; shift
  if [ -n "$PG_CONTAINER" ]; then docker exec -i "$PG_CONTAINER" "$tool" "$@"; else "$tool" "$@"; fi
}
sql() { # sql DB QUERY: one value per line, no headers, stops at the first error
  pg psql -X -q -At -v ON_ERROR_STOP=1 "$TOOL_BASE/$1" -c "$2"
}

WORK=$(mktemp -d "${TMPDIR:-/tmp}/adam-treasury-backup.XXXXXX")
chmod 700 "$WORK"
SERVICE_PID=""

stop_service() {
  if [ -n "$SERVICE_PID" ]; then
    kill "$SERVICE_PID" 2>/dev/null || true
    wait "$SERVICE_PID" 2>/dev/null || true
    SERVICE_PID=""
  fi
}
cleanup() {
  status=$?
  [ "$status" -eq 0 ] || echo "backup-restore: stopped with exit status $status" >&2
  stop_service
  if [ "$status" -ne 0 ] && [ -f "$WORK/serve.log" ]; then echo "--- the service's log (last lines) ---" >&2; tail -n 20 "$WORK/serve.log" >&2; fi
  for db in "$SRC" "$DST"; do sql postgres "DROP DATABASE IF EXISTS $db WITH (FORCE)" >/dev/null 2>&1 || true; done
  rm -rf "$WORK"
  exit "$status"
}
trap cleanup EXIT INT TERM

# The tools must not be older than the server: pg_dump refuses a newer server.
server_num=$(sql postgres "SHOW server_version_num") || die "cannot reach PostgreSQL"
[ "$server_num" -ge 190000 ] || die "PostgreSQL 19 or later is needed (the server says $server_num)"
client_major=$(pg pg_dump --version | sed -n 's/[^0-9]*\([0-9][0-9]*\).*/\1/p' | head -n 1)
[ "$client_major" -ge $((server_num / 10000)) ] || die "pg_dump is version $client_major, older than the server (use BACKUP_CHECK_PG_CONTAINER)"

CHECKS=0
FAILED=0
check() { # check NAME STATUS: record one assertion
  CHECKS=$((CHECKS + 1))
  if [ "$2" -eq 0 ]; then echo "ok    $1"; else echo "FAIL  $1"; FAILED=$((FAILED + 1)); fi
}

# ---- the service ------------------------------------------------------------------------------------------------------

start_service() { # start_service DB: the headers mode, so the check needs no token issuer
  printf '%s' "$HOST_BASE/$1" > "$WORK/database-url"
  cat > "$WORK/config.yaml" <<YAML
listen: 127.0.0.1:$PORT
database: {url_file: $WORK/database-url}
currencies: [{id: 1, code: EUR, exponent: 2}]
labels: [{id: 2, name: promo}, {id: 1, name: main}]
auth: {mode: headers}
YAML
  "$BIN" serve --config "$WORK/config.yaml" > "$WORK/serve.log" 2>&1 &
  SERVICE_PID=$!
  n=0
  until curl -fsS "$API/readyz" >/dev/null 2>&1; do
    n=$((n + 1)); [ "$n" -le 120 ] || die "the service did not become ready"
    kill -0 "$SERVICE_PID" 2>/dev/null || die "the service exited at start"
    sleep 0.5
  done
}

# call PROC JSON-ARGS [IDEMPOTENCY-KEY] [OWNER]: the answer's body in $WORK/answer, its HTTP status on stdout. In the
# headers mode, every write needs an Idempotency-Key (KEY), and the procedures that act for a person (usage) need the owner and subject headers (ADR 0016): pass OWNER.
call() {
  set -- "$1" "$2" "${3:-}" "${4:-}"
  : > "$WORK/answer"
  if [ -n "$3" ]; then key="idempotency-key: $3"; else key="x-none: 1"; fi
  if [ -n "$4" ]; then owner="x-account-id: $4"; sub="x-edge-sub: member-bk"; else owner="x-none: 1"; sub="x-none: 1"; fi
  curl -sS -o "$WORK/answer" -w '%{http_code}' -X POST "$API/v1/\$procs/$1" \
    -H 'content-type: application/json' -H "$key" -H "$owner" -H "$sub" --data "{\"args\": $2}"
}
# Say what the service answered: the procedure, the status and the body (it holds no secret: ids and amounts).
explain() { echo "backup-restore: $1 answered $2: $(head -c 600 "$WORK/answer" 2>/dev/null)" >&2; }
ok_call() { # ok_call PROC JSON-ARGS [KEY] [OWNER]: fail the run, loudly, when the service answers anything but 200
  code=$(call "$@") || die "$1: curl failed with status $? (no answer)"
  [ "$code" = 200 ] || { explain "$1" "$code"; die "$1 was refused"; }
}

# ---- what is compared -------------------------------------------------------------------------------------------------

# One line per table of the schema (rows and a hash of its content, in a fixed order) and per kind of schema object.
# The ledger's tables, the idempotency records (ob_credit, ob_reversal, ob_usage_event, ob_event_outcome, ob_top_up) and
# the balances are all in it, so one diff covers the lot.
fingerprint() { # fingerprint DB
  tables=$(sql "$1" "SELECT c.relname FROM pg_class c WHERE c.relnamespace = 'public'::regnamespace
                     AND c.relkind IN ('r', 'p') AND NOT c.relispartition ORDER BY 1")
  for t in $tables; do
    sql "$1" "SELECT '$t', count(*), md5(coalesce(string_agg(x::text, E'\n' ORDER BY x::text), '')) FROM \"$t\" x"
  done
  sql "$1" "SELECT 'triggers', count(*) FROM pg_trigger WHERE NOT tgisinternal AND tgrelid IN
              (SELECT oid FROM pg_class WHERE relnamespace = 'public'::regnamespace)"
  sql "$1" "SELECT 'functions', count(*), md5(string_agg(p.oid::regprocedure::text, ',' ORDER BY p.oid::regprocedure::text))
              FROM pg_proc p WHERE p.pronamespace = 'public'::regnamespace"
  sql "$1" "SELECT 'views', count(*) FROM pg_class WHERE relnamespace = 'public'::regnamespace AND relkind = 'v'"
  sql "$1" "SELECT 'constraints', count(*) FROM pg_constraint WHERE connamespace = 'public'::regnamespace"
}

# The ledger's own invariants, read with the SQL the migrations ship, in database $1; each line is a failure.
invariants() { # invariants DB
  n=$(sql "$1" "SELECT count(*) FROM (SELECT t.txn_id FROM ob_txn t LEFT JOIN ob_entry e USING (txn_id)
                  GROUP BY t.txn_id HAVING count(e.txn_id) = 0 OR sum(e.amount) <> 0) q")
  [ "$n" = 0 ] || echo "$n ledger transactions do not balance or have no entry"
  n=$(sql "$1" "SELECT count(*) FROM ob_lot_drift")
  [ "$n" = 0 ] || echo "$n lots drifted from their entries (ob_lot_drift)"
  n=$(sql "$1" "SELECT count(*) FROM ob_debt_drift")
  [ "$n" = 0 ] || echo "$n debts drifted from their entries (ob_debt_drift)"
  n=$(sql "$1" "SELECT count(*) FROM ob_usage_event e WHERE e.state <> 'received'
                  AND NOT EXISTS (SELECT 1 FROM ob_event_outcome o WHERE o.event_id = e.event_id)")
  [ "$n" = 0 ] || echo "$n decided events have no outcome record"
  n=$(sql "$1" "SELECT count(*) FROM ob_credit c WHERE NOT EXISTS (SELECT 1 FROM ob_txn t WHERE t.txn_id = c.txn_id)")
  [ "$n" = 0 ] || echo "$n credits have no ledger transaction"
  # The append-only trigger came back with the data: a delete must be refused (inside a transaction that is rolled back).
  if pg psql -X -q -v ON_ERROR_STOP=1 "$TOOL_BASE/$1" -c "BEGIN; DELETE FROM ob_entry WHERE true; ROLLBACK" >/dev/null 2>&1; then
    echo "ob_entry accepts a delete: its append-only trigger is missing"
  fi
}

# ---- 1. a fresh database, migrated and seeded through the API --------------------------------------------------------

sql postgres "CREATE DATABASE $SRC" >/dev/null
start_service "$SRC"
NOW=$(date -u +%Y-%m-%dT%H:%M:%S.000000Z)
usage_batch() { # usage_batch EVENTID OWNER MICROS
  printf '{"events": [{"eventId": "%s", "owner": "%s", "member": "member-bk", "currency": "EUR", "amountMicros": "%s", "occurredAt": "%s"}]}' \
    "$1" "$2" "$3" "$NOW"
}
grant() { # grant ID SOURCE OWNER LABEL MICROS
  printf '{"creditId": "%s", "source": "%s", "owner": "%s", "currency": "EUR", "label": "%s", "amountMicros": "%s"}' "$1" "$2" "$3" "$4" "$5"
}
account() { printf '{"accountId": "%s", "owner": "%s", "currency": "EUR", "label": "%s"}' "$1" "$2" "$3"; }

ok_call openAccount "$(account bk-main-a "$OWNER_A" main)" bk-open-1
ok_call openAccount "$(account bk-promo-a "$OWNER_A" promo)" bk-open-2
ok_call openAccount "$(account bk-main-b "$OWNER_B" main)" bk-open-3
ok_call grantCredit "$(grant bk-adj-a adjustment "$OWNER_A" main 10000000)" bk-grant-1
ok_call grantCredit "$(grant bk-promo-a promotion "$OWNER_A" promo 2000000)" bk-grant-2
ok_call grantCredit "$(grant bk-adj-b adjustment "$OWNER_B" main 1000000)" bk-grant-3
for i in 1 2 3; do ok_call recordUsage "$(usage_batch "bk-use-a-$i" "$OWNER_A" 1500000)" "bk-key-use-a-$i" "$OWNER_A"; done
# Owner B uses more than it holds: 800 000 micro-units of debt, which must come back too.
ok_call recordUsage "$(usage_batch bk-use-b-1 "$OWNER_B" 1800000)" "bk-key-use-b-1" "$OWNER_B"
n=0
until [ "$(sql "$SRC" "SELECT count(*) FROM ob_event_outcome WHERE state = 'applied'")" = 4 ]; do
  n=$((n + 1)); [ "$n" -le 120 ] || die "the seeded usage was not drained"
  sleep 0.5
done
stop_service

# The seed must be worth restoring: debt booked, credit drawn, every record present.
debt_b=$(sql "$SRC" "SELECT debt FROM ob_balance WHERE owner = '$OWNER_B'")
[ "$debt_b" = 800000 ] || die "the seed did not book the debt it should (owner B owes $debt_b)"
[ "$(sql "$SRC" "SELECT count(*) FROM ob_credit")" = 3 ] || die "the seed does not hold three credits"
sql "$SRC" "SELECT count(*) FROM ob_entry" | grep -qv '^0$' || die "the seed holds no entry"
inv=$(invariants "$SRC"); [ -z "$inv" ] || die "the source database is already inconsistent: $inv"
fingerprint "$SRC" > "$WORK/source.fp"

# ---- 2. back up, restore into a fresh database -----------------------------------------------------------------------

# The proof run takes a backup that lacks the data of one ledger table, as a broken backup job would.
DUMP_EXTRA=""
if [ "$PROVE_FAIL" -eq 1 ]; then DUMP_EXTRA="--exclude-table-data=ob_entry"; fi
# shellcheck disable=SC2086
pg pg_dump --format=custom --no-owner --no-privileges $DUMP_EXTRA "$TOOL_BASE/$SRC" > "$WORK/backup.dump" || die "pg_dump failed"
[ -s "$WORK/backup.dump" ] || die "pg_dump wrote nothing"
sql postgres "CREATE DATABASE $DST" >/dev/null
pg pg_restore --no-owner --no-privileges --exit-on-error --dbname "$TOOL_BASE/$DST" < "$WORK/backup.dump" \
  || die "pg_restore failed"

# ---- 3. verify -------------------------------------------------------------------------------------------------------

fingerprint "$DST" > "$WORK/restored.fp"
if diff "$WORK/source.fp" "$WORK/restored.fp" > "$WORK/fp.diff"; then check "every table, function, trigger and constraint came back" 0
else check "every table, function, trigger and constraint came back" 1; sed 's/^/        /' "$WORK/fp.diff"; fi
inv=$(invariants "$DST")
if [ -z "$inv" ]; then check "the ledger invariants hold after the restore" 0
else check "the ledger invariants hold after the restore" 1; echo "$inv" | sed 's/^/        /'; fi

if [ "$PROVE_FAIL" -eq 0 ] && [ "$FAILED" -eq 0 ]; then
  # The service runs on the restored database, and a replay of what was seeded is still recognised and moves nothing.
  start_service "$DST"
  code=$(call recordUsage "$(usage_batch bk-use-a-1 "$OWNER_A" 1500000)" "bk-key-replay-1" "$OWNER_A") || die "replay: curl failed"
  if [ "$code" = 200 ] && [ "$(jq -r '"\(.accepted) \(.replayed)"' "$WORK/answer")" = "0 1" ]; then
    check "a replayed usage event is recognised" 0; else check "a replayed usage event is recognised" 1; explain recordUsage "$code"; fi
  code=$(call recordUsage "$(usage_batch bk-use-a-1 "$OWNER_A" 9999999)" "bk-key-conflict-1" "$OWNER_A") || die "conflict: curl failed"
  if [ "$code" = 409 ]; then check "a changed payload under a used event id is refused" 0
  else check "a changed payload under a used event id is refused" 1; explain recordUsage "$code"; fi
  code=$(call grantCredit "$(grant bk-adj-a adjustment "$OWNER_A" main 10000000)" "bk-key-replay-2") || die "replay: curl failed"
  if [ "$code" = 200 ] && [ "$(jq -r .replayed "$WORK/answer")" = true ]; then
    check "a replayed credit is recognised" 0; else check "a replayed credit is recognised" 1; explain grantCredit "$code"; fi
  stop_service
  fingerprint "$DST" > "$WORK/replayed.fp"
  # Every keyed call writes its answer to `cratestack_idempotency`, the API's cache of answers by Idempotency-Key: three
  # new rows are expected. Every other table, the whole ledger included, must be as the dump left it.
  grep -v '^cratestack_idempotency|' "$WORK/source.fp" > "$WORK/source.ledger.fp"
  grep -v '^cratestack_idempotency|' "$WORK/replayed.fp" > "$WORK/replayed.ledger.fp"
  if diff -q "$WORK/source.ledger.fp" "$WORK/replayed.ledger.fp" >/dev/null; then check "the replays wrote nothing to the ledger" 0
  else check "the replays wrote nothing to the ledger" 1; diff "$WORK/source.ledger.fp" "$WORK/replayed.ledger.fp" | sed 's/^/        /'; fi
fi

echo "$CHECKS checks, $FAILED failed"
if [ "$PROVE_FAIL" -eq 1 ]; then
  # The backup left out the data of ob_entry: the check must have noticed.
  if [ "$FAILED" -gt 0 ]; then echo "the check noticed the broken restore, as it must"; exit 0; fi
  echo "the check did NOT notice a backup without the data of ob_entry" >&2
  exit 1
fi
[ "$FAILED" -eq 0 ] || exit 1
