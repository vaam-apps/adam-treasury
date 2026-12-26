//! `adam-treasury serve`: connect, migrate, then run the API, the drain, the partition job, with a payment provider
//! the top-up reconciler and, with `price_book`, the price book file's watch until a signal:
//! Ctrl-C (`SIGINT`) or `SIGTERM`, the signal a container runtime sends to stop a container.

use std::sync::Arc;
use std::time::Duration;

use adam_treasury_core::{
    Classify, ErrorClass, LedgerStore, ReconcileSettings, RefuseWhen, reconcile_pending,
};
use adam_treasury_http::auth::{BearerAuth, RefuseAll};
use adam_treasury_http::{
    Services, garbage_collect_idempotency, prepare, router, router_trusting_headers,
};
use adam_treasury_jwt::JwtVerifier;
use adam_treasury_pg::{LedgerSettings, PgLedger, PgStore, Woken};
use adam_treasury_telemetry::{Counter, global};
use adam_treasury_vpay::VpayProvider;
use anyhow::{Context, Result};
use tracing::Instrument as _;

use crate::config::{PriceBookSettings, Settings};
use crate::price_book::{Outcome, Unreadable, Watch};
use crate::{ACCENT, WARN};

/// How many events one drain takes.
const DRAIN_BATCH: u32 = 500;
/// How long the drain waits for a notification before it polls anyway (ADR 0001, point 16).
const POLL: Duration = Duration::from_secs(5);
/// How often partitions are made ahead (ADR 0001, point 10).
const PARTITIONS_EVERY: Duration = Duration::from_secs(3600);
/// How often the expired idempotency records are deleted.
const IDEMPOTENCY_GC_EVERY: Duration = Duration::from_secs(3600);
/// How often the queue and pool gauges are read.
const SAMPLE_EVERY: Duration = Duration::from_secs(15);
/// How long the exporter may take to flush when the service stops.
const FLUSH: Duration = Duration::from_secs(5);

/// Counts an error of a loop by class and where it happened.
fn count_error(class: adam_treasury_core::ErrorClass, source: &'static str) {
    global().add(
        Counter::Errors,
        &[("class", class.as_str()), ("source", source)],
        1,
    );
}

/// Drains until a drain takes nothing, then waits for a wake-up or the poll. A failure is reported by its class
/// and retried after the poll: the table is the truth.
async fn drain_forever(ledger: PgLedger) {
    let mut wakeup = match ledger.wakeup().await {
        Ok(wakeup) => Some(wakeup),
        Err(error) => {
            anstream::eprintln!(
                "{WARN}adam-treasury:{WARN:#} no LISTEN connection ({}); polling only",
                error.class()
            );
            None
        }
    };
    loop {
        // One span per pass: the database calls it makes are its children.
        let pass = tracing::info_span!(
            "drain.cycle",
            treasury.batch.limit = u64::from(DRAIN_BATCH),
            treasury.events.decided = tracing::field::Empty,
            treasury.events.applied = tracing::field::Empty,
            treasury.events.refused = tracing::field::Empty,
        );
        match ledger.drain(DRAIN_BATCH).instrument(pass.clone()).await {
            Ok(report) if !report.decided.is_empty() => {
                pass.record("treasury.events.decided", report.decided.len() as u64);
                pass.record("treasury.events.applied", report.applied() as u64);
                pass.record(
                    "treasury.events.refused",
                    (report.decided.len() - report.applied()) as u64,
                );
                continue;
            }
            Ok(_) => {}
            Err(error) => {
                count_error(error.class(), "drain");
                tracing::warn!(
                    treasury.error.class = error.class().as_str(),
                    "drain failed"
                );
                anstream::eprintln!(
                    "{WARN}adam-treasury:{WARN:#} drain failed ({})",
                    error.class()
                );
            }
        }
        match wakeup.as_mut() {
            Some(wakeup) => match wakeup.wait(POLL).await {
                Ok(Woken::Notified | Woken::Polled) => {}
                Err(_) => tokio::time::sleep(POLL).await,
            },
            None => tokio::time::sleep(POLL).await,
        }
    }
}

