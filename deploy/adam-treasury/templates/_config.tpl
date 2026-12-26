{{- /*
The service's configuration file (ADR 0014), the whole of it: `treasury.config` (the policy, the pool, the retention,
the reconciler, vpay, telemetry) with what the chart owns added to it: where the pod listens, the database URLs (files of
the Secrets it mounts), the currencies, the labels, the lot order, the token verifier or the headers mode (`treasury.auth`), the
collector (`treasury.otel`) and the price book file (`treasury.priceBook`, the file of the ConfigMap it mounts). The service reads nothing else: no variable, no other file. A key the chart owns that
`treasury.config` also sets is the chart's.
*/ -}}
{{- define "treasury.configfile" -}}
  {{- $o := .Values.treasury -}}
  {{- $file := deepCopy (default dict $o.config) -}}

  {{- $_ := set $file "listen" "0.0.0.0:8080" -}}

  {{- $database := deepCopy (default dict (get $file "database")) -}}
  {{- $_ := set $database "url_file" "/etc/adam-treasury/secrets/database/url" -}}
  {{- if dig "directKey" "" (default dict $o.database) -}}
    {{- $_ := set $database "direct_url_file" "/etc/adam-treasury/secrets/database-direct/url" -}}
  {{- end -}}
  {{- $_ := set $file "database" $database -}}

  {{- $_ := set $file "currencies" $o.currencies -}}
  {{- $_ := set $file "labels" $o.labels -}}
  {{- if $o.lots -}}
    {{- $_ := set $file "lots" $o.lots -}}
  {{- end -}}

  {{- $auth := default dict $o.auth -}}
  {{- if eq (trim (toString (dig "mode" "" $auth))) "headers" -}}
    {{- $trusted := dict "mode" "headers" -}}
    {{- range $from, $to := dict "ownerHeader" "owner_header" "subjectHeader" "subject_header" -}}
      {{- if trim (toString (dig $from "" $auth)) -}}
        {{- $_ := set $trusted $to (trim (toString (get $auth $from))) -}}
      {{- end -}}
    {{- end -}}
    {{- if $auth.operatorSubjects -}}
      {{- $_ := set $trusted "operator_subjects" $auth.operatorSubjects -}}
    {{- end -}}
    {{- if $auth.budgetSubjects -}}
      {{- $_ := set $trusted "budget_subjects" $auth.budgetSubjects -}}
    {{- end -}}
    {{- $_ := set $file "auth" $trusted -}}
  {{- else if trim (toString (dig "issuer" "" $auth)) -}}
    {{- $verifier := dict "issuer" (trim (toString $auth.issuer)) "audience" (trim (toString $auth.audience)) -}}
    {{- range $from, $to := dict "issuerInternal" "issuer_internal" "jwksUrl" "jwks_url" "rolesClaim" "roles_claim" -}}
      {{- if trim (toString (dig $from "" $auth)) -}}
        {{- $_ := set $verifier $to (trim (toString (get $auth $from))) -}}
      {{- end -}}
    {{- end -}}
    {{- if $auth.roleMap -}}
      {{- $_ := set $verifier "role_map" $auth.roleMap -}}
    {{- end -}}
    {{- $_ := set $file "auth" $verifier -}}
  {{- end -}}

  {{- $otel := default dict $o.otel -}}
  {{- $telemetry := deepCopy (default dict (get $file "telemetry")) -}}
  {{- if trim (toString (dig "endpoint" "" $otel)) -}}
    {{- $_ := set $telemetry "endpoint" (trim (toString $otel.endpoint)) -}}
    {{- if trim (toString (dig "environment" "" $otel)) -}}
      {{- $attributes := deepCopy (default dict (get $telemetry "resource_attributes")) -}}
      {{- $_ := set $attributes "deployment.environment.name" (trim (toString $otel.environment)) -}}
      {{- $_ := set $telemetry "resource_attributes" $attributes -}}
    {{- end -}}
  {{- end -}}
  {{- if $telemetry -}}
    {{- $_ := set $file "telemetry" $telemetry -}}
  {{- end -}}

  {{- $priceBook := default dict $o.priceBook -}}
  {{- if trim (toString (dig "configMap" "" $priceBook)) -}}
    {{- $book := dict "file" "/etc/adam-treasury/price-book/price-book.yaml" -}}
    {{- if trim (toString (dig "every" "" $priceBook)) -}}
      {{- $_ := set $book "every" (trim (toString $priceBook.every)) -}}
    {{- end -}}
    {{- $_ := set $file "price_book" $book -}}
  {{- end -}}

  {{- toYaml $file -}}
{{- end -}}
