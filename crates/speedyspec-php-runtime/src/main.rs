//! `speedyspec-php-runtime`: the PHP runtime the server starts for every PHP app's workers.
//!
//! - `worker --spec <json>` serves FastCGI on the spec's socket until the server goes away.
//! - `front --spec <json>` stands on the spec's socket instead, and proxies each request to a worker it starts. On
//!   SIGTERM it drains: it stops accepting, finishes its open requests, stops its workers, and exits.
//! - `manifest` prints the [`RuntimeManifest`] the server reads before using this binary.

mod admin_operations;
mod content;
mod database;
mod journal;
mod live;
mod members_secrets;
mod migrations;
mod ports;
mod preflight;
mod probes;
mod scheduling;
mod secrets;
mod wake;
mod worker;

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use speedyspec_runtime_contract::{CONTRACT_MAJOR, RuntimeManifest, WorkerSpec};

#[derive(Parser)]
#[command(name = "speedyspec-php-runtime", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve FastCGI requests as one of an app's workers.
    Worker {
        /// The worker spec, as JSON.
        #[arg(
            long,
            conflicts_with = "spec_stdin",
            required_unless_present = "spec_stdin"
        )]
        spec: Option<String>,
        /// Read the worker spec, as JSON, from standard input (how the server passes it: the app's credentials never
        /// show in the process list).
        #[arg(long)]
        spec_stdin: bool,
    },
    /// Serve FastCGI requests as an app's front: proxy them to the workers it starts (`worker --spec-stdin`).
    Front {
        /// The spec its workers are started from, as JSON.
        #[arg(
            long,
            conflicts_with = "spec_stdin",
            required_unless_present = "spec_stdin"
        )]
        spec: Option<String>,
        /// Read the spec, as JSON, from standard input.
        #[arg(long)]
        spec_stdin: bool,
    },
    /// Print this runtime's manifest as JSON.
    Manifest,
    /// Read one media file on standard input and write its description to standard output: the isolated child a
    /// worker starts for every untrusted read. Not for people to run.
    #[command(hide = true, name = "media-probe")]
    MediaProbe {
        /// The read's limits, as the worker passes them.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, num_args = 0..)]
        args: Vec<std::ffi::OsString>,
    },
}

/// The spec, from the argument or from standard input.
fn read_spec(spec: Option<String>, from_stdin: bool) -> Result<String, String> {
    match spec {
        Some(spec) if !from_stdin => Ok(spec),
        _ => {
            let mut spec = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut spec)
                .map_err(|err| err.to_string())?;
            Ok(spec)
        }
    }
}

/// Serves as the front until the server goes away or sends SIGTERM (a retired release), on a single-threaded runtime:
/// the front only moves bytes.
fn run_front(spec: WorkerSpec) -> ExitCode {
    let settings = match speedyspec_php_front::FrontSettings::from_env(&spec.env) {
        Ok(settings) => settings,
        Err(err) => {
            eprintln!("speedyspec-php-runtime front: {err}");
            return ExitCode::from(2);
        }
    };
    let served = std::env::current_exe()
        .map_err(|err| format!("finding this runtime's executable: {err}"))
        .and_then(|exe| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|err| format!("starting the async runtime: {err}"))?;
            runtime.block_on(async {
                // Installed before the front binds, so a SIGTERM from the moment it is reachable drains it.
                let mut terminate =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                        .map_err(|err| format!("watching for SIGTERM: {err}"))?;
                speedyspec_php_front::run_front_until(spec, settings, exe, None, async move {
                    terminate.recv().await;
                })
                .await
                .map_err(|err| err.to_string())
            })
        });
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("speedyspec-php-runtime front: {err}");
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Worker { spec, spec_stdin } => match read_spec(spec, spec_stdin).and_then(|spec| {
            serde_json::from_str::<WorkerSpec>(&spec).map_err(|err| err.to_string())
        }) {
            Ok(spec) => ExitCode::from(u8::try_from(worker::run_worker(spec)).unwrap_or(1)),
            Err(err) => {
                eprintln!("speedyspec-php-runtime worker: --spec is not valid: {err}");
                ExitCode::from(2)
            }
        },
        Command::Front { spec, spec_stdin } => match read_spec(spec, spec_stdin).and_then(|spec| {
            serde_json::from_str::<WorkerSpec>(&spec).map_err(|err| err.to_string())
        }) {
            Ok(spec) => run_front(spec),
            Err(err) => {
                eprintln!("speedyspec-php-runtime front: --spec is not valid: {err}");
                ExitCode::from(2)
            }
        },
        Command::MediaProbe { args } => speedyspec_wp_media_isolate::child::run(&args),
        Command::Manifest => {
            let sodium = match speedyspec_wp_crypto_sodium::Sodium::init() {
                Ok(sodium) => speedyspec_wp_crypto_contracts::CryptoLibrary::version(&sodium),
                Err(err) => {
                    eprintln!("speedyspec-php-runtime manifest: {err}; WordPress needs libsodium");
                    return ExitCode::from(1);
                }
            };
            let manifest = RuntimeManifest::new(
                env!("CARGO_PKG_VERSION")
                    .parse()
                    .expect("the package version is SemVer"),
                vec![CONTRACT_MAJOR],
                speedyspec_php::PHP_VERSION,
            )
            .with_sodium(sodium)
            .with_ffmpeg(speedyspec_ffmpeg_sys::version());
            println!(
                "{}",
                serde_json::to_string(&manifest).expect("a manifest serializes")
            );
            ExitCode::SUCCESS
        }
    }
}