/// Makes partitions ahead, then drops the expired ones (ADR 0001, point 10), every hour. Dropping is leader-safe:
/// the store's job takes an advisory lock, so on several instances one runs and the others do nothing. Only counts
/// are logged.
async fn partitions_forever(ledger: PgLedger) {
    // The first pass runs at once, in the background: a detach waits for every transaction on the table, and the
    // service must not wait for it to listen (a rolling restart would never become ready).
    let mut first = true;
    loop {
        if !first {
            tokio::time::sleep(PARTITIONS_EVERY).await;
        }
        first = false;
        let pass = tracing::info_span!("partitions.run");
        if let Err(error) = ledger.prepare_partitions().instrument(pass).await {
            count_error(error.class(), "partitions");
            tracing::warn!(
                treasury.error.class = error.class().as_str(),
                "preparing partitions failed"
            );
            anstream::eprintln!(
                "{WARN}adam-treasury:{WARN:#} preparing partitions failed ({})",
                error.class()
            );
        }
        let pass = tracing::info_span!("retention.run");
        match ledger.run_retention().instrument(pass).await {
            Ok(report) => {
                if !report.dropped.is_empty() {
                    anstream::eprintln!(
                        "{ACCENT}adam-treasury:{ACCENT:#} dropped {} expired usage partition(s)",
                        report.dropped.len()
                    );
                }
            }
            Err(error) => {
                count_error(error.class(), "retention");
                tracing::warn!(
                    treasury.error.class = error.class().as_str(),
                    "dropping expired partitions failed"
                );
                anstream::eprintln!(
                    "{WARN}adam-treasury:{WARN:#} dropping expired partitions failed ({})",
                    error.class()
                );
            }
        }
    }
}

/// Deletes the expired idempotency records every hour (the table is CrateStack's, and it never deletes them itself).
/// Deleting is idempotent, so several instances running it only share the work. Only counts are logged.
async fn idempotency_gc_forever(pool: cratestack::sqlx::PgPool) {
    loop {
        match garbage_collect_idempotency(&pool).await {
            Ok(0) => {}
            Ok(deleted) => {
                tracing::info!(deleted, "deleted expired idempotency records");
            }
            Err(_) => {
                count_error(ErrorClass::Unavailable, "idempotency_gc");
                tracing::warn!("deleting expired idempotency records failed");
                anstream::eprintln!(
                    "{WARN}adam-treasury:{WARN:#} deleting expired idempotency records failed"
                );
            }
        }
        tokio::time::sleep(IDEMPOTENCY_GC_EVERY).await;
    }
}

