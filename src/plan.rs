//! Project a PostgreSQL plan onto metrics safe to compare across different trees.
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

type Object = Map<String, Value>;

// Schema can be absent in non-VERBOSE output. Alias distinguishes self-joins.
type Relation = (Option<String>, String, String);

#[derive(Default)]
struct Access {
    indexed: BTreeSet<String>,
    sequential: bool,
}

pub struct Sample {
    pub ms: f64,
    root: String,
    buffers: Value,
    scans: BTreeMap<Relation, Access>,
    row_errors: Vec<Value>,
    nodes: usize,
    measured_nodes: usize,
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
            .map(Some)
            .ok_or_else(|| format!("expected a nonnegative integer for {key}")),
    }
}

fn field<'a>(object: &'a Object, key: &str) -> Option<&'a str> {
    object.get(key)?.as_str().filter(|s| !s.is_empty())
}

pub fn parse(bytes: &[u8]) -> Result<Sample, String> {
    let doc: Value = serde_json::from_slice(bytes)
        .map_err(|e| format!("invalid JSON at line {}, column {}", e.line(), e.column()))?;
    let entry = match &doc {
        Value::Array(items) if items.len() == 1 => &items[0],
        Value::Object(_) => &doc,
        _ => return Err("expected one PostgreSQL plan per file".into()),
    };
    let entry = entry.as_object().ok_or("expected an EXPLAIN object")?;
    let ms = metric(entry, "Execution Time")?
        .ok_or("missing Execution Time, capture ANALYZE with SUMMARY enabled")?;
    let root = entry
        .get("Plan")
        .and_then(Value::as_object)
        .ok_or("missing Plan object")?;

    // Parent counters already include their children. Summing them double counts.
    let mut sample = Sample {
        ms,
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
    };
    sample.visit(root)?;
    Ok(sample)
}

impl Sample {
    fn visit(&mut self, node: &Object) -> Result<(), String> {
        let kind = field(node, "Node Type").ok_or("missing Node Type")?;
        let loops = metric(node, "Actual Loops")?;
        let estimate = metric(node, "Plan Rows")?;
        let actual = metric(node, "Actual Rows")?;
        let relation = field(node, "Relation Name");
        let alias = field(node, "Alias").or(relation);
        let schema = field(node, "Schema");
        self.nodes += 1;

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
                let ratio = (low > 0.0).then(|| high / low);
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
                self.visit(child.as_object().ok_or("invalid child plan")?)?;
            }
        }
        Ok(())
    }

    pub fn evidence(&self) -> Value {
        json!({
            "execution_ms": self.ms,
            "root": self.root,
            "buffers": self.buffers,
            "nodes": self.nodes,
            "nodes_with_row_metrics": self.measured_nodes,
            "row_errors": self.row_errors,
        })
    }

    pub fn scan_changes(&self, after: &Sample) -> Vec<Value> {
        let mut changes = Vec::new();
        for (key, old) in &self.scans {
            if old.sequential || old.indexed.is_empty() {
                continue;
            }
            if let Some(new) = after.scans.get(key) {
                if new.sequential && new.indexed.is_empty() {
                    changes.push(json!({
                        "schema": key.0,
                        "relation": key.1,
                        "alias": key.2,
                        "before": old.indexed,
                        "after": "Seq Scan",
                    }));
                }
            }
        }
        changes
    }
}
