use serde_json::json;
use sql_time_machine::{compare, plan::parse, plan::Sample, Budget};

fn scan(ms: u64, kind: &str, loops: u64) -> Sample {
    parse(
        json!({
            "Execution Time": ms,
            "Plan": {
                "Node Type": kind,
                "Schema": "private_schema",
                "Relation Name": "private_table",
                "Alias": "private_alias",
                "Actual Loops": loops
            }
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap()
}

fn strict() -> Budget {
    Budget {
        fail_on_scan: true,
        redact: true,
        ..Budget::default()
    }
}

#[test]
fn intermittent_regression_outside_the_median_sample_blocks() {
    let before = [scan(1, "Index Scan", 1), scan(2, "Index Only Scan", 1)];
    let after = [
        scan(1, "Index Scan", 1),
        scan(2, "Index Scan", 1),
        scan(3, "Seq Scan", 1),
    ];
    let report = compare(&before, &after, &strict()).unwrap();
    assert_eq!(report["reasons"], json!(["scan_change"]));
    assert_eq!(report["scan_changes"][0]["after_sequential_runs"], 1);
    assert_eq!(report["scan_changes"][0]["after_total_runs"], 3);
    assert_eq!(report["scan_changes"][0]["before_indexed_runs"], 2);
    assert!(!report.to_string().contains("private"));
}

#[test]
fn existing_sequential_access_or_unexecuted_candidate_is_not_new_regression() {
    let before = [scan(1, "Index Scan", 1), scan(2, "Seq Scan", 1)];
    let after = [scan(1, "Seq Scan", 1)];
    assert_eq!(
        compare(&before, &after, &strict()).unwrap()["failed"],
        false
    );
    let before = [scan(1, "Index Scan", 1)];
    let after = [scan(1, "Seq Scan", 0)];
    assert_eq!(
        compare(&before, &after, &strict()).unwrap()["failed"],
        false
    );
}

#[test]
fn rejects_duplicate_keys_at_any_depth_and_escaped_equivalents() {
    for input in [
        r#"{"Execution Time":1,"Execution Time":2,"Plan":{"Node Type":"Result"}}"#,
        r#"{"Execution Time":1,"Plan":{"Node Type":"Seq Scan","Node Type":"Index Scan"}}"#,
        r#"{"Execution Time":1,"Plan":{"Node Type":"Result","x":1,"\u0078":2}}"#,
        r#"{"Execution Time":1,"Plan":{"Node Type":"Result","Plans":[{"Node Type":"Result","x":null,"x":1}]}}"#,
    ] {
        assert!(parse(input.as_bytes()).is_err());
    }
    assert!(parse(
        br#"{"Execution Time":1,"Plan":{"Node Type":"Result","Plans":[{"Node Type":"Result"}]}}"#
    )
    .is_ok());
}

#[test]
fn impossible_execution_time_is_not_a_passing_report() {
    assert!(parse(br#"{"Execution Time":1e300,"Plan":{"Node Type":"Result"}}"#).is_err());
}