/// A spawned pass that is aborted when this handle is dropped, so that aborting [`reconcile_forever`] (a stop) cancels
/// the pass it is running instead of leaving it detached. The task is still its own, so a panic stays isolated.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> AbortOnDrop<T> {
    async fn join(&mut self) -> Result<T, tokio::task::JoinError> {
        (&mut self.0).await
    }
}

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Reads back the pending top-ups that are due, every `every` (ADR 0003, amended 2026-11-28): a paid top-up whose webhook
/// never came is found here. Safe on any number of instances: a claim takes each top-up for one caller. A failure of
/// a pass is counted and logged by class and retried at the next one; a top-up that could not be settled is read again
/// later. Only counts are logged.
async fn reconcile_forever(
    ledger: PgLedger,
    provider: VpayProvider,
    settings: ReconcileSettings,
    every: Duration,
) {
    loop {
        tokio::time::sleep(every).await;
        let pass = tracing::info_span!("reconcile.run");
        // Each pass is its own task: a panic in one (a bug, never a normal failure) is caught at the join, counted as
        // an error, and the next pass runs, so reconciliation does not silently end.
        let mut run = AbortOnDrop(tokio::spawn({
            let (ledger, provider, settings) = (ledger.clone(), provider.clone(), settings);
            async move {
                reconcile_pending(&ledger, &provider, &settings)
                    .instrument(pass)
                    .await
            }
        }));
        let result = match run.join().await {
            Ok(result) => result,
            Err(joined) => {
                global().add(Counter::TopUpsReconciled, &[("outcome", "error")], 1);
                count_error(ErrorClass::Internal, "reconcile");
                tracing::error!(
                    treasury.error.class = "internal",
                    panicked = joined.is_panic(),
                    "a reconciliation pass did not finish"
                );
                anstream::eprintln!(
                    "{WARN}adam-treasury:{WARN:#} a reconciliation pass did not finish; the next one runs on time"
                );
                continue;
            }
        };
        match result {
            Ok(report) => {
                for (outcome, n) in [
                    ("credited", report.credited + report.last.credited),
                    ("replayed", report.replayed + report.last.replayed),
                    ("pending", report.pending),
                    ("expired", report.last.pending),
                    ("not_ours", report.not_ours + report.last.not_ours),
                    ("canceled", report.canceled + report.last.canceled),
                    ("mismatch", report.mismatched + report.last.mismatched),
                    ("error", report.failed + report.last.failed),
                ] {
                    if n > 0 {
                        global().add(
                            Counter::TopUpsReconciled,
                            &[("outcome", outcome)],
                            u64::from(n),
                        );
                    }
                }
                // Every top-up moved to `expired` this pass: after a last read that found it pending, unread because the
                // provider said there is no such payment, or by the backstop.
                let expired = report.expired
                    + u64::from(report.last.pending)
                    + u64::from(report.expired_unread);
                if expired > 0 {
                    global().add(Counter::TopUpsExpired, &[], expired);
                }
                if let Some(class) = report.expire_error {
                    count_error(class, "reconcile");
                    tracing::warn!(
                        treasury.error.class = class.as_str(),
                        "expiring stale top-ups failed; the due ones were still read back"
                    );
                }
                let (credited, mismatched, failed) = (
                    report.credited + report.last.credited,
                    report.mismatched + report.last.mismatched,
                    report.failed + report.last.failed,
                );
                if credited + mismatched + failed + report.last.pending + report.expired_unread > 0
                {
                    anstream::eprintln!(
                        "{ACCENT}adam-treasury:{ACCENT:#} read back {} pending top-up(s): {credited} credited, {mismatched} differed, {failed} failed; {} expired after a last read, {} expired unread",
                        report.total(),
                        report.last.pending,
                        report.expired_unread
                    );
                }
            }
            Err(error) => {
                count_error(error.class(), "reconcile");
                tracing::warn!(
                    treasury.error.class = error.class().as_str(),
                    "reading back pending top-ups failed"
                );
                anstream::eprintln!(
                    "{WARN}adam-treasury:{WARN:#} reading back pending top-ups failed ({})",
                    error.class()
                );
            }
        }
    }
}

