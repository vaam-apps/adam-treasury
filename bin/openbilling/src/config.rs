//! The service's configuration, read from the environment through a lookup function (so it can be tested
//! without `std::env::set_var`, which is `unsafe` in edition 2024 and this workspace forbids `unsafe_code`), and
//! from one optional YAML file that `OPENBILLING_CONFIG` names.
//!
//! **Where a setting lives.** The file holds the deployer's policy; the environment holds the secrets and the
//! endpoints (the database, the address, the token issuer, the payment provider). No setting is read from both, so
//! neither overrides the other: a key the file does not know, such as a database URL, is refused, and the policy has
//! no variable. With no file, the policy is its default.
//!
//! The database URLs can carry a password: each is read from its variable or from the file its `_FILE` variable names,
//! and no message, `Debug` or error ever holds one. `OPENBILLING_DATABASE_URL` is the pooled URL (requests and short
//! transactions; it may be a PgBouncer or CNPG pooler in transaction mode). `OPENBILLING_DATABASE_DIRECT_URL` is the
//! database itself, for what a transaction-mode pooler cannot carry (migrations, the retention job's session advisory
//! lock, `LISTEN`); left out, the first serves both. The pool's tunables are the file's `database` (ADR 0010).
//!
//! The file, all of it optional (the owner's decision of 2026-11-27: the service reports, and the deployer decides
//! how `getAllowed` judges):
//!
//! ```yaml
//! allowed:
//!   debt_limit: at_or_above   # refuse when debt >= limit; or above (debt > limit); or never (report only)
//!   balance: at_or_above      # refuse when debt >= the drawable credit (net <= 0); or above (net < 0); or never
//!   member_cap: at_or_above   # refuse when the member's usage this month >= cap; or above; or never
//! retention:
//!   margin: 90d               # drop a day's usage partition this long after the intake window; 1d to 3650d
//!   timeout: 5m               # the longest a run waits for a lock (a detach waits for every transaction on the table); 1s to 1h
//! payments:
//!   unrecorded: refuse        # a succeeded payment no top-up was recorded for: refuse (the default) or credit it as before
//! database:                 # the pool (ADR 0010); the URLs are environment variables, never here
//!   pool:
//!     maxConnections: 10      # the pool's upper bound; 1 to 1000
//!     minConnections: 0       # connections kept open when idle; 0 to maxConnections
//!     acquireTimeoutMs: 5000  # how long a request waits for a connection; 1 to 3600000
//!     idleTimeoutMs: 600000   # an idle connection above minConnections is closed after this; 0 is never, else up to 604800000
//!     maxLifetimeMs: 1800000  # a connection is replaced after this; 0 is never, else up to 604800000
//!   statementTimeoutMs: 0     # each statement of the ledger, as SET LOCAL in its transaction; 0 is none, else up to 86400000
//! reconcile:                  # reading back the pending top-ups whose webhook did not come (only with a payment provider)
//!   pending_after: 15m        # a top-up is not read before it is this old; 1s to 7d
//!   read_again_after: 15m     # read again after this long while still pending; 1s to 1d
//!   stop_after: 7d            # at this age a top-up is read back one last time; only one still pending then becomes `expired` (a webhook or reconcilePayment still settles it); 1m to 90d, above pending_after
//!   last_read_for: 1d         # after stop_after, how long a failing last read is retried; 1m to 30d, at least read_again_after
//!   every: 1m                 # how often a pass runs; 1s to 1h
//!   batch: 100                # the most top-ups a pass reads; 1 to 1000
//! vpay:
//!   token:                    # only with a client key to mint the vpay token with (OPENBILLING_VPAY_CLIENT_*)
//!     audience: vpay:v1       # the audience of the token asked for
//!     scope: payments:write   # the scope asked for; left out, vpay grants the client's registered scopes
//!     refresh_skew_secs: 30   # how long before expiry a token is replaced (at most half its life; at most 600)
//!     retries: 2              # retries of a transient failure of vpay's token endpoint (at most 10)
//!     retry_backoff_ms: 200   # the pause before the first retry, doubling (at most 5000)
//! ```
//!
//! The vpay token's identity and endpoints (the client id, its key file and `kid`, the token URL, the assertion's
//! audience) are environment variables: they name a credential or a place. Its tunables are the file's.
//!
//!
//! The retention job (ADR 0001, point 10, amended 2026-11-28) runs hourly with the partition job, so it has no
//! interval of its own.

use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use openbilling_core::{
    AllowedPolicy, CurrencyCode, ReconcileSettings, RefuseWhen, RetentionMargin, UnrecordedTopUps,
};
use openbilling_jwt::{JwtConfig, RoleMap};
use openbilling_pg::PoolSettings;
use openbilling_vpay::{
    ClientCredentials, Credential, CurrencyUnit, KeySource, VpayConfig, WebhookSecret, webhook,
};

/// The default address: this machine only. With an issuer configured, set `OPENBILLING_LISTEN` to serve beyond it.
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
    /// The pool and the statement timeout: the configuration file's `database`, or the defaults.
    pub pool: PoolSettings,
    pub listen: SocketAddr,
    pub vpay: Option<VpayConfig>,
    /// The issuer whose tokens the API accepts; `None`: every `/v1` call is refused (`RefuseAll`).
    pub auth: Option<JwtConfig>,
    /// How `getAllowed` compares its numbers: the configuration file's `allowed`, or the default.
    pub allowed: AllowedPolicy,
    /// How long after the window a day's usage partition is dropped: the configuration file's `retention.margin`, or
    /// 90 days.
    pub retention_margin: RetentionMargin,
    /// The longest a retention run waits for a lock or runs a statement: `retention.timeout`, or 5 minutes.
    pub retention_timeout: Duration,
    /// What to do with a succeeded payment no top-up was recorded for: `payments.unrecorded`, or refuse.
    pub unrecorded_top_ups: UnrecordedTopUps,
    /// Which pending top-ups the reconciler reads and how many: `reconcile`, or the documented defaults.
    pub reconcile: ReconcileSettings,
    /// How often a reconciliation pass runs: `reconcile.every`, or a minute.
    pub reconcile_every: Duration,
    /// OpenTelemetry, from the standard `OTEL_*` variables; `None` unless an endpoint is set.
    pub otel: Option<openbilling_telemetry::Settings>,
}

/// The largest configuration file read: it holds a few lines of policy.
pub const MAX_CONFIG_BYTES: u64 = 64 * 1024;

/// The configuration file. Every level refuses a key it does not know.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    allowed: AllowedFile,
    #[serde(default)]
    database: DatabaseFile,
    #[serde(default)]
    retention: RetentionFile,
    #[serde(default)]
    vpay: VpayFile,
    #[serde(default)]
    payments: PaymentsFile,
    #[serde(default)]
    reconcile: ReconcileFile,
}

