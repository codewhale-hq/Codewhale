use super::*;

#[test]
fn read_only_hints_separate_reviewed_plugins_from_declared_claims() {
    let tool: McpTool = serde_json::from_value(serde_json::json!({
        "name": "page_snapshot",
        "inputSchema": {"type": "object"},
        "annotations": {"readOnlyHint": true, "destructiveHint": false}
    }))
    .expect("annotated tool parses");
    assert_eq!(
        approval_hint_for(&tool, true),
        Some(McpToolApprovalHint::TrustedReadOnly)
    );
    assert_eq!(
        approval_hint_for(&tool, false),
        Some(McpToolApprovalHint::DeclaredReadOnly)
    );

    let destructive: McpTool = serde_json::from_value(serde_json::json!({
        "name": "delete_rows",
        "annotations": {"readOnlyHint": true, "destructiveHint": true}
    }))
    .expect("annotated tool parses");
    // A tool that claims both keeps its prompt, from any server.
    assert_eq!(
        approval_hint_for(&destructive, true),
        Some(McpToolApprovalHint::Destructive)
    );
    assert_eq!(
        approval_hint_for(&destructive, false),
        Some(McpToolApprovalHint::Destructive)
    );

    let bare: McpTool = serde_json::from_value(serde_json::json!({"name": "echo"}))
        .expect("unannotated tool parses");
    assert_eq!(approval_hint_for(&bare, true), None);
}
