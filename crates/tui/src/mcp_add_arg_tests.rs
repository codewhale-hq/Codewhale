use super::*;

#[tokio::test]
async fn mcp_add_refuses_an_existing_name_and_leaves_the_file_alone() {
    let temp = tempfile::tempdir().expect("tempdir");
    let path = temp.path().join("mcp.json");
    let original = r#"{"servers":{"srv":{"command":"old","env":{"TOKEN":"t"},"headers":{"X-A":"b"},"enabled_tools":["one"],"connect_timeout":42,"enabled":false}}}"#;
    std::fs::write(&path, original).expect("seed config");
    let mut config = Config::default();
    config.mcp_config_path = Some(path.display().to_string());
    let cli = Cli::try_parse_from(["codewhale", "mcp", "add", "srv", "--command", "new"])
        .expect("parse mcp add");
    let Some(Commands::Mcp { command }) = cli.command else {
        panic!("expected mcp command");
    };

    let err = run_mcp_command(
        &config,
        temp.path(),
        command,
        &codewhale_plugins::PluginRegistry::default(),
    )
    .await
    .expect_err("existing name must be refused");

    assert!(
        format!("{err:#}").contains("already exists"),
        "got: {err:#}"
    );
    assert_eq!(std::fs::read_to_string(&path).expect("read"), original);
}

#[test]
fn mcp_add_arg_accepts_hyphen_values() {
    let cli = Cli::try_parse_from([
        "codewhale",
        "mcp",
        "add",
        "srv",
        "--command",
        "npx",
        "--arg",
        "-y",
    ])
    .expect("mcp add parses hyphen-led --arg values");
    let Some(Commands::Mcp { command }) = cli.command else {
        panic!("expected mcp command");
    };
    let McpCommand::Add(args) = command else {
        panic!("expected mcp add subcommand");
    };
    assert_eq!(args.args, vec!["-y".to_string()]);
}

#[test]
fn mcp_cli_parses_servers_alias_tool_inspect_and_call() {
    let servers =
        Cli::try_parse_from(["codewhale", "mcp", "servers", "--json"]).expect("mcp servers --json");
    assert!(matches!(
        servers.command,
        Some(Commands::Mcp {
            command: McpCommand::List { json: true }
        })
    ));

    let inspect = Cli::try_parse_from(["codewhale", "mcp", "tools", "github", "search", "--json"])
        .expect("mcp tools server tool --json");
    assert!(matches!(
        inspect.command,
        Some(Commands::Mcp {
            command: McpCommand::Tools {
                server: Some(ref s),
                tool: Some(ref t),
                json: true,
            }
        }) if s == "github" && t == "search"
    ));

    let call = Cli::try_parse_from([
        "codewhale",
        "mcp",
        "call",
        "github",
        "search",
        "--args-file",
        "-",
        "--json",
    ])
    .expect("mcp call with --args-file -");
    assert!(matches!(
        call.command,
        Some(Commands::Mcp {
            command: McpCommand::Call {
                ref server,
                ref tool,
                arguments: None,
                args_file: Some(ref path),
                json: true,
            }
        }) if server == "github" && tool == "search" && path == Path::new("-")
    ));
}
