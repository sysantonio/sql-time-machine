//! Project a PostgreSQL plan onto metrics safe to compare across different trees.
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_PLAN_BYTES: usize = 8 * 1024 * 1024;
// Even sample counts can produce half blocks. Keep every half-integer exact in
// both Rust f64 arithmetic and JavaScript consumers of the JSON report.
pub const MAX_BLOCKS: u64 = (1_u64 << 52) - 1;
const MAX_NODES: usize = 8192;
const MAX_DISPLAY_NODES: usize = 128;

type Object = Map<String, Value>;

// Schema can be absent in non-VERBOSE output. Alias distinguishes self-joins.
type Relation = (Option<String>, String, String);

#[derive(Default)]
struct Access {
    indexed: BTreeSet<String>,
    sequential: bool,
}

#[derive(Default)]
struct ScanEvidence {
    indexed_runs: usize,
    sequential_runs: usize,
    mixed_runs: usize,
    indexed: BTreeSet<String>,
}

pub struct Sample {
    pub ms: f64,
    pub(crate) source_bytes: usize,
    root: String,
    buffers: Value,
    scans: BTreeMap<Relation, Access>,
    row_errors: Vec<Value>,
    nodes: usize,
    measured_nodes: usize,
    display_nodes: Vec<Value>,
}

fn metric(object: &Object, key: &str) -> Result<Option<f64>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(Some)
            .ok_or_else(|| format!("expected a nonnegative number for {key}")),
    }
}

fn count(object: &Object, key: &str) -> Result<Option<u64>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .filter(|value| *value <= MAX_BLOCKS)
            .map(Some)
            .ok_or_else(|| format!("expected an integer from 0 to {MAX_BLOCKS} for {key}")),
    }
}

fn field<'a>(object: &'a Object, key: &str) -> Option<&'a str> {
    object.get(key)?.as_str().filter(|s| !s.is_empty())
}

pub fn parse(bytes: &[u8]) -> Result<Sample, String> {
    if bytes.len() > MAX_PLAN_BYTES {
        return Err("plan exceeds 8 MiB".into());
    }
    let doc = crate::strict_json::parse(bytes)
        .map_err(|e| format!("invalid JSON at line {}, column {}", e.line(), e.column()))?;
    let entry = match &doc {
        Value::Array(items) if items.len() == 1 => &items[0],
        Value::Object(_) => &doc,
        _ => return Err("expected one PostgreSQL plan per file".into()),
    };
    let entry = entry.as_object().ok_or("expected an EXPLAIN object")?;
    let ms = metric(entry, "Execution Time")?
        .ok_or("missing Execution Time, capture ANALYZE with SUMMARY enabled")?;
    if ms > 1_000_000_000_000.0 {
        return Err("Execution Time exceeds supported range".into());
    }
    let root = entry
        .get("Plan")
        .and_then(Value::as_object)
        .ok_or("missing Plan object")?;

    // Parent counters already include their children. Summing them double counts.
    let mut sample = Sample {
        ms,
        source_bytes: bytes.len(),
        root: field(root, "Node Type").ok_or("missing Node Type")?.into(),
        buffers: json!({
            "shared_hit": count(root, "Shared Hit Blocks")?,
            "shared_read": count(root, "Shared Read Blocks")?,
            "temp_read": count(root, "Temp Read Blocks")?,
            "temp_written": count(root, "Temp Written Blocks")?,
        }),
        scans: BTreeMap::new(),
        row_errors: Vec::new(),
        nodes: 0,
        measured_nodes: 0,
        display_nodes: Vec::new(),
    };
    sample.visit(root, None)?;
    Ok(sample)
}

