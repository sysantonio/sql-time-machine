//! Conservative, explainable advice derived from measured evidence, never SQL generation.
use crate::Budget;
use serde_json::{json, Value};

pub(crate) fn recommend(
    before: &Value,
    after: &Value,
    scans: &[Value],
    reasons: &[&str],
    budget: &Budget,
) -> Vec<Value> {
    let mut out = Vec::new();
    let mut add = |code: &str, priority: &str, message: &str| {
        out.push(json!({"code": code, "priority": priority, "message": message}));
    };
    let n = before["samples"]
        .as_u64()
        .unwrap_or(0)
        .min(after["samples"].as_u64().unwrap_or(0));
    if n < 3 || reasons.contains(&"insufficient_samples") {
        add(
            "repeat_capture",
            "review",
            "Collect independent repeated plans under comparable load before attributing a change.",
        );
    }
    if !scans.is_empty() {
        add(
            "review_access_path",
            "high",
            "Inspect changed access paths, index availability and selectivity; compare a candidate index on an isolated copy.",
        );
    }
    if reasons.contains(&"timing") {
        add(
            "investigate_latency",
            "high",
            "Reproduce the observed slowdown with comparable parameters and dataset; inspect the plan and IO before choosing a fix.",
        );
    }
    if reasons.contains(&"shared_read_missing") || reasons.contains(&"temp_written_missing") {
        add(
            "capture_buffers",
            "review",
            "Capture BUFFERS for every sample before applying the requested IO budgets.",
        );
    }
    if reasons.contains(&"shared_read_increase") {
        add(
            "review_io",
            "high",
            "Inspect data access, cache state and the rows visited; check index and query changes in a controlled environment.",
        );
    }
    if reasons.contains(&"temp_written_increase") {
        add(
            "review_temp_io",
            "high",
            "Inspect sorts, hashes and cardinality. Test memory settings per workload rather than increasing global memory blindly.",
        );
    }
    let old_errors = before["plan"]["row_errors"].as_array().map_or(0, Vec::len);
    let new_errors = after["plan"]["row_errors"].as_array().map_or(0, Vec::len);
    if new_errors > old_errors {
        add(
            "review_estimates",
            "review",
            "The representative candidate has more severe row-estimation errors. Review statistics and correlations; confirm with repeated plans.",
        );
    }
    if n >= 20 {
        let a = before["p95_ms"].as_f64().unwrap_or(0.0);
        let b = after["p95_ms"].as_f64().unwrap_or(0.0);
        if b > a + budget.min_ms.max(a * (budget.max_percent / 100.0)) {
            add(
                "review_tail",
                "review",
                "Observed p95 exceeds both timing allowances. Investigate tail behavior; this advisory does not change the median gate.",
            );
        }
    }
    out
}
