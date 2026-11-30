//! `speedyspec-admin-parity scan <reference repo> <commit> [inventory.json]`: reads the reference's routes at
//! `commit` and rewrites the inventory, keeping each route's state.

use std::path::PathBuf;
use std::process::ExitCode;

use speedyspec_admin_parity::{Inventory, merge, scan};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [command, repo, commit, rest @ ..] = args.as_slice() else {
        eprintln!("usage: speedyspec-admin-parity scan <reference repo> <commit> [inventory.json]");
        return ExitCode::from(2);
    };
    if command != "scan" {
        eprintln!("unknown command {command}");
        return ExitCode::from(2);
    }
    let path = rest
        .first()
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
