//! `speedyspec-admin-parity`:
//!
//! - `scan <reference repo> <commit> [inventory.json]`: reads the reference's routes at `commit` and rewrites the
//!   inventory, keeping each route's state.
//! - `record <wp-url> <scenario-dir>`: records each scenario against stock WordPress with `wp-admin/v1` at
//!   `http://host:port`. The recorder's traces are read from `PARITY_TRACE_DIR`; scenarios with a user sign in as
//!   `PARITY_WP_USER` / `PARITY_WP_PASSWORD` (the local development site's `admin` / `password` by default).
//! - `replay <target> <scenario-dir>`: replays each enabled scenario against an admin API worker
//!   (`http://host:port`, or `fastcgi:<socket>?script=<SCRIPT_FILENAME>` straight to the worker) and fails when one
//!   does not match.

use std::path::PathBuf;
use std::process::ExitCode;

use speedyspec_admin_parity::record::{Credentials, record_dir, trace_dir_from_env};
use speedyspec_admin_parity::replay::replay;
use speedyspec_admin_parity::scenario::load_dir;
use speedyspec_admin_parity::transport::parse_target;
use speedyspec_admin_parity::{Inventory, merge, scan};

const USAGE: &str = "usage: speedyspec-admin-parity scan <reference repo> <commit> [inventory.json]
       speedyspec-admin-parity record <wp-url> <scenario-dir>
       speedyspec-admin-parity replay <target> <scenario-dir>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [command, repo, commit, rest @ ..] if command == "scan" && rest.len() <= 1 => {
            run_scan(repo, commit, rest.first())
        }
        [command, url, dir] if command == "record" => run_record(url, dir),
        [command, target, dir] if command == "replay" => run_replay(target, dir),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn run_scan(repo: &str, commit: &str, inventory: Option<&String>) -> ExitCode {
    let path = inventory
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("inventory.json"));
    let scanned = match scan(&PathBuf::from(repo), commit) {
        Ok(inventory) => inventory,
        Err(err) => {
            eprintln!("scan failed: {err}");
            return ExitCode::FAILURE;
        }
    };
    let merged = match std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Inventory>(&t).ok())
    {
        Some(previous) => merge(&previous, scanned),
        None => scanned,
    };
    let text = serde_json::to_string_pretty(&merged).expect("an inventory serializes") + "\n";
    if let Err(err) = std::fs::write(&path, text) {
        eprintln!("{}: {err}", path.display());
        return ExitCode::FAILURE;
    }
    println!(
        "{} routes at {}",
        merged.routes.len(),
        merged.reference_commit
    );
    ExitCode::SUCCESS
}

fn run_record(url: &str, dir: &str) -> ExitCode {
    let target = match parse_target(url) {
        Ok(target) => target,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(2);
        }
    };
    let credentials = Credentials {
        username: std::env::var("PARITY_WP_USER").unwrap_or_else(|_| "admin".into()),
        password: std::env::var("PARITY_WP_PASSWORD").unwrap_or_else(|_| "password".into()),
    };
    let trace_dir = trace_dir_from_env();
    match record_dir(
        target.as_ref(),
        &PathBuf::from(dir),
        trace_dir.as_deref(),
        &credentials,
    ) {
        Ok(report) => {
            println!(
                "{} recorded, {} written from the design",
                report.recorded.len(),
                report.kept.len()
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("record failed: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_replay(target: &str, dir: &str) -> ExitCode {
    let target = match parse_target(target) {
        Ok(target) => target,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(2);
        }
    };
    let files = match load_dir(&PathBuf::from(dir)) {
        Ok(files) => files,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    let report = replay(target.as_ref(), &files, trace_dir_from_env().as_deref());
    println!("{report}");
    if report.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
