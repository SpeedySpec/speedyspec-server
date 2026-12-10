//! The Site Health widget's data: `_wp_admin_dashboard_site_health()` ([`site_health`]) over the stored results of
//! the last checks (the `health-check-site-status-result` transient, JSON), scored by
//! `wp_admin_site_health_progress()` ([`site_health_progress`]), as `site-health.js` scores them.
//!
//! Pattern: Transaction Script (one per reference function); Value Object ([`Progress`]).

use speedyspec_admin::text::sprintf;
use speedyspec_admin_content::{ContentPorts, php_int, php_string};
use speedyspec_operation_contracts::Value;

/// Where the last checks' counts are kept.
const RESULT_TRANSIENT: &str = "health-check-site-status-result";

/// The Site Health screen, relative to `wp-admin/`.
const SCREEN: &str = "site-health.php";

/// A score: `score` (0–100), `status` (`good` or `improvable`) and `dash_offset` (the ring's stroke-dashoffset, in
/// pixels).
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub score: i64,
    pub status: &'static str,
    pub dash_offset: f64,
}

impl Progress {
    /// `{score, status, dashOffset}`; `dashOffset` is always a float, as PHP's `( ( 100 - $score ) / 100 ) * ( M_PI
    /// * 180 )` is (`0.0` at 100).
    pub fn to_value(&self) -> Value {
        Value::map([
            ("score", Value::Int(self.score)),
            ("status", Value::from(self.status)),
            ("dashOffset", Value::Float(self.dash_offset)),
        ])
    }
}

/// `wp_admin_site_health_progress( $counts )`: no test counted, no score and the label `loading`; otherwise
/// `100 − ceil( failed / total · 100 )` clamped to 0–100, where `total = good + recommended + 1.5·critical` and
/// `failed = 0.5·recommended + 1.5·critical`; `good` from 80 without a critical issue, else `improvable`, which is
/// also the label.
pub fn site_health_progress(
    good: i64,
    recommended: i64,
    critical: i64,
) -> (Option<Progress>, &'static str) {
    let total = good as f64 + recommended as f64 + critical as f64 * 1.5;
    let failed = recommended as f64 * 0.5 + critical as f64 * 1.5;
    if total <= 0.0 {
        return (None, "loading");
    }
    let score = (100.0 - (failed / total * 100.0).ceil()).clamp(0.0, 100.0) as i64;
    let status = if score >= 80 && critical == 0 {
        "good"
    } else {
        "improvable"
    };
    let dash_offset = ((100 - score) as f64 / 100.0) * (std::f64::consts::PI * 180.0);
    (
        Some(Progress {
            score,
            status,
            dash_offset,
        }),
        status,
    )
}

/// `json_decode( $get_issues, true )` of the stored results: `Ok(Some)` when it is a non-empty array, `Ok(None)`
/// otherwise (no counts); `Err` for stored results a filter made an array, on which `json_decode()` throws a
/// `TypeError`.
fn decoded_counts(p: &ContentPorts, stored: &Value) -> Result<Option<Value>, ()> {
    // `json_decode()` takes a string; a scalar a filter stored is read as PHP casts it to one.
    let decoded = match stored {
        Value::Map(_) | Value::List(_) => return Err(()),
        other => p.helpers.json_decode(&php_string(other)),
    };
    Ok(match &decoded {
        Value::Map(map) if !map.is_empty() => Some(decoded),
        Value::List(items) if !items.is_empty() => Some(decoded),
        _ => None,
    })
}

/// `(int) ( $issue_counts[ $key ] ?? 0 )`.
fn count(counts: Option<&Value>, key: &str) -> i64 {
    counts.and_then(|counts| counts.get(key)).map_or(0, php_int)
}

/// `_wp_admin_dashboard_site_health()`: `{hasResults, counts{good, recommended, critical}, issues, message,
/// issuesText, label, progress, url}`. `message` is `no-results` (no stored results), `all-clear` (no recommended or
/// critical issue), then `critical-one`, `critical-many`, `recommended-one` or `recommended-many`; `issuesText` the
/// "Take a look at …" sentence when there are issues and results; `label` `no-information` when there are no results
/// and no score. `None` when the stored results cannot be decoded (the widget fails, as PHP's `TypeError` makes it).
pub fn site_health(p: &ContentPorts) -> Option<Value> {
    let h = p.helpers.as_ref();
    let stored = h.get_transient(RESULT_TRANSIENT);
    let issue_counts = match stored.as_ref() {
        Some(stored) => decoded_counts(p, stored).ok()?,
        None => None,
    };

    let good = count(issue_counts.as_ref(), "good");
    let recommended = count(issue_counts.as_ref(), "recommended");
    let critical = count(issue_counts.as_ref(), "critical");
    let issues = recommended.wrapping_add(critical);

    let message = if stored.is_none() {
        "no-results"
    } else if issues <= 0 {
        "all-clear"
    } else if critical == 1 {
        "critical-one"
    } else if critical > 1 {
        "critical-many"
    } else if recommended == 1 {
        "recommended-one"
    } else {
        "recommended-many"
    };

    let issues_text = if issues > 0 && stored.is_some() {
        let text = h.translate_plural(
            "Take a look at the <strong>%1$d item</strong> on the <a href=\"%2$s\">Site Health screen</a>.",
            "Take a look at the <strong>%1$d items</strong> on the <a href=\"%2$s\">Site Health screen</a>.",
            u64::try_from(issues).unwrap_or(0),
        );
        Value::from(sprintf(&text, &[&issues.to_string(), SCREEN]))
    } else {
        Value::Null
    };

    let (progress, mut label) = site_health_progress(good, recommended, critical);
    if stored.is_none() && progress.is_none() {
        label = "no-information";
    }

    Some(Value::map([
        ("hasResults", Value::Bool(stored.is_some())),
        (
            "counts",
            Value::map([
                ("good", Value::Int(good)),
                ("recommended", Value::Int(recommended)),
                ("critical", Value::Int(critical)),
            ]),
        ),
        ("issues", Value::Int(issues)),
        ("message", Value::from(message)),
        ("issuesText", issues_text),
        ("label", Value::from(label)),
        (
            "progress",
            progress.map_or(Value::Null, |progress| progress.to_value()),
        ),
        ("url", Value::from(SCREEN)),
    ]))
}
