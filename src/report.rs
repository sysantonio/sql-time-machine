use serde_json::Value;
use std::fmt::Write;

fn display(value: &Value) -> String {
    match value.as_f64() {
        Some(n) => format!("{n:.3}"),
        None => "n/a".into(),
    }
}

fn blocks(value: &Value) -> String {
    value
        .as_f64()
        .map(|n| n.to_string())
        .unwrap_or_else(|| "n/a".into())
}

fn reason(code: &str) -> &str {
    match code {
        "insufficient_samples" => "Collect more runs on the side below the minimum.",
        "timing" => "Median execution time exceeds both slowdown allowances.",
        "shared_read_missing" => "Capture Shared Read Blocks with BUFFERS in every run.",
        "temp_written_missing" => "Capture Temp Written Blocks with BUFFERS in every run.",
        "shared_read_increase" => "Median shared reads exceed the allowed increase.",
        "temp_written_increase" => "Median temporary writes exceed the allowed increase.",
        "scan_change" => "Review the observed switch to sequential access.",
        _ => code,
    }
}

pub fn human(report: &Value) -> String {
    let mut out = String::new();
    let status = if report["failed"] == true {
        "FAIL"
    } else {
        "PASS"
    };
    let percent = report["delta_percent"]
        .as_f64()
        .map(|v| format!("{v:+.1}%"))
        .unwrap_or_else(|| "relative change undefined".into());
    writeln!(
        out,
        "{status}   {} ms -> {} ms   ({} ms, {percent})",
        display(&report["before"]["median_ms"]),
        display(&report["after"]["median_ms"]),
        display(&report["delta_ms"])
    )
    .unwrap();
    for code in report["reasons"].as_array().unwrap() {
        writeln!(out, "  * {}", reason(code.as_str().unwrap())).unwrap();
    }
    let budget = &report["budget"];
    writeln!(
        out,
        "Timing limits   {}% and {} ms   |   min samples {}   |   block scan change {}",
        budget["max_percent"], budget["min_ms"], budget["min_samples"], budget["fail_on_scan"]
    )
    .unwrap();
    for (label, median, delta, limit) in [
        (
            "Shared reads",
            "median_shared_read",
            "delta_read_blocks",
            "max_read_blocks_increase",
        ),
        (
            "Temp writes",
            "median_temp_written",
            "delta_temp_blocks",
            "max_temp_blocks_increase",
        ),
    ] {
        let cap = budget[limit]
            .as_u64()
            .map(|n| format!("   limit +{n}"))
            .unwrap_or_default();
        writeln!(
            out,
            "{label}   {} -> {} blocks   change {}{cap}",
            blocks(&report["before"][median]),
            blocks(&report["after"][median]),
            blocks(&report[delta])
        )
        .unwrap();
    }
    for side in ["before", "after"] {
        let summary = &report[side];
        let plan = &summary["plan"];
        writeln!(
            out,
            "\n{side}   {} sample(s)   {}..{} ms   MAD {} ms   |   plan #{} ({})",
            summary["samples"],
            display(&summary["min_ms"]),
            display(&summary["max_ms"]),
            display(&summary["mad_ms"]),
            summary["representative_input"],
            plan["root"]
        )
        .unwrap();
        let counters = &plan["buffers"];
        writeln!(
            out,
            "  Plan blocks   shared hit/read {}/{}   temporary read/written {}/{}",
            blocks(&counters["shared_hit"]),
            blocks(&counters["shared_read"]),
            blocks(&counters["temp_read"]),
            blocks(&counters["temp_written"])
        )
        .unwrap();
        writeln!(
            out,
            "  Row estimates checked {}/{} nodes",
            plan["nodes_with_row_metrics"], plan["nodes"]
        )
        .unwrap();
        for error in plan["row_errors"].as_array().unwrap() {
            let label = match error.get("alias") {
                Some(Value::String(_)) => format!(" {}", error["alias"]),
                _ => String::new(),
            };
            writeln!(
                out,
                "  {}{label}   rows/loop estimated {} actual {}   loops {}   q-error {}",
                error["node"],
                error["estimated_per_loop"],
                error["actual_per_loop"],
                error["loops"],
                display(&error["q_error"])
            )
            .unwrap();
        }
    }
    if let Some(advice) = report["recommendations"].as_array() {
        for item in advice {
            writeln!(
                out,
                "  Advice [{}]: {}",
                item["code"].as_str().unwrap_or("unknown"),
                item["message"].as_str().unwrap_or("")
            )
            .unwrap();
        }
    }
    for scan in report["scan_changes"].as_array().unwrap() {
        let label = if report["redacted"] == true {
            "(redacted)".into()
        } else {
            format!("{} (alias {})", scan["relation"], scan["alias"])
        };
        writeln!(
            out,
            "\nCheck access path for {label}   {} -> {} (sequential in {}/{} candidate runs)",
            scan["before"], scan["after"], scan["after_sequential_runs"], scan["after_total_runs"]
        )
        .unwrap();
    }
    out
}
