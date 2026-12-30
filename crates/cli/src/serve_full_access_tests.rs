use super::*;

#[test]
fn serve_full_access_flag_is_captured_after_the_subcommand() {
    for flag in ["--full-access", "--yolo"] {
        let mut cli = Cli::try_parse_from(["codewhale", "serve", "--acp", flag])
            .unwrap_or_else(|error| panic!("serve {flag} must parse: {error}"));
        capture_serve_full_access(&mut cli);
        assert!(cli.runtime_options.yolo, "{flag} must request Full Access");
        let Some(Commands::Serve(args)) = cli.command else {
            panic!("expected serve command");
        };
        assert_eq!(
            args.args,
            ["--acp"],
            "{flag} must be removed before dispatch"
        );
    }

    let mut guarded = Cli::try_parse_from(["codewhale", "serve", "--acp", "--", "--full-access"])
        .expect("serve with a separator parses");
    capture_serve_full_access(&mut guarded);
    assert!(
        !guarded.runtime_options.yolo,
        "an argument after -- is not a flag"
    );
    let Some(Commands::Serve(args)) = guarded.command else {
        panic!("expected serve command");
    };
    assert_eq!(args.args, ["--acp", "--", "--full-access"]);
}
