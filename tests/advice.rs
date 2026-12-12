use serde_json::json;
use sql_time_machine::{compare, plan::parse, plan::Sample, Budget};

fn sample(ms: f64, kind: &str) -> Sample {
    parse(
        json!({"Execution Time":ms,"Plan":{"Node Type":kind,
            "Relation Name":"private_identifier","Actual Loops":1}})
        .to_string()
        .as_bytes(),
    )
    .unwrap()
}

#[test]
fn advice_uses_observed_access_and_does_not_change_gate() {
    let old = [sample(1.0, "Index Scan")];
    let new = [sample(1.0, "Seq Scan")];
    let report = compare(
        &old,
        &new,
        &Budget {
            redact: true,
            ..Budget::default()
        },
    )
    .unwrap();
    assert_eq!(report["failed"], false);
    let advice = report["recommendations"].as_array().unwrap();
    assert!(advice.iter().any(|a| a["code"] == "review_access_path"));
    assert!(advice.iter().any(|a| a["code"] == "repeat_capture"));
    assert!(!report.to_string().contains("private_identifier"));
}

#[test]
fn tail_advice_requires_twenty_observations_per_side() {
    let old: Vec<_> = (0..20).map(|_| sample(1.0, "Result")).collect();
    let new: Vec<_> = (0..20)
        .map(|i| sample(if i >= 18 { 30.0 } else { 1.0 }, "Result"))
        .collect();
    let report = compare(&old, &new, &Budget::default()).unwrap();
    assert_eq!(report["before"]["p95_ms"].as_f64(), Some(1.0));
    assert_eq!(report["after"]["p95_ms"].as_f64(), Some(30.0));
    assert_eq!(report["failed"], false);
    assert!(report["recommendations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["code"] == "review_tail"));
    let small = compare(&old[..2], &new[18..], &Budget::default()).unwrap();
    assert!(!small["recommendations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["code"] == "review_tail"));
}
