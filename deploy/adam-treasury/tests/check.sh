#!/bin/sh
# check.sh: every check of the chart, run by CI (ci.yml, job `chart`) and runnable as is on a laptop.
#
#   sh deploy/adam-treasury/tests/check.sh
#
# Needs helm (v4; CI pins the version) and kubeconform on PATH, and the network once: the common library is pulled
# from ghcr.io, and kubeconform reads the Kubernetes schemas from GitHub. The ServiceMonitor, PrometheusRule and AlertmanagerConfig schemas are vendored.
#
#   1. the versions agree: Cargo.toml's workspace version, Chart.yaml's version and appVersion;
#   2. the common library is the archive Chart.yaml pins, by sha256;
#   3. helm lint, defaults and every accepted values file;
#   4. helm template of each, then render-check.sh and kubeconform (strict) on the render;
#   5. the defaults: every /v1 call refused, and the configuration file with the currencies and labels, every check
#      at_or_above and a retention margin of 90d and timeout of 5m, mounted where `serve --config` says; full.yaml's
#      file is its own, and no render sets a variable;
#   6. every refused values file is refused, with its message.
#
# With TREASURY_BIN naming a built `adam-treasury`, the configuration file of each render is also handed to
# `adam-treasury serve` (with a database that is never reached), which must accept it: the chart's refusals and the
# binary's agree.

set -eu

