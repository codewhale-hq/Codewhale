use super::is_command_code_route;

#[test]
fn bundled_descriptor_route_matches() {
    assert!(is_command_code_route(
        "command-code",
        "https://api.commandcode.ai/provider/v1"
    ));
}

#[test]
fn custom_route_to_command_code_host_matches() {
    assert!(is_command_code_route(
        "my-gateway",
        "https://api.commandcode.ai/provider/v1"
    ));
}

#[test]
fn other_routes_do_not_match() {
    assert!(!is_command_code_route(
        "alias",
        "https://api.commandcode.ai.example.org/"
    ));
    assert!(!is_command_code_route(
        "alias",
        "https://example.org/api.commandcode.ai"
    ));
    assert!(!is_command_code_route(
        "deepseek",
        "https://api.deepseek.com"
    ));
    assert!(!is_command_code_route(
        "opencode-go",
        "https://opencode.ai/zen/go/v1"
    ));
}
