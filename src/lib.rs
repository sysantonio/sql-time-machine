//! Offline comparison of PostgreSQL EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) files.
mod advice;
#[cfg(target_arch = "wasm32")]
mod browser;
pub mod plan;
mod strict_json;

use plan::Sample;
use serde_json::{json, Value};

pub const MAX_SAMPLES: usize = 256;
pub const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_TOTAL_NODES: usize = 65_536;
pub const MAX_SCAN_CHANGES: usize = 8192;

#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub max_percent: f64,
    pub min_ms: f64,
    pub fail_on_scan: bool,
    pub max_read_blocks_increase: Option<u64>,
    pub max_temp_blocks_increase: Option<u64>,
    pub min_samples: usize,
    pub redact: bool,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_percent: 20.0,
            min_ms: 5.0,
            fail_on_scan: false,
            max_read_blocks_increase: None,
            max_temp_blocks_increase: None,
            min_samples: 1,
            redact: false,
        }
    }
}

impl Budget {
    pub fn validate(&self) -> Result<(), String> {
        if [self.min_ms, self.max_percent]
            .iter()
            .any(|x| !x.is_finite() || *x < 0.0)
        {
            return Err("time budgets must be nonnegative finite numbers".into());
        }
        if !(1..=MAX_SAMPLES).contains(&self.min_samples) {
            return Err(format!("min-samples must be between 1 and {MAX_SAMPLES}"));
        }
        for n in [self.max_read_blocks_increase, self.max_temp_blocks_increase]
            .into_iter()
            .flatten()
        {
            if n > plan::MAX_BLOCKS {
                return Err(format!("block budgets cannot exceed {}", plan::MAX_BLOCKS));
            }
        }
        Ok(())
    }
}

struct Group {
    median: f64,
    reads: Option<f64>,
    writes: Option<f64>,
    summary: Value,
}

// All callers supply a nonempty set of finite nonnegative numbers.
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let lo = values[(values.len() - 1) / 2];
    let hi = values[values.len() / 2];
    lo + (hi - lo) / 2.0
}

// A missing observation makes the whole group unavailable for that counter.
// Dropping it silently would change which runs enter the cost comparison.
fn blocks(samples: &[Sample], key: &str) -> Option<f64> {
    let mut numbers = samples
        .iter()
        .map(|s| s.blocks(key).map(|n| n as f64))
        .collect::<Option<Vec<_>>>()?;
    Some(median(&mut numbers))
}

fn group(samples: &[Sample], redact: bool) -> Result<Group, String> {
    let mut times: Vec<_> = samples.iter().map(|s| s.ms).collect();
    if times
        .iter()
        .any(|t| !t.is_finite() || *t < 0.0 || *t > 1_000_000_000_000.0)
    {
        return Err("invalid execution time".into());
    }
    let center = median(&mut times);
    let mut distances: Vec<_> = times.iter().map(|t| (t - center).abs()).collect();
    let mad = median(&mut distances);
    let reads = blocks(samples, "shared_read");
    let writes = blocks(samples, "temp_written");

    // Keep the lower central observation, resolving equal times by input order.
    let lower = times[(times.len() - 1) / 2];
    let index = samples.iter().position(|s| s.ms == lower).unwrap();
    let sample = &samples[index];
    let summary = json!({
        "samples": samples.len(),
        "median_ms": center,
        "mad_ms": mad,
        "p95_ms": times[(95 * times.len()).div_ceil(100) - 1],
        "min_ms": times[0],
        "max_ms": times[times.len() - 1],
        "median_shared_read": reads,
        "median_temp_written": writes,
        "representative_input": index + 1,
        "plan": sample.report_evidence(redact),
    });
    Ok(Group {
        median: center,
        reads,
        writes,
        summary,
    })
}

fn check_blocks(
    delta: Option<f64>,
    limit: Option<u64>,
    missing: &'static str,
    exceeded: &'static str,
    reasons: &mut Vec<&'static str>,
) {
    if let Some(cap) = limit {
        match delta {
            None => reasons.push(missing),
            Some(n) if n > cap as f64 => reasons.push(exceeded),
            _ => {}
        }
    }
}

/// Compare independent groups. A valid comparison may fail for insufficient
/// evidence. Invalid inputs return an error instead of a partial report.
pub fn compare(before: &[Sample], after: &[Sample], budget: &Budget) -> Result<Value, String> {
    budget.validate()?;
    for n in [before.len(), after.len()] {
        if !(1..=MAX_SAMPLES).contains(&n) {
            return Err(format!("supply 1 to {MAX_SAMPLES} samples per side"));
        }
    }
    let bytes: u64 = before
        .iter()
        .chain(after)
        .map(|sample| sample.source_bytes as u64)
        .sum();
    if bytes > MAX_TOTAL_BYTES as u64 {
        return Err("combined plans exceed 64 MiB".into());
    }

    let nodes: usize = before.iter().chain(after).map(Sample::node_count).sum();
    if nodes > MAX_TOTAL_NODES {
        return Err("combined plans exceed 65,536 nodes".into());
    }

    let mut reasons = Vec::new();
    if before.len().min(after.len()) < budget.min_samples {
        reasons.push("insufficient_samples");
    }
    let scans = plan::compare_scans(before, after, budget.redact);
    if scans.len() > MAX_SCAN_CHANGES {
        return Err("combined plans exceed 8,192 distinct scan changes".into());
    }
    let before = group(before, budget.redact)?;
    let after = group(after, budget.redact)?;
    let delta = after.median - before.median;
    let percent = (before.median > 0.0)
        .then(|| (delta / before.median) * 100.0)
        .filter(|v| v.is_finite());
    let threshold = budget
        .min_ms
        .max(before.median * (budget.max_percent / 100.0));
    let timing_failed = after.median > before.median + threshold;
    if timing_failed {
        reasons.push("timing");
    }
    let reads = after.reads.zip(before.reads).map(|(a, b)| a - b);
    let writes = after.writes.zip(before.writes).map(|(a, b)| a - b);
    check_blocks(
        reads,
        budget.max_read_blocks_increase,
        "shared_read_missing",
        "shared_read_increase",
        &mut reasons,
    );
    check_blocks(
        writes,
        budget.max_temp_blocks_increase,
        "temp_written_missing",
        "temp_written_increase",
        &mut reasons,
    );
    if budget.fail_on_scan && !scans.is_empty() {
        reasons.push("scan_change");
    }

    let recommendations =
        advice::recommend(&before.summary, &after.summary, &scans, &reasons, budget);

    Ok(json!({
        "schema_version": 1,
        "tool_version": env!("CARGO_PKG_VERSION"),
        "redacted": budget.redact,
        "before": before.summary,
        "after": after.summary,
        "delta_ms": delta,
        "delta_percent": percent,
        "delta_read_blocks": reads,
        "delta_temp_blocks": writes,
        "budget": {
            "max_percent": budget.max_percent,
            "min_ms": budget.min_ms,
            "fail_on_scan": budget.fail_on_scan,
            "min_samples": budget.min_samples,
            "max_read_blocks_increase": budget.max_read_blocks_increase,
            "max_temp_blocks_increase": budget.max_temp_blocks_increase,
        },
        "timing_failed": timing_failed,
        "scan_changes": scans,
        "failed": !reasons.is_empty(),
        "reasons": reasons,
        "recommendations": recommendations,
    }))
}
