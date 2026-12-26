//! The PostgreSQL store of adam-treasury.
//!
//! [ADR 0001](https://github.com/vaam-apps/adam-treasury/blob/main/docs/architecture/09-architecture-decisions.md) makes
//! PostgreSQL the queue, the once-only record and the ledger, and
//! [ADR 0002](https://github.com/vaam-apps/adam-treasury/blob/main/docs/architecture/09-architecture-decisions.md)
//! gives an owner several accounts. Every rule of the ledger is SQL in `migrations/` (agent guide, rule 12);
//! [`PgLedger`] implements the [`LedgerStore`](adam_treasury_core::LedgerStore) port by calling it, and
//! [`sqlstate`] maps what it raises. It also implements the [`PriceBook`](adam_treasury_core::PriceBook) port
//! (ADR 0004): it parses a YAML price list and the SQL checks and loads it.
//!
//! PostgreSQL 19 is the minimum (ADR 0001, amended 2026-11-27). The store uses its features and refuses to start
//! against an older server.

use std::borrow::Cow;
use std::time::Duration;

use adam_treasury_core::{Classify, ErrorClass, LedgerConfig};
use sqlx::migrate::{Migration, MigrationType, Migrator};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgPool, SqlSafeStr};

mod ledger;
mod price_list;
pub mod sqlstate;
mod timed;

pub use ledger::{
    LedgerSettings, NOTIFY_CHANNEL, PgLedger, QUEUE_BACKLOG_CAP, QueueStats, Wakeup, Woken,
};

/// The migrations, in order: hand-written SQL, embedded in the binary.
const MIGRATIONS: [(i64, &str, &str); 22] = [
    (
        20_261_127_000_001,
        "configuration and accounts",
        include_str!("../migrations/20261127000001_configuration_and_accounts.sql"),
    ),
    (
        20_261_127_000_002,
        "ledger",
        include_str!("../migrations/20261127000002_ledger.sql"),
    ),
    (
        20_261_127_000_003,
        "usage queue",
        include_str!("../migrations/20261127000003_usage_queue.sql"),
    ),
    (
        20_261_127_000_004,
        "ledger functions",
        include_str!("../migrations/20261127000004_ledger_functions.sql"),
    ),
    (
        20_261_127_000_005,
        "rated events",
        include_str!("../migrations/20261127000005_rated_events.sql"),
    ),
    (
        20_261_127_000_006,
        "price book",
        include_str!("../migrations/20261127000006_price_book.sql"),
    ),
    (
        20_261_127_000_007,
        "always book debt",
        include_str!("../migrations/20261127000007_always_book_debt.sql"),
    ),
    (
        20_261_127_000_008,
        "allowed policy",
        include_str!("../migrations/20261127000008_allowed_policy.sql"),
    ),
    (
        20_261_128_000_001,
        "partition retention",
        include_str!("../migrations/20261128000001_partition_retention.sql"),
    ),
    (
        20_261_128_000_002,
        "top ups",
        include_str!("../migrations/20261128000002_top_ups.sql"),
    ),
    (
        20_261_128_000_003,
        "top up last read",
        include_str!("../migrations/20261128000003_top_up_last_read.sql"),
    ),
    (
        20_261_128_000_004,
        "top up resolution",
        include_str!("../migrations/20261128000004_top_up_resolution.sql"),
    ),
    (
        20_261_128_000_005,
        "read indexes",
        include_str!("../migrations/20261128000005_read_indexes.sql"),
    ),
    (
        20_261_129_000_001,
        "autovacuum",
        include_str!("../migrations/20261129000001_autovacuum.sql"),
    ),
    (
        20_261_130_000_001,
        "numbered currencies and labels",
        include_str!("../migrations/20261130000001_numbered_currencies_and_labels.sql"),
    ),
    (
        20_261_202_000_001,
        "spend currency",
        include_str!("../migrations/20261202000001_spend_currency.sql"),
    ),
    (
        20_261_203_000_001,
        "allowed single sum",
        include_str!("../migrations/20261203000001_allowed_single_sum.sql"),
    ),
    (
        20_261_210_000_001,
        "allowed checks every comparison",
        include_str!("../migrations/20261210000001_allowed_checks_every_comparison.sql"),
    ),
    (
        20_261_210_000_002,
        "open mismatches",
        include_str!("../migrations/20261210000002_open_mismatches.sql"),
    ),
    (
        20_261_210_000_003,
        "lot hot updates",
        include_str!("../migrations/20261210000003_lot_hot_updates.sql"),
    ),
    (
        20_261_226_000_001,
        "budgets",
        include_str!("../migrations/20261226000001_budgets.sql"),
    ),
    (
        20_261_226_000_002,
        "budget index",
        include_str!("../migrations/20261226000002_budget_index.sql"),
    ),
];

