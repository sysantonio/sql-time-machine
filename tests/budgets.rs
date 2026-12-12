use serde_json::{json, Value};
use sql_time_machine::{
    compare,
    plan::{parse, Sample, MAX_BLOCKS, MAX_PLAN_BYTES},
    Budget, MAX_SAMPLES,
};
use std::process::{Command, Output};

fn sample(ms: f64, plan: Value) -> Sample {
    let doc = json!({"Execution Time": ms, "Plan": plan});
    parse(doc.to_string().as_bytes()).unwrap()
}

fn measured(ms: f64, reads: u64, writes: u64) -> Sample {
    sample(
        ms,
        json!({
            "Node Type": "Result",
            "Shared Read Blocks": reads,
            "Temp Written Blocks": writes,
            "Temp Read Blocks": 777
        }),
    )
}

fn strict() -> Budget {
    Budget {
        max_read_blocks_increase: Some(0),
        max_temp_blocks_increase: Some(0),
        ..Budget::default()
    }
}

#[test]
fn block_medians_are_independent_of_timing_and_resist_single_outliers() {
    let a = [
        measured(1.0, 4, 8),
        measured(2.0, 1000, 1000),
        measured(3.0, 6, 9),
    ];
    let b = [
        measured(2.0, 8, 15),
        measured(3.0, 10, 16),
        measured(40.0, 8, 15),
    ];
    let report = compare(&a, &b, &strict()).unwrap();
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["tool_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(report["before"]["median_shared_read"], 6.0);
    assert_eq!(report["before"]["plan"]["buffers"]["shared_read"], 1000);
    assert_eq!(report["after"]["mad_ms"], 1.0);
    assert_eq!(report["delta_read_blocks"], 2.0);
    assert_eq!(report["delta_temp_blocks"], 6.0);
    assert_eq!(report["timing_failed"], false);
    assert_eq!(
        report["reasons"],
        json!(["shared_read_increase", "temp_written_increase"])
    );
}

#[test]
fn equality_passes_and_half_block_changes_do_not_round_down() {
    let a = [measured(1.0, 10, 12), measured(3.0, 11, 10)];
    let b = [measured(2.0, 13, 13)];
    let budget = Budget {
        max_read_blocks_increase: Some(2),
        max_temp_blocks_increase: Some(2),
        ..Budget::default()
    };
    let up = compare(&a, &b, &budget).unwrap();
    assert_eq!(up["delta_read_blocks"], 2.5);
    assert_eq!(up["reasons"], json!(["shared_read_increase"]));
    let down = compare(&b, &a, &strict()).unwrap();
    assert_eq!(down["delta_temp_blocks"], -2.0);
    assert_eq!(down["failed"], false);
}

#[test]
fn requesting_a_missing_counter_blocks_even_if_representative_has_it() {
    let a = [
        measured(2.0, 2, 1),
        sample(3.0, json!({"Node Type":"Result"})),
    ];
    let b = [measured(2.0, 2, 1)];
    let open = compare(&a, &b, &Budget::default()).unwrap();
    assert_eq!(open["failed"], false);
    assert!(open["before"]["median_shared_read"].is_null());
    assert!(open["delta_temp_blocks"].is_null());
    let closed = compare(&a, &b, &strict()).unwrap();
    assert_eq!(closed["failed"], true);
    assert_eq!(
        closed["reasons"],
        json!(["shared_read_missing", "temp_written_missing"])
    );
}

#[test]
fn report_collects_all_failures_in_stable_order() {
    let old = [parse(include_bytes!("../examples/before.json")).unwrap()];
    let new = [parse(include_bytes!("../examples/after.json")).unwrap()];
    let budget = Budget {
        min_samples: 2,
        fail_on_scan: true,
        ..strict()
    };
    let report = compare(&old, &new, &budget).unwrap();
    assert_eq!(
        report["reasons"],
        json!([
            "insufficient_samples",
            "timing",
            "shared_read_increase",
            "scan_change"
        ])
    );
}

#[test]
fn redaction_keeps_findings_but_omits_identifiers_and_custom_labels() {
    let make = |kind: &str| {
        sample(
            3.0,
            json!({
                "Node Type": "tenant_private_extension",
                "Plans": [{
                    "Node Type": kind, "Schema": "private_schema", "Relation Name": "private_table",
                    "Alias": "private_alias", "Plan Rows": 15, "Actual Rows": 1, "Actual Loops": 2,
                    "Filter": "private_literal"
                }]
            }),
        )
    };
    let a = [make("Index Scan")];
    let b = [make("Seq Scan")];
    let report = compare(
        &a,
        &b,
        &Budget {
            redact: true,
            fail_on_scan: true,
            ..strict()
        },
    )
    .unwrap();
    assert!(!report.to_string().contains("private"));
    assert_eq!(report["redacted"], true);
    assert!(report["scan_changes"][0].get("relation").is_none());
    assert_eq!(report["after"]["plan"]["row_errors"][0]["q_error"], 15.0);
    assert_eq!(report["scan_changes"][0]["after"], "Seq Scan");
    assert!(a[0].evidence().to_string().contains("private_alias"));
}

#[test]
fn input_and_policy_limits_return_errors() {
    let oversized = vec![b' '; MAX_PLAN_BYTES + 1];
    assert!(matches!(parse(&oversized), Err(e) if e.contains("8 MiB")));
    for node in [
        json!({"Node Type": "Scan", "Alias": 12}),
        json!({"Node Type": "Scan", "Actual Loops": 0.5}),
        json!({"Node Type": " "}),
        json!({"Node Type": "Scan", "Temp Written Blocks": MAX_BLOCKS + 1}),
    ] {
        let doc = json!({"Plan":node,"Execution Time":1});
        assert!(parse(doc.to_string().as_bytes()).is_err());
    }
    for count in [0, MAX_SAMPLES + 1] {
        let budget = Budget {
            min_samples: count,
            ..strict()
        };
        assert!(budget.validate().is_err());
    }
    let budget = Budget {
        max_read_blocks_increase: Some(MAX_BLOCKS + 1),
        ..strict()
    };
    assert!(budget.validate().is_err());
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sql-time-machine"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "--before",
            "examples/before.json",
            "--after",
            "examples/after.json",
        ])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn cli_redacts_human_and_machine_reports_and_enforces_read_delta() {
    let result = cli(&[
        "--redact",
        "--min-ms",
        "100",
        "--max-read-blocks-increase",
        "4386",
    ]);
    assert_eq!(result.status.code(), Some(1));
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(!text.contains("orders"));
    assert!(text.contains("4387"));
    let ok = cli(&[
        "--json",
        "--redact",
        "--min-ms",
        "100",
        "--max-read-blocks-increase",
        "4387",
        "--max-temp-blocks-increase",
        "0",
    ]);
    assert!(ok.status.success());
    let report: Value = serde_json::from_slice(&ok.stdout).unwrap();
    assert_eq!(report["reasons"], json!([]));
    assert!(!report.to_string().contains("orders"));
}

#[test]
fn invalid_flags_exit_two_but_an_insufficient_sample_guard_emits_a_report() {
    for args in [
        &["--min-samples", "0"][..],
        &["--max-temp-blocks-increase", "-1"],
        &["--max-read-blocks-increase", "0.5"],
        &["--min-ms", "1", "--min-ms", "1000"],
    ] {
        let error = cli(args);
        assert_eq!(error.status.code(), Some(2));
        assert!(error.stdout.is_empty());
    }
    let result = cli(&["--min-samples", "3", "--min-ms", "100", "--json"]);
    assert_eq!(result.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["reasons"], json!(["insufficient_samples"]));
}
