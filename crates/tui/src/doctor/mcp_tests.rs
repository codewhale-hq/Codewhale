use crate::*;

fn make_server(command: Option<&str>, args: &[&str], url: Option<&str>) -> McpServerConfig {
    McpServerConfig {
        command: command.map(String::from),
        args: args.iter().map(|s| s.to_string()).collect(),
        env: std::collections::HashMap::new(),
        cwd: None,
        url: url.map(String::from),
        transport: None,
        connect_timeout: None,
        execute_timeout: None,
        read_timeout: None,
        disabled: false,
        enabled: true,
        required: false,
        lazy: false,
        enabled_tools: Vec::new(),
        disabled_tools: Vec::new(),
        always_allow_tools: Vec::new(),
        headers: std::collections::HashMap::new(),
        env_headers: std::collections::HashMap::new(),
        bearer_token_env_var: None,
        scopes: Vec::new(),
        oauth: None,
        oauth_resource: None,
        reviewed_plugin: None,
        runtime_added: false,
        desktop_browser_verified: false,
        allow_private_network: false,
    }
}

#[test]
fn test_no_command_or_url_is_error() {
    let server = make_server(None, &[], None);
    assert!(matches!(
        doctor_check_mcp_server(&server),
        McpServerDoctorStatus::Error(_)
    ));
}

#[test]
fn test_url_server_is_ok() {
    let server = make_server(None, &[], Some("http://localhost:3000/mcp"));
    match doctor_check_mcp_server(&server) {
        McpServerDoctorStatus::Ok(detail) => assert!(detail.contains("HTTP/SSE")),
        other => panic!("Expected Ok, got {other:?}"),
    }
}

#[test]
fn test_command_server_is_ok() {
    let executable = std::env::current_exe().expect("current test executable");
    let executable = executable.to_string_lossy();
    let server = make_server(Some(&executable), &["server.js"], None);
    match doctor_check_mcp_server(&server) {
        McpServerDoctorStatus::Ok(detail) => assert!(detail.contains("stdio")),
        other => panic!("Expected Ok, got {other:?}"),
    }
}

#[test]
fn test_relative_stdio_path_arg_without_cwd_warns() {
    let executable = std::env::current_exe().expect("current test executable");
    let executable = executable.to_string_lossy();
    let server = make_server(Some(&executable), &["server/mcp_server.py"], None);
    match doctor_check_mcp_server(&server) {
        McpServerDoctorStatus::Warning(detail) => {
            assert!(detail.contains("relative path argument"));
            assert!(detail.contains("cwd"));
        }
        other => panic!("Expected Warning for relative path argument, got {other:?}"),
    }
}

#[test]
fn test_scoped_npm_package_spec_without_cwd_is_not_a_path_warning() {
    let absolute_npx = if cfg!(windows) {
        r"C:\Program Files\nodejs\npx.cmd"
    } else {
        "/opt/homebrew/bin/npx"
    };
    for command in ["npx", "npx.cmd", absolute_npx] {
        let server = make_server(
            Some(command),
            &["-y", "@playwright/mcp@0.0.79", "--isolated"],
            None,
        );
        match doctor_check_mcp_server(&server) {
            McpServerDoctorStatus::Ok(detail) => assert!(detail.contains("stdio")),
            other => panic!("Expected Ok for scoped npm package via {command}, got {other:?}"),
        }
    }
}

#[test]
fn test_scoped_npm_exception_does_not_hide_relative_paths() {
    for (command, argument) in [
        ("npx", "scripts/server.js"),
        ("npx", "@scope/package/extra"),
        ("npx", "@scope/package@"),
        ("npx", "@scope/package@@1.0.0"),
        ("npx", "@.scope/package"),
        ("npx.cmd", "@scope/_package"),
        ("node", "@scope/package@1.0.0"),
    ] {
        let server = make_server(Some(command), &[argument], None);
        assert!(
            matches!(
                doctor_check_mcp_server(&server),
                McpServerDoctorStatus::Warning(_)
            ),
            "Expected a relative-path warning for {command} {argument}"
        );
    }
}

#[test]
fn test_relative_stdio_path_arg_with_cwd_is_ok() {
    let executable = std::env::current_exe().expect("current test executable");
    let executable = executable.to_string_lossy();
    let mut server = make_server(Some(&executable), &["server/mcp_server.py"], None);
    server.cwd = Some(PathBuf::from("/tmp/codewhale-project"));
    match doctor_check_mcp_server(&server) {
        McpServerDoctorStatus::Ok(detail) => assert!(detail.contains("stdio")),
        other => panic!("Expected Ok when cwd anchors relative path, got {other:?}"),
    }
}

#[test]
fn test_self_hosted_absolute_is_ok() {
    let executable = std::env::current_exe().expect("current test executable");
    let executable = executable.to_string_lossy();
    let server = make_server(Some(&executable), &["serve", "--mcp"], None);
    match doctor_check_mcp_server(&server) {
        McpServerDoctorStatus::Ok(detail) => assert!(detail.contains("stdio server")),
        McpServerDoctorStatus::Warning(detail) => {
            panic!("Absolute path should not warn: {detail}")
        }
        McpServerDoctorStatus::Error(detail) => panic!("unexpected error: {detail}"),
    }
}

#[cfg(test)]
mod mcp_auth_guidance_tests {
    #[test]
    fn mcp_auth_hint_is_actionable_for_connect_failures() {
        let hint = codewhale_engine::mcp::oauth::auth_required_login_hint("nordic-mcp");
        assert_eq!(
            hint,
            "MCP server 'nordic-mcp' requires OAuth authentication. Run `codewhale mcp login nordic-mcp` to authenticate."
        );
    }
}

#[test]
fn test_empty_command_is_error() {
    let server = make_server(Some(""), &[], None);
    assert!(matches!(
        doctor_check_mcp_server(&server),
        McpServerDoctorStatus::Error(_)
    ));
}

#[test]
fn doctor_json_separates_configuration_from_live_health() {
    let server = make_server(None, &[], Some("http://127.0.0.1:3000/mcp"));
    let report = doctor_mcp_server_json("tools-only", &server);

    assert_eq!(report["check_scope"], "configuration");
    assert_eq!(report["checks"]["configuration"]["status"], "valid");
    assert_eq!(report["checks"]["command"]["status"], "not_applicable");
    assert_eq!(
        report["checks"]["process_reachable"]["status"],
        "not_checked"
    );
    assert_eq!(
        report["checks"]["protocol_initialized"]["status"],
        "not_checked"
    );
    assert_eq!(
        report["checks"]["backend_tool_health"]["status"],
        "not_checked"
    );
    assert!(!report.to_string().contains("healthy"));
}

#[cfg(unix)]
#[test]
fn static_mcp_check_never_starts_the_configured_command() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().expect("tempdir");
    let marker = temp.path().join("started");
    let script = temp.path().join("mcp-server");
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .expect("write test server");
    let mut permissions = std::fs::metadata(&script)
        .expect("script metadata")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&script, permissions).expect("make script executable");

    let script = script.to_string_lossy();
    let server = make_server(Some(&script), &[], None);
    assert!(matches!(
        doctor_check_mcp_server(&server),
        McpServerDoctorStatus::Ok(_)
    ));
    assert!(!marker.exists(), "static doctor check started MCP server");
}
