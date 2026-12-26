//! The service's configuration: one YAML file, whose path `serve` is given (`--config <FILE>`, or the variable
//! `TREASURY_CONFIG`). No other setting is read from the environment (ADR 0014; the owner's decision of 2026-11-30).
//!
//! The file is read once, at start, and refused whole when anything in it is not the configuration: an unknown key or
//! a value out of its range stops the service. The messages name the line and the key, never a value from the file.
//! A secret is never in the file: it holds the path of a file that holds it (`*_file`), which a deployment mounts from
//! a Secret.
//!
//! ```yaml
//! listen: 0.0.0.0:8080            # default 127.0.0.1:8080, this machine only
//! database:
//!   url_file: /run/secrets/database/url          # the PostgreSQL 19 URL (a secret); a pooler is allowed (ADR 0010)
//!   direct_url_file: /run/secrets/database/direct # optional: the database itself, for migrations, locks, LISTEN
//!   pool:                                         # each key optional
//!     maxConnections: 10      # 1 to 1000
//!     minConnections: 0       # 0 to maxConnections
//!     acquireTimeoutMs: 5000  # how long a request waits for a connection; 1 to 3600000
//!     idleTimeoutMs: 600000   # an idle connection above minConnections is closed after this; 0 is never
//!     maxLifetimeMs: 1800000  # a connection is replaced after this; 0 is never
//!   statementTimeoutMs: 0     # each ledger statement, SET LOCAL in its transaction; 0 is none
//! currencies:                 # (ADR 0013) a currency is a number in the database; this maps it to its ISO 4217 code
//!   - {id: 1, code: EUR, exponent: 2}   # exponent 0 to 6: the decimal places of the minor unit
//!   - {id: 2, code: USD, exponent: 2}
//! labels:                     # an account label is a number in the database; the list is the draw order, first first
//!   - {id: 1, name: promo}
//!   - {id: 2, name: main}
//! lots:                       # optional: the order lots are drawn in within an account; this is the default
//!   - {kind: allowance, within: soonest_expiry_first}
//!   - {kind: promotion, within: soonest_expiry_first}
//!   - {kind: adjustment, within: oldest_first}
//!   - {kind: payment, within: oldest_first}
//! auth:                       # all optional; with neither issuer nor audience every /v1 call answers 401
//!   mode: token               # token (the default): a bearer token from the issuer; or headers (ADR 0016)
//!   issuer: https://idp.example
//!   audience: billing
//!   issuer_internal: http://idp.ns.svc:8080
//!   jwks_url: https://idp.example/keys
//!   roles_claim: roles        # a dotted path; default roles
//!   role_map: {admin: operator, meter: producer}   # token value to role; default operator and producer as themselves
//! # auth: {mode: headers, owner_header: x-account-id, subject_header: x-edge-sub}
//! #   headers: no token is verified; only behind a NetworkPolicy or mTLS. The person comes from the two headers, whose
//! #   names default as shown; no issuer key goes with it. No caller is an operator unless its subject header is
//! #   listed: operator_subjects: [ops-alice] (ADR 0018), and only these and budget_subjects: [svc-gateway] set a
//! #   budget (ADR 0020).
//! allowed:                    # how getAllowed judges: at_or_above (default), above or never
//!   debt_limit: at_or_above
//!   balance: at_or_above
//!   member_cap: at_or_above
//!   budget_cap: at_or_above
//! retention:
//!   margin: 90d               # drop a day's usage partition this long after the intake window; 1d to 3650d
//!   timeout: 5m               # the longest a run waits for a lock; 1s to 1h
//! payments:
//!   unrecorded: refuse        # a succeeded payment no top-up was recorded for: refuse (the default) or credit
//! reconcile:                  # reading back the pending top-ups whose webhook did not come (with a payment provider)
//!   pending_after: 15m
//!   read_again_after: 15m
//!   stop_after: 7d
//!   last_read_for: 1d
//!   every: 1m
//!   batch: 100
//! price_book:                 # optional: load the price book from this file at start and whenever its content changes
//!   file: /etc/adam-treasury/price-book/price-book.yaml   # required in the section; at most 1 MiB
//!   every: 30s                # how often the file is read; 5s to 1h
//! vpay:                       # the payment provider; leave out for none: top-ups and webhooks then answer 503
//!   base_url: https://vpay.example
//!   token_file: /run/secrets/vpay/token       # a bearer token something else keeps fresh; or `client`, not both
//!   client:                                   # mint the token: client_credentials with an RS256 private_key_jwt
//!     id: merchant
//!     key_file: /run/secrets/vpay/key.pem     # PKCS#8 or PKCS#1 PEM, read at each mint
//!     key_id: k1                              # optional kid
//!     token_url: https://vpay.example/v1/oauth/token   # default <base_url>/v1/oauth/token
//!     assertion_audience: https://vpay.example         # default the token endpoint
//!   token:                                    # tunables of a minted token, each optional
//!     audience: vpay:v1
//!     scope: payments:write
//!     refresh_skew_secs: 30
//!     retries: 2
//!     retry_backoff_ms: 200
//!   webhook_secrets_file: /run/secrets/vpay/webhook   # one secret per line
//!   webhook_tolerance_secs: 300
//!   payment_method_types: [card]              # every intent offers these
//! telemetry:                  # OpenTelemetry, off without an endpoint; see `Telemetry`
//!   endpoint: http://collector:4318
//! catalog:                     # optional (ADR 0015): the public catalogue at /.well-known/api-catalog
//!   baseUrl: https://billing.example.test  # default http://<listen>, `localhost` for an unspecified address
//!   apis:                     # default: one entry, /v1, with `status: /readyz` and this repository's API contract
//!     - anchor: /v1
//!       title: Treasury API v1
//!       serviceDoc: [{href: "https://docs.example.test/billing", type: text/html}]
//!       status: [{href: /readyz}]
//! ```
//!
//! The currencies of a top-up are the configured `currencies`: each one's `exponent` says how a payment provider's
//! minor units become micro-units. A number is permanent: it never changes meaning and is never reused, so the file
//! only ever adds entries (ADR 0013). At start the service refuses a number that appears twice, a code or a name that
//! appears twice, an exponent past 6, and a database that holds a number the file no longer lists.
//!
//! The database URLs can carry a password: each is read from its file, and no message, `Debug` or error ever holds one.

use std::collections::BTreeMap;
use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use adam_treasury_core::{
    AllowedPolicy, CurrencyCode, CurrencyEntry, CurrencyNumber, LabelEntry, LabelNumber,
    LedgerConfig, LotKind, LotOrder, ReconcileSettings, RefuseWhen, RetentionMargin,
    UnrecordedTopUps, WithinKind,
};
use adam_treasury_http::headers::{
    BudgetSubjects, DEFAULT_OWNER_HEADER, DEFAULT_SUBJECT_HEADER, HeaderNames, OperatorSubjects,
};
use adam_treasury_jwt::{JwtConfig, RoleMap};
use adam_treasury_pg::PoolSettings;
use adam_treasury_vpay::{
    ClientCredentials, Credential, CurrencyUnit, KeySource, VpayConfig, WebhookSecret, webhook,
};
use anyhow::{Context, Result, bail};
use cratestack::catalog::{ApiSection, Catalog, CatalogSection, LinkSection};

/// The default address: this machine only. Set `listen` to serve beyond it.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8080";

/// A database URL, never printed.
pub struct DatabaseUrl(String);

impl DatabaseUrl {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for DatabaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DatabaseUrl(<hidden>)")
    }
}

/// Everything `serve` needs.
#[derive(Debug)]
pub struct Settings {
    pub database_url: DatabaseUrl,
    /// The database itself, for migrations, session advisory locks and `LISTEN`; `None`: `database_url` serves them.
    pub database_direct_url: Option<DatabaseUrl>,
    /// The pool and the statement timeout: the file's `database`, or the defaults.
    pub pool: PoolSettings,
    pub listen: SocketAddr,
    pub vpay: Option<VpayConfig>,
    /// The issuer whose tokens the API accepts; `None`: every `/v1` call is refused (`RefuseAll`), unless
    /// `trusted_headers` is set.
    pub auth: Option<JwtConfig>,
    /// The headers mode (`auth.mode: headers`, ADR 0016): no token is verified and the person comes from these
    /// headers. `None` in the token mode.
    pub trusted_headers: Option<HeaderNames>,
    /// The subjects that get the role `operator` in the headers mode (`auth.operator_subjects`, ADR 0018). Empty:
    /// nobody is an operator.
    pub operator_subjects: OperatorSubjects,
    /// The subjects that may set a budget in the headers mode (`auth.budget_subjects`, ADR 0020). Empty: only an operator.
    pub budget_subjects: BudgetSubjects,
    /// The currencies and labels and their numbers, and the order lots are drawn in (ADR 0013).
    pub ledger: LedgerConfig,
    /// How `getAllowed` compares its numbers: the file's `allowed`, or the default.
    pub allowed: AllowedPolicy,
    /// How long after the window a day's usage partition is dropped: `retention.margin`, or 90 days.
    pub retention_margin: RetentionMargin,
    /// The longest a retention run waits for a lock or runs a statement: `retention.timeout`, or 5 minutes.
    pub retention_timeout: Duration,
    /// What to do with a succeeded payment no top-up was recorded for: `payments.unrecorded`, or refuse.
    pub unrecorded_top_ups: UnrecordedTopUps,
    /// Which pending top-ups the reconciler reads and how many: `reconcile`, or the documented defaults.
    pub reconcile: ReconcileSettings,
    /// How often a reconciliation pass runs: `reconcile.every`, or a minute.
    pub reconcile_every: Duration,
    /// The price book file `serve` loads and watches: the file's `price_book`; `None`: the price book is loaded only
    /// through the API (`loadPriceList`), as before.
    pub price_book: Option<PriceBookSettings>,
    /// OpenTelemetry, from `telemetry`; `None` unless an endpoint is set.
    pub otel: Option<adam_treasury_telemetry::Settings>,
    /// The public catalogue at `/.well-known/api-catalog`: the file's `catalog`, or one derived from `listen` (ADR 0015).
    pub catalog: Catalog,
}