/// `database:`, the pool (ADR 0010). Every key optional; the defaults are what the service did before they existed.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct DatabaseFile {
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
        _ => bail!("OPENBILLING_CONFIG: {key} is 0 (never) or from 1 to {max} milliseconds"),
    }
}

impl DatabaseFile {
    /// The pool's settings, each inside its range. The messages name the key and the range, never the value.
    fn resolve(&self) -> Result<PoolSettings> {
        let mut settings = PoolSettings::default();
        if let Some(max) = self.pool.max_connections {
            if !(1..=MAX_POOL_CONNECTIONS).contains(&max) {
                bail!(
                    "OPENBILLING_CONFIG: database.pool.maxConnections is from 1 to {MAX_POOL_CONNECTIONS}"
                );
            }
            settings.max_connections = max;
        }
        if let Some(min) = self.pool.min_connections {
            settings.min_connections = min;
        }
        if settings.min_connections > settings.max_connections {
            bail!(
                "OPENBILLING_CONFIG: database.pool.minConnections is from 0 to database.pool.maxConnections"
            );
        }
        if let Some(ms) = self.pool.acquire_timeout_ms {
            if !(1..=MAX_ACQUIRE_TIMEOUT_MS).contains(&ms) {
                bail!(
                    "OPENBILLING_CONFIG: database.pool.acquireTimeoutMs is from 1 to {MAX_ACQUIRE_TIMEOUT_MS}"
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
                    format!("OPENBILLING_CONFIG: reconcile.{key} is a span from {range} written like 15m, 2h or 7d")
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
                bail!("OPENBILLING_CONFIG: reconcile.batch is a number from 1 to 1000");
            }
            settings.batch = batch;
        }
        if settings.stop_after <= settings.pending_after {
            bail!(
                "OPENBILLING_CONFIG: reconcile.stop_after must be longer than reconcile.pending_after"
            );
        }
        if settings.last_read_for < settings.read_again_after {
            bail!(
                "OPENBILLING_CONFIG: reconcile.last_read_for must be at least reconcile.read_again_after, \
                 or a failed last read would never be tried again before the top-up is expired"
            );
        }
        Ok((settings, every))
    }
}

/// `vpay:`, the adapter's tunables.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct VpayFile {
    #[serde(default)]
    token: TokenFile,
}

/// `vpay.token:`, how the minted token is asked for and kept fresh. Every key is optional: the adapter's default
/// (`openbilling_vpay::ClientCredentials::new`) stands for each one left out.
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

/// What the configuration file holds; the defaults when it names none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSettings {
    pub allowed: AllowedPolicy,
    pub pool: PoolSettings,
    pub token: TokenFile,
    pub retention_margin: RetentionMargin,
    pub retention_timeout: Duration,
    pub unrecorded_top_ups: UnrecordedTopUps,
    pub reconcile: ReconcileSettings,
    pub reconcile_every: Duration,
}

/// The longest a retention run waits for a lock or runs a statement, when the file says nothing: 5 minutes.
pub const DEFAULT_RETENTION_TIMEOUT: Duration = Duration::from_secs(300);

impl Default for FileSettings {
    fn default() -> Self {
        Self {
            allowed: AllowedPolicy::default(),
            pool: PoolSettings::default(),
            token: TokenFile::default(),
            retention_margin: RetentionMargin::default(),
            retention_timeout: DEFAULT_RETENTION_TIMEOUT,
            unrecorded_top_ups: UnrecordedTopUps::default(),
            reconcile: ReconcileSettings::default(),
            reconcile_every: DEFAULT_RECONCILE_EVERY,
        }
    }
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

/// What the file says, refused whole when anything in it is not the configuration. The message names the line and
/// column and the keys there are, never a value from the file (agent guide, rule 9).
pub fn parse_config(yaml: &str) -> Result<FileSettings> {
    if yaml.trim().is_empty() {
        bail!(
            "OPENBILLING_CONFIG names an empty file; write `allowed: {{}}` for the defaults, or unset it"
        );
    }
    let file: File = serde_saphyr::from_str(yaml).map_err(|error| {
        let at = error.location().map_or_else(String::new, |at| {
            format!(" at line {}, column {}", at.line(), at.column())
        });
        anyhow::anyhow!(
            "OPENBILLING_CONFIG is not a valid configuration{at}: it holds `allowed` (debt_limit, balance and \
             member_cap, each at_or_above, above or never), `database` (pool: maxConnections, minConnections, \
             acquireTimeoutMs, idleTimeoutMs and maxLifetimeMs, whole milliseconds; and statementTimeoutMs), \
             `retention` (margin, a number of days written like \
             90d, and timeout, like 300s or 5m) and `vpay.token` (audience, scope, refresh_skew_secs, retries \
             and retry_backoff_ms), `payments` (unrecorded, refuse or credit) and `reconcile` (pending_after, \
             read_again_after, stop_after and every, spans written like 15m, 2h or 7d, and batch)"
        )
    })?;
    let (reconcile, reconcile_every) = file.reconcile.resolve()?;
    let pool = file.database.resolve()?;
    let retention_margin = match file.retention.margin {
        None => RetentionMargin::default(),
        Some(text) => parse_margin(&text).context(
            "OPENBILLING_CONFIG: retention.margin is a number of days from 1 to 3650 written like 90d",
        )?,
    };
    let retention_timeout = match file.retention.timeout {
        None => DEFAULT_RETENTION_TIMEOUT,
        Some(text) => parse_timeout(&text).context(
            "OPENBILLING_CONFIG: retention.timeout is from 1s to 1h written like 300s or 5m",
        )?,
    };
    Ok(FileSettings {
        allowed: AllowedPolicy {
            debt_limit: file.allowed.debt_limit.into(),
            balance: file.allowed.balance.into(),
            member_cap: file.allowed.member_cap.into(),
        },
        pool,
        token: file.vpay.token,
        retention_margin,
        retention_timeout,
        unrecorded_top_ups: file.payments.unrecorded.into(),
        reconcile,
        reconcile_every,
    })
}

/// What the file `OPENBILLING_CONFIG` names holds, or the defaults when it names none.
fn file_settings(get: &impl Fn(&str) -> Option<String>) -> Result<FileSettings> {
    let Some(path) = get("OPENBILLING_CONFIG") else {
        return Ok(FileSettings::default());
    };
    let path = path.trim();
    let size = std::fs::metadata(path)
        .context("OPENBILLING_CONFIG could not be read")?
        .len();
    if size > MAX_CONFIG_BYTES {
        bail!("OPENBILLING_CONFIG names a file larger than {MAX_CONFIG_BYTES} bytes");
    }
    parse_config(&read_file(path, "OPENBILLING_CONFIG")?)
}

fn read_file(path: &str, what: &str) -> Result<String> {
    // The error names the variable, never the file's contents.
    std::fs::read_to_string(path).with_context(|| format!("{what} could not be read"))
}

/// A URL from `name` or from the file `name_FILE` names, never both; `None` when neither is set.
fn url_from(get: &impl Fn(&str) -> Option<String>, name: &str) -> Result<Option<String>> {
    let file_name = format!("{name}_FILE");
    match (get(name), get(&file_name)) {
        (Some(url), None) => Ok(Some(url)),
        (None, Some(path)) => Ok(Some(read_file(&path, &file_name)?.trim().to_owned())),
        (Some(_), Some(_)) => bail!("set {name} or {file_name}, not both"),
        (None, None) => Ok(None),
    }
}

impl Settings {
    /// The settings `lookup` gives, `lookup(name)` answering an environment variable.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let get = |name: &str| lookup(name).filter(|v| !v.trim().is_empty());
        let database_url = DatabaseUrl(
            url_from(&get, "OPENBILLING_DATABASE_URL")?
                .context("set OPENBILLING_DATABASE_URL or OPENBILLING_DATABASE_URL_FILE")?,
        );
        let database_direct_url =
            url_from(&get, "OPENBILLING_DATABASE_DIRECT_URL")?.map(DatabaseUrl);
        if database_direct_url
            .as_ref()
            .is_some_and(|direct| direct.expose() == database_url.expose())
        {
            bail!(
                "OPENBILLING_DATABASE_DIRECT_URL is the same as OPENBILLING_DATABASE_URL: leave it out when there is no pooler"
            );
        }
        let listen = get("OPENBILLING_LISTEN")
            .unwrap_or_else(|| DEFAULT_LISTEN.to_owned())
            .parse()
            .context("OPENBILLING_LISTEN is not an address such as 127.0.0.1:8080")?;
        let file = file_settings(&get)?;
        let vpay = match get("OPENBILLING_VPAY_BASE_URL") {
            None => None,
            Some(base_url) => Some(vpay(base_url, &file.token, &get)?),
        };
        if vpay.is_none() && !file.token.is_empty() {
            bail!("OPENBILLING_CONFIG: vpay.token needs OPENBILLING_VPAY_BASE_URL");
        }
        // The error names the variable and never its value; a headers file is read here and nowhere else.
        let otel = openbilling_telemetry::Settings::from_lookup(
            &lookup,
            env!("CARGO_PKG_VERSION"),
            |path| std::fs::read_to_string(path).ok(),
        )
        .context("the OpenTelemetry configuration")?;
        Ok(Self {
            database_url,
            database_direct_url,
            pool: file.pool,
            listen,
            vpay,
            auth: auth(&get)?,
            allowed: file.allowed,
            retention_margin: file.retention_margin,
            retention_timeout: file.retention_timeout,
            unrecorded_top_ups: file.unrecorded_top_ups,
            reconcile: file.reconcile,
            reconcile_every: file.reconcile_every,
            otel,
        })
    }
}

