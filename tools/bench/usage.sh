#!/bin/sh
# The usage benchmark (docs/size-a-deployment.md): start `adam-treasury serve` on a fresh database, drive the write path
# (`recordUsage`, in batches) and a read (`getAllowed`) at fixed concurrency, and report throughput, latency and how
# the database grows. One fresh database and one service per scenario. It is a benchmark of one machine, not a promise.
#
#   sh tools/bench/usage.sh            the full matrix (a few minutes)
#   sh tools/bench/usage.sh --smoke    one small scenario: CI's check that the benchmark still completes (no threshold)
#
# Needs: curl, jq, awk, psql, the built service and driver:
#   cargo build --release -p adam-treasury -p adam-treasury-bench --locked
# PostgreSQL 19: the server BENCH_DATABASE_URL names (its user may create databases), or, when unset, a throwaway one this
# script starts in a temporary directory and removes at the end (it runs it as the `postgres` user when you are root).
#   BENCH_DATABASE_URL     an admin URL, no query string (default: start a throwaway server, PG_BIN, port 54331)
#   BENCH_PG_CONTAINER     name of a running PostgreSQL container: psql runs inside it
#   BENCH_PG_ARGS          extra `postgres -c name=value` options for the throwaway server (default: none, the server's defaults)
#   TREASURY_BIN           the service (default target/release/adam-treasury)
#   BENCH_BIN              the driver (default target/release/usage-bench)
#   BENCH_PORT             the service's port on 127.0.0.1 (default 18090)
#   BENCH_EVENTS           events per scenario (default 20000)
#   BENCH_READS            getAllowed calls per scenario (default 5000), sent after every event is decided
#   BENCH_PRELOAD          events written and decided before the measured write, as a first round (default 0; 500 in --smoke). The owners'
#                          members then hold this many events when the measured write starts
#   BENCH_AFTER_PRELOAD_SQL  SQL to run on the database after the preload is decided and before the measured write, a statement
#                          or several (for example "VACUUM (ANALYZE) ob_event_outcome") (default: none)
#   BENCH_READ_DURING      getAllowed calls at a time while the measured write is being decided (default 0: none; 2 in --smoke). They run for
#                          BENCH_READ_DURING_SECONDS (default 15; 2 in --smoke), so choose BENCH_EVENTS for a drain that lasts longer
#   BENCH_SCENARIOS        one scenario per line: "OWNERS BATCH CONCURRENCY POOL [SERVICES]" (default: the matrix below)
#   BENCH_DRAIN_TIMEOUT    seconds to wait for every event to be decided (default 600)
#   BENCH_OUT              write the results, one JSON line per scenario, to this file
#   BENCH_POOLER           "session": start PgBouncer in session pool mode between the service and PostgreSQL, and run the same
#                          scenarios through it (default: none, the service connects to PostgreSQL itself). Needs `pgbouncer` on
#                          PATH (1.21 or later) and a BENCH_DATABASE_URL, or the throwaway server, with no password. The
#                          script's own queries still go to PostgreSQL directly. Only session mode: the service's drain holds a
#                          `LISTEN` connection, which transaction mode cannot carry (ADR 0010)
#   BENCH_POOLER_PORT      PgBouncer's port on 127.0.0.1 (default 54332)
#
# Exit status: 0 completed, 1 a scenario failed (an error, an event not applied, the ledger not summing to zero), 2 it could
# not start. No database URL is printed: it can hold a password.
set -eu

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
SMOKE=0
for arg in "$@"; do
  case "$arg" in
    --smoke) SMOKE=1 ;;
    -h | --help) sed -n '2,38p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done

if [ "$SMOKE" -eq 1 ]; then
  EVENTS=${BENCH_EVENTS:-2000}
  READS=${BENCH_READS:-500}
  SCENARIOS=${BENCH_SCENARIOS:-"20 100 4 10 1"}
