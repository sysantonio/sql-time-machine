use serde_json::json;
use sql_time_machine::plan::parse;

#[test]
fn tree_preserves_parent_relationships_without_identifiers() {
    let source = json!({
        "Execution Time": 2.5,
        "Plan": {
            "Node Type": "Hash Join",
            "Plans": [
                {"Node Type": "Seq Scan", "Relation Name": "private_orders",
                 "Filter": "private_condition", "Actual Loops": 1, "Actual Rows": 100},
                {"Node Type": "Hash", "Plans": [
                    {"Node Type": "tenant_private_node", "Actual Loops": 0}
                ]}
            ]
        }
    });
    let plan = parse(source.to_string().as_bytes()).unwrap();
    let report = plan.evidence();
    let tree = &report["tree"];
    assert_eq!(tree[0]["parent"], json!(null));
    assert_eq!(tree[1]["parent"], 0);
    assert_eq!(tree[3]["parent"], 2);
    assert_eq!(tree[3]["kind"], "Other");
    assert_eq!(tree[1]["actual_rows"], 100);
    assert!(!tree.to_string().contains("private"));
    assert_eq!(report["tree_truncated"], false);
}

#[test]
fn truncation_limits_display_only_not_analysis() {
    let children: Vec<_> = (0..140)
        .map(|_| json!({"Node Type": "Result"}))
        .collect();
    let plan = parse(
        json!({"Execution Time":1,"Plan":{"Node Type":"Append","Plans":children}})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    let report = plan.evidence();
    assert_eq!(report["nodes"], 141);
    assert_eq!(report["tree"].as_array().unwrap().len(), 128);
    assert_eq!(report["tree_truncated"], true);
}