/// The largest configuration file read: it holds a few dozen lines.
pub const MAX_CONFIG_BYTES: u64 = 64 * 1024;

/// The price book file `serve` loads and keeps loading when its content changes (`price_book`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PriceBookSettings {
    /// The YAML price list, the form `loadPriceList` takes. Read at most every `every`, never written.
    pub file: PathBuf,
    /// How often the file is read: `price_book.every`, or 30 seconds.
    pub every: Duration,
}

/// How often the price book file is read when the file says nothing: 30 seconds.
pub const DEFAULT_PRICE_BOOK_EVERY: Duration = Duration::from_secs(30);

/// The configuration file. Every level refuses a key it does not know.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    listen: Option<String>,
    #[serde(default)]
    database: DatabaseFile,
    #[serde(default)]
    currencies: Vec<CurrencyFile>,
    #[serde(default)]
    labels: Vec<LabelFile>,
    lots: Option<Vec<LotFile>>,
    #[serde(default)]
    auth: AuthFile,
    #[serde(default)]
    allowed: AllowedFile,
    #[serde(default)]
    retention: RetentionFile,
    #[serde(default)]
    payments: PaymentsFile,
    #[serde(default)]
    reconcile: ReconcileFile,
    #[serde(default)]
    vpay: VpayFile,
    #[serde(default)]
    telemetry: TelemetryFile,
    catalog: Option<CatalogSection>,
    price_book: Option<PriceBookFile>,
}

/// `price_book:`, the price book loaded from a file. `file` is required when the section is there; `every` is optional.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PriceBookFile {
    file: Option<String>,
    every: Option<String>,
}

impl PriceBookFile {
    /// The file and the interval, each checked. The messages name the key and its range, never the value.
    fn resolve(&self) -> Result<PriceBookSettings> {
        let file = set(&self.file).context(
            "the configuration file: price_book.file is needed in price_book: the path of the price list",
        )?;
        let every = match &self.every {
            None => DEFAULT_PRICE_BOOK_EVERY,
            Some(text) => parse_span(text, 5, 3600).context(
                "the configuration file: price_book.every is a span from 5s to 1h written like 30s, 5m or 1h",
            )?,
        };
        Ok(PriceBookSettings {
            file: PathBuf::from(file),
            every,
        })
    }
}

/// An entry of `currencies:`.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CurrencyFile {
    id: u16,
    code: String,
    exponent: u8,
}

/// An entry of `labels:`.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LabelFile {
    id: u16,
    name: String,
}

/// An entry of `lots:`.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LotFile {
    kind: LotKindFile,
    within: WithinFile,
}

#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum LotKindFile {
    Allowance,
    Promotion,
    Adjustment,
    Payment,
}

#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum WithinFile {
    SoonestExpiryFirst,
    OldestFirst,
}

impl File {
    /// The ledger's configuration: the currencies, the labels in draw order and the lot order.
    fn ledger(&self) -> Result<LedgerConfig> {
        let currencies = self
            .currencies
            .iter()
            .map(|c| {
                Ok(CurrencyEntry {
                    number: CurrencyNumber::new(c.id)
                        .context("the configuration file: a currency id is from 1 to 32767")?,
                    code: CurrencyCode::new(c.code.as_str()).context(
                        "the configuration file: a currency code is capital letters and digits, 1 to 16",
                    )?,
                    exponent: c.exponent,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let labels = self
            .labels
            .iter()
            .map(|l| {
                Ok(LabelEntry {
                    number: LabelNumber::new(l.id)
                        .context("the configuration file: a label id is from 1 to 32767")?,
                    name: adam_treasury_core::AccountLabel::new(l.name.as_str()).context(
                        "the configuration file: a label name is lowercase letters, digits, _ and -, 1 to 64",
                    )?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let lot_order = self.lots.as_ref().map_or_else(LotOrder::default, |lots| {
            LotOrder(
                lots.iter()
                    .map(|l| {
                        let kind = match l.kind {
                            LotKindFile::Allowance => LotKind::Allowance,
                            LotKindFile::Promotion => LotKind::Promotion,
                            LotKindFile::Adjustment => LotKind::Adjustment,
                            LotKindFile::Payment => LotKind::Payment,
                        };
                        let within = match l.within {
                            WithinFile::SoonestExpiryFirst => WithinKind::SoonestExpiryFirst,
                            WithinFile::OldestFirst => WithinKind::OldestFirst,
                        };
                        (kind, within)
                    })
                    .collect(),
            )
        });
        LedgerConfig::new(currencies, labels, lot_order)
            .context("the configuration file: currencies, labels or lots")
    }
}

/// `database:`, the pool (ADR 0010). Every key optional; the defaults are what the service did before they existed.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct DatabaseFile {
    /// The file that holds the pooled database URL, a secret (`*_file`: never the URL itself).
    #[serde(rename = "url_file")]
    url_file: Option<String>,
    /// The file that holds the database's own URL, for what a transaction-mode pooler cannot carry (ADR 0010).
    #[serde(rename = "direct_url_file")]
    direct_url_file: Option<String>,
    #[serde(default)]
    pool: PoolFile,
    statement_timeout_ms: Option<u64>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PoolFile {
    max_connections: Option<u32>,
    min_connections: Option<u32>,
    acquire_timeout_ms: Option<u64>,
    idle_timeout_ms: Option<u64>,
    max_lifetime_ms: Option<u64>,
}

/// The most connections a pool may be told to hold.
pub const MAX_POOL_CONNECTIONS: u32 = 1000;
/// The longest acquire timeout: an hour.
pub const MAX_ACQUIRE_TIMEOUT_MS: u64 = 3_600_000;
/// The longest idle timeout or connection lifetime: a week.
pub const MAX_CONNECTION_AGE_MS: u64 = 604_800_000;
/// The longest statement timeout: a day.
pub const MAX_STATEMENT_TIMEOUT_MS: u64 = 86_400_000;

/// `0` is never, anything else is a span of at most `max` milliseconds.
fn never_or(ms: u64, max: u64, key: &str) -> Result<Option<Duration>> {
    match ms {
        0 => Ok(None),
        ms if ms <= max => Ok(Some(Duration::from_millis(ms))),
        _ => bail!("the configuration file: {key} is 0 (never) or from 1 to {max} milliseconds"),
    }
}

impl DatabaseFile {
    /// The pool's settings, each inside its range. The messages name the key and the range, never the value.
    fn resolve(&self) -> Result<PoolSettings> {
        let mut settings = PoolSettings::default();
        if let Some(max) = self.pool.max_connections {
            if !(1..=MAX_POOL_CONNECTIONS).contains(&max) {
                bail!(
                    "the configuration file: database.pool.maxConnections is from 1 to {MAX_POOL_CONNECTIONS}"
                );
            }
            settings.max_connections = max;
        }
        if let Some(min) = self.pool.min_connections {
            settings.min_connections = min;
        }
        if settings.min_connections > settings.max_connections {
            bail!(
                "the configuration file: database.pool.minConnections is from 0 to database.pool.maxConnections"
            );
        }
        if let Some(ms) = self.pool.acquire_timeout_ms {
            if !(1..=MAX_ACQUIRE_TIMEOUT_MS).contains(&ms) {
                bail!(
                    "the configuration file: database.pool.acquireTimeoutMs is from 1 to {MAX_ACQUIRE_TIMEOUT_MS}"
                );
            }
            settings.acquire_timeout = Duration::from_millis(ms);
        }
        if let Some(ms) = self.pool.idle_timeout_ms {
            settings.idle_timeout =
                never_or(ms, MAX_CONNECTION_AGE_MS, "database.pool.idleTimeoutMs")?;
        }
        if let Some(ms) = self.pool.max_lifetime_ms {
            settings.max_lifetime =
                never_or(ms, MAX_CONNECTION_AGE_MS, "database.pool.maxLifetimeMs")?;
        }
        if let Some(ms) = self.statement_timeout_ms {
            settings.statement_timeout =
                never_or(ms, MAX_STATEMENT_TIMEOUT_MS, "database.statementTimeoutMs")?;
        }
        Ok(settings)
    }
}

/// `payments:`, what the deployment decides about money it did not ask for.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PaymentsFile {
    #[serde(default)]
    unrecorded: Unrecorded,
}

/// `payments.unrecorded`; [`UnrecordedTopUps`] in the core.
#[derive(Clone, Copy, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Unrecorded {
    #[default]
    Refuse,
    Credit,
}

impl From<Unrecorded> for UnrecordedTopUps {
    fn from(value: Unrecorded) -> Self {
        match value {
            Unrecorded::Refuse => Self::Refuse,
            Unrecorded::Credit => Self::Credit,
        }
    }
}

/// `reconcile:`, every key optional; each default is the core's [`ReconcileSettings::default`], and `every` is a
/// minute.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconcileFile {
    pending_after: Option<String>,
    read_again_after: Option<String>,
    stop_after: Option<String>,
    last_read_for: Option<String>,
    every: Option<String>,
    batch: Option<u32>,
}

/// How often a reconciliation pass runs when the file says nothing: a minute.
pub const DEFAULT_RECONCILE_EVERY: Duration = Duration::from_secs(60);

/// A span as the file writes it: digits and `s`, `m`, `h` or `d`, no leading zero, between `min` and `max` seconds.
fn parse_span(text: &str, min: u64, max: u64) -> Option<Duration> {
    let (digits, unit) = text.split_at(text.len().checked_sub(1)?);
    if !digits.starts_with(|c: char| ('1'..='9').contains(&c))
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || digits.len() > 6
    {
        return None;
    }
    let secs = digits.parse::<u64>().ok()?
        * match unit {
            "s" => 1,
            "m" => 60,
            "h" => 3600,
            "d" => 86_400,
            _ => return None,
        };
    (min..=max)
        .contains(&secs)
        .then(|| Duration::from_secs(secs))
}

impl ReconcileFile {
    /// The settings and the pass interval, each value inside its documented range. The messages name the key and its
    /// range, never the value.
    fn resolve(&self) -> Result<(ReconcileSettings, Duration)> {
        let mut settings = ReconcileSettings::default();
        let span = |text: &Option<String>,
                    key: &str,
                    range: &str,
                    min,
                    max,
                    into: &mut Duration| {
            if let Some(text) = text {
                *into = parse_span(text, min, max).with_context(|| {
                    format!("the configuration file: reconcile.{key} is a span from {range} written like 15m, 2h or 7d")
                })?;
            }
            anyhow::Ok(())
        };
        span(
            &self.pending_after,
            "pending_after",
            "1s to 7d",
            1,
            7 * 86_400,
            &mut settings.pending_after,
        )?;
        span(
            &self.read_again_after,
            "read_again_after",
            "1s to 1d",
            1,
            86_400,
            &mut settings.read_again_after,
        )?;
        span(
            &self.stop_after,
            "stop_after",
            "1m to 90d",
            60,
            90 * 86_400,
            &mut settings.stop_after,
        )?;
        span(
            &self.last_read_for,
            "last_read_for",
            "1m to 30d",
            60,
            30 * 86_400,
            &mut settings.last_read_for,
        )?;
        let mut every = DEFAULT_RECONCILE_EVERY;
        span(&self.every, "every", "1s to 1h", 1, 3600, &mut every)?;
        if let Some(batch) = self.batch {
            if !(1..=1000).contains(&batch) {
                bail!("the configuration file: reconcile.batch is a number from 1 to 1000");
            }
            settings.batch = batch;
        }
        if settings.stop_after <= settings.pending_after {
            bail!(
                "the configuration file: reconcile.stop_after must be longer than reconcile.pending_after"
            );
        }
        if settings.last_read_for < settings.read_again_after {
            bail!(
                "the configuration file: reconcile.last_read_for must be at least reconcile.read_again_after, \
                 or a failed last read would never be tried again before the top-up is expired"
            );
        }
        Ok((settings, every))
    }
}

/// `auth:`, the token verifier (ADR 0003, amended 2026-11-27, D1 to D6). None of it is a secret.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AuthFile {
    #[serde(default)]
    mode: AuthMode,
    owner_header: Option<String>,
    subject_header: Option<String>,
    operator_subjects: Option<Vec<String>>,
    budget_subjects: Option<Vec<String>>,
    issuer: Option<String>,
    audience: Option<String>,
    issuer_internal: Option<String>,
    jwks_url: Option<String>,
    roles_claim: Option<String>,
    #[serde(default)]
    role_map: BTreeMap<String, String>,
}

/// `auth.mode`: who the API trusts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum AuthMode {
    /// A bearer token the issuer signed (ADR 0003).
    #[default]
    Token,
    /// The network decides who may call; the person comes from headers (ADR 0016).
    Headers,
}

/// `vpay:`, the payment provider and the adapter's tunables.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct VpayFile {
    base_url: Option<String>,
    token_file: Option<String>,
    client: Option<ClientFile>,
    #[serde(default)]
    token: TokenFile,
    webhook_secrets_file: Option<String>,
    webhook_tolerance_secs: Option<u32>,
    #[serde(default)]
    payment_method_types: Vec<String>,
}

/// `vpay.client:`, the identity of a client that mints its own token.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientFile {
    id: String,
    key_file: String,
    key_id: Option<String>,
    token_url: Option<String>,
    assertion_audience: Option<String>,
}

/// `telemetry:`, OpenTelemetry over OTLP/HTTP with JSON bodies. Each key stands for the standard variable named
/// beside it, which the exporter's messages name; the headers, which carry a credential, are a file.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TelemetryFile {
    /// `OTEL_EXPORTER_OTLP_ENDPOINT`: the collector's base URL; `/v1/traces`, `/v1/metrics` and `/v1/logs` are appended.
    endpoint: Option<String>,
    /// `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`, `…_METRICS_ENDPOINT`, `…_LOGS_ENDPOINT`: a full URL for one signal.
    traces_endpoint: Option<String>,
    metrics_endpoint: Option<String>,
    logs_endpoint: Option<String>,
    /// A file of `Name: value` lines sent with every export: https, or this machine only.
    headers_file: Option<String>,
    /// `OTEL_SERVICE_NAME`: default `adam-treasury`.
    service_name: Option<String>,
    /// `OTEL_RESOURCE_ATTRIBUTES`: `deployment.environment.name` and `service.instance.id` are read.
    #[serde(default)]
    resource_attributes: BTreeMap<String, String>,
    /// `OTEL_TRACES_SAMPLER_ARG`: the share of traces kept, 0 to 1; default 1.
    traces_sampler_arg: Option<f64>,
    /// `OTEL_METRIC_EXPORT_INTERVAL`, `OTEL_BSP_SCHEDULE_DELAY` and `OTEL_EXPORTER_OTLP_TIMEOUT`, in milliseconds.
    metric_export_interval_ms: Option<u64>,
    bsp_schedule_delay_ms: Option<u64>,
    exporter_timeout_ms: Option<u64>,
    /// `OTEL_TRACES_EXPORTER`, `…_METRICS_EXPORTER`, `…_LOGS_EXPORTER`: `none` turns a signal off.
    traces_exporter: Option<String>,
    metrics_exporter: Option<String>,
    logs_exporter: Option<String>,
    /// `OTEL_SDK_DISABLED`: true turns every signal off.
    sdk_disabled: Option<bool>,
}

