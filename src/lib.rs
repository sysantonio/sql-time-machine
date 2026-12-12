//! Offline comparison of PostgreSQL EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) files.
pub mod plan;

use plan::Sample;
use serde_json::{json, Value};

pub struct Budget {
    pub max_percent: f64,
    pub min_ms: f64,
    pub fail_on_scan: bool,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_percent: 20.0,
            min_ms: 5.0,
            fail_on_scan: false,
        }
    }
}

struct Group<'a> {
    median: f64,
    sample: &'a Sample,
    summary: Value,
}

fn group(samples: &[Sample]) -> Result<Group<'_>, String> {
    if samples.is_empty() {
        return Err("each side requires at least one sample".into());
    }
    let mut times: Vec<_> = samples.iter().map(|s| s.ms).collect();
    times.sort_by(f64::total_cmp);
    let hi = times.len() / 2;
    let lo = (times.len() - 1) / 2;
    let median = times[lo] + (times[hi] - times[lo]) / 2.0;

    // The lower central observation is deterministic even for an even-sized set.
    let index = samples.iter().position(|s| s.ms == times[lo]).unwrap();
    let sample = &samples[index];
    let summary = json!({
        "samples": samples.len(),
        "median_ms": median,
        "min_ms": times[0],
        "max_ms": times[times.len() - 1],
        "representative_input": index + 1,
        "plan": sample.evidence(),
    });
    Ok(Group {
        median,
        sample,
        summary,
    })
}

/// Compare independent groups. Each time is the statement's Execution Time.
pub fn compare(before: &[Sample], after: &[Sample], budget: &Budget) -> Result<Value, String> {
    if [budget.min_ms, budget.max_percent]
        .iter()
        .any(|x| !x.is_finite() || *x < 0.0)
    {
        return Err("budgets must be nonnegative finite numbers".into());
    }
    let before = group(before)?;
    let after = group(after)?;
    let delta = after.median - before.median;
    let percent = (before.median > 0.0).then(|| (delta / before.median) * 100.0);
    let threshold = budget
        .min_ms
        .max(before.median * (budget.max_percent / 100.0));
    let timing_failed = after.median > before.median + threshold;
    let scans = before.sample.scan_changes(after.sample);
    let failed = timing_failed || (budget.fail_on_scan && !scans.is_empty());

    Ok(json!({
        "before": before.summary,
        "after": after.summary,
        "delta_ms": delta,
        "delta_percent": percent,
        "budget": {
            "max_percent": budget.max_percent,
            "min_ms": budget.min_ms,
            "fail_on_scan": budget.fail_on_scan,
        },
        "timing_failed": timing_failed,
        "scan_changes": scans,
        "failed": failed,
    }))
}
