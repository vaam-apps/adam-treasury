{{- /*
The refusals values cannot say. Each names the value to change. Run before the common library renders anything.
*/ -}}
{{- define "treasury.validate" -}}
  {{- $database := dig "database" dict (.Values.treasury | default dict) -}}
  {{- if not (dig "existingSecret" "" $database) -}}
    {{- fail "treasury.database.existingSecret: name the existing Secret that holds the database URL; the chart never makes one" -}}
  {{- end -}}
  {{- if not (dig "key" "" $database) -}}
    {{- fail "treasury.database.key: name the key of that Secret that holds the URL" -}}
  {{- end -}}
  {{- /* The direct URL (ADR 0010): optional, from a key of a Secret that already exists; never the pooled URL itself. */ -}}
  {{- $directKey := toString (dig "directKey" "" $database) -}}
  {{- $directSecret := toString (dig "directExistingSecret" "" $database) -}}
  {{- if and $directSecret (not $directKey) -}}
    {{- fail "treasury.database.directKey: name the key that holds the direct URL, or leave directExistingSecret empty" -}}
  {{- end -}}
  {{- if and $directKey (eq (default (dig "existingSecret" "" $database) $directSecret) (dig "existingSecret" "" $database)) (eq $directKey (dig "key" "" $database)) -}}
    {{- fail "treasury.database.directKey: the direct URL is never the pooled one; name another key or another Secret" -}}
  {{- end -}}

  {{- /* The token verifier: the issuer and the audience together, or neither (as the binary refuses at start). */ -}}
  {{- $auth := dig "auth" dict (.Values.treasury | default dict) -}}
  {{- /* The mode (ADR 0016): token, the default, or headers, which verifies no token and takes no issuer key. */ -}}
  {{- $mode := trim (toString (dig "mode" "" $auth)) -}}
  {{- if not (has $mode (list "" "token" "headers")) -}}
    {{- fail "treasury.auth.mode: token or headers" -}}
  {{- end -}}
  {{- if eq $mode "headers" -}}
    {{- range $name := list "issuer" "audience" "issuerInternal" "jwksUrl" "rolesClaim" -}}
      {{- if trim (toString (dig $name "" $auth)) -}}
        {{- fail (printf "treasury.auth.%s: not with treasury.auth.mode headers, which verifies no token" $name) -}}
      {{- end -}}
    {{- end -}}
    {{- if dig "roleMap" dict $auth -}}
      {{- fail "treasury.auth.roleMap: not with treasury.auth.mode headers, which verifies no token" -}}
    {{- end -}}
    {{- range $name := list "operatorSubjects" "budgetSubjects" -}}
      {{- $subjects := dig $name (list) $auth -}}
      {{- if not (kindIs "slice" $subjects) -}}
        {{- fail (printf "treasury.auth.%s: a list of subjects" $name) -}}
      {{- end -}}
      {{- range $subjects -}}
        {{- if not (and (kindIs "string" .) (regexMatch "^[!-~]{1,255}$" .)) -}}
          {{- fail (printf "treasury.auth.%s: each subject is 1 to 255 visible ASCII characters" $name) -}}
        {{- end -}}
      {{- end -}}
    {{- end -}}
    {{- $owner := trim (toString (dig "ownerHeader" "" $auth)) -}}
    {{- $subject := trim (toString (dig "subjectHeader" "" $auth)) -}}
    {{- range $name, $value := dict "ownerHeader" $owner "subjectHeader" $subject -}}
      {{- if and $value (not (regexMatch "^[a-z0-9!#$%&'*+.^_`|~-]+$" $value)) -}}
        {{- fail (printf "treasury.auth.%s: a lower-case HTTP header name" $name) -}}
      {{- end -}}
      {{- if has $value (list "authorization" "idempotency-key" "content-type" "content-length" "host" "cookie") -}}
        {{- fail (printf "treasury.auth.%s: a header the service reads for something else" $name) -}}
      {{- end -}}
    {{- end -}}
    {{- if eq (default "x-account-id" $owner) (default "x-edge-sub" $subject) -}}
      {{- fail "treasury.auth.subjectHeader: the owner and the subject headers need two names" -}}
    {{- end -}}
  {{- else -}}
    {{- range $name := list "ownerHeader" "subjectHeader" -}}
      {{- if trim (toString (dig $name "" $auth)) -}}
        {{- fail (printf "treasury.auth.%s: needs treasury.auth.mode headers" $name) -}}
      {{- end -}}
    {{- end -}}
    {{- range $name := list "operatorSubjects" "budgetSubjects" -}}
      {{- if dig $name (list) $auth -}}
        {{- fail (printf "treasury.auth.%s: needs treasury.auth.mode headers" $name) -}}
      {{- end -}}
    {{- end -}}
  {{- end -}}
  {{- $issuer := trim (toString (dig "issuer" "" $auth)) -}}
  {{- $audience := trim (toString (dig "audience" "" $auth)) -}}
  {{- if and $issuer (not $audience) -}}
    {{- fail "treasury.auth.audience: set it with treasury.auth.issuer, or set neither" -}}
  {{- end -}}
  {{- if and $audience (not $issuer) -}}
    {{- fail "treasury.auth.issuer: set it with treasury.auth.audience, or set neither" -}}
  {{- end -}}
  {{- if not $issuer -}}
    {{- range $name := list "issuerInternal" "jwksUrl" "rolesClaim" -}}
      {{- if trim (toString (dig $name "" $auth)) -}}
        {{- fail (printf "treasury.auth.%s: needs treasury.auth.issuer and treasury.auth.audience" $name) -}}
      {{- end -}}
    {{- end -}}
    {{- if dig "roleMap" dict $auth -}}
      {{- fail "treasury.auth.roleMap: needs treasury.auth.issuer and treasury.auth.audience" -}}
    {{- end -}}
  {{- end -}}
  {{- $roleMap := dig "roleMap" dict $auth -}}
  {{- if not (kindIs "map" $roleMap) -}}
    {{- fail "treasury.auth.roleMap: a map of the issuer's role value to operator or producer, such as {admin: operator, meter: producer}" -}}
  {{- end -}}
  {{- range $value, $role := $roleMap -}}
    {{- if not (has (toString $role) (list "operator" "producer")) -}}
      {{- fail "treasury.auth.roleMap: each value maps to operator or producer" -}}
    {{- end -}}
  {{- end -}}
  {{- if and $issuer (not (regexMatch "^https://|^http://(127\\.[0-9.]+|localhost|\\[::1\\])([:/]|$)" $issuer)) -}}
    {{- fail "treasury.auth.issuer: https, or http to a loopback address" -}}
  {{- end -}}
  {{- $internal := trim (toString (dig "issuerInternal" "" $auth)) -}}
  {{- if $internal -}}
    {{- if not (regexMatch "^https://[^/?#@]+([/:]|$)|^http://([A-Za-z0-9-]+|[A-Za-z0-9.-]+\\.svc|[A-Za-z0-9.-]+\\.svc\\.cluster\\.local|127\\.[0-9.]+|\\[::1\\])(:[0-9]+)?(/|$)" $internal) -}}
      {{- fail "treasury.auth.issuerInternal: https, or http to a loopback or cluster-local host (*.svc, *.svc.cluster.local, a single-label name)" -}}
    {{- end -}}
    {{- if regexMatch "[?#@]" $internal -}}
      {{- fail "treasury.auth.issuerInternal: no credentials, query or fragment" -}}
    {{- end -}}
    {{- if trim (toString (dig "jwksUrl" "" $auth)) -}}
      {{- fail "treasury.auth.issuerInternal: not with treasury.auth.jwksUrl" -}}
    {{- end -}}
  {{- end -}}

  {{- /* The currencies, the labels and the lot order (ADR 0013), refused here as the binary refuses them at start:
  a number or a code or a name twice, a number outside 1 to 32767, an exponent past 6, a lot order that does not name
  each kind once. A number never changes meaning and is never reused: only add entries. */ -}}
  {{- $currencies := dig "currencies" (list) (.Values.treasury | default dict) -}}
  {{- if or (not (kindIs "slice" $currencies)) (not $currencies) -}}
    {{- fail "treasury.currencies: a list of {id, code, exponent}; at least one" -}}
  {{- end -}}
  {{- $ids := list -}}
  {{- $codes := list -}}
  {{- range $currencies -}}
    {{- if not (kindIs "map" .) -}}
      {{- fail "treasury.currencies: each entry is a map of id, code and exponent" -}}
    {{- end -}}
    {{- range $key, $_ := . -}}
      {{- if not (has $key (list "id" "code" "exponent")) -}}
        {{- fail (printf "treasury.currencies: %s is not a key; the keys are id, code and exponent" $key) -}}
      {{- end -}}
    {{- end -}}
    {{- $id := dig "id" "" . -}}
    {{- if or (not (or (kindIs "float64" $id) (kindIs "int64" $id) (kindIs "int" $id))) (lt (float64 $id) 1.0) (gt (float64 $id) 32767.0) (ne (float64 $id) (floor (float64 $id))) -}}
      {{- fail "treasury.currencies: an id is a whole number from 1 to 32767" -}}
    {{- end -}}
    {{- if has (int $id) $ids -}}
      {{- fail (printf "treasury.currencies: id %d appears twice" (int $id)) -}}
    {{- end -}}
    {{- $ids = append $ids (int $id) -}}
    {{- $code := toString (dig "code" "" .) -}}
    {{- if not (regexMatch "^[A-Z0-9]{1,16}$" $code) -}}
      {{- fail (printf "treasury.currencies: the code of id %d is capital letters and digits, 1 to 16" (int $id)) -}}
    {{- end -}}
    {{- if has $code $codes -}}
      {{- fail (printf "treasury.currencies: the code of id %d is also another currency's" (int $id)) -}}
    {{- end -}}
    {{- $codes = append $codes $code -}}
    {{- $exponent := dig "exponent" "" . -}}
    {{- if or (not (or (kindIs "float64" $exponent) (kindIs "int64" $exponent) (kindIs "int" $exponent))) (lt (float64 $exponent) 0.0) (gt (float64 $exponent) 6.0) (ne (float64 $exponent) (floor (float64 $exponent))) -}}
      {{- fail (printf "treasury.currencies: the exponent of id %d is a whole number from 0 to 6" (int $id)) -}}
    {{- end -}}
  {{- end -}}
  {{- $labels := dig "labels" (list) (.Values.treasury | default dict) -}}
  {{- if or (not (kindIs "slice" $labels)) (not $labels) -}}
    {{- fail "treasury.labels: a list of {id, name}, in draw order; at least one" -}}
  {{- end -}}
  {{- $labelIds := list -}}
  {{- $labelNames := list -}}
  {{- range $labels -}}
    {{- if not (kindIs "map" .) -}}
      {{- fail "treasury.labels: each entry is a map of id and name" -}}
    {{- end -}}
    {{- range $key, $_ := . -}}
      {{- if not (has $key (list "id" "name")) -}}
        {{- fail (printf "treasury.labels: %s is not a key; the keys are id and name" $key) -}}
      {{- end -}}
    {{- end -}}
    {{- $id := dig "id" "" . -}}
    {{- if or (not (or (kindIs "float64" $id) (kindIs "int64" $id) (kindIs "int" $id))) (lt (float64 $id) 1.0) (gt (float64 $id) 32767.0) (ne (float64 $id) (floor (float64 $id))) -}}
      {{- fail "treasury.labels: an id is a whole number from 1 to 32767" -}}
    {{- end -}}
    {{- if has (int $id) $labelIds -}}
      {{- fail (printf "treasury.labels: id %d appears twice" (int $id)) -}}
    {{- end -}}
    {{- $labelIds = append $labelIds (int $id) -}}
    {{- $name := toString (dig "name" "" .) -}}
    {{- if not (regexMatch "^[a-z0-9_-]{1,64}$" $name) -}}
      {{- fail (printf "treasury.labels: the name of id %d is lowercase letters, digits, _ and -, 1 to 64" (int $id)) -}}
    {{- end -}}
    {{- if has $name $labelNames -}}
      {{- fail (printf "treasury.labels: the name of id %d is also another label's" (int $id)) -}}
    {{- end -}}
    {{- $labelNames = append $labelNames $name -}}
  {{- end -}}
  {{- $lots := dig "lots" (list) (.Values.treasury | default dict) -}}
  {{- if $lots -}}
    {{- $kinds := list -}}
    {{- if not (kindIs "slice" $lots) -}}
      {{- fail "treasury.lots: a list of {kind, within}" -}}
    {{- end -}}
    {{- range $lots -}}
      {{- if not (and (kindIs "map" .) (has (toString (dig "kind" "" .)) (list "allowance" "promotion" "adjustment" "payment")) (has (toString (dig "within" "" .)) (list "soonest_expiry_first" "oldest_first"))) -}}
        {{- fail "treasury.lots: each entry is {kind: allowance, promotion, adjustment or payment; within: soonest_expiry_first or oldest_first}" -}}
      {{- end -}}
      {{- $kinds = append $kinds (toString .kind) -}}
    {{- end -}}
    {{- if ne (len ($kinds | uniq)) 4 -}}
      {{- fail "treasury.lots: name each of allowance, promotion, adjustment and payment once" -}}
    {{- end -}}
    {{- if ne (len $kinds) 4 -}}
      {{- fail "treasury.lots: name each of allowance, promotion, adjustment and payment once" -}}
    {{- end -}}
  {{- end -}}

  {{- /* The rest of the configuration file (`serve --config`): what the binary takes, refused here as it refuses it
  at start. A secret is never in it: a `*_file` key names a file that holds one. */ -}}
  {{- $config := dig "config" dict (.Values.treasury | default dict) -}}
  {{- if not (kindIs "map" $config) -}}
    {{- fail "treasury.config: a map; it holds `allowed`, `database`, `retention`, `vpay`, `payments`, `reconcile`, `telemetry` and `catalog`" -}}
  {{- end -}}
  {{- range $key, $_ := $config -}}
    {{- if eq $key "price_book" -}}
      {{- fail "treasury.config.price_book: set treasury.priceBook instead; the chart mounts the file and names it" -}}
    {{- end -}}
    {{- if not (has $key (list "allowed" "database" "retention" "vpay" "payments" "reconcile" "telemetry" "catalog")) -}}
      {{- fail (printf "treasury.config.%s: not a key the chart leaves to config, which holds `allowed`, `database`, `retention`, `vpay`, `payments`, `reconcile`, `telemetry` and `catalog`; the listen address, the database URLs, the currencies, the labels, the lots and the token verifier are the chart's own values" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- $allowed := dig "allowed" dict $config -}}
  {{- if not (kindIs "map" $allowed) -}}
    {{- fail "treasury.config.allowed: a map of debt_limit, balance, member_cap and budget_cap" -}}
  {{- end -}}
  {{- $checks := list "debt_limit" "balance" "member_cap" "budget_cap" -}}
  {{- range $key, $mode := $allowed -}}
    {{- if not (has $key $checks) -}}
      {{- fail (printf "treasury.config.allowed.%s: not a check; the checks are debt_limit, balance, member_cap and budget_cap" $key) -}}
    {{- end -}}
    {{- if not (has (toString $mode) (list "at_or_above" "above" "never")) -}}
      {{- fail (printf "treasury.config.allowed.%s: at_or_above, above or never" $key) -}}
    {{- end -}}
  {{- end -}}

  {{- $retention := dig "retention" dict $config -}}
  {{- if not (kindIs "map" $retention) -}}
    {{- fail "treasury.config.retention: a map holding margin" -}}
  {{- end -}}
  {{- range $key, $_ := $retention -}}
    {{- if not (has $key (list "margin" "timeout")) -}}
      {{- fail (printf "treasury.config.retention.%s: not a key; the keys are margin and timeout" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- if hasKey $retention "margin" -}}
    {{- $margin := toString (get $retention "margin") -}}
    {{- if not (regexMatch "^[1-9][0-9]{0,3}d$" $margin) -}}
      {{- fail "treasury.config.retention.margin: a number of days written like 90d, from 1d to 3650d" -}}
    {{- end -}}
    {{- if or (lt (int (trimSuffix "d" $margin)) 1) (gt (int (trimSuffix "d" $margin)) 3650) -}}
      {{- fail "treasury.config.retention.margin: a number of days written like 90d, from 1d to 3650d" -}}
    {{- end -}}
  {{- end -}}

  {{- if hasKey $retention "timeout" -}}
    {{- $timeout := toString (get $retention "timeout") -}}
    {{- if not (regexMatch "^[1-9][0-9]{0,3}[sm]$" $timeout) -}}
      {{- fail "treasury.config.retention.timeout: from 1s to 1h written like 300s or 5m" -}}
    {{- end -}}
    {{- $secs := mul (int (trimSuffix "s" (trimSuffix "m" $timeout))) (ternary 60 1 (hasSuffix "m" $timeout)) -}}
    {{- if gt $secs 3600 -}}
      {{- fail "treasury.config.retention.timeout: from 1s to 1h written like 300s or 5m" -}}
    {{- end -}}
  {{- end -}}

  {{- /* payments.unrecorded: what to do with a succeeded payment no top-up was recorded for (ADR 0003, amended
  2026-11-28). */ -}}
  {{- $payments := dig "payments" dict $config -}}
  {{- if not (kindIs "map" $payments) -}}
    {{- fail "treasury.config.payments: a map holding unrecorded" -}}
  {{- end -}}
  {{- range $key, $value := $payments -}}
    {{- if ne $key "unrecorded" -}}
      {{- fail (printf "treasury.config.payments.%s: not a key; payments holds only unrecorded" $key) -}}
    {{- end -}}
    {{- if not (has (toString $value) (list "refuse" "credit")) -}}
      {{- fail "treasury.config.payments.unrecorded: refuse or credit" -}}
    {{- end -}}
  {{- end -}}

  {{- /* reconcile: which pending top-ups the service reads back from the provider, and how often. Each span is
  digits and one of s, m, h or d, no leading zero, inside its range; stop_after is longer than pending_after and
  last_read_for is at least read_again_after. */ -}}
  {{- $reconcile := dig "reconcile" dict $config -}}
  {{- if not (kindIs "map" $reconcile) -}}
    {{- fail "treasury.config.reconcile: a map of pending_after, read_again_after, stop_after, last_read_for, every and batch" -}}
  {{- end -}}
  {{- $spans := dict "pending_after" (list 1 604800 "1s to 7d") "read_again_after" (list 1 86400 "1s to 1d") "stop_after" (list 60 7776000 "1m to 90d") "last_read_for" (list 60 2592000 "1m to 30d") "every" (list 1 3600 "1s to 1h") -}}
  {{- $units := dict "s" 1 "m" 60 "h" 3600 "d" 86400 -}}
  {{- $seconds := dict -}}
  {{- range $key, $value := $reconcile -}}
    {{- if hasKey $spans $key -}}
      {{- $range := get $spans $key -}}
      {{- $text := toString $value -}}
      {{- if not (regexMatch "^[1-9][0-9]{0,5}[smhd]$" $text) -}}
        {{- fail (printf "treasury.config.reconcile.%s: a span from %s written like 15m, 2h or 7d" $key (index $range 2)) -}}
      {{- end -}}
      {{- $unit := regexFind "[smhd]$" $text -}}
      {{- $secs := mul (int (trimSuffix $unit $text)) (get $units $unit) -}}
      {{- if or (lt $secs (int (index $range 0))) (gt $secs (int (index $range 1))) -}}
        {{- fail (printf "treasury.config.reconcile.%s: a span from %s written like 15m, 2h or 7d" $key (index $range 2)) -}}
      {{- end -}}
      {{- $_ := set $seconds $key $secs -}}
    {{- else if eq $key "batch" -}}
      {{- if not (or (kindIs "float64" $value) (kindIs "int64" $value) (kindIs "int" $value)) -}}
        {{- fail "treasury.config.reconcile.batch: a whole number from 1 to 1000" -}}
      {{- end -}}
      {{- if or (lt (float64 $value) 1.0) (gt (float64 $value) 1000.0) (ne (float64 $value) (floor (float64 $value))) -}}
        {{- fail "treasury.config.reconcile.batch: a whole number from 1 to 1000" -}}
      {{- end -}}
    {{- else -}}
      {{- fail (printf "treasury.config.reconcile.%s: not a key; the keys are pending_after, read_again_after, stop_after, last_read_for, every and batch" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- if le (int (dig "stop_after" 604800 $seconds)) (int (dig "pending_after" 900 $seconds)) -}}
    {{- fail "treasury.config.reconcile.stop_after: longer than reconcile.pending_after" -}}
  {{- end -}}
  {{- if lt (int (dig "last_read_for" 86400 $seconds)) (int (dig "read_again_after" 900 $seconds)) -}}
    {{- fail "treasury.config.reconcile.last_read_for: at least reconcile.read_again_after" -}}
  {{- end -}}

  {{- /* vpay.token: the tunables of a minted vpay token (the binary also refuses them without a client key). */ -}}
  {{- $vpay := dig "vpay" dict $config -}}
  {{- if not (kindIs "map" $vpay) -}}
    {{- fail "treasury.config.vpay: a map of base_url, token_file, client, token, webhook_secrets_file, webhook_tolerance_secs and payment_method_types" -}}
  {{- end -}}
  {{- range $key, $_ := $vpay -}}
    {{- if not (has $key (list "token" "base_url" "token_file" "client" "webhook_secrets_file" "webhook_tolerance_secs" "payment_method_types")) -}}
      {{- fail (printf "treasury.config.vpay.%s: not a key; the keys are base_url, token_file, client, token, webhook_secrets_file, webhook_tolerance_secs and payment_method_types" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- $token := dig "token" dict $vpay -}}
  {{- if not (kindIs "map" $token) -}}
    {{- fail "treasury.config.vpay.token: a map of audience, scope, refresh_skew_secs, retries and retry_backoff_ms" -}}
  {{- end -}}
  {{- $bounds := dict "refresh_skew_secs" 600 "retries" 10 "retry_backoff_ms" 5000 -}}
  {{- range $key, $value := $token -}}
    {{- if has $key (list "audience" "scope") -}}
      {{- if not (and (kindIs "string" $value) $value) -}}
        {{- fail (printf "treasury.config.vpay.token.%s: a non-empty string" $key) -}}
      {{- end -}}
    {{- else if hasKey $bounds $key -}}
      {{- if not (or (kindIs "float64" $value) (kindIs "int64" $value) (kindIs "int" $value)) -}}
        {{- fail (printf "treasury.config.vpay.token.%s: a whole number" $key) -}}
      {{- end -}}
      {{- if or (lt (float64 $value) 0.0) (gt (float64 $value) (float64 (get $bounds $key))) (ne (float64 $value) (floor (float64 $value))) -}}
        {{- fail (printf "treasury.config.vpay.token.%s: a whole number from 0 to %v" $key (get $bounds $key)) -}}
      {{- end -}}
    {{- else -}}
      {{- fail (printf "treasury.config.vpay.token.%s: not a key; the keys are audience, scope, refresh_skew_secs, retries and retry_backoff_ms" $key) -}}
    {{- end -}}
  {{- end -}}

  {{- /* database: the pool and the statement timeout (ADR 0010). The URLs are the chart's: files of the Secrets it mounts. */ -}}
  {{- $dbConfig := dig "database" dict $config -}}
  {{- if not (kindIs "map" $dbConfig) -}}
    {{- fail "treasury.config.database: a map of pool and statementTimeoutMs" -}}
  {{- end -}}
  {{- range $key, $_ := $dbConfig -}}
    {{- if not (has $key (list "pool" "statementTimeoutMs")) -}}
      {{- fail (printf "treasury.config.database.%s: not a key; the keys are pool and statementTimeoutMs (the URLs are files of the Secrets treasury.database names)" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- if hasKey $dbConfig "statementTimeoutMs" -}}
    {{- $value := get $dbConfig "statementTimeoutMs" -}}
    {{- if not (or (kindIs "float64" $value) (kindIs "int64" $value) (kindIs "int" $value)) -}}
      {{- fail "treasury.config.database.statementTimeoutMs: a whole number of milliseconds from 0 (none) to 86400000" -}}
    {{- end -}}
    {{- if or (lt (float64 $value) 0.0) (gt (float64 $value) 86400000.0) (ne (float64 $value) (floor (float64 $value))) -}}
      {{- fail "treasury.config.database.statementTimeoutMs: a whole number of milliseconds from 0 (none) to 86400000" -}}
    {{- end -}}
  {{- end -}}
  {{- $pool := dig "pool" dict $dbConfig -}}
  {{- if not (kindIs "map" $pool) -}}
    {{- fail "treasury.config.database.pool: a map of maxConnections, minConnections, acquireTimeoutMs, idleTimeoutMs and maxLifetimeMs" -}}
  {{- end -}}
  {{- $poolRanges := dict "maxConnections" (list 1 1000 "from 1 to 1000") "minConnections" (list 0 1000 "from 0 to maxConnections") "acquireTimeoutMs" (list 1 3600000 "of milliseconds from 1 to 3600000") "idleTimeoutMs" (list 0 604800000 "of milliseconds from 0 (never) to 604800000") "maxLifetimeMs" (list 0 604800000 "of milliseconds from 0 (never) to 604800000") -}}
  {{- range $key, $value := $pool -}}
    {{- if not (hasKey $poolRanges $key) -}}
      {{- fail (printf "treasury.config.database.pool.%s: not a key; the keys are maxConnections, minConnections, acquireTimeoutMs, idleTimeoutMs and maxLifetimeMs" $key) -}}
    {{- end -}}
    {{- $range := get $poolRanges $key -}}
    {{- if not (or (kindIs "float64" $value) (kindIs "int64" $value) (kindIs "int" $value)) -}}
      {{- fail (printf "treasury.config.database.pool.%s: a whole number %s" $key (index $range 2)) -}}
    {{- end -}}
    {{- if or (lt (float64 $value) (float64 (index $range 0))) (gt (float64 $value) (float64 (index $range 1))) (ne (float64 $value) (floor (float64 $value))) -}}
      {{- fail (printf "treasury.config.database.pool.%s: a whole number %s" $key (index $range 2)) -}}
    {{- end -}}
  {{- end -}}
  {{- if gt (int (dig "minConnections" 0 $pool)) (int (dig "maxConnections" 10 $pool)) -}}
    {{- fail "treasury.config.database.pool.minConnections: from 0 to maxConnections (10 when maxConnections is left out)" -}}
  {{- end -}}

  {{- /* telemetry: the keys beyond the collector's URL, which `treasury.otel` sets (the binary checks the rest). */ -}}
  {{- $telemetry := dig "telemetry" dict $config -}}
  {{- if not (kindIs "map" $telemetry) -}}
    {{- fail "treasury.config.telemetry: a map of the keys `treasury.otel` has no value for, such as headers_file and service_name" -}}
  {{- end -}}
  {{- if or (hasKey $telemetry "endpoint") (hasKey $telemetry "resource_attributes") -}}
    {{- if and (hasKey $telemetry "endpoint") -}}
      {{- fail "treasury.config.telemetry.endpoint: set treasury.otel.endpoint instead" -}}
    {{- end -}}
  {{- end -}}

  {{- $otel := dig "otel" dict (.Values.treasury | default dict) -}}
  {{- $endpoint := toString (dig "endpoint" "" $otel) -}}
  {{- if and $endpoint (not (regexMatch "^https?://[^/@ ]+(/[^ ]*)?$" $endpoint)) -}}
    {{- fail "treasury.otel.endpoint: an http(s) URL with no user or password (a credential is a header, from a file), or empty for no OpenTelemetry" -}}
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
      {{- fail (printf "treasury.otel.endpoint: the NetworkPolicy is on and networkpolicies.main.rules.egress allows no port %s, the collector's; add a rule for it" $port) -}}
    {{- end -}}
  {{- end -}}

  {{- /* The price book file: an existing ConfigMap and its key, read every 5s to 1h (as the binary refuses it). */ -}}
  {{- $priceBook := dig "priceBook" dict (.Values.treasury | default dict) -}}
  {{- if not (kindIs "map" $priceBook) -}}
    {{- fail "treasury.priceBook: a map of configMap, key and every" -}}
  {{- end -}}
  {{- range $key, $_ := $priceBook -}}
    {{- if not (has $key (list "configMap" "key" "every")) -}}
      {{- fail (printf "treasury.priceBook.%s: not a key; the keys are configMap, key and every" $key) -}}
    {{- end -}}
  {{- end -}}
  {{- $bookMap := trim (toString (dig "configMap" "" $priceBook)) -}}
  {{- $bookKey := trim (toString (dig "key" "" $priceBook)) -}}
  {{- $bookEvery := trim (toString (dig "every" "" $priceBook)) -}}
  {{- if $bookMap -}}
    {{- if or (gt (len $bookMap) 253) (not (regexMatch "^[a-z0-9]([-a-z0-9.]*[a-z0-9])?$" $bookMap)) -}}
      {{- fail "treasury.priceBook.configMap: the name of an existing ConfigMap (lower-case letters, digits, - and .)" -}}
    {{- end -}}
    {{- if or (not $bookKey) (gt (len $bookKey) 253) (not (regexMatch "^[-._a-zA-Z0-9]+$" $bookKey)) -}}
      {{- fail "treasury.priceBook.key: the key of the ConfigMap that holds the price list (letters, digits, -, _ and .)" -}}
    {{- end -}}
  {{- else if $bookEvery -}}
    {{- fail "treasury.priceBook.every: needs treasury.priceBook.configMap" -}}
  {{- end -}}
  {{- if $bookEvery -}}
    {{- if not (regexMatch "^[1-9][0-9]{0,5}[smhd]$" $bookEvery) -}}
      {{- fail "treasury.priceBook.every: a span from 5s to 1h written like 30s, 5m or 1h" -}}
    {{- end -}}
    {{- $unit := regexFind "[smhd]$" $bookEvery -}}
    {{- $secs := mul (int (trimSuffix $unit $bookEvery)) (get (dict "s" 1 "m" 60 "h" 3600 "d" 86400) $unit) -}}
    {{- if or (lt $secs 5) (gt $secs 3600) -}}
      {{- fail "treasury.priceBook.every: a span from 5s to 1h written like 30s, 5m or 1h" -}}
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

{{- /*
One Alertmanager matcher, `label="value"`, as the operator's {name, value, matchType}. The operators are the four of
Alertmanager's matcher syntax. Anything else fails the render.
*/ -}}
{{- define "treasury.amMatchers" -}}
{{- range . }}
{{- if not (regexMatch "^[A-Za-z_][A-Za-z0-9_]*(=~|!~|!=|=)\".*\"$" .) }}{{ fail (printf "alerts/alertmanager.example.yaml: the matcher %s is not label=\"value\" (operators =, !=, =~, !~)" .) }}{{ end }}
- name: {{ regexReplaceAll "^([A-Za-z_][A-Za-z0-9_]*)(=~|!~|!=|=)\"(.*)\"$" . "${1}" | quote }}
  value: {{ regexReplaceAll "^([A-Za-z_][A-Za-z0-9_]*)(=~|!~|!=|=)\"(.*)\"$" . "${3}" | quote }}
  matchType: {{ regexReplaceAll "^([A-Za-z_][A-Za-z0-9_]*)(=~|!~|!=|=)\"(.*)\"$" . "${2}" | quote }}
{{- end }}
{{- end }}
