use serde_json::{json, Value};
use sql_time_machine::{
    compare,
    plan::{parse, Sample},
    Budget,
};
use std::process::{Command, Output};

const BEFORE: &[u8] = include_bytes!("../examples/before.json");
const AFTER: &[u8] = include_bytes!("../examples/after.json");

fn sample(ms: f64, root: Value) -> Sample {
    let doc = json!({"Plan": root, "Execution Time": ms});
    parse(doc.to_string().as_bytes()).unwrap()
}

fn timed(ms: f64) -> Sample {
    sample(ms, json!({"Node Type": "Result"}))
}

fn check(before: f64, after: f64) -> Value {
    compare(&[timed(before)], &[timed(after)], &Budget::default()).unwrap()
}

#[test]
fn detects_access_change_across_extra_sort_without_summing_child_buffers() {
    let report = compare(
        &[parse(BEFORE).unwrap()],
        &[parse(AFTER).unwrap()],
        &Budget::default(),
    )
    .unwrap();
    assert_eq!(report["delta_ms"], 81.5);
    assert_eq!(report["delta_percent"], 2037.5);
    assert_eq!(report["failed"], true);
    assert_eq!(report["scan_changes"][0]["relation"], "orders");
    let after = &report["after"]["plan"];
    assert_eq!(after["buffers"]["shared_read"], 4400);
    assert_eq!(after["row_errors"][0]["q_error"], 20.0);
    assert_eq!(after["nodes_with_row_metrics"], 3);
    let output = report.to_string();
    assert!(!output.contains("customer_id"));
    assert!(!output.contains("orders_customer_created_idx"));
}

#[test]
fn budget_requires_both_limits_to_be_exceeded() {
    assert_eq!(check(1.0, 6.0)["failed"], false);
    assert_eq!(check(100.0, 120.0)["failed"], false);
    assert_eq!(check(100.0, 120.01)["failed"], true);
    assert_eq!(check(100.0, 60.0)["failed"], false);
    let zero = check(0.0, 6.0);
    assert_eq!(zero["failed"], true);
    assert!(zero["delta_percent"].is_null());
}

#[test]
fn independent_medians_resist_an_outlier_and_select_real_evidence() {
    let before = [timed(2000.0), timed(12.0), timed(8.0), timed(10.0)];
    let after = [timed(12.0), timed(14.0), timed(9.0)];
    let report = compare(&before, &after, &Budget::default()).unwrap();
    assert_eq!(report["before"]["median_ms"], 11.0);
    assert_eq!(report["before"]["representative_input"], 4);
    assert_eq!(report["before"]["plan"]["execution_ms"], 10.0);
    assert_eq!(report["after"]["median_ms"], 12.0);
    assert_eq!(report["failed"], false);
}

#[test]
fn skips_missing_and_unexecuted_nodes_and_compares_rows_per_loop() {
    let root = json!({
        "Node Type": "Append",
        "Plans": [
            {"Node Type": "Result", "Actual Loops": 100, "Plan Rows": 1, "Actual Rows": 1},
            {"Node Type": "Result", "Actual Loops": 0, "Plan Rows": 50, "Actual Rows": 0},
            {"Node Type": "Result", "Plan Rows": 50, "Actual Rows": 0},
            {"Node Type": "Result", "Actual Loops": 100, "Plan Rows": 20, "Actual Rows": 0},
            {"Node Type": "Result", "Actual Loops": 2, "Plan Rows": 1, "Actual Rows": 10}
        ]
    });
    let evidence = sample(7.0, root).evidence();
    assert_eq!(evidence["nodes_with_row_metrics"], 3);
    let errors = evidence["row_errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2);
    assert!(errors[0]["q_error"].is_null());
    assert_eq!(errors[1]["q_error"], 10.0);
    assert!(evidence["buffers"]["shared_read"].is_null());
}

fn scan(kind: &str, alias: &str, loops: usize) -> Value {
    json!({
        "Node Type": kind, "Relation Name": "events", "Alias": alias, "Actual Loops": loops,
    })
}

#[test]
fn self_joins_unused_nodes_and_mixed_access_do_not_trigger_a_scan_failure() {
    let old = sample(4.0, scan("Index Only Scan", "event_a", 1));
    for root in [
        scan("Seq Scan", "event_b", 1),
        scan("Seq Scan", "event_a", 0),
        json!({"Node Type": "Append", "Plans": [
            scan("Seq Scan", "event_a", 1), scan("Index Scan", "event_a", 1)
        ]}),
    ] {
        assert!(old.scan_changes(&sample(6.0, root)).is_empty());
    }
}

#[test]
fn scan_change_can_fail_independently_of_time() {
    let before = [sample(4.0, scan("Bitmap Heap Scan", "e", 1))];
    let after = [sample(3.0, scan("Seq Scan", "e", 1))];
    let default = Budget::default();
    assert_eq!(compare(&before, &after, &default).unwrap()["failed"], false);
    let strict = Budget {
        fail_on_scan: true,
        ..default
    };
    let report = compare(&before, &after, &strict).unwrap();
    assert_eq!(report["timing_failed"], false);
    assert_eq!(report["failed"], true);
}

#[test]
fn rejects_ambiguous_or_unmeasured_plans_and_invalid_budgets() {
    for invalid in [
        "not JSON",
        "[]",
        "[{},{}]",
        r#"{"Plan":{"Node Type":"Result"}}"#,
        r#"{"Plan":{"Node Type":"Result"},"Execution Time":-3}"#,
        r#"{"Plan":{"Node Type":"Result","Plans":[null]},"Execution Time":1}"#,
        r#"{"Plan":{"Node Type":"Result","Shared Read Blocks":-2},"Execution Time":1}"#,
    ] {
        assert!(parse(invalid.as_bytes()).is_err());
    }
    assert!(compare(&[], &[timed(2.0)], &Budget::default()).is_err());
    let bad = Budget {
        min_ms: f64::NAN,
        ..Budget::default()
    };
    assert!(compare(&[timed(1.0)], &[timed(2.0)], &bad).is_err());
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sql-time-machine"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn binary_distinguishes_regression_from_invalid_input() {
    let failed = cli(&[
        "--before",
        "examples/before.json",
        "--after",
        "examples/after.json",
        "--json",
    ]);
    assert_eq!(failed.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(report["failed"], true);
    let invalid = cli(&["--before", "examples/before.json", "--after", "Cargo.toml"]);
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stdout.is_empty());
}

#[test]
fn binary_accepts_distinct_paths_and_human_report() {
    let passing = cli(&[
        "--before",
        "examples/after.json",
        "--before",
        "examples/before.json",
        "--after",
        "examples/control.json",
    ]);
    assert!(passing.status.success());
    let text = String::from_utf8(passing.stdout).unwrap();
    assert!(text.contains("PASS"));
    assert!(text.contains("2 sample(s)"));
}

#[test]
fn binary_rejects_reused_files_even_across_cohorts() {
    for paths in [
        [
            "--before",
            "examples/before.json",
            "--before",
            "examples/./before.json",
            "--after",
            "examples/after.json",
        ],
        [
            "--before",
            "examples/before.json",
            "--after",
            "examples/after.json",
            "--after",
            "examples/before.json",
        ],
    ] {
        let result = cli(&paths);
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("repeated plan file"));
    }
}
