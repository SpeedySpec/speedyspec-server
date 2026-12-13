//! The benchmark report: its JSON field names (the guide's graphs read them), the 95% interval, and a disagreeing row.

use speedyspec_wp_text_corpus::{BenchReport, BenchRow, Estimate};

fn estimate(median: f64, low: f64, high: f64) -> Estimate {
    Estimate { median, low, high }
}

#[test]
fn report_round_trips_through_json() {
    let report = BenchReport {
        server_commit: "abc123".into(),
        wordpress_commit: "def456".into(),
        machine: "macos aarch64 Apple M9".into(),
        rows: vec![BenchRow {
            symbol: "wpautop".into(),
            group: "short".into(),
            native_ns: estimate(10.0, 9.0, 12.0),
            wordpress_ns: estimate(100.0, 90.0, 120.0),
            agree: true,
            native: true,
        }],
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/report.json");
    report.write(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    for field in ["server_commit", "wordpress_commit", "machine", "rows"] {
        assert!(json.get(field).is_some(), "missing {field}");
    }
    let row = &json["rows"][0];
    for field in [
        "symbol",
        "group",
        "native_ns",
        "wordpress_ns",
        "agree",
        "native",
    ] {
        assert!(row.get(field).is_some(), "missing {field}");
    }
    for field in ["median", "low", "high"] {
        assert!(row["native_ns"].get(field).is_some(), "missing {field}");
        assert!(row["wordpress_ns"].get(field).is_some(), "missing {field}");
    }
    assert_eq!(json["rows"][0]["wordpress_ns"]["median"], 100.0);
    let back: BenchReport = serde_json::from_str(&text).unwrap();
    assert_eq!(back, report);
}

#[test]
fn estimate_from_samples_is_median_and_95_interval() {
    let mut samples = [5.0, 1.0, 3.0, 2.0, 4.0];
    let e = Estimate::from_samples(&mut samples);
    assert_eq!(e.median, 3.0);
    // The 2.5th and 97.5th percentiles, interpolated between ranks.
    assert!((e.low - 1.1).abs() < 1e-9, "{}", e.low);
    assert!((e.high - 4.9).abs() < 1e-9, "{}", e.high);
    let mut even = [4.0, 1.0, 3.0, 2.0];
    assert_eq!(Estimate::from_samples(&mut even).median, 2.5);
    let mut one = [7.0];
    assert_eq!(Estimate::from_samples(&mut one), estimate(7.0, 7.0, 7.0));
}

#[test]
fn disagreeing_row_is_kept_with_agree_false() {
    let row = BenchRow::disagreeing("wp_kses_split", "snippets");
    assert!(!row.agree);
    assert_eq!(row.native_ns, estimate(0.0, 0.0, 0.0));
    let report = BenchReport {
        server_commit: String::new(),
        wordpress_commit: String::new(),
        machine: String::new(),
        rows: vec![row],
    };
    let text = serde_json::to_string(&report).unwrap();
    let back: BenchReport = serde_json::from_str(&text).unwrap();
    assert_eq!(back.rows.len(), 1);
    assert!(!back.rows[0].agree);
}

#[test]
fn not_native_row_is_kept_untimed() {
    let row = BenchRow::untimed("zeroise", "short", false, true);
    assert!(!row.native);
    assert!(row.agree);
    assert_eq!(row.native_ns, estimate(0.0, 0.0, 0.0));
    assert_eq!(row.wordpress_ns, estimate(0.0, 0.0, 0.0));
    assert!(BenchRow::disagreeing("wp_kses_split", "snippets").native);
    let json = serde_json::to_value(&row).unwrap();
    assert_eq!(json["native"], false);
}
