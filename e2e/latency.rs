//! Scenario: the API answers in under a second (ADR 0009). Every `/v1` route, read and write, is called many times at
//! once on a deployment seeded with a realistic volume: 40 owners with two accounts each, a price book, tens of
//! thousands of usage events drained into the ledger, credits, and a month of older history. Each call is timed by
//! the client, which measures more than the server does (the socket, the client's own queue), so the p99 it finds is a
//! safe upper bound of the server's `http_server_request_duration_seconds`. The test fails when any route's p99 is one
//! second or more, and prints the table of p50, p95 and p99 per route.
//!
//! The routes run as one shuffled mix, so a read competes with writes and with the drain, as it would in service. The
//! suite runs the server as a debug build, which is slower than a release one: a pass here is a pass with room to
//! spare.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use openbilling_core::{Amount, CreditId, RefundStatus};
use openbilling_testkit::payments::{Alteration, ProviderFixture};
use openbilling_vpay::stand_in;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::payments::vpay_env;
use crate::support::{DAY, Deployment, SECOND, TempDir, Who, now, plus, priced, raw, text};

/// The requirement (the owner's, 2026-11-28): every route answers in under a second, p99.
const BUDGET: Duration = Duration::from_secs(1);
const OWNERS: usize = 40;
const MEMBERS: usize = 10;
/// Events sent through the API (the intake window is seven days), and rows of older history written beside them.
const API_EVENTS: usize = 40_000;
const RAW_EVENTS: usize = 3_000;
const HISTORY_ROWS: usize = 1_000_000;
/// Credits of other owners, written beside the history: the credits reads must not grow with them.
const HISTORY_CREDITS: usize = 200_000;
/// Calls at once, and calls per route (a p99 over 400 is its fourth slowest; the admin routes get fewer).
const IN_FLIGHT: usize = 32;
const READS: usize = 400;
const WRITES: usize = 250;
const RARE: usize = 100;

fn owner(i: usize) -> String {
    format!("tenant-lat-{i:02}")
}

fn account(i: usize, label: &str) -> String {
    format!("acct-lat-{i:02}-{label}")
}

/// One call to make: the route it belongs to in the table, how, as whom, and the statuses that count as an answer.
struct Call {
    route: &'static str,
    request: Request,
    token: String,
    ok: &'static [u16],
}

enum Request {
    Get(String),
    Procedure {
        name: &'static str,
        key: Option<String>,
        args: Value,
    },
    Webhook {
        body: Vec<u8>,
        signature: String,
    },
}

/// A tiny deterministic generator, so a run is the same run: nothing here needs randomness's quality.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next()).unwrap() % n
    }
}

fn price_list(effective_from: &str) -> String {
    format!(
        "effective_from: \"{effective_from}\"\n\
         meters:\n\
         \x20 - name: tokens.input\n    unit: token\n    dimensions: [model]\n\
         \x20 - name: tokens.output\n    unit: token\n    dimensions: [model]\n\
         \x20 - name: compute.seconds\n    unit: second\n\
         prices:\n\
         \x20 - meter: tokens.input\n    currency: EUR\n    dimensions: {{ model: example-small }}\n    price_micros: 250\n    per: 1000\n\
         \x20 - meter: tokens.output\n    currency: EUR\n    dimensions: {{ model: example-small }}\n    price_micros: 1000\n    per: 1000\n\
         \x20 - meter: compute.seconds\n    currency: EUR\n    price_micros: 40\n    per: 1\n"
    )
}

fn top_up(owner: &str, key: &str) -> Value {
    json!({"key": key, "owner": owner, "currency": "EUR", "label": "main", "amountMicros": "12340000",
           "successUrl": "https://service.example/paid", "cancelUrl": "https://service.example/cancel"})
}