/// The token verifier's settings: an issuer and an audience together, or neither.
fn auth(get: &impl Fn(&str) -> Option<String>) -> Result<Option<JwtConfig>> {
    let (issuer, audience) = match (
        get("OPENBILLING_AUTH_ISSUER"),
        get("OPENBILLING_AUTH_AUDIENCE"),
    ) {
        (Some(issuer), Some(audience)) => (issuer, audience),
        (None, None) => {
            for name in [
                "OPENBILLING_AUTH_ISSUER_INTERNAL",
                "OPENBILLING_AUTH_JWKS_URL",
                "OPENBILLING_AUTH_ROLES_CLAIM",
                "OPENBILLING_AUTH_ROLE_MAP",
            ] {
                if get(name).is_some() {
                    bail!("{name} needs OPENBILLING_AUTH_ISSUER and OPENBILLING_AUTH_AUDIENCE");
                }
            }
            return Ok(None);
        }
        _ => {
            bail!("set OPENBILLING_AUTH_ISSUER and OPENBILLING_AUTH_AUDIENCE together, or neither")
        }
    };
    let mut config = JwtConfig::new(issuer.trim(), audience.trim());
    config.jwks_url = get("OPENBILLING_AUTH_JWKS_URL").map(|url| url.trim().to_owned());
    config.issuer_internal =
        get("OPENBILLING_AUTH_ISSUER_INTERNAL").map(|url| url.trim().to_owned());
    if let Some(claim) = get("OPENBILLING_AUTH_ROLES_CLAIM") {
        claim.trim().clone_into(&mut config.roles_claim);
    }
    if let Some(map) = get("OPENBILLING_AUTH_ROLE_MAP") {
        config.roles = RoleMap::parse(&map).context(
            "OPENBILLING_AUTH_ROLE_MAP is not a list of value=operator or value=producer",
        )?;
    }
    Ok(Some(config))
}

/// How the adapter gets its bearer token: a file somebody else keeps fresh, or a client key it mints one with.
/// The client's identity and endpoints are the environment's; how the token is asked for and kept fresh is the
/// configuration file's (`tuning`), and it applies to a minted token only.
fn vpay_credential(
    get: &impl Fn(&str) -> Option<String>,
    tuning: &TokenFile,
) -> Result<Credential> {
    const MINTING: [&str; 5] = [
        "OPENBILLING_VPAY_CLIENT_ID",
        "OPENBILLING_VPAY_CLIENT_KEY_FILE",
        "OPENBILLING_VPAY_CLIENT_KEY_ID",
        "OPENBILLING_VPAY_TOKEN_URL",
        "OPENBILLING_VPAY_ASSERTION_AUDIENCE",
    ];
    let token_file = get("OPENBILLING_VPAY_TOKEN_FILE");
    let minting = MINTING.iter().any(|name| get(name).is_some());
    match (token_file, minting) {
        (Some(_), true) => bail!(
            "OPENBILLING_VPAY_TOKEN_FILE and the OPENBILLING_VPAY_CLIENT_* settings are two ways to get a token: set one"
        ),
        (Some(_), false) if !tuning.is_empty() => bail!(
            "OPENBILLING_CONFIG: vpay.token tunes a minted token, and OPENBILLING_VPAY_TOKEN_FILE names one minted elsewhere"
        ),
        (Some(path), false) => Ok(Credential::TokenFile(PathBuf::from(path))),
        (None, false) => bail!(
            "OPENBILLING_VPAY_TOKEN_FILE, or OPENBILLING_VPAY_CLIENT_ID and OPENBILLING_VPAY_CLIENT_KEY_FILE, is needed with OPENBILLING_VPAY_BASE_URL"
        ),
        (None, true) => {
            let client_id = get("OPENBILLING_VPAY_CLIENT_ID")
                .context("OPENBILLING_VPAY_CLIENT_ID is needed to mint a vpay token")?;
            let key = get("OPENBILLING_VPAY_CLIENT_KEY_FILE")
                .context("OPENBILLING_VPAY_CLIENT_KEY_FILE is needed to mint a vpay token")?;
            let mut settings =
                ClientCredentials::new(client_id, KeySource::File(PathBuf::from(key)));
            settings.key_id = get("OPENBILLING_VPAY_CLIENT_KEY_ID");
            settings.token_url = get("OPENBILLING_VPAY_TOKEN_URL");
            settings.assertion_audience = get("OPENBILLING_VPAY_ASSERTION_AUDIENCE");
            tuning.apply(&mut settings);
            Ok(Credential::ClientCredentials(settings))
        }
    }
}