/// The migrator of the schema. Each migration runs in its own transaction, and sqlx sends its file whole, as one
/// simple-protocol query, so the `BEGIN ATOMIC` bodies inside it are never split on `;` (*verified 2026-11-27*,
/// sqlx-postgres 0.9.0 source: `migrate.rs` executes the file's text with no arguments, which
/// `connection/executor.rs` sends as one `Query` message).
#[must_use]
pub fn migrator() -> Migrator {
    Migrator::with_migrations(
        MIGRATIONS
            .iter()
            .map(|(version, description, sql)| {
                Migration::new(
                    *version,
                    Cow::Borrowed(*description),
                    MigrationType::Simple,
                    sql.into_sql_str(),
                    false,
                )
            })
            .collect(),
    )
}

/// How long [`PgStore::connect`] and every query wait for a free connection, unless [`PoolSettings`] says otherwise.
pub const DEFAULT_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

/// How many connections [`PgStore::connect`] opens at most, unless [`PoolSettings`] says otherwise.
pub const DEFAULT_MAX_CONNECTIONS: u32 = 10;

/// An idle connection above the minimum is closed after this, unless [`PoolSettings`] says otherwise (sqlx's own default).
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// A connection is replaced after this, unless [`PoolSettings`] says otherwise (sqlx's own default).
pub const DEFAULT_MAX_LIFETIME: Duration = Duration::from_secs(30 * 60);

/// How many connections the direct pool opens at most: the listener, a retention run and a migration.
const DIRECT_MAX_CONNECTIONS: u32 = 4;

/// The oldest server the store accepts, as `server_version_num`: PostgreSQL 19.0.
pub const MIN_SERVER_VERSION_NUM: i32 = 190_000;

/// How the pool behaves (ADR 0010). [`Default`] is what the store did before the settings existed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolSettings {
    /// The most connections the pool holds (at least 1).
    pub max_connections: u32,
    /// The connections kept open when idle (at most `max_connections`).
    pub min_connections: u32,
    /// How long a request waits for a connection before it fails (more than zero).
    pub acquire_timeout: Duration,
    /// An idle connection above `min_connections` is closed after this; `None`: never.
    pub idle_timeout: Option<Duration>,
    /// A connection is replaced after this; `None`: never.
    pub max_lifetime: Option<Duration>,
    /// Each statement of the ledger runs under this `statement_timeout`, set `LOCAL` to its transaction; `None`: none.
    pub statement_timeout: Option<Duration>,
}

impl Default for PoolSettings {
    fn default() -> Self {
        Self {
            max_connections: DEFAULT_MAX_CONNECTIONS,
            min_connections: 0,
            acquire_timeout: DEFAULT_ACQUIRE_TIMEOUT,
            idle_timeout: Some(DEFAULT_IDLE_TIMEOUT),
            max_lifetime: Some(DEFAULT_MAX_LIFETIME),
            statement_timeout: None,
        }
    }
}

impl PoolSettings {
    fn options(&self) -> PgPoolOptions {
        PgPoolOptions::new()
            .acquire_timeout(self.acquire_timeout)
            .max_connections(self.max_connections)
            .min_connections(self.min_connections)
            .idle_timeout(self.idle_timeout)
            .max_lifetime(self.max_lifetime)
    }
}

/// The pools of one PostgreSQL database: the pooled one, for requests and short transactions, and the direct one, for
/// what a transaction-mode pooler cannot carry (migrations, session advisory locks, `LISTEN`). With no direct URL the
/// direct pool is the pooled one.
#[derive(Clone, Debug)]
pub struct PgStore {
    pool: PgPool,
    direct: PgPool,
    statement_timeout: Option<Duration>,
}

