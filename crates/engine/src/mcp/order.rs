pub(super) fn resource_item_sort_key(item: &serde_json::Value) -> (u8, String, String, String) {
    let server = item
        .get("server")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let kind = if item.get("error").is_some() {
        0_u8
    } else {
        1_u8
    };
    let locator = item
        .get("uri")
        .or_else(|| item.get("uri_template"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| item.get("error").and_then(serde_json::Value::as_str))
        .unwrap_or_default()
        .to_string();
    let name = item
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    (kind, server, locator, name)
}