else
  EVENTS=${BENCH_EVENTS:-20000}
  READS=${BENCH_READS:-5000}
  # OWNERS BATCH CONCURRENCY POOL SERVICES. Concurrency 1 to 64 over many owners, then what one owner does, then what a batch of
  # one event does, then what a bigger pool does.
  SCENARIOS=${BENCH_SCENARIOS:-"100 100 1 10 1
100 100 4 10 1
100 100 16 10 1
100 100 64 10 1
1 100 16 10 1
100 1 16 10 1
100 1000 16 10 1
100 100 64 50 1
100 100 16 10 2
100 100 16 10 3"}
fi
ADMIN=${BENCH_DATABASE_URL:-}
BIN=${TREASURY_BIN:-$ROOT/target/release/adam-treasury}
DRIVER=${BENCH_BIN:-$ROOT/target/release/usage-bench}
PORT=${BENCH_PORT:-18090}
PG_CONTAINER=${BENCH_PG_CONTAINER:-}
POOLER=${BENCH_POOLER:-}
POOLER_PORT=${BENCH_POOLER_PORT:-54332}
DRAIN_TIMEOUT=${BENCH_DRAIN_TIMEOUT:-600}
# The smoke run also preloads a few events and reads during the drain, so CI covers those paths.
PRELOAD=${BENCH_PRELOAD:-$([ "$SMOKE" -eq 1 ] && echo 500 || echo 0)}
AFTER_PRELOAD_SQL=${BENCH_AFTER_PRELOAD_SQL:-}
READ_DURING=${BENCH_READ_DURING:-$([ "$SMOKE" -eq 1 ] && echo 2 || echo 0)}
READ_DURING_SECONDS=${BENCH_READ_DURING_SECONDS:-$([ "$SMOKE" -eq 1 ] && echo 2 || echo 15)}
API=http://127.0.0.1:$PORT

die() { echo "bench: $*" >&2; exit 2; }
for tool in curl jq awk; do command -v "$tool" >/dev/null 2>&1 || die "$tool is needed and not on PATH"; done
[ -n "$PG_CONTAINER" ] || command -v psql >/dev/null 2>&1 || die "psql is needed and not on PATH (or set BENCH_PG_CONTAINER)"
[ -x "$BIN" ] || die "the service $BIN is missing: cargo build --release -p adam-treasury --locked"
[ -x "$DRIVER" ] || die "the driver $DRIVER is missing: cargo build --release -p adam-treasury-bench --locked"
case "$ADMIN" in *\?*) die "BENCH_DATABASE_URL must have no query string" ;; esac
case "$POOLER" in
  "" | session) ;;
  *) die "BENCH_POOLER is \"session\" or unset, not \"$POOLER\"" ;;
esac
[ -z "$POOLER" ] || command -v pgbouncer >/dev/null 2>&1 || die "pgbouncer is needed for BENCH_POOLER and not on PATH"

WORK=$(mktemp -d "${TMPDIR:-/tmp}/adam-treasury-bench.XXXXXX")
chmod 755 "$WORK"
SERVICE_PIDS=""
POOLER_STARTED=""
SAMPLER_PID=""
READER_PID=""
PG_STARTED=""
DB=""

pg_as() { # run a command as the postgres user when this script is root (PostgreSQL refuses to run as root)
  if [ "$(id -u)" -eq 0 ]; then su postgres -s /bin/sh -c "$(sh_quote "$@")"; else "$@"; fi
}
sh_quote() { # each argument single-quoted, so `su -c` gets the same arguments a direct call does
  for arg in "$@"; do printf "'%s' " "$(printf '%s' "$arg" | sed "s/'/'\\\\''/g")"; done
}