impl PgStore {
    /// Connects to the database at `url` (`postgres://…`), opens one connection to prove it answers, and checks that
    /// the server is PostgreSQL 19 or later.
    ///
    /// # Errors
    ///
    /// - [`Error::Connect`] when the URL is malformed or the database cannot be reached. The error's message never
    ///   holds the URL, which can carry a password.
    /// - [`Error::UnsupportedServer`] when the server is older than PostgreSQL 19. The pool is closed.
    pub async fn connect(url: &str) -> Result<Self, Error> {
        Self::connect_pooled(url, None, PoolSettings::default()).await
    }

    /// [`PgStore::connect`] with parsed options and a pool of at most `max_connections`.
    ///
    /// # Errors
    ///
    /// As [`PgStore::connect`].
    pub async fn connect_with(
        options: PgConnectOptions,
        max_connections: u32,
    ) -> Result<Self, Error> {
        let settings = PoolSettings {
            max_connections,
            ..PoolSettings::default()
        };
        Self::connect_options(options, None, settings).await
    }

    /// [`PgStore::connect`] with the pool's settings and, optionally, the URL of the database itself for migrations,
    /// session advisory locks and `LISTEN` (`direct_url`; absent, `url` serves them too, and must then be no
    /// transaction-mode pooler).
    ///
    /// # Errors
    ///
    /// As [`PgStore::connect`], for either URL.
    pub async fn connect_pooled(
        url: &str,
        direct_url: Option<&str>,
        settings: PoolSettings,
    ) -> Result<Self, Error> {
        let options: PgConnectOptions = url.parse().map_err(Error::Connect)?;
        let direct = direct_url
            .map(str::parse::<PgConnectOptions>)
            .transpose()
            .map_err(Error::Connect)?;
        Self::connect_options(options, direct, settings).await
    }

    /// [`PgStore::connect_pooled`] with parsed options.
    ///
    /// # Errors
    ///
    /// As [`PgStore::connect`], for either.
    pub async fn connect_pooled_options(
        options: PgConnectOptions,
        direct: Option<PgConnectOptions>,
        settings: PoolSettings,
    ) -> Result<Self, Error> {
        Self::connect_options(options, direct, settings).await
    }

    async fn connect_options(
        options: PgConnectOptions,
        direct: Option<PgConnectOptions>,
        settings: PoolSettings,
    ) -> Result<Self, Error> {
        // No `extra_float_digits` startup parameter: PgBouncer refuses it unless told to ignore it, and PostgreSQL 12
        // and later (19 is the minimum) already send floats at full precision. The only other startup parameters sqlx
        // sends (`DateStyle`, `client_encoding`, `TimeZone`) are the ones PgBouncer tracks by default (*verified
        // 2026-11-28*, PgBouncer 1.26.1 against sqlx-postgres 0.9.0).
        let options = options.extra_float_digits(None);
        let direct = direct.map(|options| options.extra_float_digits(None));
        let pool = settings
            .options()
            .connect_with(options)
            .await
            .map_err(Error::Connect)?;
        let direct = match direct {
            None => pool.clone(),
            Some(options) => match PgPoolOptions::new()
                .acquire_timeout(settings.acquire_timeout)
                .max_connections(DIRECT_MAX_CONNECTIONS)
                .connect_with(options)
                .await
            {
                Ok(direct) => direct,
                Err(error) => {
                    pool.close().await;
                    return Err(Error::Connect(error));
                }
            },
        };
        let store = Self {
            pool,
            direct,
            statement_timeout: settings.statement_timeout,
        };
        for pool in [&store.pool, &store.direct] {
            let version = server_version_num(pool).await?;
            if version < MIN_SERVER_VERSION_NUM {
                store.clone().close().await;
                return Err(Error::UnsupportedServer { version });
            }
        }
        Ok(store)
    }

    /// The server's `server_version_num`, for example `190000` for PostgreSQL 19.0.
    ///
    /// # Errors
    ///
    /// [`Error::Query`] when the database does not answer.
    pub async fn server_version_num(&self) -> Result<i32, Error> {
        server_version_num(&self.pool).await
    }

    /// Runs `SELECT 1` on a connection of the pool.
    ///
    /// # Errors
    ///
    /// [`Error::Query`] when the database does not answer.
    pub async fn ping(&self) -> Result<(), Error> {
        let one: i32 = sqlx::query_scalar("SELECT 1")
            .fetch_one(&self.pool)
            .await
            .map_err(Error::Query)?;
        if one == 1 {
            Ok(())
        } else {
            Err(Error::UnexpectedAnswer)
        }
    }

