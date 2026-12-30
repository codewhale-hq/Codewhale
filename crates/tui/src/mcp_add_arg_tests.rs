use super::*;
#[tokio::test]
async fn mcp_add_refuses_existing_name_without_touching_settings() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("mcp.json");
    let initial = r#"{"servers":{"existing":{"command":"original","env":{"TOKEN":"keep"},"headers":{"X-Test":"keep"},"enabled_tools":["read"],"disabled":false,"enabled":false}}}"#;
    std::fs::write(&path, initial).unwrap();

    let mut config = Config::default();
    config.mcp_config_path = Some(path.to_string_lossy().to_string());

    let cli = Cli::try_parse_from([
        "codewhale",
        "mcp",
        "add",
        "existing",
        "--command",
        "replacement",
    ])
    .expect("mcp add parses");
    let Some(Commands::Mcp { command }) = cli.command else {
        panic!("expected mcp command");
    };

    let err = run_mcp_command(
        &config,
        root.path(),
        command,
        &codewhale_plugins::PluginRegistry::empty(root.path()),
    )
    .await
    .expect_err("mcp add must refuse an existing name");
    assert!(
        format!("{err:#}").contains("already exists"),
        "got: {err:#}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        initial,
        "the existing entry must stay byte-identical"
    );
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