stop_service() {
  for pid in $SERVICE_PIDS; do kill "$pid" 2>/dev/null || true; done
  for pid in $SERVICE_PIDS; do wait "$pid" 2>/dev/null || true; done
  SERVICE_PIDS=""
  if [ -n "$READER_PID" ]; then kill "$READER_PID" 2>/dev/null || true; wait "$READER_PID" 2>/dev/null || true; READER_PID=""; fi
  if [ -n "$SAMPLER_PID" ]; then kill "$SAMPLER_PID" 2>/dev/null || true; wait "$SAMPLER_PID" 2>/dev/null || true; SAMPLER_PID=""; fi
}
cleanup() {
  status=$?
  [ "$status" -eq 0 ] || echo "bench: stopped with exit status $status" >&2
  stop_service
  if [ "$status" -ne 0 ] && [ -f "$WORK/serve-0.log" ]; then echo "--- the first service's log (last lines) ---" >&2; tail -n 20 "$WORK/serve-0.log" >&2; fi
  if [ -n "$DB" ]; then sql postgres "DROP DATABASE IF EXISTS $DB WITH (FORCE)" >/dev/null 2>&1 || true; fi
  if [ -n "$POOLER_STARTED" ] && [ -f "$WORK/pgbouncer/pgbouncer.pid" ]; then kill "$(cat "$WORK/pgbouncer/pgbouncer.pid")" 2>/dev/null || true; fi
  if [ -n "$PG_STARTED" ]; then pg_as "$PG_BIN/pg_ctl" -D "$WORK/pg/data" -m immediate stop >/dev/null 2>&1 || true; fi
  rm -rf "$WORK"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# ---- PostgreSQL ------------------------------------------------------------------------------------------------------

if [ -z "$ADMIN" ]; then
  PG_BIN=${PG_BIN:-$(pg_config --bindir 2>/dev/null || echo /usr/lib/postgresql/19/bin)}
  [ -x "$PG_BIN/initdb" ] || die "no PostgreSQL 19 to start: set BENCH_DATABASE_URL, or PG_BIN to its bin directory"
  mkdir -p "$WORK/pg"
  if [ "$(id -u)" -eq 0 ]; then chown postgres "$WORK/pg"; fi
  pg_as "$PG_BIN/initdb" -D "$WORK/pg/data" -A trust -U postgres >/dev/null
  # shellcheck disable=SC2086
  opts="-p 54331 -k $WORK/pg -c listen_addresses=127.0.0.1"
  for o in ${BENCH_PG_ARGS:-}; do opts="$opts -c $o"; done
  pg_as "$PG_BIN/pg_ctl" -D "$WORK/pg/data" -o "$opts" -l "$WORK/pg/postgres.log" -w start >/dev/null
  PG_STARTED=1
  ADMIN=postgres://postgres@127.0.0.1:54331/postgres
fi
HOST_BASE=${ADMIN%/*}
if [ -n "$PG_CONTAINER" ]; then TOOL_BASE=postgres://postgres@127.0.0.1:5432; else TOOL_BASE=$HOST_BASE; fi
sql() { # sql DB QUERY: one value per line, no headers, stops at the first error
  if [ -n "$PG_CONTAINER" ]; then
    docker exec -i "$PG_CONTAINER" psql -X -q -At -v ON_ERROR_STOP=1 "$TOOL_BASE/$1" -c "$2"
  else
    psql -X -q -At -v ON_ERROR_STOP=1 "$TOOL_BASE/$1" -c "$2"
  fi
}
sql_script() { # sql_script DB TEXT: run TEXT as a script, one statement at a time (so it may hold a VACUUM)
  if [ -n "$PG_CONTAINER" ]; then
    printf '%s\n' "$2" | docker exec -i "$PG_CONTAINER" psql -X -q -At -v ON_ERROR_STOP=1 "$TOOL_BASE/$1" -f -
  else
    printf '%s\n' "$2" | psql -X -q -At -v ON_ERROR_STOP=1 "$TOOL_BASE/$1" -f -
  fi
}
# ---- PgBouncer (BENCH_POOLER=session) --------------------------------------------------------------------------------

SERVICE_BASE=$HOST_BASE
if [ -n "$POOLER" ]; then
  # HOST_BASE is postgres://USER@HOST:PORT. The service connects to PgBouncer, which connects here. No password: PgBouncer
  # trusts its local clients, and the upstream must trust PgBouncer.
  upstream=${HOST_BASE#*://}
  case "$upstream" in *:*@*) die "BENCH_POOLER needs a BENCH_DATABASE_URL with no password" ;; esac
  pg_user=${upstream%@*}
  pg_addr=${upstream#*@}
  pg_host=${pg_addr%:*}
  pg_port=${pg_addr##*:}
  case "$pg_port" in '' | *[!0-9]*) pg_port=5432 ;; esac
  mkdir -p "$WORK/pgbouncer"
  if [ "$(id -u)" -eq 0 ]; then chown postgres "$WORK/pgbouncer"; fi
  printf '"%s" ""\n' "$pg_user" > "$WORK/pgbouncer/userlist.txt"
  # Session mode holds one server connection per client connection, so the pool must cover every service's pool.
  # `*` passes each scenario's fresh database through. No `ignore_startup_parameters`: the service sends only the ones
  # PgBouncer tracks (crates/adam-treasury-pg/src/lib.rs).
  cat > "$WORK/pgbouncer/pgbouncer.ini" <<INI
[databases]
* = host=$pg_host port=$pg_port
[pgbouncer]
listen_addr = 127.0.0.1
listen_port = $POOLER_PORT
auth_type = trust
auth_file = $WORK/pgbouncer/userlist.txt
pool_mode = session
max_client_conn = 1000
default_pool_size = 90
unix_socket_dir =
logfile = $WORK/pgbouncer/pgbouncer.log
pidfile = $WORK/pgbouncer/pgbouncer.pid
INI
  pg_as "$(command -v pgbouncer)" -d "$WORK/pgbouncer/pgbouncer.ini" || die "PgBouncer did not start"
  POOLER_STARTED=1
  if command -v pg_isready >/dev/null 2>&1; then
    n=0
    until pg_isready -q -h 127.0.0.1 -p "$POOLER_PORT"; do
      n=$((n + 1)); [ "$n" -le 30 ] || die "PgBouncer did not answer on port $POOLER_PORT"
      sleep 1
    done
  else
    sleep 3
  fi
  SERVICE_BASE=postgres://$pg_user@127.0.0.1:$POOLER_PORT
fi

server_num=$(sql postgres "SHOW server_version_num") || die "cannot reach PostgreSQL"
[ "$server_num" -ge 190000 ] || die "PostgreSQL 19 or later is needed (the server says $server_num)"

now() { date +%s.%N; }

# ---- the machine -----------------------------------------------------------------------------------------------------

cpu_model=$(sed -n 's/^model name[^:]*: *//p' /proc/cpuinfo 2>/dev/null | head -n 1)
mem_mb=$(awk '/^MemTotal:/ { printf "%d", $2 / 1024 }' /proc/meminfo 2>/dev/null || echo 0)
setting() { sql postgres "SELECT setting || coalesce(unit, '') FROM pg_settings WHERE name = '$1'"; }
echo "== the machine (one box runs the driver, the service and PostgreSQL together)"
echo "cpus:      $(nproc 2>/dev/null || echo '?') (${cpu_model:-unknown})"
echo "memory:    $mem_mb MB"
echo "kernel:    $(uname -sr)"
echo "postgres:  $(sql postgres 'SHOW server_version')"
for s in shared_buffers work_mem max_connections fsync synchronous_commit wal_sync_method max_wal_size checkpoint_timeout autovacuum; do
  echo "  $s = $(setting "$s")"
done
if [ -n "$POOLER" ]; then
  echo "pooler:    $(pgbouncer --version | head -n 1) in $POOLER pool mode, between the service and PostgreSQL"
else
  echo "pooler:    none (the service connects to PostgreSQL)"
fi
echo "events per scenario: $EVENTS (after $PRELOAD preloaded); getAllowed calls: $READS; reads during the drain: $READ_DURING at a time for ${READ_DURING_SECONDS}s; mode: $([ "$SMOKE" -eq 1 ] && echo smoke || echo full)"
echo

# ---- one scenario ----------------------------------------------------------------------------------------------------

FAILED=0
RESULTS="$WORK/results.jsonl"
: > "$RESULTS"

start_service() { # start_service DB POOL INSTANCES: INSTANCES services on one database, on ports PORT, PORT+1, ...
  printf '%s' "$SERVICE_BASE/$1" > "$WORK/database-url"
  k=0
  while [ "$k" -lt "$3" ]; do
    port=$((PORT + k))
    cat > "$WORK/config-$k.yaml" <<YAML
listen: 127.0.0.1:$port
database: {url_file: $WORK/database-url, pool: {maxConnections: $2}}
currencies: [{id: 1, code: EUR, exponent: 2}]
labels: [{id: 1, name: main}]
auth: {mode: headers, operator_subjects: [ops-bench]}
YAML
    "$BIN" serve --config "$WORK/config-$k.yaml" > "$WORK/serve-$k.log" 2>&1 &
    SERVICE_PIDS="$SERVICE_PIDS $!"
    # The first one migrates; start the others once it listens.
    n=0
    until curl -fsS "http://127.0.0.1:$port/readyz" >/dev/null 2>&1; do
      n=$((n + 1)); [ "$n" -le 240 ] || die "the service did not become ready"
      kill -0 "${SERVICE_PIDS##* }" 2>/dev/null || die "the service exited at start"
      sleep 0.5
    done
    k=$((k + 1))
  done
}

# Sizes of the tables the write path grows, in bytes with indexes and TOAST (pg_total_relation_size), and their rows.
# One line per table: name, rows, bytes. The usage queue is the sum over its partitions.
table_sizes() { # table_sizes DB
  sql "$1" "SELECT 'ob_usage_event', (SELECT count(*) FROM ob_usage_event),
                   (SELECT coalesce(sum(pg_total_relation_size(relid)), 0) FROM pg_partition_tree('ob_usage_event') WHERE isleaf)"
  for t in ob_event_outcome ob_txn ob_entry ob_lot ob_balance cratestack_idempotency; do
    sql "$1" "SELECT '$t', (SELECT count(*) FROM $t), pg_total_relation_size('$t')"
  done
  sql "$1" "SELECT 'database', 0, pg_database_size('$1')"
}

scenario() { # scenario OWNERS BATCH CONCURRENCY POOL INSTANCES
  owners=$1; batch=$2; conc=$3; pool=$4; inst=${5:-1}
  name="owners=$owners batch=$batch concurrency=$conc pool=$pool services=$inst"
  URLS=$API
  k=1
  while [ "$k" -lt "$inst" ]; do URLS="$URLS,http://127.0.0.1:$((PORT + k))"; k=$((k + 1)); done
  echo "== $name"
  DB=bench_$$
  sql postgres "CREATE DATABASE $DB" >/dev/null
  start_service "$DB" "$pool" "$inst"
  grep -q "database pool: at most $pool," "$WORK/serve-0.log" || die "the service did not start with a pool of $pool"
  "$DRIVER" --url "$URLS" --owners "$owners" seed >/dev/null || { echo "seed failed" >&2; FAILED=1; return 0; }
  if [ "$PRELOAD" -gt 0 ]; then
    "$DRIVER" --url "$URLS" --owners "$owners" write --events "$PRELOAD" --batch "$batch" --concurrency "$conc" --round pre \
      --occurred-at "$(date -u +%Y-%m-%dT%H:%M:%S.000000Z)" > /dev/null || { echo "the preload failed" >&2; FAILED=1; return 0; }
    while [ "$(sql "$DB" "SELECT count(*) FROM ob_event_outcome WHERE state <> 'pending'")" -lt "$PRELOAD" ]; do sleep 0.2; done
    [ -z "$AFTER_PRELOAD_SQL" ] || sql_script "$DB" "$AFTER_PRELOAD_SQL" > /dev/null
  fi
  # Let the first autovacuum round and the checkpoint of the seed pass, then measure from a settled database.
  sql "$DB" "CHECKPOINT" >/dev/null 2>&1 || true
  table_sizes "$DB" > "$WORK/sizes.before"

  # Sample what the active backends wait on, twice a second, for the whole write and drain.
  : > "$WORK/waits.raw"
  (
    while :; do
      sql postgres "SELECT what || '|' || count(*) FROM (SELECT CASE WHEN query LIKE '%ob_drain%' THEN 'drain' WHEN query LIKE '%ob_intake%' THEN 'intake' ELSE 'other' END
                      || ' ' || coalesce(wait_event_type || ':' || wait_event, 'on CPU') AS what
                    FROM pg_stat_activity WHERE datname = '$DB' AND state = 'active' AND pid <> pg_backend_pid()) q GROUP BY what" >> "$WORK/waits.raw" 2>/dev/null || true
      sleep 0.5
    done
  ) &
  SAMPLER_PID=$!

  occurred=$(date -u +%Y-%m-%dT%H:%M:%S.000000Z)
  t0=$(now)
  if [ "$READ_DURING" -gt 0 ]; then
    "$DRIVER" --url "$URLS" --owners "$owners" read --requests 100000000 --concurrency "$READ_DURING" \
      --max-seconds "$READ_DURING_SECONDS" > "$WORK/read-during.json" &
    READER_PID=$!
  else
    echo '{}' > "$WORK/read-during.json"
  fi
  "$DRIVER" --url "$URLS" --owners "$owners" write --events "$EVENTS" --batch "$batch" --concurrency "$conc" \
    --occurred-at "$occurred" > "$WORK/write.json" || { echo "the write phase failed" >&2; FAILED=1; stop_service; sql postgres "DROP DATABASE IF EXISTS $DB WITH (FORCE)" >/dev/null; DB=""; return 0; }
  t1=$(now)
  decided=0
  while :; do
    decided=$(sql "$DB" "SELECT count(*) FROM ob_event_outcome WHERE state <> 'pending'")
    [ "$decided" -ge "$((PRELOAD + EVENTS))" ] && break
    awk -v a="$t0" -v b="$(now)" -v max="$DRAIN_TIMEOUT" 'BEGIN { exit !(b - a > max) }' && { echo "only $decided of $EVENTS events were decided in ${DRAIN_TIMEOUT}s" >&2; FAILED=1; break; }
    sleep 0.2
  done
  t2=$(now)
  if [ -n "$READER_PID" ]; then wait "$READER_PID" || { echo "the reads during the drain failed" >&2; FAILED=1; }; READER_PID=""; fi
  kill "$SAMPLER_PID" 2>/dev/null || true; wait "$SAMPLER_PID" 2>/dev/null || true; SAMPLER_PID=""

  # What was booked: every event applied, and the ledger sums to zero.
  applied=$(sql "$DB" "SELECT count(*) FROM ob_event_outcome WHERE state = 'applied'")
  sum=$(sql "$DB" "SELECT coalesce(sum(amount), 0) FROM ob_entry")
  [ "$applied" -eq "$((PRELOAD + EVENTS))" ] || { echo "$applied of $((PRELOAD + EVENTS)) events were applied" >&2; FAILED=1; }
  [ "$sum" = 0 ] || { echo "the ledger's entries sum to $sum, not zero" >&2; FAILED=1; }
  table_sizes "$DB" > "$WORK/sizes.after"

  "$DRIVER" --url "$URLS" --owners "$owners" read --requests "$READS" --concurrency "$conc" > "$WORK/read.json" \
    || { echo "the read phase failed" >&2; FAILED=1; echo '{}' > "$WORK/read.json"; }
  stop_service

  # Samples: how many times, over all samples, a backend ran which statement and waited on what.
  waits=$(awk -F'|' '{ c[$1] += $2; t += $2 } END { for (k in c) printf "%s\t%d\t%.1f\n", k, c[k], 100 * c[k] / t }' "$WORK/waits.raw" \
    | sort -t "$(printf '\t')" -k2,2nr | head -n 6 | jq -R -s -c 'split("\n") | map(select(length > 0) | split("\t") | {what: .[0], samples: (.[1] | tonumber), percent: (.[2] | tonumber)})')
  sizes=$(awk -F'|' -v e="$EVENTS" 'NR == FNR { b[$1] = $3; next } { printf "%s\t%d\t%d\t%.1f\n", $1, $2, $3 - b[$1], ($3 - b[$1]) * 1000 / e }' "$WORK/sizes.before" "$WORK/sizes.after" \
    | jq -R -s -c 'split("\n") | map(select(length > 0) | split("\t") | {table: .[0], rows: (.[1] | tonumber), bytes_added: (.[2] | tonumber), bytes_per_1000_events: (.[3] | tonumber)})')
  jq -c -n --argjson w "$(cat "$WORK/write.json")" --argjson r "$(cat "$WORK/read.json")" --argjson rd "$(cat "$WORK/read-during.json")" --argjson waits "$waits" --argjson sizes "$sizes" \
    --argjson owners "$owners" --argjson batch "$batch" --argjson pool "$pool" --argjson services "$inst" \
    --argjson write_s "$(awk -v a="$t0" -v b="$t1" 'BEGIN { printf "%.3f", b - a }')" --argjson all_s "$(awk -v a="$t0" -v b="$t2" 'BEGIN { printf "%.3f", b - a }')" \
    --argjson events "$EVENTS" --argjson preload "$PRELOAD" --arg pooler "${POOLER:-none}" \
    '{pooler: $pooler, owners: $owners, batch: $batch, pool: $pool, services: $services, concurrency: $w.concurrency, events: $events, preload: $preload,
      intake: $w, decided_events_per_s: (($events / $all_s) | round), seconds_to_decide_all: $all_s, seconds_to_accept_all: $write_s,
      read_during_drain: $rd, read: $r, waits: $waits, sizes: $sizes}' | tee -a "$RESULTS" > /dev/null
  tail -n 1 "$RESULTS" | jq -r '"  accepted \(.intake.events_per_s) events/s, decided \(.decided_events_per_s) events/s end to end; call latency ms p50 \(.intake.p50_ms) p95 \(.intake.p95_ms) p99 \(.intake.p99_ms); getAllowed \(.read.requests_per_s) calls/s, p50 \(.read.p50_ms) p95 \(.read.p95_ms) p99 \(.read.p99_ms)"'
  sql postgres "DROP DATABASE IF EXISTS $DB WITH (FORCE)" >/dev/null; DB=""
}

