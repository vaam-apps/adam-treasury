# 3. Context and scope

The service is one binary, `adam-treasury serve`, in front of one PostgreSQL database. Everything else reaches it over
HTTP, or the service reaches it over HTTP.

```mermaid
flowchart LR
  producer["Producer service<br/>[System]<br/>Records usage, asks getAllowed"]
  operator["Operator<br/>[Person]<br/>Accounts, price lists, credit"]
  owner["Owner's app<br/>[System]<br/>Balances, statements, top-ups"]
  ob["adam-treasury<br/>[System: Rust]<br/>Rates usage, keeps the ledger"]
  pg[("PostgreSQL 19<br/>[Database]<br/>Queue, once-only record, ledger")]
  idp["OpenID Connect issuer<br/>[System]<br/>Signs bearer tokens"]
  pay["vpay<br/>[System]<br/>Payments and refunds"]
  otel["OpenTelemetry Collector<br/>[System]<br/>Traces, metrics, logs"]
  producer -->|"/v1, HTTPS + JSON"| ob
  operator -->|"/v1, HTTPS + JSON"| ob
  owner -->|"/v1, HTTPS + JSON"| ob
  ob -->|"Reads and writes, SQL"| pg
  ob -->|"Reads keys, JWKS"| idp
  ob -->|"Creates and reads payments, HTTPS"| pay
  pay -->|"Signed webhook, POST /webhooks/payments"| ob
  ob -->|"Exports, OTLP/HTTP"| otel
```

| Neighbour | What crosses the boundary |
|---|---|
| Callers of `/v1` | The external API, a CrateStack schema over REST and JSON. Its contract: [docs/api](../api/README.md) |
| PostgreSQL 19 or later | Every rule of the ledger, as SQL functions; intake, the queue and the ledger tables |
| OpenID Connect issuer | Its keys (JWKS), in the token mode only. In the headers mode, no issuer: the network decides who calls ([Authentication](../auth.md)) |
| vpay | A payment and its checkout, read-backs of payments and refunds, and signed webhooks that name an object to read back. Optional: without it, top-ups and webhooks answer `503` |
| OpenTelemetry Collector | Traces, metrics and logs; off unless an endpoint is set |
| Anyone | `GET /.well-known/api-catalog`, which needs no credential ([API catalogue](../api-catalog.md)) |
