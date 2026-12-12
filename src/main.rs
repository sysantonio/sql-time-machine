use serde_json::Value;
use sql_time_machine::{compare, plan, Budget};
use std::env;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::process::ExitCode;

const HELP: &str = "sql-time-machine --before FILE --after FILE [options]

Compare saved PostgreSQL EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) files.
Repeat --before and --after for independent sample medians.

  --max-percent N   Maximum relative slowdown (default 20)
  --min-ms N        Ignore slowdowns up to this many milliseconds (default 5)
  --fail-on-scan    Also fail on a detected indexed-to-sequential scan change
  --json            Print a JSON report
  -h, --help        Show this message

Exit 0 within budget, 1 regression, 2 usage or input/output error.";

fn read_samples(paths: &[OsString], side: &str) -> Result<Vec<plan::Sample>, String> {
    paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let label = format!("{side} sample {}", i + 1);
            let bytes = fs::read(path).map_err(|e| format!("{label}: {e}"))?;
            plan::parse(&bytes).map_err(|e| format!("{label}: {e}"))
        })
        .collect()
}

fn number(value: Option<OsString>, flag: &str) -> Result<f64, String> {
    value
        .and_then(|s| s.into_string().ok())
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("{flag} expects a number"))
}

fn display(value: &Value) -> String {
    match value.as_f64() {
        Some(n) => format!("{n:.3}"),
        None => "n/a".into(),
    }
}

fn human(report: &Value) -> String {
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
    let budget = &report["budget"];
    writeln!(
        out,
        "Time budget   > {}% AND > {} ms   |   fail on scan change {}",
        budget["max_percent"], budget["min_ms"], budget["fail_on_scan"]
    )
    .unwrap();

    for side in ["before", "after"] {
        let summary = &report[side];
        let plan = &summary["plan"];
        let buffers = &plan["buffers"];
        writeln!(
            out,
            "\n{side}   {} sample(s)   {}..{} ms   |   evidence from #{} ({})",
            summary["samples"],
            display(&summary["min_ms"]),
            display(&summary["max_ms"]),
            summary["representative_input"],
            plan["root"]
        )
        .unwrap();
        writeln!(
            out,
            "  Shared blocks hit/read {}/{}   temp blocks read/written {}/{}",
            buffers["shared_hit"],
            buffers["shared_read"],
            buffers["temp_read"],
            buffers["temp_written"]
        )
        .unwrap();
        writeln!(
            out,
            "  Row estimates checked {}/{} nodes",
            plan["nodes_with_row_metrics"], plan["nodes"]
        )
        .unwrap();
        for error in plan["row_errors"].as_array().unwrap() {
            writeln!(
                out,
                "  {} {}   rows/loop estimated {} actual {}   loops {}   q-error {}",
                error["node"],
                error["alias"],
                error["estimated_per_loop"],
                error["actual_per_loop"],
                error["loops"],
                display(&error["q_error"])
            )
            .unwrap();
        }
    }
    for scan in report["scan_changes"].as_array().unwrap() {
        writeln!(
            out,
            "\nCheck access path for {} (alias {})   {} -> {}",
            scan["relation"], scan["alias"], scan["before"], scan["after"]
        )
        .unwrap();
    }
    out
}

fn emit(text: &str) -> Result<(), String> {
    let mut out = io::stdout().lock();
    writeln!(out, "{}", text.trim_end())
        .and_then(|_| out.flush())
        .map_err(|e| format!("cannot write report: {e}"))
}

fn run() -> Result<bool, String> {
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut budget = Budget::default();
    let mut json = false;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--before") => before.push(args.next().ok_or("--before expects a file")?),
            Some("--after") => after.push(args.next().ok_or("--after expects a file")?),
            Some("--max-percent") => budget.max_percent = number(args.next(), "--max-percent")?,
            Some("--min-ms") => budget.min_ms = number(args.next(), "--min-ms")?,
            Some("--fail-on-scan") => budget.fail_on_scan = true,
            Some("--json") => json = true,
            Some("--help" | "-h") => {
                emit(HELP)?;
                return Ok(false);
            }
            _ => return Err("unknown argument, see --help".into()),
        }
    }
    if before.is_empty() || after.is_empty() {
        return Err("supply both --before and --after, see --help".into());
    }
    let report = compare(
        &read_samples(&before, "before")?,
        &read_samples(&after, "after")?,
        &budget,
    )?;
    let text = if json {
        report.to_string()
    } else {
        human(&report)
    };
    emit(&text)?;
    Ok(report["failed"] == true)
}

fn main() -> ExitCode {
    match run() {
        Ok(failed) => ExitCode::from(u8::from(failed)),
        Err(error) => {
            eprintln!("sql-time-machine: {error}");
            ExitCode::from(2)
        }
    }
}