printf '%s\n' "$SCENARIOS" | while read -r o b c p i; do
  [ -n "$o" ] || continue
  echo "$o $b $c $p ${i:-1}"
done > "$WORK/scenarios"
while read -r o b c p i; do scenario "$o" "$b" "$c" "$p" "$i"; done < "$WORK/scenarios"

# ---- the report ------------------------------------------------------------------------------------------------------

echo
echo "== results (this box only; the driver, the service and PostgreSQL share its CPUs)"
echo "| owners | batch | concurrency | pool | services | accepted events/s | decided events/s | call p50 ms | p95 ms | p99 ms | getAllowed calls/s | read p50 ms | p95 ms | p99 ms |"
echo "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"
jq -r '"| \(.owners) | \(.batch) | \(.concurrency) | \(.pool) | \(.services) | \(.intake.events_per_s) | \(.decided_events_per_s) | \(.intake.p50_ms) | \(.intake.p95_ms) | \(.intake.p99_ms) | \(.read.requests_per_s) | \(.read.p50_ms) | \(.read.p95_ms) | \(.read.p99_ms) |"' "$RESULTS"
if [ "$READ_DURING" -gt 0 ]; then
  echo
  echo "== getAllowed while the events were being decided ($READ_DURING at a time), against the same calls after the drain"
  echo "| owners | services | preloaded events | decide seconds | during: calls/s | p50 ms | p95 ms | p99 ms | after: calls/s | p50 ms | p95 ms | p99 ms |"
  echo "|---|---|---|---|---|---|---|---|---|---|---|---|"
  jq -r '"| \(.owners) | \(.services) | \(.preload) | \(.seconds_to_decide_all) | \(.read_during_drain.requests_per_s) | \(.read_during_drain.p50_ms) | \(.read_during_drain.p95_ms) | \(.read_during_drain.p99_ms) | \(.read.requests_per_s) | \(.read.p50_ms) | \(.read.p95_ms) | \(.read.p99_ms) |"' "$RESULTS"
fi
echo
echo "== growth per 1 000 events, by scenario (bytes, pg_total_relation_size: heap, indexes and TOAST)"
jq -r '"owners=\(.owners) batch=\(.batch) concurrency=\(.concurrency) pool=\(.pool) services=\(.services): " + ([.sizes[] | "\(.table) \(.bytes_per_1000_events | round)"] | join("; "))' "$RESULTS"
echo
echo "== what the active database sessions did, by scenario (share of samples, every 0.5 s)"
jq -r '"owners=\(.owners) batch=\(.batch) concurrency=\(.concurrency) pool=\(.pool) services=\(.services): " + ([.waits[] | "\(.what) \(.percent)%"] | join("; "))' "$RESULTS"
if [ -n "${BENCH_OUT:-}" ]; then cp "$RESULTS" "$BENCH_OUT"; fi

if [ "$FAILED" -ne 0 ]; then echo "bench: a scenario failed" >&2; exit 1; fi
echo "bench: every scenario completed"
