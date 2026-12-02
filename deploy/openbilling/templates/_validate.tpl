{{- /*
The refusals values cannot say. Each names the value to change. Run before the common library renders anything.
*/ -}}
{{- define "openbilling.validate" -}}
  {{- $database := dig "database" dict (.Values.openbilling | default dict) -}}
  {{- if not (dig "existingSecret" "" $database) -}}
    {{- fail "openbilling.database.existingSecret: name the existing Secret that holds the database URL; the chart never makes one" -}}
  {{- end -}}
  {{- if not (dig "key" "" $database) -}}
    {{- fail "openbilling.database.key: name the key of that Secret that holds the URL" -}}
  {{- end -}}
  {{- /* The direct URL (ADR 0010): optional, from a key of a Secret that already exists; never the pooled URL itself. */ -}}
  {{- $directKey := toString (dig "directKey" "" $database) -}}
  {{- $directSecret := toString (dig "directExistingSecret" "" $database) -}}
  {{- if and $directSecret (not $directKey) -}}
    {{- fail "openbilling.database.directKey: name the key that holds the direct URL, or leave directExistingSecret empty" -}}
  {{- end -}}
  {{- if and $directKey (eq (default (dig "existingSecret" "" $database) $directSecret) (dig "existingSecret" "" $database)) (eq $directKey (dig "key" "" $database)) -}}
    {{- fail "openbilling.database.directKey: the direct URL is never the pooled one; name another key or another Secret" -}}
  {{- end -}}

  {{- /* The token verifier: the issuer and the audience together, or neither (as the binary refuses at start). */ -}}
  {{- $auth := dig "auth" dict (.Values.openbilling | default dict) -}}
  {{- /* The mode (ADR 0016): token, the default, or headers, which verifies no token and takes no issuer key. */ -}}
  {{- $mode := trim (toString (dig "mode" "" $auth)) -}}
  {{- if not (has $mode (list "" "token" "headers")) -}}
    {{- fail "openbilling.auth.mode: token or headers" -}}
  {{- end -}}
  {{- if eq $mode "headers" -}}
    {{- range $name := list "issuer" "audience" "issuerInternal" "jwksUrl" "rolesClaim" -}}
      {{- if trim (toString (dig $name "" $auth)) -}}
        {{- fail (printf "openbilling.auth.%s: not with openbilling.auth.mode headers, which verifies no token" $name) -}}
      {{- end -}}
    {{- end -}}
    {{- if dig "roleMap" dict $auth -}}
      {{- fail "openbilling.auth.roleMap: not with openbilling.auth.mode headers, which verifies no token" -}}
    {{- end -}}
    {{- $owner := trim (toString (dig "ownerHeader" "" $auth)) -}}
    {{- $subject := trim (toString (dig "subjectHeader" "" $auth)) -}}
    {{- range $name, $value := dict "ownerHeader" $owner "subjectHeader" $subject -}}
      {{- if and $value (not (regexMatch "^[a-z0-9!#$%&'*+.^_`|~-]+$" $value)) -}}
        {{- fail (printf "openbilling.auth.%s: a lower-case HTTP header name" $name) -}}
      {{- end -}}
      {{- if has $value (list "authorization" "idempotency-key" "content-type" "content-length" "host" "cookie") -}}
        {{- fail (printf "openbilling.auth.%s: a header the service reads for something else" $name) -}}
      {{- end -}}
    {{- end -}}
    {{- if eq (default "x-account-id" $owner) (default "x-edge-sub" $subject) -}}
      {{- fail "openbilling.auth.subjectHeader: the owner and the subject headers need two names" -}}
    {{- end -}}
  {{- else -}}
    {{- range $name := list "ownerHeader" "subjectHeader" -}}
      {{- if trim (toString (dig $name "" $auth)) -}}
        {{- fail (printf "openbilling.auth.%s: needs openbilling.auth.mode headers" $name) -}}
      {{- end -}}
    {{- end -}}
  {{- end -}}
  {{- $issuer := trim (toString (dig "issuer" "" $auth)) -}}
  {{- $audience := trim (toString (dig "audience" "" $auth)) -}}
  {{- if and $issuer (not $audience) -}}
    {{- fail "openbilling.auth.audience: set it with openbilling.auth.issuer, or set neither" -}}
  {{- end -}}
  {{- if and $audience (not $issuer) -}}
    {{- fail "openbilling.auth.issuer: set it with openbilling.auth.audience, or set neither" -}}
  {{- end -}}
  {{- if not $issuer -}}
    {{- range $name := list "issuerInternal" "jwksUrl" "rolesClaim" -}}
      {{- if trim (toString (dig $name "" $auth)) -}}
        {{- fail (printf "openbilling.auth.%s: needs openbilling.auth.issuer and openbilling.auth.audience" $name) -}}
      {{- end -}}
    {{- end -}}
    {{- if dig "roleMap" dict $auth -}}
      {{- fail "openbilling.auth.roleMap: needs openbilling.auth.issuer and openbilling.auth.audience" -}}
    {{- end -}}
  {{- end -}}
  {{- $roleMap := dig "roleMap" dict $auth -}}
  {{- if not (kindIs "map" $roleMap) -}}
    {{- fail "openbilling.auth.roleMap: a map of the issuer's role value to operator or producer, such as {admin: operator, meter: producer}" -}}
  {{- end -}}
  {{- range $value, $role := $roleMap -}}
    {{- if not (has (toString $role) (list "operator" "producer")) -}}
      {{- fail "openbilling.auth.roleMap: each value maps to operator or producer" -}}
    {{- end -}}
  {{- end -}}
  {{- if and $issuer (not (regexMatch "^https://|^http://(127\\.[0-9.]+|localhost|\\[::1\\])([:/]|$)" $issuer)) -}}
    {{- fail "openbilling.auth.issuer: https, or http to a loopback address" -}}
  {{- end -}}
  {{- $internal := trim (toString (dig "issuerInternal" "" $auth)) -}}
  {{- if $internal -}}
    {{- if not (regexMatch "^https://[^/?#@]+([/:]|$)|^http://([A-Za-z0-9-]+|[A-Za-z0-9.-]+\\.svc|[A-Za-z0-9.-]+\\.svc\\.cluster\\.local|127\\.[0-9.]+|\\[::1\\])(:[0-9]+)?(/|$)" $internal) -}}
      {{- fail "openbilling.auth.issuerInternal: https, or http to a loopback or cluster-local host (*.svc, *.svc.cluster.local, a single-label name)" -}}
    {{- end -}}
    {{- if regexMatch "[?#@]" $internal -}}
      {{- fail "openbilling.auth.issuerInternal: no credentials, query or fragment" -}}
    {{- end -}}
    {{- if trim (toString (dig "jwksUrl" "" $auth)) -}}
      {{- fail "openbilling.auth.issuerInternal: not with openbilling.auth.jwksUrl" -}}
    {{- end -}}
  {{- end -}}

  {{- /* The currencies, the labels and the lot order (ADR 0013), refused here as the binary refuses them at start:
  a number or a code or a name twice, a number outside 1 to 32767, an exponent past 6, a lot order that does not name
  each kind once. A number never changes meaning and is never reused: only add entries. */ -}}
  {{- $currencies := dig "currencies" (list) (.Values.openbilling | default dict) -}}
  {{- if or (not (kindIs "slice" $currencies)) (not $currencies) -}}
    {{- fail "openbilling.currencies: a list of {id, code, exponent}; at least one" -}}
  {{- end -}}
  {{- $ids := list -}}
  {{- $codes := list -}}
  {{- range $currencies -}}
    {{- if not (kindIs "map" .) -}}
      {{- fail "openbilling.currencies: each entry is a map of id, code and exponent" -}}
    {{- end -}}
    {{- range $key, $_ := . -}}
      {{- if not (has $key (list "id" "code" "exponent")) -}}
        {{- fail (printf "openbilling.currencies: %s is not a key; the keys are id, code and exponent" $key) -}}
      {{- end -}}
    {{- end -}}
    {{- $id := dig "id" "" . -}}
    {{- if or (not (or (kindIs "float64" $id) (kindIs "int64" $id) (kindIs "int" $id))) (lt (float64 $id) 1.0) (gt (float64 $id) 32767.0) (ne (float64 $id) (floor (float64 $id))) -}}
      {{- fail "openbilling.currencies: an id is a whole number from 1 to 32767" -}}
    {{- end -}}
    {{- if has (int $id) $ids -}}
      {{- fail (printf "openbilling.currencies: id %d appears twice" (int $id)) -}}
    {{- end -}}
    {{- $ids = append $ids (int $id) -}}
    {{- $code := toString (dig "code" "" .) -}}
    {{- if not (regexMatch "^[A-Z0-9]{1,16}$" $code) -}}
      {{- fail (printf "openbilling.currencies: the code of id %d is capital letters and digits, 1 to 16" (int $id)) -}}
    {{- end -}}
    {{- if has $code $codes -}}
      {{- fail (printf "openbilling.currencies: the code of id %d is also another currency's" (int $id)) -}}
    {{- end -}}
    {{- $codes = append $codes $code -}}
    {{- $exponent := dig "exponent" "" . -}}
    {{- if or (not (or (kindIs "float64" $exponent) (kindIs "int64" $exponent) (kindIs "int" $exponent))) (lt (float64 $exponent) 0.0) (gt (float64 $exponent) 6.0) (ne (float64 $exponent) (floor (float64 $exponent))) -}}
      {{- fail (printf "openbilling.currencies: the exponent of id %d is a whole number from 0 to 6" (int $id)) -}}
    {{- end -}}
  {{- end -}}
  {{- $labels := dig "labels" (list) (.Values.openbilling | default dict) -}}
  {{- if or (not (kindIs "slice" $labels)) (not $labels) -}}
    {{- fail "openbilling.labels: a list of {id, name}, in draw order; at least one" -}}
  {{- end -}}
  {{- $labelIds := list -}}
  {{- $labelNames := list -}}
  {{- range $labels -}}
    {{- if not (kindIs "map" .) -}}
      {{- fail "openbilling.labels: each entry is a map of id and name" -}}
    {{- end -}}
    {{- range $key, $_ := . -}}
      {{- if not (has $key (list "id" "name")) -}}
        {{- fail (printf "openbilling.labels: %s is not a key; the keys are id and name" $key) -}}
      {{- end -}}
    {{- end -}}
    {{- $id := dig "id" "" . -}}
    {{- if or (not (or (kindIs "float64" $id) (kindIs "int64" $id) (kindIs "int" $id))) (lt (float64 $id) 1.0) (gt (float64 $id) 32767.0) (ne (float64 $id) (floor (float64 $id))) -}}
      {{- fail "openbilling.labels: an id is a whole number from 1 to 32767" -}}
    {{- end -}}
    {{- if has (int $id) $labelIds -}}
      {{- fail (printf "openbilling.labels: id %d appears twice" (int $id)) -}}
    {{- end -}}
    {{- $labelIds = append $labelIds (int $id) -}}
    {{- $name := toString (dig "name" "" .) -}}
    {{- if not (regexMatch "^[a-z0-9_-]{1,64}$" $name) -}}
      {{- fail (printf "openbilling.labels: the name of id %d is lowercase letters, digits, _ and -, 1 to 64" (int $id)) -}}
    {{- end -}}
    {{- if has $name $labelNames -}}
      {{- fail (printf "openbilling.labels: the name of id %d is also another label's" (int $id)) -}}
    {{- end -}}
    {{- $labelNames = append $labelNames $name -}}
  {{- end -}}
  {{- $lots := dig "lots" (list) (.Values.openbilling | default dict) -}}
  {{- if $lots -}}
    {{- $kinds := list -}}
    {{- if not (kindIs "slice" $lots) -}}
      {{- fail "openbilling.lots: a list of {kind, within}" -}}
    {{- end -}}
    {{- range $lots -}}
      {{- if not (and (kindIs "map" .) (has (toString (dig "kind" "" .)) (list "allowance" "promotion" "adjustment" "payment")) (has (toString (dig "within" "" .)) (list "soonest_expiry_first" "oldest_first"))) -}}
        {{- fail "openbilling.lots: each entry is {kind: allowance, promotion, adjustment or payment; within: soonest_expiry_first or oldest_first}" -}}
      {{- end -}}
      {{- $kinds = append $kinds (toString .kind) -}}
    {{- end -}}
    {{- if ne (len ($kinds | uniq)) 4 -}}
      {{- fail "openbilling.lots: name each of allowance, promotion, adjustment and payment once" -}}
    {{- end -}}
    {{- if ne (len $kinds) 4 -}}
      {{- fail "openbilling.lots: name each of allowance, promotion, adjustment and payment once" -}}
    {{- end -}}
  {{- end -}}

  {{- /* The rest of the configuration file (`serve --config`): what the binary takes, refused here as it refuses it
  at start. A secret is never in it: a `*_file` key names a file that holds one. */ -}}
  {{- $config := dig "config" dict (.Values.openbilling | default dict) -}}
  {{- if not (kindIs "map" $config) -}}
    {{- fail "openbilling.config: a map; it holds `allowed`, `database`, `retention`, `vpay`, `payments`, `reconcile`, `telemetry` and `catalog`" -}}
  {{- end -}}
  {{- range $key, $_ := $config -}}
    {{- if not (has $key (list "allowed" "database" "retention" "vpay" "payments" "reconcile" "telemetry" "catalog")) -}}
      {{- fail (printf "openbilling.config.%s: not a key the chart leaves to config, which holds `allowed`, `database`, `retention`, `vpay`, `payments`, `reconcile`, `telemetry` and `catalog`; the listen address, the database URLs, the currencies, the labels, the lots and the token verifier are the chart's own values" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- $allowed := dig "allowed" dict $config -}}
  {{- if not (kindIs "map" $allowed) -}}
    {{- fail "openbilling.config.allowed: a map of debt_limit, balance and member_cap" -}}
  {{- end -}}
  {{- $checks := list "debt_limit" "balance" "member_cap" -}}
  {{- range $key, $mode := $allowed -}}
    {{- if not (has $key $checks) -}}
      {{- fail (printf "openbilling.config.allowed.%s: not a check; the checks are debt_limit, balance and member_cap" $key) -}}
    {{- end -}}
    {{- if not (has (toString $mode) (list "at_or_above" "above" "never")) -}}
      {{- fail (printf "openbilling.config.allowed.%s: at_or_above, above or never" $key) -}}
    {{- end -}}
  {{- end -}}

  {{- $retention := dig "retention" dict $config -}}
  {{- if not (kindIs "map" $retention) -}}
    {{- fail "openbilling.config.retention: a map holding margin" -}}
  {{- end -}}
  {{- range $key, $_ := $retention -}}
    {{- if not (has $key (list "margin" "timeout")) -}}
      {{- fail (printf "openbilling.config.retention.%s: not a key; the keys are margin and timeout" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- if hasKey $retention "margin" -}}
    {{- $margin := toString (get $retention "margin") -}}
    {{- if not (regexMatch "^[1-9][0-9]{0,3}d$" $margin) -}}
      {{- fail "openbilling.config.retention.margin: a number of days written like 90d, from 1d to 3650d" -}}
    {{- end -}}
    {{- if or (lt (int (trimSuffix "d" $margin)) 1) (gt (int (trimSuffix "d" $margin)) 3650) -}}
      {{- fail "openbilling.config.retention.margin: a number of days written like 90d, from 1d to 3650d" -}}
    {{- end -}}
  {{- end -}}

  {{- if hasKey $retention "timeout" -}}
    {{- $timeout := toString (get $retention "timeout") -}}
    {{- if not (regexMatch "^[1-9][0-9]{0,3}[sm]$" $timeout) -}}
      {{- fail "openbilling.config.retention.timeout: from 1s to 1h written like 300s or 5m" -}}
    {{- end -}}
    {{- $secs := mul (int (trimSuffix "s" (trimSuffix "m" $timeout))) (ternary 60 1 (hasSuffix "m" $timeout)) -}}
    {{- if gt $secs 3600 -}}
      {{- fail "openbilling.config.retention.timeout: from 1s to 1h written like 300s or 5m" -}}
    {{- end -}}
  {{- end -}}

  {{- /* payments.unrecorded: what to do with a succeeded payment no top-up was recorded for (ADR 0003, amended
  2026-11-28). */ -}}
  {{- $payments := dig "payments" dict $config -}}
  {{- if not (kindIs "map" $payments) -}}
    {{- fail "openbilling.config.payments: a map holding unrecorded" -}}
  {{- end -}}
  {{- range $key, $value := $payments -}}
    {{- if ne $key "unrecorded" -}}
      {{- fail (printf "openbilling.config.payments.%s: not a key; payments holds only unrecorded" $key) -}}
    {{- end -}}
    {{- if not (has (toString $value) (list "refuse" "credit")) -}}
      {{- fail "openbilling.config.payments.unrecorded: refuse or credit" -}}
    {{- end -}}
  {{- end -}}

  {{- /* reconcile: which pending top-ups the service reads back from the provider, and how often. Each span is
  digits and one of s, m, h or d, no leading zero, inside its range; stop_after is longer than pending_after and
  last_read_for is at least read_again_after. */ -}}
  {{- $reconcile := dig "reconcile" dict $config -}}
  {{- if not (kindIs "map" $reconcile) -}}
    {{- fail "openbilling.config.reconcile: a map of pending_after, read_again_after, stop_after, last_read_for, every and batch" -}}
  {{- end -}}
  {{- $spans := dict "pending_after" (list 1 604800 "1s to 7d") "read_again_after" (list 1 86400 "1s to 1d") "stop_after" (list 60 7776000 "1m to 90d") "last_read_for" (list 60 2592000 "1m to 30d") "every" (list 1 3600 "1s to 1h") -}}
  {{- $units := dict "s" 1 "m" 60 "h" 3600 "d" 86400 -}}
  {{- $seconds := dict -}}
  {{- range $key, $value := $reconcile -}}
    {{- if hasKey $spans $key -}}
      {{- $range := get $spans $key -}}
      {{- $text := toString $value -}}
      {{- if not (regexMatch "^[1-9][0-9]{0,5}[smhd]$" $text) -}}
        {{- fail (printf "openbilling.config.reconcile.%s: a span from %s written like 15m, 2h or 7d" $key (index $range 2)) -}}
      {{- end -}}
      {{- $unit := regexFind "[smhd]$" $text -}}
      {{- $secs := mul (int (trimSuffix $unit $text)) (get $units $unit) -}}
      {{- if or (lt $secs (int (index $range 0))) (gt $secs (int (index $range 1))) -}}
        {{- fail (printf "openbilling.config.reconcile.%s: a span from %s written like 15m, 2h or 7d" $key (index $range 2)) -}}
      {{- end -}}
      {{- $_ := set $seconds $key $secs -}}
    {{- else if eq $key "batch" -}}
      {{- if not (or (kindIs "float64" $value) (kindIs "int64" $value) (kindIs "int" $value)) -}}
        {{- fail "openbilling.config.reconcile.batch: a whole number from 1 to 1000" -}}
      {{- end -}}
      {{- if or (lt (float64 $value) 1.0) (gt (float64 $value) 1000.0) (ne (float64 $value) (floor (float64 $value))) -}}
        {{- fail "openbilling.config.reconcile.batch: a whole number from 1 to 1000" -}}
      {{- end -}}
    {{- else -}}
      {{- fail (printf "openbilling.config.reconcile.%s: not a key; the keys are pending_after, read_again_after, stop_after, last_read_for, every and batch" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- if le (int (dig "stop_after" 604800 $seconds)) (int (dig "pending_after" 900 $seconds)) -}}
    {{- fail "openbilling.config.reconcile.stop_after: longer than reconcile.pending_after" -}}
  {{- end -}}
  {{- if lt (int (dig "last_read_for" 86400 $seconds)) (int (dig "read_again_after" 900 $seconds)) -}}
    {{- fail "openbilling.config.reconcile.last_read_for: at least reconcile.read_again_after" -}}
  {{- end -}}

  {{- /* vpay.token: the tunables of a minted vpay token (the binary also refuses them without a client key). */ -}}
  {{- $vpay := dig "vpay" dict $config -}}
  {{- if not (kindIs "map" $vpay) -}}
    {{- fail "openbilling.config.vpay: a map of base_url, token_file, client, token, webhook_secrets_file, webhook_tolerance_secs and payment_method_types" -}}
  {{- end -}}
  {{- range $key, $_ := $vpay -}}
    {{- if not (has $key (list "token" "base_url" "token_file" "client" "webhook_secrets_file" "webhook_tolerance_secs" "payment_method_types")) -}}
      {{- fail (printf "openbilling.config.vpay.%s: not a key; the keys are base_url, token_file, client, token, webhook_secrets_file, webhook_tolerance_secs and payment_method_types" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- $token := dig "token" dict $vpay -}}
  {{- if not (kindIs "map" $token) -}}
    {{- fail "openbilling.config.vpay.token: a map of audience, scope, refresh_skew_secs, retries and retry_backoff_ms" -}}
  {{- end -}}
  {{- $bounds := dict "refresh_skew_secs" 600 "retries" 10 "retry_backoff_ms" 5000 -}}
  {{- range $key, $value := $token -}}
    {{- if has $key (list "audience" "scope") -}}
      {{- if not (and (kindIs "string" $value) $value) -}}
        {{- fail (printf "openbilling.config.vpay.token.%s: a non-empty string" $key) -}}
      {{- end -}}
    {{- else if hasKey $bounds $key -}}
      {{- if not (or (kindIs "float64" $value) (kindIs "int64" $value) (kindIs "int" $value)) -}}
        {{- fail (printf "openbilling.config.vpay.token.%s: a whole number" $key) -}}
      {{- end -}}
      {{- if or (lt (float64 $value) 0.0) (gt (float64 $value) (float64 (get $bounds $key))) (ne (float64 $value) (floor (float64 $value))) -}}
        {{- fail (printf "openbilling.config.vpay.token.%s: a whole number from 0 to %v" $key (get $bounds $key)) -}}
      {{- end -}}
    {{- else -}}
      {{- fail (printf "openbilling.config.vpay.token.%s: not a key; the keys are audience, scope, refresh_skew_secs, retries and retry_backoff_ms" $key) -}}
    {{- end -}}
  {{- end -}}

  {{- /* database: the pool and the statement timeout (ADR 0010). The URLs are the chart's: files of the Secrets it mounts. */ -}}
  {{- $dbConfig := dig "database" dict $config -}}
  {{- if not (kindIs "map" $dbConfig) -}}
    {{- fail "openbilling.config.database: a map of pool and statementTimeoutMs" -}}
  {{- end -}}
  {{- range $key, $_ := $dbConfig -}}
    {{- if not (has $key (list "pool" "statementTimeoutMs")) -}}
      {{- fail (printf "openbilling.config.database.%s: not a key; the keys are pool and statementTimeoutMs (the URLs are files of the Secrets openbilling.database names)" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- if hasKey $dbConfig "statementTimeoutMs" -}}
    {{- $value := get $dbConfig "statementTimeoutMs" -}}
    {{- if not (or (kindIs "float64" $value) (kindIs "int64" $value) (kindIs "int" $value)) -}}
      {{- fail "openbilling.config.database.statementTimeoutMs: a whole number of milliseconds from 0 (none) to 86400000" -}}
    {{- end -}}
    {{- if or (lt (float64 $value) 0.0) (gt (float64 $value) 86400000.0) (ne (float64 $value) (floor (float64 $value))) -}}
      {{- fail "openbilling.config.database.statementTimeoutMs: a whole number of milliseconds from 0 (none) to 86400000" -}}
    {{- end -}}
  {{- end -}}
  {{- $pool := dig "pool" dict $dbConfig -}}
  {{- if not (kindIs "map" $pool) -}}
    {{- fail "openbilling.config.database.pool: a map of maxConnections, minConnections, acquireTimeoutMs, idleTimeoutMs and maxLifetimeMs" -}}
  {{- end -}}
  {{- $poolRanges := dict "maxConnections" (list 1 1000 "from 1 to 1000") "minConnections" (list 0 1000 "from 0 to maxConnections") "acquireTimeoutMs" (list 1 3600000 "of milliseconds from 1 to 3600000") "idleTimeoutMs" (list 0 604800000 "of milliseconds from 0 (never) to 604800000") "maxLifetimeMs" (list 0 604800000 "of milliseconds from 0 (never) to 604800000") -}}
  {{- range $key, $value := $pool -}}
    {{- if not (hasKey $poolRanges $key) -}}
      {{- fail (printf "openbilling.config.database.pool.%s: not a key; the keys are maxConnections, minConnections, acquireTimeoutMs, idleTimeoutMs and maxLifetimeMs" $key) -}}
    {{- end -}}
    {{- $range := get $poolRanges $key -}}
    {{- if not (or (kindIs "float64" $value) (kindIs "int64" $value) (kindIs "int" $value)) -}}
      {{- fail (printf "openbilling.config.database.pool.%s: a whole number %s" $key (index $range 2)) -}}
    {{- end -}}
    {{- if or (lt (float64 $value) (float64 (index $range 0))) (gt (float64 $value) (float64 (index $range 1))) (ne (float64 $value) (floor (float64 $value))) -}}
      {{- fail (printf "openbilling.config.database.pool.%s: a whole number %s" $key (index $range 2)) -}}
    {{- end -}}
  {{- end -}}
  {{- if gt (int (dig "minConnections" 0 $pool)) (int (dig "maxConnections" 10 $pool)) -}}
    {{- fail "openbilling.config.database.pool.minConnections: from 0 to maxConnections (10 when maxConnections is left out)" -}}
  {{- end -}}

  {{- /* telemetry: the keys beyond the collector's URL, which `openbilling.otel` sets (the binary checks the rest). */ -}}
  {{- $telemetry := dig "telemetry" dict $config -}}
  {{- if not (kindIs "map" $telemetry) -}}
    {{- fail "openbilling.config.telemetry: a map of the keys `openbilling.otel` has no value for, such as headers_file and service_name" -}}
  {{- end -}}
  {{- if or (hasKey $telemetry "endpoint") (hasKey $telemetry "resource_attributes") -}}
    {{- if and (hasKey $telemetry "endpoint") -}}
      {{- fail "openbilling.config.telemetry.endpoint: set openbilling.otel.endpoint instead" -}}
    {{- end -}}
  {{- end -}}

  {{- $otel := dig "otel" dict (.Values.openbilling | default dict) -}}
  {{- $endpoint := toString (dig "endpoint" "" $otel) -}}
  {{- if and $endpoint (not (regexMatch "^https?://[^/@ ]+(/[^ ]*)?$" $endpoint)) -}}
    {{- fail "openbilling.otel.endpoint: an http(s) URL with no user or password (a credential is a header, from a file), or empty for no OpenTelemetry" -}}
  {{- end -}}
  {{- /* With the NetworkPolicy on, the collector's port must be one its egress rules allow, or the pod would silently lose its telemetry. */ -}}
  {{- $policy := dig "main" dict (.Values.networkpolicies | default dict) -}}
  {{- if and $endpoint (dig "enabled" false $policy) -}}
    {{- $authority := regexFind "^[^/]*" (regexReplaceAll "^https?://" $endpoint "") -}}
    {{- $port := ternary "443" "80" (hasPrefix "https://" $endpoint) -}}
    {{- $given := trimPrefix ":" (regexFind ":[0-9]+$" $authority) -}}
    {{- if $given -}}
      {{- $port = $given -}}
    {{- end -}}
    {{- $open := false -}}
    {{- range $rule := (dig "rules" "egress" (list) $policy) -}}
      {{- range $p := (dig "ports" (list) $rule) -}}
        {{- if eq (toString (dig "port" "" $p)) $port -}}
          {{- $open = true -}}
        {{- end -}}
      {{- end -}}
    {{- end -}}
    {{- if not $open -}}
      {{- fail (printf "openbilling.otel.endpoint: the NetworkPolicy is on and networkpolicies.main.rules.egress allows no port %s, the collector's; add a rule for it" $port) -}}
    {{- end -}}
  {{- end -}}

  {{- /* Production runs fixed versions only (ADR 0005). */ -}}
  {{- $image := dig "main" "containers" "main" "image" dict (.Values.controllers | default dict) -}}
  {{- $tag := tpl (toString (dig "tag" "" $image)) . -}}
  {{- $digest := toString (dig "digest" "" $image) -}}
  {{- if not (dig "repository" "" $image) -}}
    {{- fail "controllers.main.containers.main.image.repository: name the image" -}}
  {{- end -}}
  {{- if eq $tag "latest" -}}
    {{- fail "controllers.main.containers.main.image.tag: never `latest`; name a release (X.Y.Z), as appVersion does by default" -}}
  {{- end -}}
  {{- if and $digest (not (regexMatch "^sha256:[0-9a-f]{64}$" $digest)) -}}
    {{- fail "controllers.main.containers.main.image.digest: a digest is sha256: and 64 lower-case hex digits" -}}
  {{- end -}}
  {{- if and (not $digest) (not (regexMatch "^(v?[0-9]+\\.[0-9]+\\.[0-9]+(-[0-9A-Za-z.-]+)?|sha-[0-9a-f]{7,40})$" $tag)) -}}
    {{- fail (printf "controllers.main.containers.main.image.tag: %q is not a fixed version; name a release (X.Y.Z) or a sha-<7> build, or set image.digest" $tag) -}}
  {{- end -}}
{{- end -}}