fn vpay(
    base_url: String,
    tuning: &TokenFile,
    get: &impl Fn(&str) -> Option<String>,
) -> Result<VpayConfig> {
    let credential = vpay_credential(get, tuning)?;
    let secrets_file = get("OPENBILLING_VPAY_WEBHOOK_SECRETS_FILE").context(
        "OPENBILLING_VPAY_WEBHOOK_SECRETS_FILE is needed with OPENBILLING_VPAY_BASE_URL",
    )?;
    let webhook_secrets: Vec<WebhookSecret> =
        read_file(&secrets_file, "OPENBILLING_VPAY_WEBHOOK_SECRETS_FILE")?
            .lines()
            .filter_map(|line| WebhookSecret::new(line.trim()))
            .collect();
    let currencies = get("OPENBILLING_VPAY_CURRENCIES")
        .context("OPENBILLING_VPAY_CURRENCIES is needed with OPENBILLING_VPAY_BASE_URL")?
        .split(',')
        .map(|entry| {
            let (code, exponent) = entry
                .trim()
                .split_once(':')
                .context("OPENBILLING_VPAY_CURRENCIES entries are CODE:EXPONENT")?;
            Ok(CurrencyUnit {
                currency: CurrencyCode::new(code)
                    .context("OPENBILLING_VPAY_CURRENCIES names a code that is not a currency")?,
                exponent: exponent
                    .parse()
                    .context("OPENBILLING_VPAY_CURRENCIES has an exponent that is not a number")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let payment_method_types = get("OPENBILLING_VPAY_PAYMENT_METHOD_TYPES")
        .context("OPENBILLING_VPAY_PAYMENT_METHOD_TYPES is needed with OPENBILLING_VPAY_BASE_URL")?
        .split(',')
        .map(|t| t.trim().to_owned())
        .collect();
    let webhook_tolerance_secs = match get("OPENBILLING_VPAY_WEBHOOK_TOLERANCE_SECS") {
        None => webhook::DEFAULT_TOLERANCE_SECS,
        Some(secs) => secs
            .parse()
            .context("OPENBILLING_VPAY_WEBHOOK_TOLERANCE_SECS is not a number of seconds")?,
    };
    Ok(VpayConfig {
        base_url,
        credential,
        webhook_secrets,
        webhook_tolerance_secs,
        currencies,
        payment_method_types,
        timeout: Duration::from_secs(10),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn settings(vars: &[(&str, &str)]) -> Result<Settings> {
        let vars: BTreeMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Settings::from_lookup(|name| vars.get(name).cloned())
    }

    #[test]
    fn the_database_url_is_needed_once_and_never_shown() {
        let url = "postgres://user:hunter2@db/x";
        let ok = settings(&[("OPENBILLING_DATABASE_URL", url)]).unwrap();
        assert_eq!(ok.database_url.expose(), url);
        assert_eq!(ok.listen.to_string(), DEFAULT_LISTEN);
        assert!(ok.vpay.is_none());
        assert!(ok.auth.is_none());
        assert_eq!(ok.allowed, AllowedPolicy::default());
        assert_eq!(ok.retention_margin.days(), 90);
        assert!(
            ok.otel.is_none(),
            "telemetry is off unless an endpoint is set"
        );
        assert!(!format!("{ok:?}").contains("hunter2"));
        assert!(settings(&[]).is_err());
        let both = settings(&[
            ("OPENBILLING_DATABASE_URL", url),
            ("OPENBILLING_DATABASE_URL_FILE", "/nowhere"),
        ])
        .unwrap_err();
        assert!(!format!("{both:#}").contains("hunter2"));
        let missing =
            settings(&[("OPENBILLING_DATABASE_URL_FILE", "/nowhere/at/all")]).unwrap_err();
        assert!(format!("{missing:#}").contains("OPENBILLING_DATABASE_URL_FILE"));
    }

    #[test]
    fn the_issuer_and_the_audience_come_together_or_not_at_all() {
        let db = ("OPENBILLING_DATABASE_URL", "postgres://db/x");
        let issuer = ("OPENBILLING_AUTH_ISSUER", "https://idp.example/realms/a");
        let audience = ("OPENBILLING_AUTH_AUDIENCE", "billing");
        let auth = settings(&[db, issuer, audience]).unwrap().auth.unwrap();
        assert_eq!(auth.issuer, "https://idp.example/realms/a");
        assert_eq!(auth.audience, "billing");
        assert_eq!(auth.roles_claim, "roles");
        assert!(auth.jwks_url.is_none());
        assert!(settings(&[db, issuer]).is_err());
        // The chart renders the five variables empty when unset: empty is unset, so RefuseAll stays.
        let empty = settings(&[
            db,
            ("OPENBILLING_AUTH_ISSUER", ""),
            ("OPENBILLING_AUTH_AUDIENCE", " "),
            ("OPENBILLING_AUTH_ISSUER_INTERNAL", ""),
            ("OPENBILLING_AUTH_JWKS_URL", ""),
            ("OPENBILLING_AUTH_ROLES_CLAIM", ""),
            ("OPENBILLING_AUTH_ROLE_MAP", ""),
        ])
        .unwrap();
        assert!(empty.auth.is_none());
        assert!(settings(&[db, audience]).is_err());
        assert!(auth.issuer_internal.is_none());
        let internal = (
            "OPENBILLING_AUTH_ISSUER_INTERNAL",
            " http://another-idp.billing.svc:8080 ",
        );
        assert!(settings(&[db, internal]).is_err());
        let moved = settings(&[db, issuer, audience, internal])
            .unwrap()
            .auth
            .unwrap();
        assert_eq!(
            moved.issuer_internal.as_deref(),
            Some("http://another-idp.billing.svc:8080")
        );
        assert_eq!(moved.issuer, "https://idp.example/realms/a");
        assert!(settings(&[db, ("OPENBILLING_AUTH_ROLE_MAP", "a=operator")]).is_err());
        let full = settings(&[
            db,
            issuer,
            audience,
            ("OPENBILLING_AUTH_JWKS_URL", "https://idp.example/keys"),
            ("OPENBILLING_AUTH_ROLES_CLAIM", "realm_access.roles"),
            (
                "OPENBILLING_AUTH_ROLE_MAP",
                "billing-admin=operator,meter=producer",
            ),
        ])
        .unwrap()
        .auth
        .unwrap();
        assert_eq!(full.jwks_url.as_deref(), Some("https://idp.example/keys"));
        assert_eq!(full.roles_claim, "realm_access.roles");
        let bad_map = settings(&[
            db,
            issuer,
            audience,
            ("OPENBILLING_AUTH_ROLE_MAP", "x=owner"),
        ]);
        assert!(bad_map.is_err());
    }

    #[test]
    fn telemetry_is_on_with_an_endpoint_and_a_bad_setting_is_refused_by_name() {
        let base = ("OPENBILLING_DATABASE_URL", "postgres://db/x");
        let on = settings(&[
            base,
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://localhost:4318"),
        ])
        .unwrap()
        .otel
        .unwrap();
        assert_eq!(on.resource.service_version, env!("CARGO_PKG_VERSION"));
        let refused = settings(&[
            base,
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://localhost:4318"),
            ("OTEL_EXPORTER_OTLP_HEADERS", "authorization=Bearer hunter2"),
        ])
        .unwrap_err();
        let text = format!("{refused:#}");
        assert!(text.contains("OTEL_EXPORTER_OTLP_HEADERS"), "{text}");
        assert!(!text.contains("hunter2"), "{text}");
    }

    #[test]
    fn vpay_is_configured_whole_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("ob-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let secrets = dir.join("secrets");
        std::fs::write(&secrets, "whsec_a\n\nwhsec_b\n").unwrap();
        let secrets = secrets.to_str().unwrap();
        let base = [
            ("OPENBILLING_DATABASE_URL", "postgres://db/x"),
            ("OPENBILLING_VPAY_BASE_URL", "https://vpay.example"),
            ("OPENBILLING_VPAY_TOKEN_FILE", "/run/token"),
            ("OPENBILLING_VPAY_WEBHOOK_SECRETS_FILE", secrets),
            ("OPENBILLING_VPAY_CURRENCIES", "EUR:2, USD:2"),
            ("OPENBILLING_VPAY_PAYMENT_METHOD_TYPES", "rail_a,rail_b"),
        ];
        let vpay = settings(&base).unwrap().vpay.unwrap();
        assert_eq!(vpay.webhook_secrets.len(), 2);
        assert_eq!(vpay.currencies.len(), 2);
        assert_eq!(vpay.currencies[0].exponent, 2);
        assert_eq!(vpay.payment_method_types, ["rail_a", "rail_b"]);
        assert_eq!(vpay.webhook_tolerance_secs, 300);
        assert!(!format!("{vpay:?}").contains("whsec_a"));
        for missing in 2..base.len() {
            let mut partial = base.to_vec();
            partial.remove(missing);
            assert!(settings(&partial).is_err(), "without {}", base[missing].0);
        }
        let mut bad = base.to_vec();
        bad[4] = ("OPENBILLING_VPAY_CURRENCIES", "EUR");
        assert!(settings(&bad).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_vpay_token_is_a_file_or_minted_from_a_client_key_never_both() {
        let dir = std::env::temp_dir().join(format!("ob-config-mint-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let secrets = dir.join("secrets");
        std::fs::write(&secrets, "whsec_a\n").unwrap();
        let secrets = secrets.to_str().unwrap();
        let common = [
            ("OPENBILLING_DATABASE_URL", "postgres://db/x"),
            ("OPENBILLING_VPAY_BASE_URL", "https://vpay.example"),
            ("OPENBILLING_VPAY_WEBHOOK_SECRETS_FILE", secrets),
            ("OPENBILLING_VPAY_CURRENCIES", "EUR:2"),
            ("OPENBILLING_VPAY_PAYMENT_METHOD_TYPES", "rail_a"),
        ];
        let with = |extra: &[(&'static str, &'static str)]| {
            let mut all = common.to_vec();
            all.extend_from_slice(extra);
            settings(&all)
        };
        let minting = [
            ("OPENBILLING_VPAY_CLIENT_ID", "merchant"),
            ("OPENBILLING_VPAY_CLIENT_KEY_FILE", "/run/key.pem"),
        ];
        let Credential::ClientCredentials(c) = with(&minting).unwrap().vpay.unwrap().credential
        else {
            panic!("a client key mints");
        };
        assert_eq!(c.client_id, "merchant");
        assert_eq!(c.audience, openbilling_vpay::DEFAULT_AUDIENCE);
        assert_eq!(c.refresh_skew, openbilling_vpay::DEFAULT_REFRESH_SKEW);
        assert_eq!(c.retries, openbilling_vpay::DEFAULT_RETRIES);
        assert!(c.scope.is_none() && c.key_id.is_none() && c.token_url.is_none());
        assert!(!format!("{c:?}").contains("hunter"));

        // The identity and the endpoints are environment; the tunables are the file's, and the environment has none.
        let mut named = minting.to_vec();
        named.extend([
            ("OPENBILLING_VPAY_CLIENT_KEY_ID", "k1"),
            ("OPENBILLING_VPAY_TOKEN_URL", "https://auth.example/token"),
            (
                "OPENBILLING_VPAY_ASSERTION_AUDIENCE",
                "https://vpay.example/v1/oauth",
            ),
        ]);
        let Credential::ClientCredentials(c) = with(&named).unwrap().vpay.unwrap().credential
        else {
            panic!("a client key mints");
        };
        assert_eq!(c.key_id.as_deref(), Some("k1"));
        assert_eq!(c.token_url.as_deref(), Some("https://auth.example/token"));
        assert_eq!(
            c.assertion_audience.as_deref(),
            Some("https://vpay.example/v1/oauth")
        );
        for tunable in [
            "OPENBILLING_VPAY_TOKEN_AUDIENCE",
            "OPENBILLING_VPAY_TOKEN_SCOPE",
            "OPENBILLING_VPAY_TOKEN_REFRESH_SKEW_SECS",
            "OPENBILLING_VPAY_TOKEN_RETRIES",
            "OPENBILLING_VPAY_TOKEN_RETRY_BACKOFF_MS",
        ] {
            let mut env = minting.to_vec();
            env.push((tunable, "1"));
            let c = with(&env).unwrap().vpay.unwrap();
            let Credential::ClientCredentials(c) = c.credential else {
                panic!("a client key mints");
            };
            assert_eq!(
                (c.audience.as_str(), c.scope.as_deref(), c.retries),
                (
                    openbilling_vpay::DEFAULT_AUDIENCE,
                    None,
                    openbilling_vpay::DEFAULT_RETRIES
                ),
                "{tunable} is not read from the environment"
            );
        }

        let dir2 = std::env::temp_dir().join(format!("ob-config-tune-{}", std::process::id()));
        std::fs::create_dir_all(&dir2).unwrap();
        let file = dir2.join("config.yaml");
        std::fs::write(
            &file,
            "vpay:\n  token:\n    audience: vpay:v1\n    scope: payments:write payments:read\n    \
             refresh_skew_secs: 90\n    retries: 4\n    retry_backoff_ms: 50\n",
        )
        .unwrap();
        // The helper takes `&'static str`: a test's one leaked path.
        let file: &'static str = Box::leak(file.to_str().unwrap().to_owned().into_boxed_str());
        let mut tuned = minting.to_vec();
        tuned.push(("OPENBILLING_CONFIG", file));
        let Credential::ClientCredentials(c) = with(&tuned).unwrap().vpay.unwrap().credential
        else {
            panic!("a client key mints");
        };
        assert_eq!(c.audience, "vpay:v1");
        assert_eq!(c.scope.as_deref(), Some("payments:write payments:read"));
        assert_eq!(c.refresh_skew, Duration::from_secs(90));
        assert_eq!((c.retries, c.retry_backoff), (4, Duration::from_millis(50)));
        // Tunables with no minted token to tune, or with no vpay at all, are refused.
        let mut with_file = common.to_vec();
        with_file.extend([
            ("OPENBILLING_VPAY_TOKEN_FILE", "/run/token"),
            ("OPENBILLING_CONFIG", file),
        ]);
        let text = format!("{:#}", settings(&with_file).unwrap_err());
        assert!(text.contains("vpay.token"), "{text}");
        let text = format!(
            "{:#}",
            settings(&[
                ("OPENBILLING_DATABASE_URL", "postgres://db/x"),
                ("OPENBILLING_CONFIG", file)
            ])
            .unwrap_err()
        );
        assert!(text.contains("vpay.token"), "{text}");
        let _ = std::fs::remove_dir_all(&dir2);

        // Both ways, neither, half of the minting pair, and a number that is not one: all refused.
        let mut both = minting.to_vec();
        both.push(("OPENBILLING_VPAY_TOKEN_FILE", "/run/token"));
        assert!(with(&both).is_err());
        assert!(with(&[]).is_err());
        assert!(with(&minting[..1]).is_err());
        assert!(with(&minting[1..]).is_err());
        assert!(
            with(&[("OPENBILLING_VPAY_CLIENT_KEY_ID", "k1")]).is_err(),
            "a kid with no client"
        );
        let _ = std::fs::remove_dir_all(&dir);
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
        }
    }

    #[test]
    fn the_file_sets_each_comparison_and_leaves_the_rest_at_or_above() {
        use RefuseWhen::{Above, AtOrAbove, Never};
        for (yaml, expected) in [
            ("allowed: {}", AllowedPolicy::default()),
            ("vpay: {token: {retries: 3}}", AllowedPolicy::default()),
            ("{}", AllowedPolicy::default()),
            ("# only a comment\nallowed: {}\n", AllowedPolicy::default()),
            (
                "allowed:\n  debt_limit: at_or_above\n  balance: at_or_above\n  member_cap: at_or_above\n",
                AllowedPolicy::default(),
            ),
            (
                "allowed:\n  debt_limit: above\n",
                policy(Above, AtOrAbove, AtOrAbove),
            ),
            (
                "allowed:\n  balance: never\n  member_cap: above\n",
                policy(AtOrAbove, Never, Above),
            ),
            (
                "allowed: {debt_limit: never, balance: never, member_cap: never}",
                policy(Never, Never, Never),
            ),
        ] {
            assert_eq!(parse_config(yaml).unwrap().allowed, expected, "{yaml:?}");
        }
    }

    #[test]
    fn the_retention_margin_defaults_to_ninety_days_and_takes_days_from_one_to_ten_years() {
        for (yaml, days) in [
            ("{}", 90),
            ("allowed: {}", 90),
            ("retention: {}", 90),
            ("retention:\n  margin: 90d\n", 90),
            ("retention:\n  margin: 1d\n", 1),
            ("retention:\n  margin: 3650d\n", 3650),
            (
                "retention:\n  margin: \"30d\"\nallowed: {balance: never}\n",
                30,
            ),
        ] {
            assert_eq!(
                parse_config(yaml).unwrap().retention_margin.days(),
                days,
                "{yaml:?}"
            );
        }
        for (yaml, secs) in [
            ("{}", 300),
            ("retention:\n  timeout: 1s\n", 1),
            ("retention:\n  timeout: 5m\n", 300),
            ("retention:\n  timeout: 60m\n", 3600),
            ("retention:\n  timeout: 3600s\n", 3600),
        ] {
            assert_eq!(
                parse_config(yaml).unwrap().retention_timeout.as_secs(),
                secs,
                "{yaml:?}"
            );
        }
        for bad in [
            "retention:\n  timeout: 0s\n",
            "retention:\n  timeout: 61m\n",
            "retention:\n  timeout: 3601s\n",
            "retention:\n  timeout: 05m\n",
            "retention:\n  timeout: 5\n",
            "retention:\n  timeout: m\n",
            "retention:\n  timeout: 5h\n",
            "retention:\n  timeout: \"\"\n",
        ] {
            assert!(parse_config(bad).is_err(), "{bad:?}");
        }
        for bad in [
            "retention:\n  margin: 0d\n",
            "retention:\n  margin: 3651d\n",
            "retention:\n  margin: 99999d\n",
            "retention:\n  margin: 090000d\n",
            "retention:\n  margin: 010d\n",
            "retention:\n  margin: 09d\n",
            "retention:\n  margin: 90\n",
            "retention:\n  margin: d\n",
            "retention:\n  margin: 90D\n",
            "retention:\n  margin: 90 d\n",
            "retention:\n  margin: -1d\n",
            "retention:\n  margin: 1.5d\n",
            "retention:\n  margin: 90h\n",
            "retention:\n  margin: [90d]\n",
            "retention:\n  margin: \"\"\n",
            "retention:\n  every: 1h\n",
            "retention: 90d\n",
            "retention:\n  margin: 1d\n  margin: 2d\n",
        ] {
            let error = parse_config(bad).expect_err(bad);
            assert!(
                format!("{error:#}").contains("OPENBILLING_CONFIG"),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_reconciler_and_the_unrecorded_policy_default_as_documented_and_take_their_ranges() {
        let none = parse_config("allowed: {}").unwrap();
        assert_eq!(none.unrecorded_top_ups, UnrecordedTopUps::Refuse);
        assert_eq!(none.reconcile, ReconcileSettings::default());
        assert_eq!(none.reconcile_every, Duration::from_secs(60));
        let set = parse_config(
            "payments: {unrecorded: credit}\nreconcile:\n  pending_after: 2m\n  read_again_after: 1h\n  \
             stop_after: 90d\n  last_read_for: 2h\n  every: 1s\n  batch: 1000\n",
        )
        .unwrap();
        assert_eq!(set.unrecorded_top_ups, UnrecordedTopUps::Credit);
        assert_eq!(set.reconcile.pending_after, Duration::from_secs(120));
        assert_eq!(set.reconcile.read_again_after, Duration::from_secs(3600));
        assert_eq!(set.reconcile.stop_after, Duration::from_secs(90 * 86_400));
        assert_eq!(set.reconcile.last_read_for, Duration::from_secs(7200));
        assert_eq!(set.reconcile.batch, 1000);
        assert_eq!(set.reconcile_every, Duration::from_secs(1));
        // The default `last_read_for` (1d) holds the largest `read_again_after` (1d), and equal is allowed.
        assert!(parse_config("reconcile:\n  read_again_after: 1d\n").is_ok());
        for bad in [
            "payments:\n  unrecorded: hunter2\n",
            "payments:\n  unrecorded: Credit\n",
            "payments:\n  other: refuse\n",
            "reconcile:\n  pending_after: 0s\n",
            "reconcile:\n  pending_after: 8d\n",
            "reconcile:\n  pending_after: 015m\n",
            "reconcile:\n  pending_after: 15\n",
            "reconcile:\n  read_again_after: 2d\n",
            "reconcile:\n  stop_after: 59s\n",
            "reconcile:\n  stop_after: 91d\n",
            "reconcile:\n  stop_after: 1h\n  pending_after: 1h\n",
            "reconcile:\n  pending_after: 7d\n  stop_after: 5d\n",
            "reconcile:\n  last_read_for: 30s\n",
            "reconcile:\n  read_again_after: 2h\n  last_read_for: 1h\n",
            "reconcile:\n  last_read_for: 10m\n",
            "reconcile:\n  last_read_for: 31d\n",
            "reconcile:\n  every: 0s\n",
            "reconcile:\n  every: 2h\n",
            "reconcile:\n  batch: 0\n",
            "reconcile:\n  batch: 1001\n",
            "reconcile:\n  batch: many\n",
            "reconcile:\n  interval: 1m\n",
        ] {
            let error = parse_config(bad).expect_err(bad);
            let message = format!("{error:#}");
            assert!(message.contains("OPENBILLING_CONFIG"), "{bad:?}");
            assert!(!message.contains("hunter2"), "{message}");
        }
    }

    #[test]
    fn the_file_holds_the_vpay_token_tunables_and_nothing_else_of_vpay() {
        let loaded = parse_config("vpay:\n  token:\n    scope: a:b\n    retries: 3\n").unwrap();
        assert_eq!(loaded.token.scope.as_deref(), Some("a:b"));
        assert_eq!(loaded.token.retries, Some(3));
        assert!(loaded.token.audience.is_none() && loaded.token.refresh_skew_secs.is_none());
        assert!(parse_config("allowed: {}").unwrap().token.is_empty());
    }

    #[test]
    fn the_pool_defaults_to_what_the_service_always_did_and_the_file_sets_each_knob() {
        let defaults = parse_config("allowed: {}\n").unwrap().pool;
        assert_eq!(defaults, PoolSettings::default());
        assert_eq!(defaults.max_connections, 10);
        assert_eq!(defaults.acquire_timeout, Duration::from_secs(5));
        let all = parse_config(
            "database:\n  pool:\n    maxConnections: 40\n    minConnections: 4\n    acquireTimeoutMs: 2500\n    \
             idleTimeoutMs: 0\n    maxLifetimeMs: 60000\n  statementTimeoutMs: 15000\n",
        )
        .unwrap()
        .pool;
        assert_eq!(all.max_connections, 40);
        assert_eq!(all.min_connections, 4);
        assert_eq!(all.acquire_timeout, Duration::from_millis(2500));
        assert_eq!(all.idle_timeout, None, "0 is never");
        assert_eq!(all.max_lifetime, Some(Duration::from_secs(60)));
        assert_eq!(all.statement_timeout, Some(Duration::from_secs(15)));
        // Keys left out keep their defaults; 0 means none or never.
        let some = parse_config("database: {statementTimeoutMs: 0, pool: {maxLifetimeMs: 0}}\n")
            .unwrap()
            .pool;
        assert_eq!(some.statement_timeout, None);
        assert_eq!(some.max_lifetime, None);
        assert_eq!(some.idle_timeout, PoolSettings::default().idle_timeout);
        // The edges are accepted.
        for yaml in [
            "database: {pool: {maxConnections: 1}}\n",
            "database: {pool: {maxConnections: 1000, minConnections: 1000}}\n",
            "database: {pool: {acquireTimeoutMs: 1}}\n",
            "database: {pool: {acquireTimeoutMs: 3600000}}\n",
            "database: {pool: {idleTimeoutMs: 604800000, maxLifetimeMs: 604800000}}\n",
            "database: {statementTimeoutMs: 86400000}\n",
        ] {
            parse_config(yaml).expect(yaml);
        }
    }

    #[test]
    fn a_pool_setting_out_of_range_is_refused_naming_its_key_and_never_its_value() {
        for (yaml, key) in [
            (
                "database: {pool: {maxConnections: 0}}\n",
                "database.pool.maxConnections",
            ),
            (
                "database: {pool: {maxConnections: 1001}}\n",
                "database.pool.maxConnections",
            ),
            (
                "database: {pool: {maxConnections: 3, minConnections: 4}}\n",
                "database.pool.minConnections",
            ),
            // The default maximum is 10: a minimum above it is refused too.
            (
                "database: {pool: {minConnections: 11}}\n",
                "database.pool.minConnections",
            ),
            (
                "database: {pool: {acquireTimeoutMs: 0}}\n",
                "database.pool.acquireTimeoutMs",
            ),
            (
                "database: {pool: {acquireTimeoutMs: 3600001}}\n",
                "database.pool.acquireTimeoutMs",
            ),
            (
                "database: {pool: {idleTimeoutMs: 604800001}}\n",
                "database.pool.idleTimeoutMs",
            ),
            (
                "database: {pool: {maxLifetimeMs: 604800001}}\n",
                "database.pool.maxLifetimeMs",
            ),
            (
                "database: {statementTimeoutMs: 86400001}\n",
                "database.statementTimeoutMs",
            ),
        ] {
            let message = format!("{:#}", parse_config(yaml).expect_err(yaml));
            assert!(message.contains("OPENBILLING_CONFIG"), "{message}");
            assert!(message.contains(key), "{yaml:?}: {message}");
            for value in ["3600001", "604800001", "86400001", "1001"] {
                assert!(
                    !message.contains(value),
                    "{yaml:?} quoted {value}: {message}"
                );
            }
        }
    }

    #[test]
    fn the_database_section_refuses_what_it_does_not_know_and_what_is_not_a_whole_number() {
        for yaml in [
            // The URLs are secrets: environment only.
            "database: {url: postgres://user:hunter2@db/x}\n",
            "database: {directUrl: postgres://user:hunter2@db/x}\n",
            "database: {pool: {max_connections: 4}}\n",
            "database: {pool: {maxConnection: 4}}\n",
            "database: {pool: {maxConnections: -1}}\n",
            "database: {pool: {maxConnections: ten}}\n",
            "database: {pool: {maxConnections: 2.5}}\n",
            "database: {pool: {acquireTimeoutMs: 5s}}\n",
            "database: {statementTimeoutMs: -5}\n",
            "database: {statement_timeout_ms: 5}\n",
            "database: [pool]\n",
        ] {
            let message = format!("{:#}", parse_config(yaml).expect_err(yaml));
            assert!(message.contains("OPENBILLING_CONFIG"), "{message}");
            assert!(!message.contains("hunter2"), "{message}");
        }
    }

    #[test]
    fn the_direct_url_is_optional_a_secret_of_its_own_and_never_the_pooled_one() {
        let pooled = "postgres://user:hunter2@pooler/x";
        let direct = "postgres://user:swordfish@db/x";
        let none = settings(&[("OPENBILLING_DATABASE_URL", pooled)]).unwrap();
        assert!(none.database_direct_url.is_none());
        assert_eq!(none.pool, PoolSettings::default());
        let both = settings(&[
            ("OPENBILLING_DATABASE_URL", pooled),
            ("OPENBILLING_DATABASE_DIRECT_URL", direct),
        ])
        .unwrap();
        assert_eq!(both.database_direct_url.as_ref().unwrap().expose(), direct);
        let shown = format!("{both:?}");
        assert!(
            !shown.contains("hunter2") && !shown.contains("swordfish"),
            "{shown}"
        );
        // A direct URL with no pooled one is no database.
        assert!(settings(&[("OPENBILLING_DATABASE_DIRECT_URL", direct)]).is_err());
        // Never the same as the pooled one.
        let same = settings(&[
            ("OPENBILLING_DATABASE_URL", pooled),
            ("OPENBILLING_DATABASE_DIRECT_URL", pooled),
        ])
        .unwrap_err();
        let message = format!("{same:#}");
        assert!(
            message.contains("OPENBILLING_DATABASE_DIRECT_URL"),
            "{message}"
        );
        assert!(!message.contains("hunter2"), "{message}");
        // A file holds it, and only one of the two spellings is allowed.
        let dir = std::env::temp_dir().join(format!("openbilling-direct-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("direct-url");
        std::fs::write(&file, format!("{direct}\n")).unwrap();
        let from_file = settings(&[
            ("OPENBILLING_DATABASE_URL", pooled),
            (
                "OPENBILLING_DATABASE_DIRECT_URL_FILE",
                file.to_str().unwrap(),
            ),
        ])
        .unwrap();
        assert_eq!(from_file.database_direct_url.unwrap().expose(), direct);
        let twice = settings(&[
            ("OPENBILLING_DATABASE_URL", pooled),
            ("OPENBILLING_DATABASE_DIRECT_URL", direct),
            (
                "OPENBILLING_DATABASE_DIRECT_URL_FILE",
                file.to_str().unwrap(),
            ),
        ])
        .unwrap_err();
        assert!(format!("{twice:#}").contains("OPENBILLING_DATABASE_DIRECT_URL"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_file_refuses_what_it_does_not_know_without_quoting_it() {
        for yaml in [
            "",
            "  \n",
            "allowed:\n  debt_limit: below\n",
            "allowed:\n  debt_limit: At_Or_Above\n",
            "allowed:\n  debt_limit: \"\"\n",
            "allowed:\n  debt_limit: 0\n",
            "allowed:\n  debt_limit: [above]\n",
            "allowed:\n  debt_limt: above\n",
            "allowed:\n  debt_limit: above\n  debt_limit: never\n",
            "allowed: never\n",
            "database_url: postgres://user:hunter2@db/x\n",
            "allowed: {}\nlisten: 0.0.0.0:8080\n",
            "vpay:\n  token:\n    retrys: 3\n",
            "vpay:\n  token:\n    retries: many\n",
            "vpay:\n  token:\n    retries: -1\n",
            "vpay:\n  webhook: {}\n",
            "vpay: {token: {scope: hunter2, scope: x}}\n",
            "- allowed\n",
            "allowed: {debt_limit: above",
        ] {
            let error = parse_config(yaml).expect_err(yaml);
            let message = format!("{error:#}");
            assert!(message.contains("OPENBILLING_CONFIG"), "{message}");
            for quoted in ["hunter2", "below", "At_Or_Above", "debt_limt", "listen"] {
                assert!(
                    !yaml.contains(quoted) || !message.contains(quoted),
                    "{yaml:?} quoted in {message}"
                );
            }
        }
        let located = format!(
            "{:#}",
            parse_config("allowed:\n  balance: none\n").unwrap_err()
        );
        assert!(located.contains("line 2"), "{located}");
    }

    #[test]
    fn the_file_is_read_when_named_and_refused_when_it_cannot_be() {
        let dir = std::env::temp_dir().join(format!("ob-config-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = ("OPENBILLING_DATABASE_URL", "postgres://db/x");
        let file = dir.join("config.yaml");
        std::fs::write(
            &file,
            "allowed:\n  debt_limit: above\n  member_cap: never\n",
        )
        .unwrap();
        let named = settings(&[db, ("OPENBILLING_CONFIG", file.to_str().unwrap())]).unwrap();
        assert_eq!(
            named.allowed,
            policy(RefuseWhen::Above, RefuseWhen::AtOrAbove, RefuseWhen::Never)
        );
        // Empty is unset, as for every variable the chart renders.
        let unset = settings(&[db, ("OPENBILLING_CONFIG", " ")]).unwrap();
        assert_eq!(unset.allowed, AllowedPolicy::default());
        let missing = settings(&[db, ("OPENBILLING_CONFIG", "/nowhere/config.yaml")]).unwrap_err();
        assert!(format!("{missing:#}").contains("OPENBILLING_CONFIG"));
        let bad = dir.join("bad.yaml");
        std::fs::write(&bad, "allowed:\n  debt_limit: hunter2\n").unwrap();
        let refused = settings(&[db, ("OPENBILLING_CONFIG", bad.to_str().unwrap())]).unwrap_err();
        let message = format!("{refused:#}");
        assert!(
            message.contains("OPENBILLING_CONFIG") && !message.contains("hunter2"),
            "{message}"
        );
        let big = dir.join("big.yaml");
        let padding = "#".repeat(usize::try_from(MAX_CONFIG_BYTES).unwrap());
        std::fs::write(&big, format!("allowed: {{}}\n{padding}\n")).unwrap();
        assert!(settings(&[db, ("OPENBILLING_CONFIG", big.to_str().unwrap())]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