/// Loads the price book from its file at start and whenever its content changes (`price_book`), every `every`. The
/// load is `loadPriceList`'s, once-only by content hash in SQL (ADR 0004), so replicas and restarts load each content
/// once between them. A refused list is not tried again until the file changes, and the version in force stays; a
/// store that fails is tried again at the next tick. The service keeps serving and stays ready either way. Logs name
/// a version, a time, a class and a rule; never a price or the file's content.
async fn price_book_forever(ledger: PgLedger, settings: PriceBookSettings) {
    let mut watch = Watch::default();
    // The reason last said for an unreadable file: said once, not at every tick, until it changes or the file reads.
    let mut said: Option<Unreadable> = None;
    loop {
        let file = settings.file.clone();
        let read = tokio::task::spawn_blocking(move || crate::price_book::read(&file))
            .await
            .unwrap_or(Err(Unreadable::Failed));
        let pass = tracing::info_span!("price_book.run");
        let outcome = watch.tick(read, &ledger).instrument(pass).await;
        outcome.count(global());
        if !matches!(outcome, Outcome::Unreadable(_)) {
            said = None;
        }
        match &outcome {
            Outcome::Unchanged => {}
            Outcome::Loaded(loaded) => {
                tracing::info!("price book loaded from its file");
                anstream::eprintln!(
                    "{ACCENT}adam-treasury:{ACCENT:#} price book file loaded as version {}, in force from {}",
                    loaded.version,
                    loaded.effective_from
                );
            }
            Outcome::Replayed(loaded) => {
                tracing::debug!("price book file already loaded");
                anstream::eprintln!(
                    "adam-treasury: price book file is version {}, already loaded",
                    loaded.version
                );
            }
            Outcome::Refused(refused) => {
                let rule = refused.rule.map_or("none", |rule| rule.as_str());
                let at = refused
                    .position
                    .as_ref()
                    .map_or_else(String::new, |position| format!(" at {position}"));
                tracing::warn!(
                    treasury.error.class = refused.class.as_str(),
                    "price book file refused; the version in force stays"
                );
                anstream::eprintln!(
                    "{WARN}adam-treasury:{WARN:#} price book file refused ({}, rule {rule}){at}; the version in force \
                     stays, and the file is tried again when its content changes",
                    refused.class
                );
            }
            Outcome::Unreadable(why) => {
                if said != Some(*why) {
                    tracing::warn!("price book file could not be read");
                    anstream::eprintln!(
                        "{WARN}adam-treasury:{WARN:#} price book file {} could not be read: {}; read again every {}s",
                        settings.file.display(),
                        why.describe(),
                        settings.every.as_secs()
                    );
                    said = Some(*why);
                }
            }
            Outcome::Failed(class) => {
                count_error(*class, "price_book");
                tracing::warn!(
                    treasury.error.class = class.as_str(),
                    "loading the price book file failed"
                );
                anstream::eprintln!(
                    "{WARN}adam-treasury:{WARN:#} loading the price book file failed ({class}); tried again in {}s",
                    settings.every.as_secs()
                );
            }
        }
        tokio::time::sleep(settings.every).await;
    }
}

/// The stop signals, registered before `serve` says it is listening: a signal that arrives after that line must
/// find its handler installed, or the default action would end the process without a clean stop.
struct StopSignals {
    #[cfg(unix)]
    terminate: Option<tokio::signal::unix::Signal>,
}

