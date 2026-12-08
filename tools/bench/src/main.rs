//! The load driver of `tools/bench/usage.sh`. It talks to a running `adam-treasury serve` in the headers auth mode,
//! only through the public API, and prints one JSON line per phase: throughput and latency percentiles.
//!
//! No state is shared between workers: each one owns its slice of the work and returns its own latencies.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};

#[derive(Parser)]
#[command(
    name = "usage-bench",
    about = "Drives adam-treasury's API and reports throughput and latency (JSON, one line)"
)]
struct Cli {
    /// The service, for example http://127.0.0.1:18090. Several, comma-separated: call `i` goes to service `i` modulo
    /// their number.
    #[arg(long)]
    url: String,
    /// The owners are named `<prefix>-owner-NNNN`.
    #[arg(long, default_value = "bench")]
    prefix: String,
    /// How many owners there are.
    #[arg(long, default_value_t = 100)]
    owners: usize,
    #[command(subcommand)]
    phase: Phase,
}

#[derive(Subcommand)]
enum Phase {
    /// Open one account per owner and grant it credit.
    Seed {
        /// Credit per owner, in micro-units.
        #[arg(long, default_value_t = 1_000_000_000_000)]
        credit_micros: i64,
    },
    /// `recordUsage`: `events` events in batches of `batch`, `concurrency` calls at a time.
    Write {
        #[arg(long)]
        events: usize,
        /// Events per call; the API takes 1 to 1 000.
        #[arg(long, default_value_t = 100)]
        batch: usize,
        #[arg(long)]
        concurrency: usize,
        /// Micro-units per event.
        #[arg(long, default_value_t = 1000)]
        amount_micros: i64,
        /// The occurrence time of every event, `YYYY-MM-DDTHH:MM:SS.000000Z`, inside the intake window.
        #[arg(long)]
        occurred_at: String,
    },
    /// `getAllowed`: `requests` calls, `concurrency` at a time, over the owners in turn.
    Read {
        #[arg(long)]
        requests: usize,
        #[arg(long)]
        concurrency: usize,
    },
}

fn owner(prefix: &str, i: usize) -> String {
    format!("{prefix}-owner-{i:04}")
}

/// One call of a procedure; returns how long it took, or the refusal.
async fn call(
    http: &reqwest::Client,
    url: &str,
    procedure: &str,
    args: &Value,
    key: Option<&str>,
    who: Option<&str>,
) -> Result<Duration> {
    let mut request = http
        .post(format!("{url}/v1/$procs/{procedure}"))
        .header("content-type", "application/json")
        .body(json!({ "args": args }).to_string());
    if let Some(key) = key {
        request = request.header("idempotency-key", key);
    }
    if let Some(who) = who {
        request = request
            .header("x-account-id", who)
            .header("x-edge-sub", "member-bench");
    }
    let started = Instant::now();
    let answer = request.send().await.context("the call failed")?;
    let status = answer.status();
    let body = answer.text().await.context("the answer was cut off")?;
    let took = started.elapsed();
    if !status.is_success() {
        let shown: String = body.chars().take(300).collect();
        bail!("{procedure} answered {status}: {shown}");
    }
    Ok(took)
}

/// Runs `jobs` closures-by-index on `concurrency` tasks; worker `w` takes the jobs `w`, `w + concurrency`, ...
async fn run<F, Fut>(jobs: usize, concurrency: usize, job: F) -> Result<(Vec<Duration>, Duration)>
where
    F: Fn(usize) -> Fut + Clone + Send + 'static,
    Fut: std::future::Future<Output = Result<Duration>> + Send + 'static,
{
    let started = Instant::now();
    let workers: Vec<_> = (0..concurrency.max(1))
        .map(|w| {
            let job = job.clone();
            let step = concurrency.max(1);
            tokio::spawn(async move {
                let mut took = Vec::new();
                let mut i = w;
                while i < jobs {
                    took.push(job(i).await?);
                    i += step;
                }
                anyhow::Ok(took)
            })
        })
        .collect();
    let mut all = Vec::with_capacity(jobs);
    for worker in workers {
        all.extend(worker.await.context("a worker stopped")??);
    }
    Ok((all, started.elapsed()))
}