/// The `q`-quantile of sorted durations, by nearest rank.
fn quantile(sorted: &[Duration], q: f64) -> Duration {
    let rank = (q * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

#[tokio::test(flavor = "multi_thread")]
async fn the_api_answers_every_route_in_under_a_second_at_the_99th_percentile() {
    if crate::support::database_url().is_none() {
        return;
    }
    let fixture = stand_in::fixture().await;
    let files = TempDir::new();
    let extra = vpay_env(&fixture, &files);
    let Some(deployment) = Deployment::start(1, &extra).await else {
        return;
    };
    let d = Arc::new(deployment);
    d.configure().await;

    // ---- Seed: owners with two accounts and credit, a price book, usage drained into the ledger ----
    for i in 0..OWNERS {
        for label in ["main", "promo"] {
            d.write(
                "openAccount",
                Who::Operator,
                json!({"accountId": account(i, label), "owner": owner(i), "currency": "EUR", "label": label}),
            )
            .await
            .ok();
        }
        // The first few owners hold little, so their usage is debt: both sides of every check are in the data.
        let amount: i64 = if i < 5 { 100_000 } else { 50_000_000 };
        d.grant("adjustment", &format!("adj-lat-{i:02}"), &owner(i), amount)
            .await;
        d.grant(
            "promotion",
            &format!("promo-lat-{i:02}"),
            &owner(i),
            1_000_000,
        )
        .await;
        d.write(
            "setDebtLimit",
            Who::Operator,
            json!({"owner": owner(i), "currency": "EUR", "limitMicros": "5000000"}),
        )
        .await
        .ok();
        d.write(
            "setMemberCap",
            Who::Operator,
            json!({"owner": owner(i), "currency": "EUR", "member": "member-1", "capMicros": "2000000"}),
        )
        .await
        .ok();
    }
    let from = plus(now(), 5 * SECOND);
    let yaml = price_list(&text(from));
    d.write("loadPriceList", Who::Operator, json!({ "yaml": yaml }))
        .await
        .ok();

    // Forty thousand priced events over the last five days, and raw ones from the price list's start.
    let t = now();
    let mut sent = 0usize;
    for chunk in (0..API_EVENTS).collect::<Vec<_>>().chunks(1_000) {
        let events: Vec<Value> = chunk
            .iter()
            .map(|n| {
                let at = plus(
                    t,
                    -((i64::try_from(n % 5).unwrap()) * DAY)
                        - i64::try_from(n % 80_000).unwrap() * SECOND,
                );
                priced(
                    &format!("lat-{n:06}"),
                    &owner(n % OWNERS),
                    &format!("member-{}", n % MEMBERS),
                    100 + i64::try_from(n % 900).unwrap(),
                    at,
                )
            })
            .collect();
        sent += d.usage(events).await.ok().body["accepted"]
            .as_u64()
            .unwrap() as usize;
    }
    for chunk in (0..RAW_EVENTS).collect::<Vec<_>>().chunks(500) {
        let events: Vec<Value> = chunk
            .iter()
            .map(|n| {
                let (meter, quantity, dims): (&str, i64, Vec<(&str, &str)>) = match n % 3 {
                    0 => (
                        "tokens.input",
                        1_000 + i64::try_from(*n).unwrap(),
                        vec![("model", "example-small")],
                    ),
                    1 => (
                        "tokens.output",
                        500 + i64::try_from(*n).unwrap(),
                        vec![("model", "example-small")],
                    ),
                    _ => (
                        "compute.seconds",
                        1 + i64::try_from(n % 30).unwrap(),
                        vec![],
                    ),
                };
                raw(
                    &format!("lat-raw-{n:06}"),
                    &owner(n % OWNERS),
                    &format!("member-{}", n % MEMBERS),
                    meter,
                    quantity,
                    &dims,
                    plus(from, SECOND + i64::try_from(*n).unwrap()),
                )
            })
            .collect();
        sent += d.raw_usage(events).await.ok().body["accepted"]
            .as_u64()
            .unwrap() as usize;
    }
    assert_eq!(sent, API_EVENTS + RAW_EVENTS);
    d.wait_decided(u64::try_from(sent).unwrap(), Duration::from_secs(600))
        .await;

    // A month of older history. The intake window is seven days, so older usage cannot come through the API: it is
    // written straight into the outcomes, the one table the reads over a month ask, as applied. This is the only
    // write that is not the API's.
    let admin = sqlx::PgPool::connect(&d.database_url).await.unwrap();
    sqlx::query(
        "INSERT INTO ob_event_outcome (event_id, occurred_on, occurred_at, owner, currency, member, amount, state) \
         SELECT 'hist-' || g, ob_utc_day(at), at, 'tenant-lat-' || lpad((g % $2)::text, 2, '0'), 'EUR', \
                'member-' || (g % 10), 100 + (g % 900), 'applied' \
         FROM generate_series(1, $1::int) g, \
              LATERAL (SELECT now() - ((8 + g % 30) * interval '1 day') - (g % 86400) * interval '1 second' AS at) x",
    )
    .bind(i32::try_from(HISTORY_ROWS).unwrap())
    .bind(i32::try_from(OWNERS).unwrap())
    .execute(&admin)
    .await
    .unwrap();
    // Credits of 2 000 other owners, as old as the history (a credit books a transaction: they share one).
    sqlx::query(
        "INSERT INTO ob_account (account_id, owner, currency, label) \
         SELECT 'acct-hist-' || g, 'tenant-hist-' || g, 'EUR', 'main' FROM generate_series(1, 2000) g",
    )
    .execute(&admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ob_credit (source, credit_id, account_id, amount, txn_id, created_at) \
         SELECT 'adjustment', 'hist-' || g, 'acct-hist-' || (1 + g % 2000), 1000, (SELECT txn_id FROM ob_txn LIMIT 1), \
                now() - (g % 2_000_000) * interval '1 second' \
         FROM generate_series(1, $1::int) g",
    )
    .bind(i32::try_from(HISTORY_CREDITS).unwrap())
    .execute(&admin)
    .await
    .unwrap();
    // What autovacuum does within a minute of a load this size.
    sqlx::query("VACUUM ANALYZE").execute(&admin).await.unwrap();

    // ---- Pools the calls draw from ----
    let operator = d.issuer.token("ops-console", &["operator"]);
    let producer = d.producer_token();
    let owner_tokens: Vec<String> = (0..OWNERS)
        .map(|i| d.issuer.token(&owner(i), &[]))
        .collect();
    let mut lots: Vec<(usize, String)> = Vec::new();
    for (i, token) in owner_tokens.iter().enumerate() {
        let page = d
            .get(
                &format!("/v1/lots?accountId={}&limit=10", account(i, "main")),
                Who::Token(token),
            )
            .await
            .ok();
        for lot in page.body["items"].as_array().unwrap() {
            lots.push((i, lot["lotId"].as_str().unwrap().to_owned()));
        }
    }
    assert!(!lots.is_empty());

    // Payments: paid and credited (for the read-back, the webhook and the refunds), and altered ones to resolve.
    let paid_for = |owner_index: usize, key: String| {
        let d = Arc::clone(&d);
        async move {
            let started = d
                .write(
                    "startTopUp",
                    Who::Owner(&owner(owner_index)),
                    top_up(&owner(owner_index), &key),
                )
                .await
                .ok();
            CreditId::new(started.body["payment"].as_str().unwrap()).unwrap()
        }
    };
    let mut paid: Vec<CreditId> = Vec::new();
    for n in 0..30 {
        let payment = paid_for(5 + n, format!("lat-paid-{n}")).await;
        fixture.pay(&payment).await;
        d.write(
            "reconcilePayment",
            Who::Operator,
            json!({"id": payment.as_str()}),
        )
        .await
        .ok();
        paid.push(payment);
    }
    let mut refunds: Vec<CreditId> = Vec::new();
    for payment in paid.iter().take(20) {
        refunds.push(
            fixture
                .refund(
                    payment,
                    Amount::from_micros(10_000).unwrap(),
                    RefundStatus::Succeeded,
                )
                .await,
        );
    }
    let mut mismatched: Vec<CreditId> = Vec::new();
    for n in 0..15 {
        let payment = paid_for(5 + n, format!("lat-altered-{n}")).await;
        fixture.alter(&payment, Alteration::Amount).await;
        fixture.pay(&payment).await;
        let hook = fixture.payment_webhook(&payment, now());
        let signature = hook.headers.all("vpay-signature").next().map(str::to_owned);
        d.webhook(hook.body, signature.as_deref()).await.ok();
        mismatched.push(payment);
    }

    // ---- The calls ----
    let (year, month, _) = now().utc_day().ymd();
    let (last_year, last_month) = if month == 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    };
    let mut rng = Lcg(0x5eed);
    let mut calls: Vec<Call> = Vec::new();
    let mut counter = 0usize;
    let mut uniq = |prefix: &str| {
        counter += 1;
        format!("{prefix}-{counter:06}")
    };

    for n in 0..READS {
        let i = rng.below(OWNERS);
        let t = owner_tokens[i].clone();
        let get = |route, path: String, token: &String| Call {
            route,
            request: Request::Get(path),
            token: token.clone(),
            ok: &[200],
        };
        let procedure = |route, name, args: Value, token: &String| Call {
            route,
            request: Request::Procedure {
                name,
                key: None,
                args,
            },
            token: token.clone(),
            ok: &[200],
        };
        calls.push(get(
            "GET /v1/accounts",
            format!("/v1/accounts?owner={}", owner(i)),
            &t,
        ));
        calls.push(get(
            "GET /v1/accounts/{id}",
            format!(
                "/v1/accounts/{}",
                account(i, if n % 2 == 0 { "main" } else { "promo" })
            ),
            &t,
        ));
        calls.push(get(
            "GET /v1/lots",
            format!("/v1/lots?accountId={}&limit=50", account(i, "main")),
            &t,
        ));
        let (li, lot) = &lots[rng.below(lots.len())];
        calls.push(get(
            "GET /v1/lots/{id}",
            format!("/v1/lots/{lot}"),
            &owner_tokens[*li],
        ));
        calls.push(get(
            "GET /v1/usage_outcomes (owner)",
            format!("/v1/usage_outcomes?owner={}&limit=100", owner(i)),
            &t,
        ));
        calls.push(get(
            "GET /v1/usage_outcomes (owner, member, state)",
            format!(
                "/v1/usage_outcomes?owner={}&member=member-{}&state=applied&limit=50",
                owner(i),
                n % MEMBERS
            ),
            &t,
        ));
        calls.push(get(
            "GET /v1/usage_outcomes (operator, every owner)",
            format!("/v1/usage_outcomes?limit={}", 20 + n % 80),
            &operator,
        ));
        let event = rng.below(API_EVENTS);
        calls.push(get(
            "GET /v1/usage_outcomes/{id}",
            format!("/v1/usage_outcomes/lat-{event:06}"),
            &operator,
        ));
        let (caller, who) = if n % 4 == 0 {
            (&operator, "operator")
        } else {
            (&t, "owner")
        };
        let _ = who;
        calls.push(procedure(
            "getBalance",
            "getBalance",
            json!({"owner": owner(i), "currency": "EUR"}),
            caller,
        ));
        calls.push(procedure(
            "getAllowed",
            "getAllowed",
            json!({"owner": owner(i), "currency": "EUR", "member": format!("member-{}", n % MEMBERS)}),
            &producer,
        ));
        calls.push(procedure(
            "listCredits",
            "listCredits",
            json!({"owner": owner(i), "currency": "EUR"}),
            caller,
        ));
        let (y, m) = if n % 2 == 0 {
            (year, month)
        } else {
            (last_year, last_month)
        };
        calls.push(procedure(
            "getStatement",
            "getStatement",
            json!({"owner": owner(i), "currency": "EUR", "year": y, "month": m}),
            caller,
        ));
        calls.push(procedure(
            "getUsageSeries",
            "getUsageSeries",
            json!({"owner": owner(i), "currency": "EUR", "fromTime": text(plus(now(), -40 * DAY)), "toTime": text(now())}),
            caller,
        ));
    }

    for _ in 0..WRITES {
        let i = rng.below(OWNERS);
        let at = now();
        let events: Vec<Value> = (0..10)
            .map(|_| priced(&uniq("lat-w"), &owner(i), "member-0", 150, at))
            .collect();
        calls.push(Call {
            route: "recordUsage",
            request: Request::Procedure {
                name: "recordUsage",
                key: Some(uniq("k")),
                args: json!({ "events": events }),
            },
            token: producer.clone(),
            ok: &[200],
        });
        let events: Vec<Value> = (0..10)
            .map(|k| {
                raw(
                    &uniq("lat-rw"),
                    &owner(i),
                    "member-0",
                    "tokens.input",
                    1_000 + k,
                    &[("model", "example-small")],
                    plus(from, 2 * SECOND),
                )
            })
            .collect();
        calls.push(Call {
            route: "recordRawUsage",
            request: Request::Procedure {
                name: "recordRawUsage",
                key: Some(uniq("k")),
                args: json!({ "events": events }),
            },
            token: producer.clone(),
            ok: &[200],
        });
        calls.push(Call {
            route: "grantCredit",
            request: Request::Procedure {
                name: "grantCredit",
                key: Some(uniq("k")),
                args: json!({"creditId": uniq("lat-gc"), "source": "adjustment", "owner": owner(i), "currency": "EUR",
                             "label": "main", "amountMicros": "10000"}),
            },
            token: operator.clone(),
            ok: &[200],
        });
        calls.push(Call {
            route: "startTopUp",
            request: Request::Procedure {
                name: "startTopUp",
                key: Some(uniq("k")),
                args: top_up(&owner(i), &uniq("lat-tu")),
            },
            token: owner_tokens[i].clone(),
            ok: &[200],
        });
    }

    for n in 0..RARE {
        let i = rng.below(OWNERS);
        let admin_call = |route, name, args: Value| Call {
            route,
            request: Request::Procedure {
                name,
                key: Some(format!("rk-{n}-{name}")),
                args,
            },
            token: operator.clone(),
            ok: &[200],
        };
        calls.push(admin_call(
            "openAccount",
            "openAccount",
            json!({"accountId": uniq("acct-lat-new"), "owner": uniq("tenant-lat-new"), "currency": "EUR", "label": "main"}),
        ));
        calls.push(admin_call(
            "setDebtLimit",
            "setDebtLimit",
            json!({"owner": owner(i), "currency": "EUR", "limitMicros": (5_000_000 + n).to_string()}),
        ));
        calls.push(admin_call(
            "setMemberCap",
            "setMemberCap",
            json!({"owner": owner(i), "currency": "EUR", "member": "member-1", "capMicros": (2_000_000 + n).to_string()}),
        ));
        calls.push(admin_call(
            "loadPriceList",
            "loadPriceList",
            json!({ "yaml": yaml }),
        ));
        calls.push(admin_call(
            "configure",
            "configure",
            json!({"currencies": ["EUR"], "labels": ["promo", "main"], "lotOrder": [
                {"kind": "allowance", "soonestExpiryFirst": true},
                {"kind": "promotion", "soonestExpiryFirst": true},
                {"kind": "adjustment", "soonestExpiryFirst": false},
                {"kind": "payment", "soonestExpiryFirst": false}]}),
        ));
        calls.push(admin_call(
            "reconcilePayment",
            "reconcilePayment",
            json!({"id": paid[n % paid.len()].as_str()}),
        ));
        calls.push(admin_call(
            "reconcileRefund",
            "reconcileRefund",
            json!({"id": refunds[n % refunds.len()].as_str()}),
        ));
        calls.push(admin_call(
            "resolveTopUp",
            "resolveTopUp",
            json!({"payment": mismatched[n % mismatched.len()].as_str(), "outcome": "dismiss"}),
        ));
        let hook = fixture.payment_webhook(&paid[n % paid.len()], now());
        calls.push(Call {
            route: "POST /webhooks/payments",
            request: Request::Webhook {
                signature: hook
                    .headers
                    .all("vpay-signature")
                    .next()
                    .unwrap()
                    .to_owned(),
                body: hook.body,
            },
            token: String::new(),
            ok: &[200],
        });
    }

    // One shuffled mix: every route competes with the others and with the drain.
    for k in (1..calls.len()).rev() {
        let j = rng.below(k + 1);
        calls.swap(k, j);
    }

    // A warm-up that is not measured: the first connections and the plans' first runs.
    let (warm, calls): (Vec<Call>, Vec<Call>) = {
        let mut calls = calls;
        let rest = calls.split_off(100);
        (calls, rest)
    };
    run(&d, warm).await;
    let samples = run(&d, calls).await;

    // ---- The table ----
    let mut by_route: BTreeMap<&'static str, Vec<Duration>> = BTreeMap::new();
    for (route, took) in samples {
        by_route.entry(route).or_default().push(took);
    }
    let mut table = format!(
        "{:<48} {:>6} {:>9} {:>9} {:>9} {:>9}\n",
        "route", "calls", "p50", "p95", "p99", "max"
    );
    let mut slow = Vec::new();
    for (route, mut times) in by_route {
        times.sort();
        let ms = |q: Duration| format!("{:.1} ms", q.as_secs_f64() * 1000.0);
        let p99 = quantile(&times, 0.99);
        table += &format!(
            "{:<48} {:>6} {:>9} {:>9} {:>9} {:>9}\n",
            route,
            times.len(),
            ms(quantile(&times, 0.50)),
            ms(quantile(&times, 0.95)),
            ms(p99),
            ms(*times.last().unwrap()),
        );
        if p99 >= BUDGET {
            slow.push(format!("{route}: p99 {}", ms(p99)));
        }
    }
    // The database holds a gigabyte: the service stops, then the database goes.
    let database = d.database_url.clone();
    admin.close().await;
    drop(d);
    drop_database(&database).await;

    eprintln!("\n{table}");
    if let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(path) {
            let _ = writeln!(file, "### API latency by route\n\n```\n{table}```");
        }
    }
    assert!(
        slow.is_empty(),
        "p99 of one second or more:\n{}\n\n{table}",
        slow.join("\n")
    );
}