impl Sample {
    fn visit(&mut self, node: &Object, parent: Option<usize>) -> Result<(), String> {
        if self.nodes >= MAX_NODES {
            return Err(format!("plan exceeds {MAX_NODES} nodes"));
        }
        let kind = field(node, "Node Type").ok_or("missing Node Type")?;
        if kind.trim().is_empty() || kind.len() > 256 || kind.chars().any(char::is_control) {
            return Err("invalid Node Type".into());
        }
        for key in ["Relation Name", "Alias", "Schema"] {
            if let Some(raw) = node.get(key) {
                if !matches!(raw.as_str(), Some(s) if !s.is_empty() && s.len() <= 1024) {
                    return Err(format!("invalid {key}"));
                }
            }
        }
        let loops = metric(node, "Actual Loops")?;
        if loops.is_some_and(|n| n.fract() != 0.0) {
            return Err("Actual Loops must be an integer".into());
        }
        let estimate = metric(node, "Plan Rows")?;
        let actual = metric(node, "Actual Rows")?;
        let relation = field(node, "Relation Name");
        let alias = field(node, "Alias").or(relation);
        let schema = field(node, "Schema");
        let id = self.nodes;
        self.nodes += 1;
        // Preorder IDs describe structure, never schema or expression text.
        if id < MAX_DISPLAY_NODES {
            let mut label = json!(kind);
            hide_custom_kind(&mut label);
            self.display_nodes.push(json!({
                "id": id,
                "parent": parent,
                "kind": label,
                "loops": loops,
                "estimated_rows": estimate,
                "actual_rows": actual,
            }));
        }

        // Require evidence that the scan actually ran. Unused branches are common.
        if let (Some(table), Some(name), Some(n)) = (relation, alias, loops) {
            if n > 0.0 {
                let key = (schema.map(str::to_owned), table.to_owned(), name.to_owned());
                match kind {
                    "Index Scan" | "Index Only Scan" | "Bitmap Heap Scan" => {
                        self.scans
                            .entry(key)
                            .or_default()
                            .indexed
                            .insert(kind.into());
                    }
                    "Seq Scan" | "Parallel Seq Scan" => {
                        self.scans.entry(key).or_default().sequential = true;
                    }
                    _ => {}
                }
            }
        }

        // Both row counts are per execution. Multiplying one by loops skews q-error.
        if let (Some(plan), Some(rows), Some(n)) = (estimate, actual, loops) {
            if n > 0.0 {
                self.measured_nodes += 1;
                let low = plan.min(rows);
                let high = plan.max(rows);
                let ratio = (low > 0.0).then(|| high / low).filter(|v| v.is_finite());
                if high > 0.0 && (low == 0.0 || high >= 10.0 * low) {
                    self.row_errors.push(json!({
                        "node": kind,
                        "relation": relation,
                        "alias": alias,
                        "estimated_per_loop": plan,
                        "actual_per_loop": rows,
                        "loops": n,
                        "q_error": ratio,
                    }));
                }
            }
        }

        if let Some(children) = node.get("Plans") {
            for child in children.as_array().ok_or("Plans must be an array")? {
                self.visit(child.as_object().ok_or("invalid child plan")?, Some(id))?;
            }
        }
        Ok(())
    }

    /// Number of analyzed nodes, including nodes outside display evidence.
    pub fn node_count(&self) -> usize {
        self.nodes
    }

    pub(crate) fn blocks(&self, key: &str) -> Option<u64> {
        self.buffers.get(key)?.as_u64()
    }

    pub fn evidence(&self) -> Value {
        self.report_evidence(false)
    }

    pub(crate) fn report_evidence(&self, redact: bool) -> Value {
        let mut evidence = json!({
            "execution_ms": self.ms,
            "root": self.root,
            "buffers": self.buffers,
            "nodes": self.nodes,
            "nodes_with_row_metrics": self.measured_nodes,
            "row_errors": self.row_errors,
            "tree": self.display_nodes,
            "tree_truncated": self.nodes > MAX_DISPLAY_NODES,
        });
        if redact {
            hide_custom_kind(&mut evidence["root"]);
            for row in evidence["row_errors"].as_array_mut().unwrap() {
                let fields = row.as_object_mut().unwrap();
                fields.remove("relation");
                fields.remove("alias");
                hide_custom_kind(&mut row["node"]);
            }
        }
        evidence
    }

