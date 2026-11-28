//! The pool as an executor that gives each statement its timeout (ADR 0010).
//!
//! A statement timeout cannot be a startup option or a session `SET`: PgBouncer in transaction mode drops the first and
//! hands the second to whichever server connection comes next. So with a timeout set, each statement runs in a
//! transaction that begins with `set_config('statement_timeout', …, true)`, which is `SET LOCAL`: it ends with the
//! transaction, and nothing of it is left on the connection. With no timeout the statement runs as it always did, on a
//! connection of the pool, with no transaction.

use std::time::Duration;

use futures_core::future::BoxFuture;
use futures_core::stream::BoxStream;
use futures_util::stream::{self, StreamExt};
use sqlx::postgres::{PgQueryResult, PgRow};
use sqlx::{Either, Error, Execute, Executor, PgPool, Postgres};

/// A pool whose statements run under `statement_timeout`, when one is set. `&Timed` is an [`Executor`], so a query is
/// run against it exactly as against a [`PgPool`].
#[derive(Clone, Debug)]
pub struct Timed {
    pool: PgPool,
    timeout: Option<Duration>,
}

impl Timed {
    pub(crate) const fn new(pool: PgPool, timeout: Option<Duration>) -> Self {
        Self { pool, timeout }
    }

    /// The pool underneath, for what must not run in a transaction or must read the pool itself.
    pub(crate) const fn raw(&self) -> &PgPool {
        &self.pool
    }
}

/// The value `set_config` takes: whole milliseconds, at least one (`0` would mean no timeout).
fn setting(timeout: Duration) -> String {
    format!("{}ms", timeout.as_millis().max(1))
}

type Items = Vec<Either<PgQueryResult, PgRow>>;

async fn collect(
    mut s: BoxStream<'_, Result<Either<PgQueryResult, PgRow>, Error>>,
) -> Result<Items, Error> {
    let mut out = Vec::new();
    while let Some(item) = s.next().await {
        out.push(item?);
    }
    Ok(out)
}

async fn rows<'q>(
    pool: PgPool,
    timeout: Option<Duration>,
    query: impl Execute<'q, Postgres> + 'q,
) -> Result<Items, Error> {
    match timeout {
        None => {
            let mut conn = pool.acquire().await?;
            collect((&mut *conn).fetch_many(query)).await
        }
        Some(timeout) => {
            let mut tx = pool.begin().await?;
            sqlx::query("SELECT set_config('statement_timeout', $1, true)")
                .bind(setting(timeout))
                .execute(&mut *tx)
                .await?;
            let out = collect((&mut *tx).fetch_many(query)).await?;
            tx.commit().await?;
            Ok(out)
        }
    }
}

impl<'c> Executor<'c> for &'c Timed {
    type Database = Postgres;

    fn fetch_many<'e, 'q: 'e, E>(
        self,
        query: E,
    ) -> BoxStream<'e, Result<Either<PgQueryResult, PgRow>, Error>>
    where
        'c: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        let (pool, timeout) = (self.pool.clone(), self.timeout);
        stream::once(async move { rows(pool, timeout, query).await })
            .flat_map(|result| match result {
                Ok(items) => stream::iter(items.into_iter().map(Ok)).boxed(),
                Err(error) => stream::iter([Err(error)]).boxed(),
            })
            .boxed()
    }

    fn fetch_optional<'e, 'q: 'e, E>(self, query: E) -> BoxFuture<'e, Result<Option<PgRow>, Error>>
    where
        'c: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        let (pool, timeout) = (self.pool.clone(), self.timeout);
        Box::pin(async move {
            let items = rows(pool, timeout, query).await?;
            Ok(items.into_iter().find_map(Either::right))
        })
    }

    fn prepare_with<'e>(
        self,
        sql: sqlx::SqlStr,
        parameters: &'e [sqlx::postgres::PgTypeInfo],
    ) -> BoxFuture<'e, Result<sqlx::postgres::PgStatement, Error>>
    where
        'c: 'e,
    {
        let pool = self.pool.clone();
        Box::pin(async move { pool.acquire().await?.prepare_with(sql, parameters).await })
    }

    #[doc(hidden)]
    fn describe<'e>(
        self,
        sql: sqlx::SqlStr,
    ) -> BoxFuture<'e, Result<sqlx::Describe<Postgres>, Error>>
    where
        'c: 'e,
    {
        let pool = self.pool.clone();
        Box::pin(async move { pool.acquire().await?.describe(sql).await })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;

    /// A pool of one connection, so every statement of a test runs on the same session, or `None` to skip.
    async fn one_connection() -> Option<PgPool> {
        let url = match std::env::var("OPENBILLING_TEST_DATABASE_URL") {
            Ok(url) if !url.trim().is_empty() => url,
            _ => {
                let required = std::env::var("OPENBILLING_TEST_REQUIRE_DB").is_ok_and(|v| v == "1");
                assert!(
                    !required,
                    "OPENBILLING_TEST_REQUIRE_DB=1 but OPENBILLING_TEST_DATABASE_URL is unset or empty"
                );
                eprintln!("skipped: OPENBILLING_TEST_DATABASE_URL is unset");
                return None;
            }
        };
        Some(
            PgPoolOptions::new()
                .max_connections(1)
                .connect(&url)
                .await
                .expect("connect"),
        )
    }

    async fn show(executor: impl Executor<'_, Database = Postgres>) -> String {
        sqlx::query_scalar("SELECT current_setting('statement_timeout')")
            .fetch_one(executor)
            .await
            .unwrap()
    }

    /// The timeout is the transaction's own: a slow statement is cut short with `query_canceled`, the statements
    /// in it see the setting, and the connection comes back with none (it is `SET LOCAL`).
    #[tokio::test]
    async fn the_timeout_is_set_local_to_each_statement() {
        let Some(pool) = one_connection().await else {
            return;
        };
        let timed = Timed::new(pool.clone(), Some(Duration::from_millis(250)));
        assert_eq!(show(&timed).await, "250ms");
        let error = sqlx::query("SELECT pg_sleep(5)")
            .execute(&timed)
            .await
            .unwrap_err();
        assert!(
            matches!(&error, Error::Database(d) if d.code().as_deref() == Some("57014")),
            "{error}"
        );
        // The same, only connection of the pool: nothing of it was left on the session.
        assert_eq!(show(&pool).await, "0");
        // Rows, several of them, come back through the same path.
        let rows: Vec<i32> = sqlx::query_scalar("SELECT generate_series(1, 3)")
            .fetch_all(&timed)
            .await
            .unwrap();
        assert_eq!(rows, [1, 2, 3]);
        assert!(
            sqlx::query_scalar::<_, i32>("SELECT 1 WHERE false")
                .fetch_optional(&timed)
                .await
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            sqlx::query_scalar::<_, i32>("SELECT 1 WHERE false")
                .fetch_one(&timed)
                .await,
            Err(Error::RowNotFound)
        ));
    }

    /// With no timeout the statement runs as before, and a slow one is not cut short.
    #[tokio::test]
    async fn with_no_timeout_a_statement_is_not_cut_short() {
        let Some(pool) = one_connection().await else {
            return;
        };
        let timed = Timed::new(pool, None);
        sqlx::query("SELECT pg_sleep(0.3)")
            .execute(&timed)
            .await
            .unwrap();
        assert_eq!(show(&timed).await, "0");
    }
}
