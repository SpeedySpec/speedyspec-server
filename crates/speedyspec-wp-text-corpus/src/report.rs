//! The benchmark report the PHP harnesses write for the guide's graphs.
//!
//! Each row is one symbol on one input group: the time of a call (nanoseconds, with a 95% interval over the
//! samples) for the native function and for WordPress's own PHP, and whether the two returned the same result on
//! every input. A symbol whose results differ keeps its row with `agree: false` and no timing.

use std::io;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

/// A time estimate in nanoseconds: the median of the samples and the 95% interval around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Estimate {
    pub median: f64,
    pub low: f64,
    pub high: f64,
}

impl Estimate {
    /// The median and the 2.5th and 97.5th percentiles (interpolated between ranks) of `samples`, which it sorts.
    /// No samples give zeros.
    pub fn from_samples(samples: &mut [f64]) -> Estimate {
        if samples.is_empty() {
            return Estimate::default();
        }
        samples.sort_by(f64::total_cmp);
        let at = |p: f64| {
            let rank = p * (samples.len() - 1) as f64;
            let (below, above) = (rank.floor() as usize, rank.ceil() as usize);
            samples[below] + (samples[above] - samples[below]) * (rank - below as f64)
        };
        Estimate {
            median: at(0.5),
            low: at(0.025),
            high: at(0.975),
        }
    }
}

/// One symbol on one input group.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BenchRow {
    pub symbol: String,
    pub group: String,
    pub native_ns: Estimate,
    pub wordpress_ns: Estimate,
    pub agree: bool,
    /// Whether the function the native side called is declared by the runtime (an internal PHP function). A row
    /// that is not native is kept, untimed: both sides would run WordPress's own PHP.
    pub native: bool,
}

impl BenchRow {
    /// A row kept without timing: the native side is not declared by the runtime (`native` false), or its results
    /// differ from WordPress's (`agree` false).
    pub fn untimed(symbol: &str, group: &str, native: bool, agree: bool) -> BenchRow {
        BenchRow {
            symbol: symbol.to_string(),
            group: group.to_string(),
            native_ns: Estimate::default(),
            wordpress_ns: Estimate::default(),
            agree,
            native,
        }
    }

    /// The row of a symbol whose native and WordPress results differ: kept, not timed.
    pub fn disagreeing(symbol: &str, group: &str) -> BenchRow {
        BenchRow::untimed(symbol, group, true, false)
    }
}

/// A harness run: what it ran against, and the rows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BenchReport {
    pub server_commit: String,
    pub wordpress_commit: String,
    pub machine: String,
    pub rows: Vec<BenchRow>,
}

impl BenchReport {
    /// A report of `rows` for this checkout and machine. `server_commit` is `SPEEDYSPEC_BENCH_SERVER_COMMIT`, else
    /// `git rev-parse HEAD`; `wordpress_commit` is `SPEEDYSPEC_BENCH_WORDPRESS_COMMIT`, else `wordpress_fallback`
    /// (the release the harness loaded).
    pub fn current(rows: Vec<BenchRow>, wordpress_fallback: &str) -> BenchReport {
        BenchReport {
            server_commit: std::env::var("SPEEDYSPEC_BENCH_SERVER_COMMIT")
                .ok()
                .or_else(|| command("git", &["rev-parse", "HEAD"]))
                .unwrap_or_else(|| "unknown".to_string()),
            wordpress_commit: std::env::var("SPEEDYSPEC_BENCH_WORDPRESS_COMMIT")
                .unwrap_or_else(|_| wordpress_fallback.to_string()),
            machine: machine(),
            rows,
        }
    }

    /// Writes the report as pretty JSON, creating the folders above `path`.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        std::fs::write(path, json + "\n")
    }

    /// Writes the report to `SPEEDYSPEC_BENCH_REPORT` when it is set.
    pub fn write_if_requested(&self) -> io::Result<()> {
        match std::env::var_os("SPEEDYSPEC_BENCH_REPORT") {
            Some(path) => self.write(Path::new(&path)),
            None => Ok(()),
        }
    }
}

fn command(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// The operating system, architecture and CPU model.
pub fn machine() -> String {
    let cpu = command("sysctl", &["-n", "machdep.cpu.brand_string"])
        .or_else(|| {
            let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
            let line = info.lines().find(|l| l.starts_with("model name"))?;
            Some(line.split_once(':')?.1.trim().to_string())
        })
        .unwrap_or_else(|| "unknown cpu".to_string());
    format!("{} {} {cpu}", std::env::consts::OS, std::env::consts::ARCH)
}