    /// Applies the migrations not applied yet ([`migrator`]), on the direct pool: the migrator takes a session advisory
    /// lock, which a transaction-mode pooler would hand to another client.
    ///
    /// `config` numbers the currencies and labels that rows already in the database name by text: the migration that
    /// turns them into numbers (ADR 0013) reads the mapping from two session settings, which this sets on the one
    /// connection the migrator runs on. On a database with no such rows, or one already migrated, it is not read. A
    /// code the configuration does not number stops the migration, naming it, and nothing changes.
    ///
    /// # Errors
    ///
    /// [`Error::Migrate`] when a migration fails or one applied earlier was changed.
    pub async fn migrate(&self, config: &LedgerConfig) -> Result<(), Error> {
        let mut conn = self.direct.acquire().await.map_err(Error::Connect)?;
        // The settings are the session's: the connection is closed, not returned to the pool, whatever happens.
        conn.close_on_drop();
        let currencies: Vec<String> = config
            .currencies()
            .iter()
            .map(|e| format!("{}={}", e.code.as_str(), e.number.get()))
            .collect();
        let labels: Vec<String> = config
            .labels()
            .iter()
            .map(|e| format!("{}={}", e.name.as_str(), e.number.get()))
            .collect();
        sqlx::query(
            "SELECT set_config('openbilling.currencies', $1, false), set_config('openbilling.labels', $2, false)",
        )
        .bind(currencies.join(","))
        .bind(labels.join(","))
        .execute(&mut *conn)
        .await
        .map_err(Error::Query)?;
        migrator().run(&mut *conn).await.map_err(Error::Migrate)
    }

    /// The pool.
    #[must_use]
    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// The direct pool: the database itself, for session state. The same pool as [`PgStore::pool`] when no direct URL
    /// was given.
    #[must_use]
    pub const fn direct_pool(&self) -> &PgPool {
        &self.direct
    }

    /// The `statement_timeout` each statement of the ledger runs under, if any.
    #[must_use]
    pub const fn statement_timeout(&self) -> Option<Duration> {
        self.statement_timeout
    }

    /// Closes every connection of both pools and waits for them to close.
    pub async fn close(self) {
        self.direct.close().await;
        self.pool.close().await;
    }
}

async fn server_version_num(pool: &PgPool) -> Result<i32, Error> {
    sqlx::query_scalar("SELECT current_setting('server_version_num')::integer")
        .fetch_one(pool)
        .await
        .map_err(Error::Query)
}

/// The errors of `adam-treasury-pg`.
///
/// The messages are fixed text. The driver's error is the [`source`](std::error::Error::source), so a caller that
/// logs only the message logs no URL, no SQL and no value.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Connecting to the database failed.
    #[error("could not connect to PostgreSQL")]
    Connect(#[source] sqlx::Error),
    /// A statement failed.
    #[error("a PostgreSQL statement failed")]
    Query(#[source] sqlx::Error),
    /// A migration failed, or one applied earlier no longer matches its file.
    #[error("a PostgreSQL migration failed")]
    Migrate(#[source] sqlx::migrate::MigrateError),
    /// The database answered something no PostgreSQL answers.
    #[error("PostgreSQL gave an unexpected answer")]
    UnexpectedAnswer,
    /// The database holds currency or label numbers that the configuration does not list (ADR 0013). A number never
    /// changes meaning and is never reused, so the file must keep listing every number in use.
    #[error(
        "the database holds currency numbers {currencies:?} and label numbers {labels:?} that the configuration does not list"
    )]
    UnlistedNumbers {
        /// The currency numbers in use that the file does not list.
        currencies: Vec<i32>,
        /// The label numbers in use that the file does not list.
        labels: Vec<i32>,
    },
    /// The server is older than PostgreSQL 19, the minimum.
    #[error("PostgreSQL {version} is not supported: adam-treasury needs PostgreSQL 19 or later")]
    UnsupportedServer {
        /// The server's `server_version_num`.
        version: i32,
    },
}