here=$(cd "$(dirname "$0")" && pwd)
chart=$(cd "$here/.." && pwd)
root=$(cd "$chart/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT INT TERM

KUBERNETES_VERSION=${KUBERNETES_VERSION:-1.35.0}
# The sha256 of common-5.3.0.tgz: the layer of oci://ghcr.io/bjw-s-labs/helm/common:5.3.0 and the digest in the
# bjw-s index.yaml (verified 2026-11-27). Move it with Chart.yaml's dependency.
COMMON_ARCHIVE=common-5.3.0.tgz
COMMON_SHA256=d373034b8f8d2d7c25d4028f8280a2112486a8b1a3deb1f4e690cd132ac20f80

step() { printf '\n== %s\n' "$1"; }
die() { printf 'check.sh: %s\n' "$1" >&2; exit 1; }

for tool in helm kubeconform; do
    command -v "$tool" > /dev/null 2>&1 || die "$tool is not on PATH"
done

sha256() {
    if command -v sha256sum > /dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
    else shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

step "versions agree"
# `[^ #"]*`, never `.*$`: each line ends in the release-please marker, and a pattern anchored to the end of the line
# would match nothing and pass.
cargo_version=$(sed -n 's/^version = "\([^"]*\)" # x-release-please-version$/\1/p' "$root/Cargo.toml" | head -1)
chart_version=$(sed -n 's/^version: *\([^ #"]*\) # x-release-please-version$/\1/p' "$chart/Chart.yaml" | head -1)
app_version=$(sed -n 's/^appVersion: *"\([^"]*\)" # x-release-please-version$/\1/p' "$chart/Chart.yaml" | head -1)
printf 'Cargo.toml %s, Chart.yaml version %s, appVersion %s\n' "$cargo_version" "$chart_version" "$app_version"
[ -n "$cargo_version" ] || die "Cargo.toml has no workspace version line with its x-release-please-version marker"
[ -n "$chart_version" ] || die "Chart.yaml has no version line with its x-release-please-version marker"
[ -n "$app_version" ] || die "Chart.yaml has no appVersion line with its x-release-please-version marker"
[ "$cargo_version" = "$chart_version" ] || die "Chart.yaml version $chart_version is not Cargo.toml's $cargo_version"
[ "$cargo_version" = "$app_version" ] || die "Chart.yaml appVersion $app_version is not Cargo.toml's $cargo_version"

step "the common library"
if [ ! -f "$chart/charts/$COMMON_ARCHIVE" ]; then
    helm dependency build "$chart"
fi
got=$(sha256 "$chart/charts/$COMMON_ARCHIVE")
[ "$got" = "$COMMON_SHA256" ] || die "charts/$COMMON_ARCHIVE is $got, not the pinned $COMMON_SHA256"
printf '%s sha256:%s\n' "$COMMON_ARCHIVE" "$got"

# name|values file (empty: the defaults)|render-check flags
accepted="defaults||
full|$here/values/full.yaml|--require-digest
edge-with-digest|$here/values/edge-with-digest.yaml|--require-digest
otel|$here/values/otel.yaml|
vpay-token|$here/values/vpay-token.yaml|
payments|$here/values/payments.yaml|
alerts|$here/values/alerts.yaml|
alertmanager-config|$here/values/alertmanager-config.yaml|
auth-internal|$here/values/auth-internal.yaml|
auth-headers|$here/values/auth-headers.yaml|
pooler|$here/values/pooler.yaml|
accounts|$here/values/accounts.yaml|
price-book|$here/values/price-book.yaml|
vpay|$here/values/vpay.yaml|"

printf '%s\n' "$accepted" | while IFS='|' read -r name values flags; do
    set --
    [ -n "$values" ] && set -- -f "$values"

    step "lint: $name"
    helm lint --strict "$chart" "$@"

    step "template: $name"
    helm template adam-treasury "$chart" --namespace billing "$@" > "$work/$name.yaml"
    # shellcheck disable=SC2086 # $flags is empty or one flag.
    sh "$here/render-check.sh" "$work/$name.yaml" $flags
    kubeconform -strict -summary \
        -kubernetes-version "$KUBERNETES_VERSION" \
        -schema-location default \
        -schema-location "$here/schemas/{{.Group}}/{{.ResourceKind}}_{{.ResourceAPIVersion}}.json" \
        "$work/$name.yaml"
done

step "the alert rules"
# A PrometheusRule renders only when asked, with the shipped rules and the labels given.
if grep -q '^kind: PrometheusRule' "$work/defaults.yaml"; then
    die "the defaults render a PrometheusRule; prometheusRule.enabled is off by default"
fi
grep -q '^kind: PrometheusRule' "$work/alerts.yaml" || die "alerts.yaml renders no PrometheusRule"
wanted=$(grep -c '^ *- alert: ' "$chart/alerts/treasury.rules.yaml")
got=$(grep -c '^ *- alert: ' "$work/alerts.yaml")
[ "$wanted" -gt 0 ] && [ "$wanted" = "$got" ] || die "the PrometheusRule has $got alerts, the rules file $wanted"
grep -q '^    release: prometheus$' "$work/alerts.yaml" || die "the PrometheusRule lacks prometheusRule.labels"
pr=$(awk '/^kind: PrometheusRule/{f=1} f&&/^spec:/{exit} f' "$work/alerts.yaml")
[ "$(printf '%s\n' "$pr" | grep -c '^    app.kubernetes.io/instance:')" = 1 ] || die "the PrometheusRule repeats a label key"
printf '%s\n' "$pr" | grep -q '^    app.kubernetes.io/instance: overlaps-a-fixed-label$' || die "prometheusRule.labels does not win over a fixed label"
printf 'a PrometheusRule with the %s shipped alerts, only when asked\n' "$got"

step "the alert routing"
# An AlertmanagerConfig renders only when asked, and from the routing example: the chart's copy equals the file in
# deploy/alerts, and every receiver, route matcher and inhibit matcher of that file is in the render.
if grep -q '^kind: AlertmanagerConfig' "$work/defaults.yaml"; then
    die "the defaults render an AlertmanagerConfig; alertmanagerConfig.enabled is off by default"
fi
cmp -s "$chart/alerts/alertmanager.example.yaml" "$root/deploy/alerts/alertmanager.example.yaml" \
    || die "alerts/alertmanager.example.yaml is not a copy of deploy/alerts/alertmanager.example.yaml"
# Only the AlertmanagerConfig document: the ConfigMap beside it names files of its own.
awk '/^---/{f=0} /^# Source: .*\/alertmanagerconfig\.yaml$/{f=1} f' "$work/alertmanager-config.yaml" > "$work/amc-only.yaml"
amc=$work/amc-only.yaml
grep -q '^kind: AlertmanagerConfig' "$amc" || die "alertmanager-config.yaml renders no AlertmanagerConfig"
grep -q '^apiVersion: monitoring.coreos.com/v1alpha1$' "$amc" || die "the AlertmanagerConfig is not monitoring.coreos.com/v1alpha1"
grep -q '^    alertmanagerConfig: treasury$' "$amc" || die "the AlertmanagerConfig lacks alertmanagerConfig.labels"
example=$chart/alerts/alertmanager.example.yaml
for name in $(sed -n 's/^  - name: \(.*\)$/\1/p' "$example"); do
    grep -q "^    - name: $name\$" "$amc" || die "the example's receiver $name is not in the AlertmanagerConfig"
done
sed -n "s/^ *- matchers: \['\([a-z_]*\)=\"\(.*\)\"'\]\$/\1 \2/p; s/^ *source_matchers: \['\([a-z_]*\)=\"\(.*\)\"'\]\$/\1 \2/p; s/^ *target_matchers: \['\([a-z_]*\)=\"\(.*\)\"'\]\$/\1 \2/p" "$example" \
    | while read -r label value; do
        grep -q "name: \"$label\"" "$amc" && grep -q "value: \"$value\"" "$amc" \
            || die "the example's matcher $label=\"$value\" is not in the AlertmanagerConfig"
    done
# The example sets four of the route's own keys and its receivers; the render carries each as given.
for key in group_wait:groupWait group_interval:groupInterval repeat_interval:repeatInterval; do
    want=$(sed -n "s/^  ${key%%:*}: \(.*\)\$/\1/p" "$example")
    grep -q "^    ${key##*:}: $want\$" "$amc" || die "the example's ${key%%:*} $want is not in the AlertmanagerConfig"
done
# Nothing is inline: a target and a token are references to a Secret, and no file path of the example is left.
grep -q 'urlSecret:' "$amc" || die "the AlertmanagerConfig has no urlSecret"
if grep -Eq '^ *-? *url:|url_file|credentials_file|/etc/alertmanager|https?://' "$amc"; then
    die "the AlertmanagerConfig holds a URL or a file path; targets and tokens must be Secret references"
fi
printf 'an AlertmanagerConfig from the routing example, only when asked, with Secret references and no value\n'

step "the defaults keep every /v1 call refused"
# Without `treasury.auth` the file has no `auth` section, which the binary reads as no issuer: RefuseAll.
config_of() { # RENDER: the `config.yaml` of the render's ConfigMap, unindented.
    awk '
        /^kind:[[:space:]]*ConfigMap[[:space:]]*$/ { cm = 1 }
        /^---/ { cm = 0; inside = 0 }
        cm && /^[[:space:]]+config\.yaml:[[:space:]]*\|-?[[:space:]]*$/ { inside = 1; next }
        inside && /^    / { sub(/^    /, ""); print; next }
        inside { inside = 0 }
    ' "$1"
}
if config_of "$work/defaults.yaml" | grep -q '^auth:'; then
    die "the defaults' configuration file has an auth section; it must have none (RefuseAll)"
fi
printf 'the defaults have no auth section\n'

step "the internal issuer address"
# Unset by default; set, it is rendered beside the public issuer, which stays as given.
config_of "$work/auth-internal.yaml" | grep -Fq '  issuer_internal: http://another-idp.identity.svc:8080' \
    || die "auth-internal.yaml does not render auth.issuer_internal"
config_of "$work/auth-internal.yaml" | grep -Fq '  issuer: https://id.example.com' \
    || die "auth-internal.yaml changed auth.issuer"
config_of "$work/defaults.yaml" | grep -q 'issuer_internal' && die "the defaults set auth.issuer_internal"
printf 'auth.issuer_internal is absent by default and rendered beside the public issuer when set\n'

step "the headers mode"
# ADR 0016: `mode: headers` with the two header names and no issuer key; the defaults have no mode.
headers_auth=$(config_of "$work/auth-headers.yaml" | awk '/^auth:/{f=1; print; next} f&&/^  /{print; next} {f=0}')
[ "$headers_auth" = 'auth:
  budget_subjects:
  - svc-gateway
  mode: headers
  operator_subjects:
  - ops-alice
  - ops-bob
  owner_header: x-tenant-id
  subject_header: x-user-sub' ] || die "auth-headers.yaml renders auth as: $headers_auth"
config_of "$work/defaults.yaml" | grep -q 'mode: headers' && die "the defaults set the headers mode"
printf 'auth.mode headers is rendered with its two headers and nothing of the token mode\n'

step "the configuration file"
expected_defaults='allowed:
  balance: at_or_above
  budget_cap: at_or_above
  debt_limit: at_or_above
  member_cap: at_or_above
currencies:
- code: EUR
  exponent: 2
  id: 1
database:
  url_file: /etc/adam-treasury/secrets/database/url
labels:
- id: 1
  name: main
listen: 0.0.0.0:8080
retention:
  margin: 90d
  timeout: 5m'
[ "$(config_of "$work/defaults.yaml")" = "$expected_defaults" ] || {
    config_of "$work/defaults.yaml" >&2
    die "the defaults' configuration file is not the one listen address, the database file, one currency, one label, every check at_or_above and a retention margin of 90d and timeout of 5m"
}
expected_full='allowed:
  balance: never
  budget_cap: at_or_above
  debt_limit: above
  member_cap: at_or_above
auth:
  audience: billing
  issuer: https://idp.example/realms/billing
  jwks_url: https://idp.example/realms/billing/protocol/openid-connect/certs
  role_map:
    billing-admin: operator
    meter: producer
  roles_claim: realm_access.roles
currencies:
- code: EUR
  exponent: 2
  id: 1
database:
  url_file: /etc/adam-treasury/secrets/database/url
labels:
- id: 1
  name: main
listen: 0.0.0.0:8080
retention:
  margin: 30d
  timeout: 5m'
[ "$(config_of "$work/full.yaml")" = "$expected_full" ] || {
    config_of "$work/full.yaml" >&2
    die "full.yaml's configuration file is not its own"
}
# The currencies, the labels and the lot order are the chart's values, in the file as the numbers they are.
config_of "$work/accounts.yaml" | awk '/^currencies:/{f=1;next} /^[a-z]/{f=0} f' | grep -c '^  id:' | grep -qx 3 \
    || die "accounts.yaml does not render its three currencies"
config_of "$work/accounts.yaml" | grep -Fq 'id: 40' || die "accounts.yaml does not render the label number 40"
config_of "$work/accounts.yaml" | awk '/^lots:/{f=1;next} /^[a-z]/{f=0} f' | head -2 | tr -d '\n' | grep -Fq 'kind: payment  within: oldest_first' \
    || die "accounts.yaml does not render the lot order it was given, payment first"
expected_pooler='database:
  direct_url_file: /etc/adam-treasury/secrets/database-direct/url
  pool:
    acquireTimeoutMs: 3000
    idleTimeoutMs: 0
    maxConnections: 20
    maxLifetimeMs: 900000
    minConnections: 2
  statementTimeoutMs: 15000
  url_file: /etc/adam-treasury/secrets/database/url'
[ "$(config_of "$work/pooler.yaml" | awk '/^database:/{f=1} /^[a-z]/&&!/^database:/{f=0} f')" = "$expected_pooler" ] || {
    config_of "$work/pooler.yaml" >&2
    die "pooler.yaml's configuration file does not hold its database section"
}
config_of "$work/vpay.yaml" | grep -Fq '  base_url: https://vpay.example' || die "vpay.yaml does not render vpay.base_url"
config_of "$work/vpay.yaml" | grep -Fq '  headers_file: /etc/adam-treasury/secrets/otel/headers' || die "vpay.yaml does not render telemetry.headers_file"
# The pod has no variable of the service, and starts it on the file the ConfigMap holds (ADR 0014).
for name in defaults full edge-with-digest payments accounts vpay price-book; do
    awk '
        /^[[:space:]]+-[[:space:]]+--config[[:space:]]*$/ {
            if ((getline line) > 0 && line ~ /^[[:space:]]+-[[:space:]]+\/etc\/adam-treasury\/config\.yaml[[:space:]]*$/) arg = 1
        }
        /-[[:space:]]+mountPath:[[:space:]]+\/etc\/adam-treasury\/config\.yaml[[:space:]]*$/ { mount = 1 }
        /^[[:space:]]+subPath:[[:space:]]+config\.yaml[[:space:]]*$/ { sub_path = 1 }
        /^[[:space:]]+checksum\/configMaps:[[:space:]]+[0-9a-f]{64}[[:space:]]*$/ { checksum = 1 }
        END { exit (arg && mount && sub_path && checksum) ? 0 : 1 }
    ' "$work/$name.yaml" || die "$name: --config, its mount and the pod's checksum of the ConfigMap do not agree"
    ! grep -Eq -- '-[[:space:]]+name:[[:space:]]+(OPENBILLING|OTEL)_' "$work/$name.yaml" || die "$name sets a variable of the service"
done
if [ -n "${TREASURY_BIN:-}" ]; then
    for name in defaults full edge-with-digest pooler accounts price-book; do
        # A database on a closed port: the file is read first, then the connection fails. The URL is a file the render
        # names under /etc; it is put where the binary can read it.
        printf 'postgres://nobody@127.0.0.1:1/none' > "$work/$name.url"
        printf 'postgres://nobody@127.0.0.1:1/other' > "$work/$name.direct-url"
        config_of "$work/$name.yaml" \
            | sed "s#/etc/adam-treasury/secrets/database/url#$work/$name.url#; s#/etc/adam-treasury/secrets/database-direct/url#$work/$name.direct-url#" \
            > "$work/$name.config.yaml"
        if NO_COLOR=1 "$TREASURY_BIN" serve --config "$work/$name.config.yaml" > "$work/$name.serve" 2>&1; then
            die "$name: adam-treasury serve started against a closed port"
        fi
        grep -q 'connecting to PostgreSQL' "$work/$name.serve" || {
            cat "$work/$name.serve" >&2
            die "$name: adam-treasury serve refused the configuration file the chart rendered"
        }
    done
    printf 'adam-treasury serve accepts the configuration file of every render\n'
fi

step "the price book file"
# Optional: with treasury.priceBook.configMap, the ConfigMap's key is mounted read-only as a directory (never a subPath,
# so a change reaches the pod) and the configuration file names it, with its interval. Without it, neither.
for name in defaults full; do
    grep -q 'price-book' "$work/$name.yaml" && die "$name mounts a price book without treasury.priceBook.configMap"
    config_of "$work/$name.yaml" | grep -q '^price_book:' && die "$name names a price book file without treasury.priceBook.configMap"
done
expected_book='price_book:
  every: 1m
  file: /etc/adam-treasury/price-book/price-book.yaml'
[ "$(config_of "$work/price-book.yaml" | awk '/^price_book:/{f=1} /^[a-z]/&&!/^price_book:/{f=0} f')" = "$expected_book" ] || {
    config_of "$work/price-book.yaml" >&2
    die "price-book.yaml's configuration file does not name the mounted price book"
}
awk '
    /^[[:space:]]+- configMap:[[:space:]]*$/ { v = 1; next }
    v && /^[[:space:]]+- key:[[:space:]]+list\.yaml[[:space:]]*$/ { key = 1 }
    v && /^[[:space:]]+path:[[:space:]]+price-book\.yaml[[:space:]]*$/ { path = 1 }
    v && /^[[:space:]]+name:[[:space:]]+billing-price-book[[:space:]]*$/ { name = 1 }
    /^[[:space:]]+- mountPath:[[:space:]]+\/etc\/adam-treasury\/price-book[[:space:]]*$/ { m = 1; getline n; getline r; if (r ~ /readOnly: true/) ro = 1 }
    END { exit (key && path && name && m && ro) ? 0 : 1 }
' "$work/price-book.yaml" || die "price-book.yaml does not mount key list.yaml of billing-price-book read-only at /etc/adam-treasury/price-book"
grep -A3 'mountPath: /etc/adam-treasury/price-book' "$work/price-book.yaml" | grep -q subPath && die "the price book is mounted with a subPath, which a ConfigMap change never reaches"
printf 'the price book file is mounted and named only when treasury.priceBook.configMap names a ConfigMap\n'

step "the direct database URL"
# Optional (ADR 0010): mounted and named only when a key is named, from the Secret of the pooled URL unless another is
# named, and never with the pooled URL's own key.
for name in defaults full; do
    if grep -q 'database-direct' "$work/$name.yaml"; then
        die "$name mounts the direct URL without treasury.database.directKey"
    fi
done
awk '
    /^[[:space:]]+- name: database-direct[[:space:]]*$/ { v = 1; next }
    v && /^[[:space:]]+secretName:[[:space:]]+billing-db-app[[:space:]]*$/ { name = 1 }
    v && /^[[:space:]]+- key:[[:space:]]+uri[[:space:]]*$/ { key = 1 }
    /^[[:space:]]+- mountPath:[[:space:]]+\/etc\/adam-treasury\/secrets\/database-direct[[:space:]]*$/ { m = 1 }
    END { exit (name && key && m) ? 0 : 1 }
' "$work/pooler.yaml" || die "pooler.yaml does not mount key uri of billing-db-app at /etc/adam-treasury/secrets/database-direct"
awk '
    /^[[:space:]]+- name: database[[:space:]]*$/ { v = 1; next }
    v && /^[[:space:]]+- key:[[:space:]]+pooler-uri[[:space:]]*$/ { key = 1 }
    END { exit key ? 0 : 1 }
' "$work/pooler.yaml" || die "pooler.yaml does not read the pooled URL from key pooler-uri"
printf 'the direct database URL is mounted only when treasury.database.directKey names its key\n'
printf 'every render starts serve with --config on the file it mounts, the defaults every check at_or_above\n'

for values in "$here"/values/refused-*.yaml; do
    name=$(basename "$values" .yaml)
    step "refused: $name"
    expect=$(sed -n 's/^# expect: //p' "$values" | head -1)
    [ -n "$expect" ] || die "$values has no '# expect:' line"
    if helm template adam-treasury "$chart" -f "$values" > "$work/$name.yaml" 2> "$work/$name.err"; then
        die "$name rendered; it must be refused with: $expect"
    fi
    grep -qF -- "$expect" "$work/$name.err" || {
        cat "$work/$name.err" >&2
        die "$name was refused, but not with: $expect"
    }
    printf 'refused, as expected: %s\n' "$expect"
done

step "ok"
