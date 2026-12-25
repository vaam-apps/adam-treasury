//! The adam-treasury service. `serve` runs the API, the provider's webhook and the drain. The binary only
//! composes the crates (agent guide, rule 4).
//!
//! The command line is clap's, and the one thing it takes is the path of the configuration file (ADR 0014). Its help, and the binary's own status lines and refusals, are coloured through
//! `anstream`, which writes plain text when the stream is not a terminal, and honours `NO_COLOR` and
//! `CLICOLOR_FORCE`.

use std::process::ExitCode;

use anstyle::{AnsiColor, Effects, Style};
use clap::builder::Styles;
use clap::{Parser, Subcommand};

mod config;
mod price_book;
mod serve;

/// Headers bold, literals in the accent colour, placeholders dimmed.
const STYLES: Styles = Styles::styled()
    .header(Style::new().effects(Effects::BOLD))
    .usage(Style::new().effects(Effects::BOLD))
    .literal(AnsiColor::Cyan.on_default().effects(Effects::BOLD))
    .placeholder(Style::new().effects(Effects::DIMMED))
    .error(AnsiColor::Red.on_default().effects(Effects::BOLD))
    .valid(AnsiColor::Green.on_default())
    .invalid(AnsiColor::Yellow.on_default());

/// The accent of the binary's own status lines.
pub const ACCENT: Style = AnsiColor::Cyan.on_default().effects(Effects::BOLD);
/// A warning.
pub const WARN: Style = AnsiColor::Yellow.on_default().effects(Effects::BOLD);
/// A refusal.
pub const ERROR: Style = AnsiColor::Red.on_default().effects(Effects::BOLD);

const CONFIGURATION: &str = "\
serve reads its whole configuration from one YAML file, and nothing from the environment. Name it with
--config <FILE>, or with the variable TREASURY_CONFIG, which holds only that path. The file is read once, at
start, and refused whole when anything in it is not the configuration: an unknown key or a value out of its range.
A secret is never in the file: it names a file that holds it (a key ending in _file).

  listen: 0.0.0.0:8080       The address to listen on; default 127.0.0.1:8080, this machine only.
  database:
    url_file                 A file holding the PostgreSQL 19 URL. Never printed. May be a PgBouncer or CNPG
                             pooler in transaction mode (PgBouncer 1.21 or later with max_prepared_statements
                             above 0), when direct_url_file is set.
    direct_url_file          A file holding the database's own URL, for migrations, the retention job's session
                             advisory lock and LISTEN, which a transaction-mode pooler cannot carry. Left out,
                             the URL above serves them. Never equal to the URL above.
    pool: {maxConnections: 10, minConnections: 0, acquireTimeoutMs: 5000, idleTimeoutMs: 600000,
           maxLifetimeMs: 1800000}, statementTimeoutMs: 0        (ADR 0010; each optional)
  currencies:                A currency is a number in the database (1 to 32767); this maps it to its ISO 4217
    - {id: 1, code: EUR, exponent: 2}   code and its exponent (0 to 6, the decimal places of its minor unit).
                             A number never changes meaning and is never reused: only add entries. Refused at
                             start: a number or a code twice, an exponent past 6, a database that holds a number
                             the file does not list.
  labels:                    An account label is a number too; the list is the draw order, first drawn first.
    - {id: 1, name: promo}
  lots:                      Optional: the order lots are drawn in within an account (each kind once, each
    - {kind: allowance, within: soonest_expiry_first}   within soonest_expiry_first or oldest_first). Default:
                             allowance and promotion by soonest expiry, then adjustment and payment oldest first.
  auth:                      The issuer whose JWT bearer tokens /v1 accepts. Without issuer and audience (both or
                             neither) every /v1 call answers 401.
    issuer, audience, issuer_internal (where the issuer is reached from here, never the public issuer; https, or
    http to a loopback or cluster-local host), jwks_url, roles_claim (a dotted path; default roles), role_map
    ({admin: operator, meter: producer}; default operator and producer as themselves)
  allowed: {debt_limit, balance, member_cap, budget_cap}   each at_or_above (default), above or never
  retention: {margin: 90d, timeout: 5m}        margin 1d to 3650d; timeout 1s to 1h
  payments: {unrecorded: refuse}               or credit
  reconcile: {pending_after: 15m, read_again_after: 15m, stop_after: 7d, last_read_for: 1d, every: 1m, batch: 100}
  price_book:                Optional: load the price book from a file at start and when its content changes.
    file                     The YAML price list loadPriceList takes, at most 1 MiB. Required in the section.
    every                    How often the file is read: 5s to 1h, default 30s. A refused list stays refused
                             until the file changes; loadPriceList still works.
  vpay:                      The payment provider. Left out: no provider, and top-ups and webhooks answer 503.
    base_url, webhook_secrets_file, webhook_tolerance_secs (default 300), payment_method_types ([card, ...]),
    and one of token_file (a bearer token something else keeps fresh) or client ({id, key_file, key_id,
    token_url, assertion_audience}: mint it with an RS256 private_key_jwt). token: {audience, scope,
    refresh_skew_secs, retries, retry_backoff_ms} tunes a minted token. Every configured currency may be
    paid, with its exponent.
  telemetry:                 OpenTelemetry over OTLP/HTTP with JSON bodies, off without an endpoint.
    endpoint (or traces_endpoint, metrics_endpoint, logs_endpoint), headers_file (`Name: value` lines sent with
    every export: https, or this machine only), service_name, resource_attributes ({deployment.environment.name:
    prod}), traces_sampler_arg (0 to 1), metric_export_interval_ms, bsp_schedule_delay_ms, exporter_timeout_ms,
    traces_exporter / metrics_exporter / logs_exporter (none turns one off), sdk_disabled.";

