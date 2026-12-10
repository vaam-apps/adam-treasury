#!/bin/sh
# Proves the shipped Alertmanager routing example (deploy/alerts/alertmanager.example.yaml) against a real
# Alertmanager: critical alerts reach the `page` receiver with its bearer token, warnings reach `ticket`, a critical
# alert silences the warning of the same job, and an unknown severity falls to `ticket`. The receivers are two local
# webhook stand-ins that record what they get; no paging service is called and no secret is read. Run it with
#   sh tools/observability/routing-check.sh
# Needs python3 and curl. The Alertmanager binary comes from tools/observability/fetch.py at the pin of versions.env.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
. "$here/versions.env"
cache=${OBS_CACHE:-${HOME:-/tmp}/.cache/adam-treasury-observability}
am_dir=$cache/alertmanager-$ALERTMANAGER_TAG
am_port=${OBS_ALERTMANAGER_PORT:-9093}
page_port=${OBS_PAGE_SINK_PORT:-9291}
ticket_port=${OBS_TICKET_SINK_PORT:-9292}
mkdir -p "$cache"
python3 -I "$here/fetch.py" image "$ALERTMANAGER_REPO" "$ALERTMANAGER_DIGEST" "$am_dir" bin/alertmanager bin/amtool

work=$(mktemp -d)
pids=""
cleanup() {
  status=$?
  trap - EXIT INT TERM
  for pid in $pids; do kill "$pid" 2>/dev/null || true; done
  for pid in $pids; do wait "$pid" 2>/dev/null || true; done
  if [ "$status" -ne 0 ] && [ -f "$work/alertmanager.log" ]; then tail -n 40 "$work/alertmanager.log"; fi
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT INT TERM

# The mounted files, made up here: the targets are the local sinks and the token is not a secret.
mkdir -p "$work/secrets"
printf 'http://127.0.0.1:%s/page\n' "$page_port" >"$work/secrets/page-url"
printf 'test-only-not-a-secret\n' >"$work/secrets/page-token"
printf 'http://127.0.0.1:%s/ticket\n' "$ticket_port" >"$work/secrets/ticket-url"

# The shipped file with the secrets directory and the three timers replaced. Each replacement must match.
sed -e "s#/etc/alertmanager/secrets#$work/secrets#" \
  -e 's/group_wait: 30s/group_wait: 1s/' -e 's/group_interval: 5m/group_interval: 2s/' \
  -e 's/repeat_interval: 4h/repeat_interval: 1h/' \
  "$root/deploy/alerts/alertmanager.example.yaml" >"$work/alertmanager.yml"
for want in "$work/secrets" 'group_wait: 1s' 'group_interval: 2s' 'repeat_interval: 1h'; do
  grep -q -- "$want" "$work/alertmanager.yml" || { echo "the example no longer holds the line for: $want" >&2; exit 1; }
done

"$am_dir/amtool" check-config "$root/deploy/alerts/alertmanager.example.yaml" >/dev/null
# The route tree, asked without starting anything.
route() { "$am_dir/amtool" config routes test --config.file="$work/alertmanager.yml" "$@"; }
[ "$(route severity=critical job=x)" = page ]
[ "$(route severity=warning job=x)" = ticket ]
[ "$(route severity=info job=x)" = ticket ]

python3 -I "$here/routing_sink.py" "$work/page.jsonl" "$page_port" "$work/ticket.jsonl" "$ticket_port" &
pids="$pids $!"
"$am_dir/alertmanager" --config.file="$work/alertmanager.yml" --storage.path="$work/data" \
  --web.listen-address="127.0.0.1:$am_port" --cluster.listen-address= >"$work/alertmanager.log" 2>&1 &
pids="$pids $!"
i=0
until curl -sf --noproxy '*' -o /dev/null "http://127.0.0.1:$am_port/-/ready"; do
  i=$((i + 1)); [ "$i" -le 120 ] || { echo "Alertmanager was not ready in 60 s" >&2; exit 1; }
  sleep 0.5
done

post() { # alertname severity job
  curl -sf --noproxy '*' -X POST -H 'Content-Type: application/json' "http://127.0.0.1:$am_port/api/v2/alerts" \
    -d "[{\"labels\":{\"alertname\":\"$1\",\"severity\":\"$2\",\"job\":\"$3\"}}]" >/dev/null
}
# job a: a critical and a warning together (the warning is inhibited). job b: a warning alone. job c: an unknown severity.
post TreasuryQueueBacklogCritical critical a
post TreasuryQueueBacklogWarning warning a
post TreasuryPoolSaturatedWarning warning b
post TreasuryTestInfo info c
sleep 8

fail=0
expect() { # file alertname present|absent
  if grep -q "\"alertname\": \"$2\"" "$1"; then got=present; else got=absent; fi
  if [ "$got" != "$3" ]; then echo "FAIL: $2 in $(basename "$1"): expected $3, got $got" >&2; fail=1; else echo "ok: $2 $3 in $(basename "$1")"; fi
}
touch "$work/page.jsonl" "$work/ticket.jsonl"
expect "$work/page.jsonl" TreasuryQueueBacklogCritical present
expect "$work/page.jsonl" TreasuryQueueBacklogWarning absent
expect "$work/page.jsonl" TreasuryPoolSaturatedWarning absent
expect "$work/page.jsonl" TreasuryTestInfo absent
expect "$work/ticket.jsonl" TreasuryQueueBacklogCritical absent
expect "$work/ticket.jsonl" TreasuryQueueBacklogWarning absent
expect "$work/ticket.jsonl" TreasuryPoolSaturatedWarning present
expect "$work/ticket.jsonl" TreasuryTestInfo present
# The page receiver sent its credential from the file; the ticket receiver sent none.
grep -q '"authorization": "Bearer test-only-not-a-secret"' "$work/page.jsonl" || { echo "FAIL: page got no bearer token" >&2; fail=1; }
if grep -q '"authorization": "Bearer' "$work/ticket.jsonl"; then echo "FAIL: ticket got a bearer token" >&2; fail=1; fi
[ "$fail" -eq 0 ] && echo "routing check passed"
exit "$fail"