    pub fn scan_changes(&self, after: &Sample) -> Vec<Value> {
        self.report_scans(after, false)
    }

    pub(crate) fn report_scans(&self, after: &Sample, redact: bool) -> Vec<Value> {
        compare_scans(
            std::slice::from_ref(self),
            std::slice::from_ref(after),
            redact,
        )
    }
}

fn scan_evidence(samples: &[Sample]) -> BTreeMap<Relation, ScanEvidence> {
    let mut evidence = BTreeMap::<Relation, ScanEvidence>::new();
    for sample in samples {
        for (relation, access) in &sample.scans {
            let item = evidence.entry(relation.clone()).or_default();
            item.indexed.extend(access.indexed.iter().cloned());
            match (access.indexed.is_empty(), access.sequential) {
                (false, false) => item.indexed_runs += 1,
                (true, true) => item.sequential_runs += 1,
                (false, true) => item.mixed_runs += 1,
                (true, false) => {}
            }
        }
    }
    evidence
}

// Compare the entire cohort, not just its median-time representative.
// A baseline with any observed mixed or sequential access is not a new
// sequential-only regression. Missing/unexecuted relations are not evidence.
pub(crate) fn compare_scans(before: &[Sample], after: &[Sample], redact: bool) -> Vec<Value> {
    let old = scan_evidence(before);
    let new = scan_evidence(after);
    let mut changes = Vec::new();
    for (key, baseline) in &old {
        if baseline.indexed_runs == 0 || baseline.sequential_runs > 0 || baseline.mixed_runs > 0 {
            continue;
        }
        if let Some(candidate) = new.get(key) {
            if candidate.sequential_runs == 0 {
                continue;
            }
            let mut change = json!({
                "before": baseline.indexed,
                "after": "Seq Scan",
                "before_indexed_runs": baseline.indexed_runs,
                "before_total_runs": before.len(),
                "after_indexed_runs": candidate.indexed_runs,
                "after_sequential_runs": candidate.sequential_runs,
                "after_mixed_runs": candidate.mixed_runs,
                "after_total_runs": after.len(),
            });
            if !redact {
                change["schema"] = json!(key.0);
                change["relation"] = json!(key.1);
                change["alias"] = json!(key.2);
            }
            changes.push(change);
        }
    }
    changes
}

// Extension-supplied node labels can contain application-specific identifiers.
// Redacted reports only propagate known PostgreSQL operation names.
fn hide_custom_kind(value: &mut Value) {
    const KINDS: &[&str] = &[
        "Aggregate",
        "Append",
        "Bitmap Heap Scan",
        "Bitmap Index Scan",
        "BitmapAnd",
        "BitmapOr",
        "CTE Scan",
        "Custom Scan",
        "Foreign Scan",
        "Function Scan",
        "Gather",
        "Gather Merge",
        "Group",
        "Hash",
        "Hash Join",
        "Incremental Sort",
        "Index Only Scan",
        "Index Scan",
        "Limit",
        "LockRows",
        "Materialize",
        "Memoize",
        "Merge Append",
        "Merge Join",
        "ModifyTable",
        "Named Tuplestore Scan",
        "Nested Loop",
        "Parallel Seq Scan",
        "ProjectSet",
        "Recursive Union",
        "Result",
        "Sample Scan",
        "Seq Scan",
        "SetOp",
        "Sort",
        "Subquery Scan",
        "Table Function Scan",
        "Tid Range Scan",
        "Tid Scan",
        "Unique",
        "Values Scan",
        "WindowAgg",
        "WorkTable Scan",
    ];
    if !KINDS.contains(&value.as_str().unwrap_or_default()) {
        *value = Value::String("Other".into());
    }
}