/// Drops the database `url` names, on the server the suite is given.
async fn drop_database(url: &str) {
    use sqlx::{AssertSqlSafe, Connection, Executor};
    let name = url::Url::parse(url)
        .unwrap()
        .path()
        .trim_start_matches('/')
        .to_owned();
    let server = crate::support::database_url().unwrap();
    let mut conn = sqlx::PgConnection::connect(&server).await.unwrap();
    let _ = conn
        .execute(AssertSqlSafe(format!(
            "DROP DATABASE IF EXISTS {name} WITH (FORCE)"
        )))
        .await;
}

/// Runs `calls` with [`IN_FLIGHT`] at once; each one's route and time from just before the send to the whole body.
/// A call that is not answered with one of its statuses fails the test with what it said.
async fn run(d: &Arc<Deployment>, calls: Vec<Call>) -> Vec<(&'static str, Duration)> {
    let gate = Arc::new(Semaphore::new(IN_FLIGHT));
    let mut tasks = tokio::task::JoinSet::new();
    for call in calls {
        let permit = Arc::clone(&gate).acquire_owned().await.unwrap();
        let d = Arc::clone(d);
        tasks.spawn(async move {
            let started = Instant::now();
            let who = Who::Token(&call.token);
            let answer = match &call.request {
                Request::Get(path) => d.get(path, who).await,
                Request::Procedure { name, key, args } => {
                    d.call_at(0, name, who, key.as_deref(), args.clone()).await
                }
                Request::Webhook { body, signature } => {
                    d.webhook(body.clone(), Some(signature)).await
                }
            };
            let took = started.elapsed();
            drop(permit);
            assert!(
                call.ok.contains(&answer.status),
                "{}: {} {}",
                call.route,
                answer.status,
                answer.text
            );
            (call.route, took)
        });
    }
    let mut out = Vec::new();
    while let Some(done) = tasks.join_next().await {
        out.push(done.unwrap());
    }
    out
}