fn percentile(sorted: &[Duration], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    // Nearest rank.
    let rank = (p / 100.0 * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted[rank.min(sorted.len()) - 1].as_secs_f64() * 1000.0
}

fn report(
    phase: &str,
    events: usize,
    mut took: Vec<Duration>,
    elapsed: Duration,
    concurrency: usize,
) -> Value {
    took.sort();
    let secs = elapsed.as_secs_f64();
    json!({
        "phase": phase,
        "concurrency": concurrency,
        "requests": took.len(),
        "events": events,
        "elapsed_s": (secs * 1000.0).round() / 1000.0,
        "events_per_s": (events as f64 / secs).round() as u64,
        "requests_per_s": (took.len() as f64 / secs * 10.0).round() / 10.0,
        "p50_ms": (percentile(&took, 50.0) * 100.0).round() / 100.0,
        "p95_ms": (percentile(&took, 95.0) * 100.0).round() / 100.0,
        "p99_ms": (percentile(&took, 99.0) * 100.0).round() / 100.0,
        "max_ms": (percentile(&took, 100.0) * 100.0).round() / 100.0,
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    // reqwest is built without a crypto provider of its own; rustls uses ring.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cli = Cli::parse();
    if cli.owners == 0 {
        bail!("--owners must be at least 1");
    }
    let http = reqwest::Client::builder()
        .pool_max_idle_per_host(256)
        .build()
        .context("cannot build the HTTP client")?;
    let urls: Vec<String> = cli
        .url
        .split(',')
        .map(|u| u.trim().to_owned())
        .filter(|u| !u.is_empty())
        .collect();
    if urls.is_empty() {
        bail!("--url names no service");
    }
    let (prefix, owners) = (cli.prefix, cli.owners);

    let line = match cli.phase {
        Phase::Seed { credit_micros } => {
            let (took, elapsed) = run(owners, 16, {
                let (http, urls, prefix) = (http.clone(), urls.clone(), prefix.clone());
                move |i| {
                    let (http, urls, prefix) = (http.clone(), urls.clone(), prefix.clone());
                    async move {
                        let who = owner(&prefix, i);
                        let open = json!({"accountId": format!("{prefix}-acct-{i:04}"), "owner": who,
                            "currency": "EUR", "label": "main"});
                        let grant = json!({"creditId": format!("{prefix}-credit-{i:04}"), "source": "adjustment",
                            "owner": who, "currency": "EUR", "label": "main",
                            "amountMicros": credit_micros.to_string()});
                        let a = call(&http, &urls[i % urls.len()], "openAccount", &open, Some(&format!("{prefix}-open-{i:04}")), None).await?;
                        let b = call(&http, &urls[i % urls.len()], "grantCredit", &grant, Some(&format!("{prefix}-grant-{i:04}")), None).await?;
                        Ok(a + b)
                    }
                }
            })
            .await?;
            report("seed", owners, took, elapsed, 16)
        }
        Phase::Write {
            events,
            batch,
            concurrency,
            amount_micros,
            occurred_at,
        } => {
            if batch == 0 || batch > 1000 {
                bail!("--batch is 1 to 1000");
            }
            let batches = events.div_ceil(batch);
            let (took, elapsed) = run(batches, concurrency, {
                let (http, urls, prefix) = (http.clone(), urls.clone(), prefix.clone());
                move |b| {
                    let (http, urls, prefix, occurred_at) =
                        (http.clone(), urls.clone(), prefix.clone(), occurred_at.clone());
                    async move {
                        // A batch belongs to one owner (the owner header); the batches go round the owners.
                        let who = owner(&prefix, b % owners);
                        let first = b * batch;
                        let last = ((b + 1) * batch).min(events);
                        let list: Vec<Value> = (first..last)
                            .map(|n| {
                                json!({"eventId": format!("{prefix}-ev-{n:09}"), "owner": who,
                                    "member": "member-bench", "currency": "EUR",
                                    "amountMicros": amount_micros.to_string(), "occurredAt": occurred_at})
                            })
                            .collect();
                        call(&http, &urls[b % urls.len()], "recordUsage", &json!({ "events": list }),
                            Some(&format!("{prefix}-key-{b:09}")), Some(&who)).await
                    }
                }
            })
            .await?;
            report("write", events, took, elapsed, concurrency)
        }
        Phase::Read {
            requests,
            concurrency,
        } => {
            let (took, elapsed) = run(requests, concurrency, {
                let (http, urls, prefix) = (http.clone(), urls.clone(), prefix.clone());
                move |i| {
                    let (http, urls, prefix) = (http.clone(), urls.clone(), prefix.clone());
                    async move {
                        let who = owner(&prefix, i % owners);
                        let args =
                            json!({"owner": who, "currency": "EUR", "member": "member-bench"});
                        call(
                            &http,
                            &urls[i % urls.len()],
                            "getAllowed",
                            &args,
                            None,
                            Some(&who),
                        )
                        .await
                    }
                }
            })
            .await?;
            report("read", requests, took, elapsed, concurrency)
        }
    };
    println!("{line}");
    Ok(())
}
