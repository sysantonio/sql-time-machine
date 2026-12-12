mod report;

use sql_time_machine::{compare, plan, Budget, MAX_SAMPLES, MAX_TOTAL_BYTES, MAX_TOTAL_NODES};
use std::collections::BTreeSet;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

const HELP: &str = "sql-time-machine --before FILE --after FILE [options]

Compare PostgreSQL EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) files offline.
Repeat --before and --after with distinct files for independent sample medians.

  --max-percent N               Relative slowdown allowance (default 20)
  --min-ms N                    Absolute slowdown allowance (default 5)
  --max-read-blocks-increase N  Limit growth in median root Shared Read Blocks
  --max-temp-blocks-increase N  Limit growth in median root Temp Written Blocks
  --min-samples N               Minimum files on each side (default 1)
  --fail-on-scan                Block an indexed-to-sequential scan change
  --redact                      Omit schema, table and alias names
  --json                        Print a versioned JSON report
  -V, --version                 Show the installed version
  -h, --help                    Show this message

Timing fails above both allowances. Each requested block limit is independent
and requires that counter in every sample. Equality passes.
Exit 0 within policy, 1 policy failure, 2 usage or input/output error.";

fn read_samples(
    paths: &[OsString],
    side: &str,
    remaining: &mut usize,
    distinct: &mut BTreeSet<PathBuf>,
    remaining_nodes: &mut usize,
) -> Result<Vec<plan::Sample>, String> {
    let mut samples = Vec::with_capacity(paths.len());
    for (index, path) in paths.iter().enumerate() {
        let label = format!("{side} sample {}", index + 1);
        let canonical = fs::canonicalize(path).map_err(|e| format!("{label}: {e}"))?;
        if !distinct.insert(canonical.clone()) {
            return Err(format!(
                "{label}: repeated plan file; capture independent runs"
            ));
        }
        let meta = fs::metadata(&canonical).map_err(|e| format!("{label}: {e}"))?;
        if !meta.is_file() {
            return Err(format!("{label}: expected a regular plan file"));
        }
        let limit = plan::MAX_PLAN_BYTES.min(*remaining);
        if meta.len() > limit as u64 {
            return Err(format!("{label}: limit is 8 MiB per plan and 64 MiB total"));
        }
        // Bound the actual read too. A capture can still be growing.
        let mut bytes = Vec::new();
        File::open(&canonical)
            .and_then(|file| file.take(limit as u64 + 1).read_to_end(&mut bytes))
            .map_err(|e| format!("{label}: {e}"))?;
        if bytes.len() > limit {
            return Err(format!("{label}: plan exceeds the remaining input limit"));
        }
        *remaining -= bytes.len();
        let sample = plan::parse(&bytes).map_err(|e| format!("{label}: {e}"))?;
        *remaining_nodes = remaining_nodes
            .checked_sub(sample.node_count())
            .ok_or("combined plans exceed 65,536 nodes")?;
        samples.push(sample);
    }
    Ok(samples)
}

fn number<T: FromStr>(value: Option<OsString>, flag: &str) -> Result<T, String> {
    value
        .and_then(|s| s.into_string().ok())
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("invalid or missing number for {flag}"))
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
    let mut seen = BTreeSet::new();
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let flag = arg.to_str().ok_or("expected an option, see --help")?;
        if !matches!(flag, "--before" | "--after") && !seen.insert(flag.to_owned()) {
            return Err("only --before and --after can be repeated".into());
        }
        match flag {
            "--before" => before.push(args.next().ok_or("--before expects a file")?),
            "--after" => after.push(args.next().ok_or("--after expects a file")?),
            "--max-percent" => budget.max_percent = number(args.next(), flag)?,
            "--min-ms" => budget.min_ms = number(args.next(), flag)?,
            "--min-samples" => budget.min_samples = number(args.next(), flag)?,
            "--max-read-blocks-increase" => {
                budget.max_read_blocks_increase = Some(number(args.next(), flag)?)
            }
            "--max-temp-blocks-increase" => {
                budget.max_temp_blocks_increase = Some(number(args.next(), flag)?)
            }
            "--fail-on-scan" => budget.fail_on_scan = true,
            "--redact" => budget.redact = true,
            "--json" => json = true,
            "--version" | "-V" => {
                emit(concat!("sql-time-machine ", env!("CARGO_PKG_VERSION")))?;
                return Ok(false);
            }
            "--help" | "-h" => {
                emit(HELP)?;
                return Ok(false);
            }
            _ => return Err("unknown argument, see --help".into()),
        }
    }
    budget.validate()?;
    if before.is_empty() || after.is_empty() {
        return Err("supply both --before and --after, see --help".into());
    }
    if before.len().max(after.len()) > MAX_SAMPLES {
        return Err(format!("at most {MAX_SAMPLES} samples per side"));
    }
    let mut remaining = MAX_TOTAL_BYTES;
    let mut distinct = BTreeSet::new();
    let mut remaining_nodes = MAX_TOTAL_NODES;
    let before = read_samples(
        &before,
        "before",
        &mut remaining,
        &mut distinct,
        &mut remaining_nodes,
    )?;
    let after = read_samples(
        &after,
        "after",
        &mut remaining,
        &mut distinct,
        &mut remaining_nodes,
    )?;
    let report = compare(&before, &after, &budget)?;
    let text = if json {
        report.to_string()
    } else {
        report::human(&report)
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
