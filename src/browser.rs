//! Narrow byte interface for the browser worker. No generated bindings or imports.
//! The caller must copy the result before allocating another request.
use crate::{compare, plan, Budget};
use serde_json::{json, Value};
use std::cell::RefCell;

const LIMIT: usize = 8 * 1024 * 1024;

thread_local! {
    static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn samples(body: &Value, side: &str) -> Result<Vec<plan::Sample>, String> {
    let list = body[side].as_array().ok_or("missing sample list")?;
    if list.is_empty() || list.len() > 30 {
        return Err("Choose 1 to 30 files per side".into());
    }
    list.iter()
        .enumerate()
        .map(|(i, s)| {
            let raw = s.as_str().ok_or("Expected a JSON file as text")?;
            plan::parse(raw.as_bytes()).map_err(|e| format!("{side} sample {}: {e}", i + 1))
        })
        .collect()
}

fn evaluate(raw: &[u8]) -> Result<Value, String> {
    let v = crate::strict_json::parse(raw).map_err(|_| "invalid request")?;
    let object = v.as_object().ok_or("expected a request object")?;
    const FIELDS: &[&str] = &[
        "before",
        "after",
        "max_percent",
        "min_ms",
        "reads",
        "writes",
        "minimum",
        "scan",
    ];
    if object.keys().any(|k| !FIELDS.contains(&k.as_str())) {
        return Err("unknown request field".into());
    }
    let blocks = |k: &str| match &v[k] {
        Value::Null => Ok(None),
        n => n.as_u64().map(Some).ok_or("invalid block limit"),
    };
    let budget = Budget {
        max_percent: v["max_percent"].as_f64().ok_or("invalid percentage")?,
        min_ms: v["min_ms"].as_f64().ok_or("invalid duration")?,
        max_read_blocks_increase: blocks("reads")?,
        max_temp_blocks_increase: blocks("writes")?,
        min_samples: v["minimum"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=30).contains(n))
            .ok_or("invalid sample count")?,
        fail_on_scan: v["scan"].as_bool().ok_or("invalid scan policy")?,
        redact: true,
    };
    compare(&samples(&v, "before")?, &samples(&v, "after")?, &budget)
}

#[no_mangle]
pub extern "C" fn prepare(len: usize) -> *mut u8 {
    BUFFER.with_borrow_mut(|b| {
        b.clear();
        if len == 0 || len > LIMIT {
            return std::ptr::null_mut();
        }
        b.resize(len, 0);
        b.as_mut_ptr()
    })
}

#[no_mangle]
pub extern "C" fn analyze() -> *const u8 {
    BUFFER.with_borrow_mut(|b| {
        let report = evaluate(b).unwrap_or_else(|error| json!({ "error": error }));
        *b = report.to_string().into_bytes();
        b.as_ptr()
    })
}

#[no_mangle]
pub extern "C" fn result_size() -> usize {
    BUFFER.with_borrow(|b| b.len())
}