impl Classify for Error {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Connect(source) | Self::Query(source) => class_of(source),
            Self::Migrate(
                sqlx::migrate::MigrateError::Execute(source)
                | sqlx::migrate::MigrateError::ExecuteMigration(source, _),
            ) => class_of(source),
            Self::Migrate(_) => ErrorClass::Internal,
            Self::UnexpectedAnswer
            | Self::UnsupportedServer { .. }
            | Self::UnlistedNumbers { .. } => ErrorClass::Internal,
        }
    }
}

/// The class of a driver error: what a caller should do about it.
pub(crate) fn class_of(error: &sqlx::Error) -> ErrorClass {
    match error {
        sqlx::Error::Io(_)
        | sqlx::Error::Tls(_)
        | sqlx::Error::PoolTimedOut
        | sqlx::Error::PoolClosed
        | sqlx::Error::WorkerCrashed => ErrorClass::Unavailable,
        sqlx::Error::Database(database) => match database.code() {
            Some(code) if is_transient_sqlstate(&code) => ErrorClass::Unavailable,
            _ => ErrorClass::Internal,
        },
        _ => ErrorClass::Internal,
    }
}

/// SQLSTATEs after which the same statement may succeed later: connection exceptions (class `08`), insufficient
/// resources (`53`) and operator intervention (`57P01` to `57P03`: shutdown, crash shutdown, cannot connect now).
fn is_transient_sqlstate(code: &str) -> bool {
    code.starts_with("08") || code.starts_with("53") || matches!(code, "57P01" | "57P02" | "57P03")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every file in `migrations/` is in [`MIGRATIONS`], in version order. A file left out never runs: no
    /// service and no database test would see it.
    #[test]
    fn every_migration_file_is_listed() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/migrations");
        let mut files: Vec<i64> = std::fs::read_dir(dir)
            .expect("the migrations folder")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .into_string()
                    .expect("UTF-8")
            })
            .filter(|name| name.ends_with(".sql"))
            .map(|name| {
                name.split('_')
                    .next()
                    .and_then(|version| version.parse().ok())
                    .unwrap_or_else(|| panic!("{name} starts with its version"))
            })
            .collect();
        files.sort_unstable();
        let listed: Vec<i64> = MIGRATIONS.iter().map(|(version, _, _)| *version).collect();
        assert!(listed.is_sorted(), "MIGRATIONS is in version order");
        assert_eq!(listed, files, "every file in migrations/ is in MIGRATIONS");
    }

    #[test]
    fn an_unreachable_database_is_unavailable() {
        let io = std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "refused");
        assert_eq!(
            Error::Connect(sqlx::Error::Io(io)).class(),
            ErrorClass::Unavailable
        );
        assert_eq!(
            Error::Query(sqlx::Error::PoolTimedOut).class(),
            ErrorClass::Unavailable
        );
        assert_eq!(
            Error::Query(sqlx::Error::PoolClosed).class(),
            ErrorClass::Unavailable
        );
    }

    #[test]
    fn a_bad_configuration_is_internal() {
        let error = Error::Connect(sqlx::Error::Configuration("bad url".into()));
        assert_eq!(error.class(), ErrorClass::Internal);
        assert_eq!(Error::UnexpectedAnswer.class(), ErrorClass::Internal);
    }

    #[test]
    fn transient_sqlstates() {
        for code in [
            "08000", "08006", "53100", "53300", "57P01", "57P02", "57P03",
        ] {
            assert!(is_transient_sqlstate(code), "{code}");
        }
        for code in ["23505", "23514", "42P01", "40001", "57014", "XX000"] {
            assert!(!is_transient_sqlstate(code), "{code}");
        }
    }

    #[test]
    fn the_message_never_holds_the_source() {
        let error = Error::Connect(sqlx::Error::Configuration(
            "postgres://user:hunter2@db/x".into(),
        ));
        assert_eq!(error.to_string(), "could not connect to PostgreSQL");
    }

    #[test]
    fn an_old_server_is_the_deployments_to_fix() {
        let error = Error::UnsupportedServer { version: 180_001 };
        assert_eq!(error.class(), ErrorClass::Internal);
        assert_eq!(
            error.to_string(),
            "PostgreSQL 180001 is not supported: adam-treasury needs PostgreSQL 19 or later"
        );
    }

    #[tokio::test]
    async fn a_malformed_url_is_a_connect_error() {
        let error = PgStore::connect("not a url").await.expect_err("malformed");
        assert!(matches!(error, Error::Connect(_)));
    }
}