impl TelemetryFile {
    /// The standard variables these keys stand for, as the exporter's settings read them.
    fn variables(&self) -> BTreeMap<&'static str, String> {
        let mut vars = BTreeMap::new();
        let mut put = |name: &'static str, value: Option<String>| {
            if let Some(value) = value {
                vars.insert(name, value);
            }
        };
        put("OTEL_EXPORTER_OTLP_ENDPOINT", self.endpoint.clone());
        put(
            "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
            self.traces_endpoint.clone(),
        );
        put(
            "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT",
            self.metrics_endpoint.clone(),
        );
        put(
            "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT",
            self.logs_endpoint.clone(),
        );
        put("TREASURY_OTEL_HEADERS_FILE", self.headers_file.clone());
        put("OTEL_SERVICE_NAME", self.service_name.clone());
        if !self.resource_attributes.is_empty() {
            put(
                "OTEL_RESOURCE_ATTRIBUTES",
                Some(
                    self.resource_attributes
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(","),
                ),
            );
        }
        put(
            "OTEL_TRACES_SAMPLER_ARG",
            self.traces_sampler_arg.map(|v| v.to_string()),
        );
        put(
            "OTEL_METRIC_EXPORT_INTERVAL",
            self.metric_export_interval_ms.map(|v| v.to_string()),
        );
        put(
            "OTEL_BSP_SCHEDULE_DELAY",
            self.bsp_schedule_delay_ms.map(|v| v.to_string()),
        );
        put(
            "OTEL_EXPORTER_OTLP_TIMEOUT",
            self.exporter_timeout_ms.map(|v| v.to_string()),
        );
        put("OTEL_TRACES_EXPORTER", self.traces_exporter.clone());
        put("OTEL_METRICS_EXPORTER", self.metrics_exporter.clone());
        put("OTEL_LOGS_EXPORTER", self.logs_exporter.clone());
        put(
            "OTEL_SDK_DISABLED",
            self.sdk_disabled.map(|v| v.to_string()),
        );
        vars
    }
}

/// `vpay.token:`, how the minted token is asked for and kept fresh. Every key is optional: the adapter's default
/// (`adam_treasury_vpay::ClientCredentials::new`) stands for each one left out.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenFile {
    audience: Option<String>,
    scope: Option<String>,
    refresh_skew_secs: Option<u64>,
    retries: Option<u32>,
    retry_backoff_ms: Option<u64>,
}

impl TokenFile {
    fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    fn apply(&self, settings: &mut ClientCredentials) {
        if let Some(audience) = &self.audience {
            settings.audience.clone_from(audience);
        }
        if let Some(scope) = &self.scope {
            settings.scope = Some(scope.clone());
        }
        if let Some(secs) = self.refresh_skew_secs {
            settings.refresh_skew = Duration::from_secs(secs);
        }
        if let Some(retries) = self.retries {
            settings.retries = retries;
        }
        if let Some(ms) = self.retry_backoff_ms {
            settings.retry_backoff = Duration::from_millis(ms);
        }
    }
}

/// `retention:`: how long a usage partition outlives the window, as a number of days with a `d`: `90d`.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RetentionFile {
    margin: Option<String>,
    timeout: Option<String>,
}

/// A retention timeout as the file writes it: digits and `s` or `m`, one second to one hour (`300s`, `5m`).
fn parse_timeout(text: &str) -> Option<Duration> {
    let (digits, unit) = text.split_at(text.len().checked_sub(1)?);
    if !digits.starts_with(|c: char| ('1'..='9').contains(&c))
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || digits.len() > 4
    {
        return None;
    }
    let secs = digits.parse::<u64>().ok()?
        * match unit {
            "s" => 1,
            "m" => 60,
            _ => return None,
        };
    (1..=3600)
        .contains(&secs)
        .then(|| Duration::from_secs(secs))
}

