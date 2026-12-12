//! Deterministic generated workload. Timing is descriptive, not a latency SLA.
use serde_json::json;
use sql_time_machine::{compare, plan::parse, Budget};
use std::time::Instant;

fn main() {
    let mut cohorts = Vec::new();
    for kind in ["Index Scan", "Seq Scan"] {
        let nodes: Vec<_> = (0..127)
            .map(|i| {
                json!({"Node Type":kind,"Relation Name":format!("r{i}"),
                "Actual Loops":1,"Actual Rows":100,"Plan Rows":1})
            })
            .collect();
        let data = json!({"Execution Time": 10.0, "Plan": {"Node Type":"Append","Plans":nodes}})
            .to_string();
        cohorts.push(data);
    }
    let started = Instant::now();
    let before: Vec<_> = (0..256)
        .map(|_| parse(cohorts[0].as_bytes()).unwrap())
        .collect();
    let after: Vec<_> = (0..256)
        .map(|_| parse(cohorts[1].as_bytes()).unwrap())
        .collect();
    let parse_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let report = compare(
        &before,
        &after,
        &Budget {
            fail_on_scan: true,
            redact: true,
            ..Budget::default()
        },
    )
    .unwrap();
    let compare_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(report["scan_changes"].as_array().unwrap().len(), 127);
    assert_eq!(report["failed"], true);
    println!(
        "{}",
        json!({"benchmark":"rust-generated-v1","samples":512,"nodes":65536,
        "parse_ms":parse_ms,"compare_ms":compare_ms,"scan_changes":127,
        "json_report_bytes":report.to_string().len()})
    );
}
