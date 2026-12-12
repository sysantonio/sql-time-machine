use serde_json::json;
use sql_time_machine::{compare, plan::parse, Budget};

fn wide_plan(n: usize) -> Vec<u8> {
    let children: Vec<_> = (0..n - 1)
        .map(|_| json!({"Node Type":"Result"}))
        .collect();
    json!({"Execution Time": 1.0, "Plan": {"Node Type": "Append", "Plans": children}})
        .to_string()
        .into_bytes()
}

#[test]
fn aggregate_node_limit_never_returns_a_partial_pass() {
    let bytes = wide_plan(8192);
    let before: Vec<_> = (0..4).map(|_| parse(&bytes).unwrap()).collect();
    let mut after: Vec<_> = (0..4).map(|_| parse(&bytes).unwrap()).collect();
    assert!(compare(&before, &after, &Budget::default()).is_ok());
    after.push(parse(&bytes).unwrap());
    assert!(compare(&before, &after, &Budget::default())
        .unwrap_err()
        .contains("65,536 nodes"));
}

#[test]
fn public_sample_cannot_bypass_timing_range() {
    let mut sample = parse(&wide_plan(1)).unwrap();
    sample.ms = 1e300;
    let other = parse(&wide_plan(1)).unwrap();
    assert!(compare(&[sample], &[other], &Budget::default()).is_err());
}