/// A margin as the file writes it: digits and a `d`, one day to ten years.
fn parse_margin(text: &str) -> Option<RetentionMargin> {
    let digits = text.strip_suffix('d')?;
    // No leading zero: `090d` and `010d` are refused, as the chart refuses them.
    if !digits.starts_with(|c: char| ('1'..='9').contains(&c))
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || digits.len() > 4
    {
        return None;
    }
    RetentionMargin::new(digits.parse().ok()?).ok()
}

/// `allowed:`: one comparison per check of `getAllowed`, each `at_or_above` when left out.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AllowedFile {
    #[serde(default)]
    debt_limit: Mode,
    #[serde(default)]
    balance: Mode,
    #[serde(default)]
    member_cap: Mode,
    #[serde(default)]
    budget_cap: Mode,
}

/// A comparison as the file names it; [`RefuseWhen`] in the core.
#[derive(Clone, Copy, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    AtOrAbove,
    Above,
    Never,
}

impl From<Mode> for RefuseWhen {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::AtOrAbove => Self::AtOrAbove,
            Mode::Above => Self::Above,
            Mode::Never => Self::Never,
        }
    }
}

/// What the file says apart from the secrets it names: refused whole when anything in it is not the configuration. The
/// message names the line and column and the keys there are, never a value from the file (agent guide, rule 9).
fn parse_file(yaml: &str) -> Result<File> {
    if yaml.trim().is_empty() {
        bail!("the configuration file is empty");
    }
    serde_saphyr::from_str(yaml).map_err(|error| {
        let at = error.location().map_or_else(String::new, |at| {
            format!(" at line {}, column {}", at.line(), at.column())
        });
        anyhow::anyhow!(
            "the configuration file is not a valid configuration{at}: it holds `listen`, `database` (url_file, \
             direct_url_file, pool: maxConnections, minConnections, acquireTimeoutMs, idleTimeoutMs and \
             maxLifetimeMs in whole milliseconds, and statementTimeoutMs), `currencies` (id, code and exponent), \
             `labels` (id and name), `lots` (kind and within), `auth` (mode, token or headers; owner_header and \
             subject_header, operator_subjects and budget_subjects; issuer, audience, issuer_internal, jwks_url, roles_claim and role_map), `allowed` (debt_limit, balance, member_cap and budget_cap, each at_or_above, above or \
             never), `retention` (margin, a number of days written like 90d, and timeout, like 300s or 5m), `payments` \
             (unrecorded, refuse or credit), `reconcile` (pending_after, read_again_after, stop_after, last_read_for and \
             every, spans written like 15m, 2h or 7d, and batch), `price_book` (file and every, like 30s), `vpay` (base_url, token_file, client, token, \
             webhook_secrets_file, webhook_tolerance_secs and payment_method_types), `telemetry` and `catalog` (baseUrl, \
             apis, catalogs and maxAgeSecs)"
        )
    })
}

/// The longest a retention run waits for a lock or runs a statement, when the file says nothing: 5 minutes.
pub const DEFAULT_RETENTION_TIMEOUT: Duration = Duration::from_secs(300);

/// A secret's file read in full, trimmed; the error names the key, never the path's content.
fn read_secret(read: &impl Fn(&str) -> Result<String>, path: &str, key: &str) -> Result<String> {
    read(path)
        .with_context(|| {
            format!("the configuration file: {key} names a file that could not be read")
        })
        .map(|text| text.trim().to_owned())
}

impl Settings {
    /// The settings the file at `path` holds, its `*_file` secrets read through the same function.
    pub fn load(path: &str) -> Result<Self> {
        let read = |path: &str| std::fs::read_to_string(path).map_err(anyhow::Error::from);
        let size = std::fs::metadata(path)
            .context("the configuration file could not be read")?
            .len();
        if size > MAX_CONFIG_BYTES {
            bail!("the configuration file is larger than {MAX_CONFIG_BYTES} bytes");
        }
        // The error names the file's role, never its contents.
        let yaml =
            std::fs::read_to_string(path).context("the configuration file could not be read")?;
        Self::parse(&yaml, &read)
    }

    /// The settings `yaml` holds. `read` reads a file named by a `*_file` key.
    pub fn parse(yaml: &str, read: &impl Fn(&str) -> Result<String>) -> Result<Self> {
        let file = parse_file(yaml)?;
        let ledger = file.ledger()?;
        let url_file = file
            .database
            .url_file
            .as_deref()
            .context("the configuration file: database.url_file is needed")?;
        let database_url = DatabaseUrl(read_secret(read, url_file, "database.url_file")?);
        let database_direct_url = file
            .database
            .direct_url_file
            .as_deref()
            .map(|path| read_secret(read, path, "database.direct_url_file").map(DatabaseUrl))
            .transpose()?;
        if database_direct_url
            .as_ref()
            .is_some_and(|direct| direct.expose() == database_url.expose())
        {
            bail!(
                "the configuration file: database.direct_url_file holds the same URL as database.url_file: leave it out when there is no pooler"
            );
        }
        let listen = file
            .listen
            .as_deref()
            .unwrap_or(DEFAULT_LISTEN)
            .parse()
            .context("the configuration file: listen is not an address such as 127.0.0.1:8080")?;
        let pool = file.database.resolve()?;
        let (reconcile, reconcile_every) = file.reconcile.resolve()?;
        let retention_margin = match &file.retention.margin {
            None => RetentionMargin::default(),
            Some(text) => parse_margin(text).context(
                "the configuration file: retention.margin is a number of days from 1 to 3650 written like 90d",
            )?,
        };
        let retention_timeout = match &file.retention.timeout {
            None => DEFAULT_RETENTION_TIMEOUT,
            Some(text) => parse_timeout(text).context(
                "the configuration file: retention.timeout is from 1s to 1h written like 300s or 5m",
            )?,
        };
        let catalog = catalog(file.catalog.as_ref(), listen)?;
        let price_book = file
            .price_book
            .as_ref()
            .map(PriceBookFile::resolve)
            .transpose()?;
        let vpay = vpay(&file.vpay, &ledger, read)?;
        // The error names the key and never its value; a headers file is read here and nowhere else.
        let variables = file.telemetry.variables();
        let otel = adam_treasury_telemetry::Settings::from_lookup(
            |name| variables.get(name).cloned(),
            env!("CARGO_PKG_VERSION"),
            |path| std::fs::read_to_string(path).ok(),
        )
        .context("the configuration file: telemetry")?;
        Ok(Self {
            database_url,
            database_direct_url,
            pool,
            listen,
            vpay,
            auth: auth(&file.auth)?,
            trusted_headers: trusted_headers(&file.auth)?,
            operator_subjects: operator_subjects(&file.auth)?,
            budget_subjects: budget_subjects(&file.auth)?,
            ledger,
            allowed: AllowedPolicy {
                debt_limit: file.allowed.debt_limit.into(),
                balance: file.allowed.balance.into(),
                member_cap: file.allowed.member_cap.into(),
                budget_cap: file.allowed.budget_cap.into(),
            },
            retention_margin,
            retention_timeout,
            unrecorded_top_ups: file.payments.unrecorded.into(),
            reconcile,
            reconcile_every,
            price_book,
            otel,
            catalog,
        })
    }
}

/// Where a client finds the API's documentation when the file names none: this repository's API contract.
const DEFAULT_DOC: &str = "https://github.com/vaam-apps/adam-treasury/blob/main/docs/api/README.md";

/// The catalogue the service serves (ADR 0015). The file's `catalog` block is checked whole. Without one, the service
/// lists its own API at the origin it listens on: `http://<listen>`, with `localhost` for an unspecified address
/// (`0.0.0.0`, `::`). That origin is right for a developer and wrong behind a public host name, so a deployment sets
/// `catalog.baseUrl`.
fn catalog(section: Option<&CatalogSection>, listen: SocketAddr) -> Result<Catalog> {
    let built = match section {
        Some(section) => Catalog::from_section(section),
        None => Catalog::from_section(&default_catalog(listen)),
    };
    built.map_err(|errors| {
        // Each refusal names a key and a rule, never the value (`CatalogError`).
        let keys: Vec<String> = errors.iter().map(ToString::to_string).collect();
        anyhow::anyhow!("the configuration file: {}", keys.join("; "))
    })
}

fn default_catalog(listen: SocketAddr) -> CatalogSection {
    let host = if listen.ip().is_unspecified() {
        "localhost".to_owned()
    } else if listen.ip().is_ipv6() {
        format!("[{}]", listen.ip())
    } else {
        listen.ip().to_string()
    };
    let link = |href: &str, media_type: Option<&str>| LinkSection {
        href: href.to_owned(),
        media_type: media_type.map(str::to_owned),
        title: None,
    };
    CatalogSection {
        base_url: format!("http://{host}:{}", listen.port()),
        apis: vec![ApiSection {
            anchor: "/v1".to_owned(),
            title: "Treasury API v1".to_owned(),
            service_desc: Vec::new(),
            service_doc: vec![link(DEFAULT_DOC, Some("text/html"))],
            status: vec![link("/readyz", None)],
            service_meta: Vec::new(),
        }],
        catalogs: Vec::new(),
        max_age_secs: None,
    }
}