/// Usage billing on PostgreSQL alone.
#[derive(Debug, Parser)]
#[command(name = "adam-treasury", version, styles = STYLES, after_long_help = CONFIGURATION)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
enum Command {
    /// Apply the migrations, then serve the API, the payment provider's webhook and the drain
    Serve {
        /// The YAML configuration file; or the variable TREASURY_CONFIG, which holds only this path
        #[arg(long, value_name = "FILE")]
        config: Option<String>,
    },
}

fn refuse(error: &anyhow::Error) -> ExitCode {
    anstream::eprintln!("{ERROR}error:{ERROR:#} {error:#}");
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Serve { config } => {
            // One TLS provider for the process, aws-lc-rs, installed before anything dials: its default groups put the
            // hybrid X25519MLKEM768 first (tests/pq_tls.rs). A provider installed earlier is a bug, so this stops.
            if rustls::crypto::aws_lc_rs::default_provider()
                .install_default()
                .is_err()
            {
                return refuse(&anyhow::anyhow!(
                    "a TLS provider was installed before start"
                ));
            }
            // The one variable: the path of the file, as the argument is.
            let path = config.or_else(|| {
                std::env::var("TREASURY_CONFIG")
                    .ok()
                    .filter(|path| !path.trim().is_empty())
            });
            let Some(path) = path else {
                return refuse(&anyhow::anyhow!(
                    "no configuration file: pass --config <FILE>, or set TREASURY_CONFIG to its path"
                ));
            };
            let settings = match config::Settings::load(path.trim()) {
                Ok(settings) => settings,
                Err(error) => return refuse(&error),
            };
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => return refuse(&error.into()),
            };
            match runtime.block_on(serve::serve(settings)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => refuse(&error),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("adam-treasury").chain(args.iter().copied()))
    }

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn serve_and_nothing_else() {
        assert_eq!(
            parse(&["serve"]).unwrap().command,
            Command::Serve { config: None }
        );
        assert_eq!(
            parse(&["serve", "--config", "/etc/adam-treasury/config.yaml"])
                .unwrap()
                .command,
            Command::Serve {
                config: Some("/etc/adam-treasury/config.yaml".to_owned())
            }
        );
        for bad in [
            &[][..],
            &["--serve"],
            &["serve", "now"],
            &["unknown"],
            &["serve", "--config"],
        ] {
            let error = parse(bad).unwrap_err();
            assert_eq!(error.exit_code(), 2, "{bad:?}");
        }
        assert_eq!(parse(&["--help"]).unwrap_err().exit_code(), 0);
        assert_eq!(parse(&["--version"]).unwrap_err().exit_code(), 0);
    }
}
