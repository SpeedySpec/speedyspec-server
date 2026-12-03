//! The `wp-admin/v1` route inventory: every route WordPress's detached admin API registers (read from its
//! controllers at a pinned commit), and whether `ss-admin-api/v1` serves it yet. The project is done when no route is
//! `Pending`.
//!
//! The controllers are read, not run: their routes follow a few shapes (literal paths, `'/' . $this->rest_base . …`,
//! a route map looped over, settings routes inherited from an abstract parent), and a route the scanner cannot
//! resolve is left out of the inventory with a note on stderr rather than guessed.
//!
//! Parity: [`scenario`]s are recorded against stock WordPress ([`record`]) and replayed against SpeedySpec's admin API
//! worker ([`replay`]), each sent over a [`transport`] and observed through [`exchange`].

pub mod exchange;
mod php;
pub mod record;
pub mod replay;
pub mod scenario;
pub mod transport;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

/// Whether `ss-admin-api/v1` serves a route.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum RouteState {
    Pending,
    /// Served by the named admin route.
    Ported {
        route: String,
    },
    /// No longer in the reference.
    Removed,
}

/// One `wp-admin/v1` route.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryRoute {
    /// The controller's file name between `class-wp-rest-admin-` and `-controller.php`.
    pub controller: String,
    /// Relative to the namespace, as registered: `/terms/(?P<id>[\d]+)`.
    pub path: String,
    pub methods: Vec<String>,
    #[serde(flatten)]
    pub state: RouteState,
}

/// Every route, and the reference commit they were read at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub reference_commit: String,
    pub routes: Vec<InventoryRoute>,
}

/// The controllers' directory in the reference repository.
pub const CONTROLLERS: &str = "src/wp-includes/rest-api/endpoints";

/// The routes of `files` (file name, PHP source) read at `commit`.
pub fn scan_files(commit: &str, files: &[(String, String)]) -> Inventory {
    Inventory {
        reference_commit: commit.to_owned(),
        routes: php::routes(files),
    }
}

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The routes of the reference repository at `repo`, read at `commit` (with `git show`, so the checkout's own state
/// does not matter).
pub fn scan(repo: &Path, commit: &str) -> Result<Inventory, String> {
    let commit = git(repo, &["rev-parse", commit])?.trim().to_owned();
    let names = git(
        repo,
        &[
            "ls-tree",
            "--name-only",
            &commit,
            &format!("{CONTROLLERS}/"),
        ],
    )?;
    let mut files = Vec::new();
    for path in names.lines().filter(|p| {
        p.rsplit('/').next().is_some_and(|f| {
            f.starts_with("class-wp-rest-admin-") && f.ends_with("-controller.php")
        })
    }) {
        let name = path.rsplit('/').next().unwrap_or(path).to_owned();
        files.push((name, git(repo, &["show", &format!("{commit}:{path}")])?));
    }
    files.sort();
    Ok(scan_files(&commit, &files))
}

/// `scanned`, keeping `previous`'s state for each route still there and marking the routes that are gone `Removed`.
pub fn merge(previous: &Inventory, scanned: Inventory) -> Inventory {
    let known: BTreeMap<(&str, &str), &InventoryRoute> = previous
        .routes
        .iter()
        .map(|r| ((r.controller.as_str(), r.path.as_str()), r))
        .collect();
    let mut routes: Vec<InventoryRoute> = scanned
        .routes
        .iter()
        .map(|r| {
            let mut route = r.clone();
            if let Some(old) = known.get(&(r.controller.as_str(), r.path.as_str()))
                && old.state != RouteState::Removed
            {
                route.state = old.state.clone();
            }
            route
        })
        .collect();
    for old in &previous.routes {
        if !scanned
            .routes
            .iter()
            .any(|r| r.controller == old.controller && r.path == old.path)
        {
            routes.push(InventoryRoute {
                state: RouteState::Removed,
                ..old.clone()
            });
        }
    }
    Inventory {
        reference_commit: scanned.reference_commit,
        routes,
    }
}