impl StopSignals {
    fn register() -> Self {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let terminate = match signal(SignalKind::terminate()) {
                Ok(terminate) => Some(terminate),
                Err(_) => {
                    anstream::eprintln!(
                        "{WARN}adam-treasury:{WARN:#} no SIGTERM handler; stopping on Ctrl-C only"
                    );
                    None
                }
            };
            Self { terminate }
        }
        #[cfg(not(unix))]
        {
            Self {}
        }
    }

    /// Resolves on Ctrl-C (`SIGINT`) or, on Unix, `SIGTERM`. Kubernetes stops a pod with `SIGTERM`, and a process
    /// that is PID 1 in its container ignores a signal it has no handler for: without this, a pod would wait out its
    /// grace period and be killed, never draining its connections.
    async fn wait(self) {
        #[cfg(unix)]
        if let Some(mut terminate) = self.terminate {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Reads the queue and pool gauges now and then.
async fn sample_forever(ledger: PgLedger) {
    loop {
        ledger.sample_metrics().await;
        tokio::time::sleep(SAMPLE_EVERY).await;
    }
}

pub async fn serve(settings: Settings) -> Result<()> {
    let telemetry = start_telemetry(&settings)?;
    let result = run(settings).await;
    // On every way out, a refusal at start included: what was queued is flushed, and the metrics go out once more.
    if let Some(telemetry) = telemetry {
        telemetry.shutdown(FLUSH).await;
    }
    result
}

fn start_telemetry(settings: &Settings) -> Result<Option<adam_treasury_telemetry::Guard>> {
    // Telemetry first (the caller), so the start-up work is traced too. Off unless an endpoint is set; the metrics
    // registry records either way and costs a lock and an add.
    let Some(otel) = &settings.otel else {
        return Ok(None);
    };
    let guard = adam_treasury_telemetry::start(otel, global())
        .context("starting the OpenTelemetry exporter")?;
    anstream::eprintln!(
        "{ACCENT}adam-treasury:{ACCENT:#} exporting OpenTelemetry (traces {}, metrics {}, logs {})",
        otel.signals.traces,
        otel.signals.metrics,
        otel.signals.logs
    );
    Ok(Some(guard))
}

async fn run(settings: Settings) -> Result<()> {
    // The URL is never in an error: adam-treasury-pg's errors are fixed text.
    let store = PgStore::connect_pooled(
        settings.database_url.expose(),
        settings
            .database_direct_url
            .as_ref()
            .map(|url| url.expose()),
        settings.pool,
    )
    .await
    .context("connecting to PostgreSQL")?;
    anstream::eprintln!(
        "{ACCENT}adam-treasury:{ACCENT:#} database pool: at most {}, at least {} connections; {}",
        settings.pool.max_connections,
        settings.pool.min_connections,
        if settings.database_direct_url.is_some() {
            "migrations, advisory locks and LISTEN on the direct URL"
        } else {
            "no direct URL: the one URL carries migrations, advisory locks and LISTEN, so it must not be a transaction-mode pooler"
        }
    );
    // The migration that numbers the currencies and labels converts the rows already there with the file's numbers.
    store
        .migrate(&settings.ledger)
        .await
        .context("applying the migrations")?;
    let ledger = PgLedger::new(
        &store,
        LedgerSettings {
            retention_margin: settings.retention_margin,
            retention_timeout: settings.retention_timeout,
            unrecorded_top_ups: settings.unrecorded_top_ups,
            ..LedgerSettings::default()
        },
        settings.ledger.clone(),
    );
    // Fail closed: a number in use that the file no longer lists would be a currency or a label with no name.
    ledger
        .verify_config()
        .await
        .context("checking the configuration against the database")?;
    anstream::eprintln!(
        "{ACCENT}adam-treasury:{ACCENT:#} {} currencies ({}), {} labels, drawn {}",
        settings.ledger.currencies().len(),
        settings
            .ledger
            .currencies()
            .iter()
            .map(|c| format!("{}={}", c.number, c.code))
            .collect::<Vec<_>>()
            .join(" "),
        settings.ledger.labels().len(),
        settings
            .ledger
            .labels()
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>()
            .join(" then ")
    );
    ledger
        .prepare_partitions()
        .await
        .context("preparing partitions")?;
    prepare(store.pool())
        .await
        .map_err(|_| anyhow::anyhow!("creating CrateStack's idempotency table failed"))?;
    let provider = settings
        .vpay
        .map(VpayProvider::new)
        .transpose()
        .context("the vpay configuration")?;
    if provider.is_none() {
        anstream::eprintln!(
            "{WARN}adam-treasury:{WARN:#} no payment provider configured; top-ups and webhooks answer 503"
        );
    }
    let reconciler = provider.clone().map(|provider| {
        anstream::eprintln!(
            "{ACCENT}adam-treasury:{ACCENT:#} pending top-ups are read back every {}s once {}s old, until {}s old; a succeeded payment with no recorded top-up is {}",
            settings.reconcile_every.as_secs(),
            settings.reconcile.pending_after.as_secs(),
            settings.reconcile.stop_after.as_secs(),
            settings.unrecorded_top_ups.as_str()
        );
        (provider, settings.reconcile, settings.reconcile_every)
    });
    if let Some(book) = &settings.price_book {
        anstream::eprintln!(
            "{ACCENT}adam-treasury:{ACCENT:#} the price book is loaded from {} at start and when its content changes, read every {}s; loadPriceList still works",
            book.file.display(),
            book.every.as_secs()
        );
    }
    let allowed = settings.allowed;
    anstream::eprintln!(
        "{ACCENT}adam-treasury:{ACCENT:#} usage partitions are dropped {} days after the window",
        settings.retention_margin.days()
    );
    anstream::eprintln!(
        "{ACCENT}adam-treasury:{ACCENT:#} getAllowed refuses on debt_limit {}, balance {}, member_cap {}, budget_cap {}",
        allowed.debt_limit.as_str(),
        allowed.balance.as_str(),
        allowed.member_cap.as_str(),
        allowed.budget_cap.as_str()
    );
    if allowed.budget_cap == RefuseWhen::Never {
        anstream::eprintln!(
            "{WARN}adam-treasury:{WARN:#} a budget's cap refuses nobody (allowed.budget_cap: never): an owner can be debited past \
             the amount they agreed to"
        );
    }
    let services = Arc::new(Services {
        ledger: ledger.clone(),
        provider,
        allowed,
        config: settings.ledger.clone(),
    });
    let app = match (settings.trusted_headers, settings.auth) {
        (Some(names), _) => {
            anstream::eprintln!(
                "{WARN}adam-treasury:{WARN:#} /v1 verifies no token (auth.mode: headers): every caller that reaches it \
                 is trusted, so only a NetworkPolicy or mTLS may decide who connects; the person comes from {} and {}",
                names.owner(),
                names.subject()
            );
            if settings.operator_subjects.is_empty() {
                anstream::eprintln!(
                    "{WARN}adam-treasury:{WARN:#} no operator subject is configured (auth.operator_subjects): every operator \
                     procedure answers 403 in the headers mode"
                );
            } else {
                anstream::eprintln!(
                    "{ACCENT}adam-treasury:{ACCENT:#} {} operator subject(s) in the headers mode; every other caller is a producer",
                    settings.operator_subjects.len()
                );
            }
            router_trusting_headers(
                services,
                store.pool().clone(),
                names,
                settings.operator_subjects,
                settings.budget_subjects,
            )
        }
        (None, Some(config)) => {
            let verifier =
                JwtVerifier::new(config).context("the token verifier's configuration")?;
            let keys = verifier
                .config()
                .issuer_internal
                .as_deref()
                .map_or_else(String::new, |internal| {
                    format!(", keys from {internal} (internal)")
                });
            anstream::eprintln!(
                "{ACCENT}adam-treasury:{ACCENT:#} /v1 accepts the bearer tokens of {} for the audience {}{keys}",
                verifier.config().issuer,
                verifier.config().audience
            );
            router(services, store.pool().clone(), BearerAuth::new(verifier))
        }
        (None, None) => {
            anstream::eprintln!(
                "{WARN}adam-treasury:{WARN:#} no token issuer configured; every /v1 call answers 401 \
                 (set auth.issuer and auth.audience in the configuration file)"
            );
            router(services, store.pool().clone(), BearerAuth::new(RefuseAll))
        }
    };
    // The public catalogue (ADR 0015): merged beside the API, outside its bearer check.
    anstream::eprintln!(
        "{ACCENT}adam-treasury:{ACCENT:#} the API catalogue is at {}",
        settings.catalog.url()
    );
    let app = app.merge(settings.catalog.router());

    let stop = StopSignals::register();
    let drain = tokio::spawn(drain_forever(ledger.clone()));
    let partitions = tokio::spawn(partitions_forever(ledger.clone()));
    let reconcile = reconciler.map(|(provider, reconcile, every)| {
        tokio::spawn(reconcile_forever(
            ledger.clone(),
            provider,
            reconcile,
            every,
        ))
    });
    let price_book = settings
        .price_book
        .map(|book| tokio::spawn(price_book_forever(ledger.clone(), book)));
    let idempotency_gc = tokio::spawn(idempotency_gc_forever(store.pool().clone()));
    let sampler = tokio::spawn(sample_forever(ledger));

    let listener = tokio::net::TcpListener::bind(settings.listen)
        .await
        .with_context(|| format!("listening on {}", settings.listen))?;
    anstream::eprintln!(
        "{ACCENT}adam-treasury:{ACCENT:#} listening on {}",
        settings.listen
    );
    cratestack::axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(stop.wait())
    .await
    .context("serving")?;
    // The drain holds a LISTEN connection for as long as it runs, and closing the pool waits for every connection
    // to come back: stop both loops first. A drain cut short rolls its transaction back; the table is the truth.
    drain.abort();
    partitions.abort();
    sampler.abort();
    idempotency_gc.abort();
    if let Some(reconcile) = &reconcile {
        reconcile.abort();
    }
    if let Some(price_book) = &price_book {
        price_book.abort();
    }
    let _ = drain.await;
    let _ = partitions.await;
    let _ = sampler.await;
    let _ = idempotency_gc.await;
    if let Some(reconcile) = reconcile {
        let _ = reconcile.await;
    }
    if let Some(price_book) = price_book {
        let _ = price_book.await;
    }
    store.close().await;
    Ok(())
}