/// A blank value is no value.
fn set(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// The headers mode's header names (ADR 0016), or `None` in the token mode. The header keys belong to the headers mode
/// and the issuer's keys to the token mode: the file never mixes them.
fn trusted_headers(file: &AuthFile) -> Result<Option<HeaderNames>> {
    if file.mode == AuthMode::Token {
        for (key, present) in [
            ("owner_header", file.owner_header.is_some()),
            ("subject_header", file.subject_header.is_some()),
            ("operator_subjects", file.operator_subjects.is_some()),
            ("budget_subjects", file.budget_subjects.is_some()),
        ] {
            if present {
                bail!("the configuration file: auth.{key} needs auth.mode: headers");
            }
        }
        return Ok(None);
    }
    for (key, present) in [
        ("issuer", set(&file.issuer).is_some()),
        ("audience", set(&file.audience).is_some()),
        ("issuer_internal", set(&file.issuer_internal).is_some()),
        ("jwks_url", set(&file.jwks_url).is_some()),
        ("roles_claim", set(&file.roles_claim).is_some()),
        ("role_map", !file.role_map.is_empty()),
    ] {
        if present {
            bail!(
                "the configuration file: auth.{key} is for auth.mode: token; the headers mode verifies no token"
            );
        }
    }
    let owner = file.owner_header.as_deref().unwrap_or(DEFAULT_OWNER_HEADER);
    let subject = file
        .subject_header
        .as_deref()
        .unwrap_or(DEFAULT_SUBJECT_HEADER);
    HeaderNames::new(owner, subject)
        .map(Some)
        .map_err(|error| anyhow::anyhow!("the configuration file: auth: {error}"))
}

/// The headers mode's operators (ADR 0018): the subjects named in `auth.operator_subjects`. Absent or empty, nobody is
/// an operator. An entry that is no subject is refused, and the message never holds it.
fn operator_subjects(file: &AuthFile) -> Result<OperatorSubjects> {
    OperatorSubjects::new(file.operator_subjects.iter().flatten().map(String::as_str))
        .map_err(|error| anyhow::anyhow!("the configuration file: auth.operator_subjects: {error}"))
}

/// The headers mode's setters of budgets (ADR 0020): the subjects named in `auth.budget_subjects`. Absent or empty, only an
/// operator sets one.
fn budget_subjects(file: &AuthFile) -> Result<BudgetSubjects> {
    BudgetSubjects::new(file.budget_subjects.iter().flatten().map(String::as_str))
        .map_err(|error| anyhow::anyhow!("the configuration file: auth.budget_subjects: {error}"))
}

/// The token verifier's settings: an issuer and an audience together, or neither. Nothing in the headers mode.
fn auth(file: &AuthFile) -> Result<Option<JwtConfig>> {
    if file.mode == AuthMode::Headers {
        return Ok(None);
    }
    let (issuer, audience) = match (set(&file.issuer), set(&file.audience)) {
        (Some(issuer), Some(audience)) => (issuer, audience),
        (None, None) => {
            for (key, present) in [
                ("issuer_internal", set(&file.issuer_internal).is_some()),
                ("jwks_url", set(&file.jwks_url).is_some()),
                ("roles_claim", set(&file.roles_claim).is_some()),
                ("role_map", !file.role_map.is_empty()),
            ] {
                if present {
                    bail!("the configuration file: auth.{key} needs auth.issuer and auth.audience");
                }
            }
            return Ok(None);
        }
        _ => {
            bail!("the configuration file: set auth.issuer and auth.audience together, or neither")
        }
    };
    let mut config = JwtConfig::new(issuer, audience);
    config.jwks_url = set(&file.jwks_url).map(str::to_owned);
    config.issuer_internal = set(&file.issuer_internal).map(str::to_owned);
    if let Some(claim) = set(&file.roles_claim) {
        claim.clone_into(&mut config.roles_claim);
    }
    if !file.role_map.is_empty() {
        let map = file
            .role_map
            .iter()
            .map(|(value, role)| format!("{value}={role}"))
            .collect::<Vec<_>>()
            .join(",");
        config.roles = RoleMap::parse(&map).context(
            "the configuration file: auth.role_map maps a token value to operator or producer",
        )?;
    }
    Ok(Some(config))
}

/// How the adapter gets its bearer token: a file somebody else keeps fresh, or a client key it mints one with.
/// The client's identity and endpoints are `vpay.client`; how the token is asked for and kept fresh is `vpay.token`,
/// and it applies to a minted token only.
fn vpay_credential(file: &VpayFile, read: &impl Fn(&str) -> Result<String>) -> Result<Credential> {
    let _ = read;
    match (&file.token_file, &file.client) {
        (Some(_), Some(_)) => bail!(
            "the configuration file: vpay.token_file and vpay.client are two ways to get a token: set one"
        ),
        (Some(_), None) if !file.token.is_empty() => bail!(
            "the configuration file: vpay.token tunes a minted token, and vpay.token_file names one minted elsewhere"
        ),
        (Some(path), None) => Ok(Credential::TokenFile(PathBuf::from(path))),
        (None, None) => bail!(
            "the configuration file: vpay.token_file, or vpay.client, is needed with vpay.base_url"
        ),
        (None, Some(client)) => {
            let mut settings = ClientCredentials::new(
                client.id.clone(),
                KeySource::File(PathBuf::from(&client.key_file)),
            );
            settings.key_id.clone_from(&client.key_id);
            settings.token_url.clone_from(&client.token_url);
            settings
                .assertion_audience
                .clone_from(&client.assertion_audience);
            file.token.apply(&mut settings);
            Ok(Credential::ClientCredentials(settings))
        }
    }
}

fn vpay(
    file: &VpayFile,
    ledger: &LedgerConfig,
    read: &impl Fn(&str) -> Result<String>,
) -> Result<Option<VpayConfig>> {
    let Some(base_url) = set(&file.base_url) else {
        let any = file.token_file.is_some()
            || file.client.is_some()
            || !file.token.is_empty()
            || file.webhook_secrets_file.is_some()
            || file.webhook_tolerance_secs.is_some()
            || !file.payment_method_types.is_empty();
        if any {
            bail!("the configuration file: vpay needs vpay.base_url");
        }
        return Ok(None);
    };
    let credential = vpay_credential(file, read)?;
    let secrets_file = file.webhook_secrets_file.as_deref().context(
        "the configuration file: vpay.webhook_secrets_file is needed with vpay.base_url",
    )?;
    let webhook_secrets: Vec<WebhookSecret> =
        read_secret(read, secrets_file, "vpay.webhook_secrets_file")?
            .lines()
            .filter_map(|line| WebhookSecret::new(line.trim()))
            .collect();
    if file.payment_method_types.is_empty() {
        bail!("the configuration file: vpay.payment_method_types is needed with vpay.base_url");
    }
    let currencies = ledger
        .currencies()
        .iter()
        .map(|entry| CurrencyUnit {
            currency: entry.code.clone(),
            exponent: u32::from(entry.exponent),
        })
        .collect();
    Ok(Some(VpayConfig {
        base_url: base_url.to_owned(),
        credential,
        webhook_secrets,
        webhook_tolerance_secs: file
            .webhook_tolerance_secs
            .unwrap_or(webhook::DEFAULT_TOLERANCE_SECS),
        currencies,
        payment_method_types: file
            .payment_method_types
            .iter()
            .map(|t| t.trim().to_owned())
            .collect(),
        timeout: Duration::from_secs(10),
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    /// What every configuration needs besides the part a test is about: the two lists, and a database.
    const BASE: &str = "database: {url_file: /db}\n\
        currencies: [{id: 1, code: EUR, exponent: 2}, {id: 2, code: USD, exponent: 2}]\n\
        labels: [{id: 2, name: promo}, {id: 1, name: main}]\n";

    const URL: &str = "postgres://user:hunter2@db/x";

    /// The files the tests name: `*_file` secrets are read through this, never from a disk.
    fn read(path: &str) -> Result<String> {
        match path {
            "/db" => Ok(format!("{URL}\n")),
            "/direct" => Ok("postgres://user:swordfish@direct/x\n".to_owned()),
            "/pooled-again" => Ok(format!("  {URL}")),
            "/webhook" => Ok("whsec_a\n\nwhsec_b\n".to_owned()),
            _ => Err(anyhow::anyhow!("no such file")),
        }
    }

    fn parse(yaml: &str) -> Result<Settings> {
        Settings::parse(yaml, &read)
    }

    /// `BASE` with `extra` after it (a key `BASE` already holds is not repeated in `extra`).
    fn with(extra: &str) -> Result<Settings> {
        parse(&format!("{BASE}{extra}"))
    }

    fn message(result: Result<Settings>) -> String {
        format!("{:#}", result.unwrap_err())
    }

    #[test]
    fn a_configuration_with_a_database_currencies_and_labels_is_complete() {
        let settings = parse(BASE).unwrap();
        assert_eq!(settings.database_url.expose(), URL);
        assert!(settings.database_direct_url.is_none());
        assert_eq!(settings.listen.to_string(), DEFAULT_LISTEN);
        assert!(settings.vpay.is_none() && settings.auth.is_none() && settings.otel.is_none());
        assert!(
            settings.trusted_headers.is_none(),
            "the token mode is the default"
        );
        assert_eq!(settings.allowed, AllowedPolicy::default());
        assert_eq!(settings.retention_margin.days(), 90);
        assert_eq!(settings.pool, PoolSettings::default());
        assert!(!format!("{settings:?}").contains("hunter2"));
        let eur = CurrencyCode::new("EUR").unwrap();
        assert_eq!(settings.ledger.currency_number(&eur).unwrap().get(), 1);
        assert_eq!(settings.ledger.exponent(&eur), Some(2));
        // The list is the draw order; the numbers are the file's, not the positions.
        let labels: Vec<_> = settings
            .ledger
            .labels()
            .iter()
            .map(|l| (l.number.get(), l.name.as_str().to_owned()))
            .collect();
        assert_eq!(labels, [(2, "promo".to_owned()), (1, "main".to_owned())]);
        assert_eq!(settings.ledger.lot_order(), &LotOrder::default());
    }

    #[test]
    fn the_database_url_is_a_file_needed_once_and_never_shown() {
        let lists =
            "currencies: [{id: 1, code: EUR, exponent: 2}]\nlabels: [{id: 1, name: main}]\n";
        assert!(message(parse(lists)).contains("database.url_file"));
        let missing = message(parse(&BASE.replace("/db", "/nowhere")));
        assert!(missing.contains("database.url_file"), "{missing}");
        // A URL is never a value of the file: only a path to one.
        let literal = message(parse(&format!("database: {{url: {URL}}}\n{lists}")));
        assert!(!literal.contains("hunter2"), "{literal}");
    }

    #[test]
    fn the_direct_url_is_optional_a_secret_of_its_own_and_never_the_pooled_one() {
        let both = parse(&BASE.replace(
            "{url_file: /db}",
            "{url_file: /db, direct_url_file: /direct}",
        ))
        .unwrap();
        assert_eq!(
            both.database_direct_url.as_ref().unwrap().expose(),
            "postgres://user:swordfish@direct/x"
        );
        let shown = format!("{both:?}");
        assert!(
            !shown.contains("hunter2") && !shown.contains("swordfish"),
            "{shown}"
        );
        let same = message(parse(&BASE.replace(
            "{url_file: /db}",
            "{url_file: /db, direct_url_file: /pooled-again}",
        )));
        assert!(same.contains("direct_url_file"), "{same}");
        assert!(!same.contains("hunter2"), "{same}");
        let unreadable = message(parse(
            &BASE.replace("{url_file: /db}", "{url_file: /db, direct_url_file: /no}"),
        ));
        assert!(
            unreadable.contains("database.direct_url_file"),
            "{unreadable}"
        );
    }

    #[test]
    fn listen_is_an_address() {
        let on = with("listen: 0.0.0.0:8080\n").unwrap();
        assert_eq!(on.listen.to_string(), "0.0.0.0:8080");
        assert!(with("listen: nowhere\n").is_err());
    }

    #[test]
    fn the_currencies_and_labels_are_refused_for_each_fault_naming_a_number() {
        let list = |currencies: &str, labels: &str| {
            parse(&format!(
                "database: {{url_file: /db}}\ncurrencies: {currencies}\nlabels: {labels}\n"
            ))
        };
        let eur = "{id: 1, code: EUR, exponent: 2}";
        let main = "{id: 1, name: main}";
        assert!(list(&format!("[{eur}]"), &format!("[{main}]")).is_ok());
        for (currencies, labels, expect) in [
            (
                "[]".to_owned(),
                format!("[{main}]"),
                "at least one currency",
            ),
            (format!("[{eur}]"), "[]".to_owned(), "at least one label"),
            (
                format!("[{eur}, {{id: 1, code: USD, exponent: 2}}]"),
                format!("[{main}]"),
                "currency number 1 appears twice",
            ),
            (
                format!("[{eur}, {{id: 2, code: EUR, exponent: 2}}]"),
                format!("[{main}]"),
                "currency number 2",
            ),
            (
                "[{id: 1, code: EUR, exponent: 7}]".to_owned(),
                format!("[{main}]"),
                "exponent of currency number 1",
            ),
            (
                "[{id: 0, code: EUR, exponent: 2}]".to_owned(),
                format!("[{main}]"),
                "a currency id is from 1 to 32767",
            ),
            (
                "[{id: 70000, code: EUR, exponent: 2}]".to_owned(),
                format!("[{main}]"),
                "line",
            ),
            (
                "[{id: 1, code: eur, exponent: 2}]".to_owned(),
                format!("[{main}]"),
                "a currency code is capital letters",
            ),
            (
                format!("[{eur}]"),
                format!("[{main}, {{id: 1, name: promo}}]"),
                "label number 1 appears twice",
            ),
            (
                format!("[{eur}]"),
                format!("[{main}, {{id: 2, name: main}}]"),
                "label number 2",
            ),
            (
                format!("[{eur}]"),
                "[{id: 1, name: Main}]".to_owned(),
                "a label name is lowercase",
            ),
        ] {
            let text = message(list(&currencies, &labels));
            assert!(text.contains(expect), "{currencies} {labels}: {text}");
        }
    }

    #[test]
    fn the_lot_order_is_the_default_or_each_kind_once() {
        let custom = with(
            "lots:\n  - {kind: payment, within: oldest_first}\n  - {kind: adjustment, within: oldest_first}\n  \
             - {kind: promotion, within: soonest_expiry_first}\n  - {kind: allowance, within: soonest_expiry_first}\n",
        )
        .unwrap();
        let order: Vec<_> = custom
            .ledger
            .lot_order()
            .0
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(order, ["payment", "adjustment", "promotion", "allowance"]);
        assert!(
            message(with("lots:\n  - {kind: payment, within: oldest_first}\n")).contains("lots")
        );
        assert!(with("lots:\n  - {kind: coupon, within: oldest_first}\n").is_err());
    }

    #[test]
    fn the_issuer_and_the_audience_come_together_or_not_at_all() {
        let auth = with("auth: {issuer: 'https://idp.example/realms/a', audience: billing}\n")
            .unwrap()
            .auth
            .unwrap();
        assert_eq!(auth.issuer, "https://idp.example/realms/a");
        assert_eq!(auth.audience, "billing");
        assert_eq!(auth.roles_claim, "roles");
        assert!(auth.jwks_url.is_none() && auth.issuer_internal.is_none());
        assert!(with("auth: {issuer: 'https://idp.example'}\n").is_err());
        assert!(with("auth: {audience: billing}\n").is_err());
        // Empty is unset, so a deployment that renders blanks keeps every /v1 call refused.
        assert!(
            with("auth: {issuer: '', audience: ' ', jwks_url: ''}\n")
                .unwrap()
                .auth
                .is_none()
        );
        for extra in [
            "issuer_internal: 'http://idp.ns.svc:8080'",
            "jwks_url: 'https://idp.example/keys'",
            "roles_claim: roles",
            "role_map: {a: operator}",
        ] {
            let text = message(with(&format!("auth: {{{extra}}}\n")));
            assert!(text.contains("auth.issuer"), "{extra}: {text}");
        }
        let full = with(
            "auth:\n  issuer: 'https://idp.example'\n  audience: billing\n  issuer_internal: 'http://another-idp.billing.svc:8080'\n  \
             jwks_url: 'https://idp.example/keys'\n  roles_claim: realm_access.roles\n  role_map: {billing-admin: operator, meter: producer}\n",
        )
        .unwrap()
        .auth
        .unwrap();
        assert_eq!(
            full.issuer_internal.as_deref(),
            Some("http://another-idp.billing.svc:8080")
        );
        assert_eq!(full.jwks_url.as_deref(), Some("https://idp.example/keys"));
        assert_eq!(full.roles_claim, "realm_access.roles");
        assert!(with("auth: {issuer: 'https://i', audience: a, role_map: {x: owner}}\n").is_err());
    }

    #[test]
    fn the_headers_mode_names_two_headers_and_takes_no_issuer() {
        let token = with("auth: {mode: token, issuer: 'https://i', audience: a}\n").unwrap();
        assert!(token.auth.is_some() && token.trusted_headers.is_none());

        let headers = with("auth: {mode: headers}\n").unwrap();
        assert!(headers.auth.is_none());
        let names = headers.trusted_headers.unwrap();
        assert_eq!(
            (names.owner(), names.subject()),
            ("x-account-id", "x-edge-sub")
        );

        let named = with("auth: {mode: headers, owner_header: x-tenant, subject_header: x-user}\n")
            .unwrap()
            .trusted_headers
            .unwrap();
        assert_eq!((named.owner(), named.subject()), ("x-tenant", "x-user"));

        for (yaml, key) in [
            (
                "auth: {mode: headers, issuer: 'https://i', audience: a}\n",
                "auth.issuer",
            ),
            (
                "auth: {mode: headers, role_map: {a: operator}}\n",
                "auth.role_map",
            ),
            ("auth: {owner_header: x-tenant}\n", "auth.owner_header"),
            ("auth: {budget_subjects: [svc]}\n", "auth.budget_subjects"),
            (
                "auth: {mode: headers, budget_subjects: ['a b']}\n",
                "auth.budget_subjects",
            ),
            (
                "auth: {operator_subjects: [ops]}\n",
                "auth.operator_subjects",
            ),
            (
                "auth: {mode: headers, operator_subjects: ['a b']}\n",
                "auth.operator_subjects",
            ),
            (
                "auth: {mode: headers, operator_subjects: ['']}\n",
                "auth.operator_subjects",
            ),
            (
                "auth: {mode: token, subject_header: x-user}\n",
                "auth.subject_header",
            ),
            (
                "auth: {mode: headers, owner_header: x-a, subject_header: x-a}\n",
                "two names",
            ),
            (
                "auth: {mode: headers, owner_header: Authorization}\n",
                "owner header",
            ),
            (
                "auth: {mode: headers, subject_header: authorization}\n",
                "subject header",
            ),
        ] {
            let text = message(with(yaml));
            assert!(text.contains(key), "{yaml}: {text}");
        }
        assert!(message(with("auth: {mode: trust}\n")).contains("configuration file"));
        // Nobody is an operator unless the file lists the subject (ADR 0018).
        assert!(headers.operator_subjects.is_empty());
        assert!(headers.budget_subjects.is_empty());
        let setters = with("auth: {mode: headers, budget_subjects: [svc-a]}\n").unwrap();
        assert!(setters.budget_subjects.contains("svc-a"));
        assert!(setters.operator_subjects.is_empty(), "never an operator");
        let listed =
            with("auth: {mode: headers, operator_subjects: [ops-a, ops-b, ops-a]}\n").unwrap();
        assert_eq!(listed.operator_subjects.len(), 2);
        assert!(listed.operator_subjects.contains("ops-b"));
        assert!(!listed.operator_subjects.contains("ops"));
        let secret = message(with(
            "auth: {mode: headers, operator_subjects: ['s e c r e t']}\n",
        ));
        assert!(!secret.contains("s e c r e t"), "{secret}");
    }

    #[test]
    fn telemetry_is_on_with_an_endpoint_and_a_bad_setting_is_refused() {
        let on = with(
            "telemetry:\n  endpoint: 'http://localhost:4318'\n  resource_attributes: {deployment.environment.name: prod}\n",
        )
        .unwrap()
        .otel
        .unwrap();
        assert_eq!(on.resource.service_version, env!("CARGO_PKG_VERSION"));
        assert!(
            with("telemetry: {sdk_disabled: true, endpoint: 'http://localhost:4318'}\n")
                .unwrap()
                .otel
                .is_none()
        );
        let refused = message(with(
            "telemetry: {endpoint: 'http://localhost:4318', traces_sampler_arg: 3.0}\n",
        ));
        assert!(refused.contains("telemetry"), "{refused}");
        assert!(with("telemetry: {headers: x}\n").is_err());
    }

    #[test]
    fn vpay_is_configured_whole_or_not_at_all() {
        let whole = "vpay:\n  base_url: 'https://vpay.example'\n  token_file: /run/token\n  \
                     webhook_secrets_file: /webhook\n  payment_method_types: [rail_a, rail_b]\n";
        let vpay = with(whole).unwrap().vpay.unwrap();
        assert_eq!(vpay.webhook_secrets.len(), 2);
        // Every configured currency can be paid, with the exponent the file gives it.
        assert_eq!(vpay.currencies.len(), 2);
        assert_eq!(
            (
                vpay.currencies[0].currency.as_str(),
                vpay.currencies[0].exponent
            ),
            ("EUR", 2)
        );
        assert_eq!(vpay.payment_method_types, ["rail_a", "rail_b"]);
        assert_eq!(vpay.webhook_tolerance_secs, 300);
        assert!(!format!("{vpay:?}").contains("whsec_a"));
        for dropped in [
            "  token_file: /run/token\n",
            "  webhook_secrets_file: /webhook\n",
            "  payment_method_types: [rail_a, rail_b]\n",
        ] {
            let partial = whole.replace(dropped, "");
            assert!(with(&partial).is_err(), "without {dropped}");
        }
        // Keys of vpay with no base URL are refused rather than ignored.
        assert!(message(with("vpay: {token_file: /run/token}\n")).contains("vpay.base_url"));
        assert!(with("vpay: {}\n").unwrap().vpay.is_none());
        let unreadable = whole.replace("/webhook", "/nowhere");
        assert!(message(with(&unreadable)).contains("vpay.webhook_secrets_file"));
    }

    #[test]
    fn a_vpay_token_is_a_file_or_minted_from_a_client_key_never_both() {
        let common = "  base_url: 'https://vpay.example'\n  webhook_secrets_file: /webhook\n  payment_method_types: [rail_a]\n";
        let vpay = |extra: &str| with(&format!("vpay:\n{common}{extra}"));
        let minting = "  client: {id: merchant, key_file: /run/key.pem}\n";
        let Credential::ClientCredentials(c) = vpay(minting).unwrap().vpay.unwrap().credential
        else {
            panic!("a client key mints");
        };
        assert_eq!(c.client_id, "merchant");
        assert_eq!(c.audience, adam_treasury_vpay::DEFAULT_AUDIENCE);
        assert_eq!(c.refresh_skew, adam_treasury_vpay::DEFAULT_REFRESH_SKEW);
        assert_eq!(c.retries, adam_treasury_vpay::DEFAULT_RETRIES);
        assert!(c.scope.is_none() && c.key_id.is_none() && c.token_url.is_none());

        let named = vpay(
            "  client: {id: merchant, key_file: /run/key.pem, key_id: k1, token_url: 'https://auth.example/token', \
             assertion_audience: 'https://vpay.example/v1/oauth'}\n  token: {audience: 'vpay:v1', scope: 'payments:write payments:read', \
             refresh_skew_secs: 90, retries: 4, retry_backoff_ms: 50}\n",
        )
        .unwrap();
        let Credential::ClientCredentials(c) = named.vpay.unwrap().credential else {
            panic!("a client key mints");
        };
        assert_eq!(c.key_id.as_deref(), Some("k1"));
        assert_eq!(c.token_url.as_deref(), Some("https://auth.example/token"));
        assert_eq!(
            c.assertion_audience.as_deref(),
            Some("https://vpay.example/v1/oauth")
        );
        assert_eq!(c.scope.as_deref(), Some("payments:write payments:read"));
        assert_eq!(c.refresh_skew, Duration::from_secs(90));
        assert_eq!((c.retries, c.retry_backoff), (4, Duration::from_millis(50)));

        // Tunables with no minted token to tune are refused; so are both ways, neither, and half a client.
        assert!(
            message(vpay("  token_file: /run/token\n  token: {retries: 3}\n"))
                .contains("vpay.token")
        );
        assert!(vpay("  token_file: /run/token\n  client: {id: m, key_file: /k}\n").is_err());
        assert!(vpay("").is_err());
        assert!(vpay("  client: {id: merchant}\n").is_err());
        assert!(vpay("  client: {key_file: /k}\n").is_err());
    }

    fn policy(
        debt_limit: RefuseWhen,
        balance: RefuseWhen,
        member_cap: RefuseWhen,
    ) -> AllowedPolicy {
        AllowedPolicy {
            debt_limit,
            balance,
            member_cap,
            budget_cap: RefuseWhen::AtOrAbove,
        }
    }

    #[test]
    fn the_file_sets_each_comparison_and_leaves_the_rest_at_or_above() {
        use RefuseWhen::{Above, AtOrAbove, Never};
        for (extra, expected) in [
            ("allowed: {}\n", AllowedPolicy::default()),
            ("vpay: {token: {}}\n", AllowedPolicy::default()),
            ("", AllowedPolicy::default()),
            (
                "allowed:\n  debt_limit: above\n",
                policy(Above, AtOrAbove, AtOrAbove),
            ),
            (
                "allowed:\n  balance: never\n  member_cap: above\n",
                policy(AtOrAbove, Never, Above),
            ),
            (
                "allowed: {debt_limit: never, balance: never, member_cap: never}\n",
                policy(Never, Never, Never),
            ),
            (
                "allowed: {budget_cap: above}\n",
                AllowedPolicy {
                    budget_cap: Above,
                    ..AllowedPolicy::default()
                },
            ),
        ] {
            assert_eq!(with(extra).unwrap().allowed, expected, "{extra:?}");
        }
    }

    #[test]
    fn the_retention_margin_and_timeout_default_and_take_their_ranges() {
        for (extra, days) in [
            ("", 90),
            ("retention: {}\n", 90),
            ("retention: {margin: 1d}\n", 1),
            ("retention: {margin: 3650d}\n", 3650),
        ] {
            assert_eq!(
                with(extra).unwrap().retention_margin.days(),
                days,
                "{extra:?}"
            );
        }
        for (extra, secs) in [
            ("", 300),
            ("retention: {timeout: 1s}\n", 1),
            ("retention: {timeout: 5m}\n", 300),
            ("retention: {timeout: 60m}\n", 3600),
        ] {
            assert_eq!(
                with(extra).unwrap().retention_timeout.as_secs(),
                secs,
                "{extra:?}"
            );
        }
        for bad in [
            "retention: {timeout: 0s}\n",
            "retention: {timeout: 61m}\n",
            "retention: {timeout: 05m}\n",
            "retention: {timeout: 5}\n",
            "retention: {margin: 0d}\n",
            "retention: {margin: 3651d}\n",
            "retention: {margin: 010d}\n",
            "retention: {margin: 90}\n",
            "retention: {margin: 90D}\n",
            "retention: {margin: [90d]}\n",
            "retention: {every: 1h}\n",
            "retention: 90d\n",
        ] {
            let text = message(with(bad));
            assert!(text.contains("configuration file"), "{bad:?}: {text}");
        }
    }

    #[test]
    fn the_reconciler_and_the_unrecorded_policy_default_as_documented_and_take_their_ranges() {
        let none = with("").unwrap();
        assert_eq!(none.unrecorded_top_ups, UnrecordedTopUps::Refuse);
        assert_eq!(none.reconcile, ReconcileSettings::default());
        assert_eq!(none.reconcile_every, Duration::from_secs(60));
        let set = with(
            "payments: {unrecorded: credit}\nreconcile:\n  pending_after: 2m\n  read_again_after: 1h\n  \
             stop_after: 90d\n  last_read_for: 2h\n  every: 1s\n  batch: 1000\n",
        )
        .unwrap();
        assert_eq!(set.unrecorded_top_ups, UnrecordedTopUps::Credit);
        assert_eq!(set.reconcile.pending_after, Duration::from_secs(120));
        assert_eq!(set.reconcile.stop_after, Duration::from_secs(90 * 86_400));
        assert_eq!(set.reconcile.batch, 1000);
        assert_eq!(set.reconcile_every, Duration::from_secs(1));
        assert!(with("reconcile: {read_again_after: 1d}\n").is_ok());
        for bad in [
            "payments: {unrecorded: hunter2}\n",
            "payments: {unrecorded: Credit}\n",
            "reconcile: {pending_after: 0s}\n",
            "reconcile: {pending_after: 8d}\n",
            "reconcile: {read_again_after: 2d}\n",
            "reconcile: {stop_after: 1h, pending_after: 1h}\n",
            "reconcile: {last_read_for: 10m}\n",
            "reconcile: {every: 0s}\n",
            "reconcile: {batch: 0}\n",
            "reconcile: {batch: 1001}\n",
            "reconcile: {interval: 1m}\n",
        ] {
            let text = message(with(bad));
            assert!(text.contains("configuration file"), "{bad:?}: {text}");
            assert!(!text.contains("hunter2"), "{text}");
        }
    }

    #[test]
    fn the_price_book_file_is_optional_needs_its_file_and_reads_every_30s_by_default() {
        assert_eq!(with("").unwrap().price_book, None, "absent: the API alone");
        assert_eq!(with("price_book: null\n").unwrap().price_book, None);
        let default = with("price_book: {file: /etc/adam-treasury/price-book/list.yaml}\n")
            .unwrap()
            .price_book
            .unwrap();
        assert_eq!(
            default.file,
            PathBuf::from("/etc/adam-treasury/price-book/list.yaml")
        );
        assert_eq!(default.every, DEFAULT_PRICE_BOOK_EVERY);
        assert_eq!(default.every, Duration::from_secs(30));
        for (every, secs) in [
            ("5s", 5),
            ("90s", 90),
            ("2m", 120),
            ("1h", 3600),
            ("60m", 3600),
        ] {
            let set = with(&format!("price_book: {{file: /p.yaml, every: {every}}}\n"))
                .unwrap()
                .price_book
                .unwrap();
            assert_eq!(set.every, Duration::from_secs(secs), "{every}");
        }
        for (bad, key) in [
            ("price_book: {}\n", "price_book.file"),
            ("price_book: {every: 30s}\n", "price_book.file"),
            ("price_book: {file: \"  \"}\n", "price_book.file"),
            (
                "price_book: {file: /p.yaml, every: 4s}\n",
                "price_book.every",
            ),
            (
                "price_book: {file: /p.yaml, every: 61m}\n",
                "price_book.every",
            ),
            (
                "price_book: {file: /p.yaml, every: 2h}\n",
                "price_book.every",
            ),
            (
                "price_book: {file: /p.yaml, every: 030s}\n",
                "price_book.every",
            ),
            (
                "price_book: {file: /p.yaml, every: 30}\n",
                "price_book.every",
            ),
            (
                "price_book: {file: /p.yaml, every: hunter2}\n",
                "price_book.every",
            ),
        ] {
            let text = message(with(bad));
            assert!(text.contains(key), "{bad:?}: {text}");
            assert!(
                !text.contains("hunter2") && !text.contains("/p.yaml"),
                "{text}"
            );
        }
        for bad in [
            "price_book: {file: /p.yaml, interval: 30s}\n",
            "price_book: {path: /p.yaml}\n",
            "price_book: /p.yaml\n",
        ] {
            let text = message(with(bad));
            assert!(text.contains("configuration file"), "{bad:?}: {text}");
        }
    }

    #[test]
    fn the_pool_defaults_to_what_the_service_always_did_and_the_file_sets_each_knob() {
        let db = |extra: &str| {
            parse(&format!(
                "database: {{url_file: /db, {extra}}}\ncurrencies: [{{id: 1, code: EUR, exponent: 2}}]\nlabels: [{{id: 1, name: main}}]\n"
            ))
        };
        assert_eq!(db("").unwrap().pool, PoolSettings::default());
        let all = db(
            "pool: {maxConnections: 40, minConnections: 4, acquireTimeoutMs: 2500, idleTimeoutMs: 0, maxLifetimeMs: 60000}, statementTimeoutMs: 15000",
        )
        .unwrap()
        .pool;
        assert_eq!((all.max_connections, all.min_connections), (40, 4));
        assert_eq!(all.acquire_timeout, Duration::from_millis(2500));
        assert_eq!(all.idle_timeout, None, "0 is never");
        assert_eq!(all.max_lifetime, Some(Duration::from_secs(60)));
        assert_eq!(all.statement_timeout, Some(Duration::from_secs(15)));
        for (extra, key) in [
            ("pool: {maxConnections: 0}", "database.pool.maxConnections"),
            (
                "pool: {maxConnections: 1001}",
                "database.pool.maxConnections",
            ),
            (
                "pool: {maxConnections: 3, minConnections: 4}",
                "database.pool.minConnections",
            ),
            (
                "pool: {acquireTimeoutMs: 0}",
                "database.pool.acquireTimeoutMs",
            ),
            (
                "pool: {idleTimeoutMs: 604800001}",
                "database.pool.idleTimeoutMs",
            ),
            (
                "statementTimeoutMs: 86400001",
                "database.statementTimeoutMs",
            ),
        ] {
            let text = message(db(extra));
            assert!(text.contains(key), "{extra}: {text}");
        }
        for bad in [
            "url: x",
            "pool: {max_connections: 4}",
            "pool: {maxConnections: -1}",
            "statement_timeout_ms: 5",
            "pool: [x]",
        ] {
            assert!(db(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_catalogue_defaults_to_the_listen_address_and_the_file_may_set_it() {
        let default = |listen: &str| {
            let settings = parse(&format!("{BASE}listen: \"{listen}\"\n")).unwrap();
            settings.catalog.url().to_owned()
        };
        assert_eq!(
            default("127.0.0.1:9000"),
            "http://127.0.0.1:9000/.well-known/api-catalog"
        );
        assert_eq!(
            default("0.0.0.0:8080"),
            "http://localhost:8080/.well-known/api-catalog"
        );
        assert_eq!(
            default("[::]:8080"),
            "http://localhost:8080/.well-known/api-catalog"
        );
        assert_eq!(
            default("[::1]:8080"),
            "http://[::1]:8080/.well-known/api-catalog"
        );
        let document = |settings: &Settings| -> serde_json::Value {
            serde_json::from_slice(settings.catalog.body()).unwrap()
        };
        let settings = parse(BASE).unwrap();
        let linkset = document(&settings);
        assert_eq!(linkset["linkset"][1]["anchor"], "http://127.0.0.1:8080/v1");
        assert_eq!(
            linkset["linkset"][1]["status"][0]["href"],
            "http://127.0.0.1:8080/readyz"
        );
        let set = "catalog:\n  baseUrl: https://billing.example.test\n  apis:\n    - anchor: /v1\n      \
            title: Billing\n      serviceDoc: [{href: /docs}]\n      status: [{href: /readyz}]\n";
        let settings = parse(&format!("{BASE}{set}")).unwrap();
        assert_eq!(
            settings.catalog.url(),
            "https://billing.example.test/.well-known/api-catalog"
        );
    }

    #[test]
    fn a_bad_catalogue_stops_the_service_naming_the_key_and_never_the_value() {
        let text = message(parse(&format!(
            "{BASE}catalog:\n  baseUrl: https://b.example.test\n  apis:\n    - anchor: /v1\n      \
             title: Billing\n      serviceDoc: [{{href: /docs}}]\n      status: [{{href: /admin/zzz}}]\n"
        )));
        assert!(
            text.contains("catalog.apis[0].status[0].href: names an internal path"),
            "{text}"
        );
        assert!(!text.contains("zzz"), "{text}");
        let text = message(parse(&format!(
            "{BASE}catalog:\n  baseUrl: https://b.example.test\n  apiz: []\n"
        )));
        assert!(text.contains("configuration file"), "{text}");
    }

    #[test]
    fn the_file_refuses_what_it_does_not_know_without_quoting_it() {
        for yaml in [
            "allowed:\n  debt_limit: below\n",
            "allowed:\n  debt_limt: above\n",
            "allowed:\n  debt_limit: above\n  debt_limit: never\n",
            "database_url: postgres://user:hunter2@db/x\n",
            "TREASURY_DATABASE_URL: x\n",
            "vpay:\n  token:\n    retrys: 3\n",
            "allowed: {debt_limit: above",
        ] {
            let text = message(parse(&format!("{BASE}{yaml}")));
            assert!(text.contains("configuration file"), "{text}");
            for quoted in ["hunter2", "below", "debt_limt"] {
                assert!(
                    !yaml.contains(quoted) || !text.contains(quoted),
                    "{yaml:?} quoted in {text}"
                );
            }
        }
        assert!(message(parse("")).contains("empty"));
        assert!(message(parse("  \n")).contains("empty"));
        assert!(message(parse("allowed:\n  balance: none\n")).contains("line 2"));
    }

    #[test]
    fn the_file_is_read_when_named_and_refused_when_it_cannot_be() {
        let dir = std::env::temp_dir().join(format!("ob-config-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("db-url");
        std::fs::write(&db, format!("{URL}\n")).unwrap();
        let file = dir.join("config.yaml");
        std::fs::write(
            &file,
            format!(
                "database: {{url_file: '{}'}}\ncurrencies: [{{id: 1, code: EUR, exponent: 2}}]\n\
                 labels: [{{id: 1, name: main}}]\nallowed:\n  debt_limit: above\n",
                db.display()
            ),
        )
        .unwrap();
        let loaded = Settings::load(file.to_str().unwrap()).unwrap();
        assert_eq!(loaded.database_url.expose(), URL);
        assert_eq!(loaded.allowed.debt_limit, RefuseWhen::Above);
        let missing = format!("{:#}", Settings::load("/nowhere/config.yaml").unwrap_err());
        assert!(missing.contains("configuration file"), "{missing}");
        let big = dir.join("big.yaml");
        let padding = "#".repeat(usize::try_from(MAX_CONFIG_BYTES).unwrap());
        std::fs::write(&big, format!("allowed: {{}}\n{padding}\n")).unwrap();
        assert!(Settings::load(big.to_str().unwrap()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
