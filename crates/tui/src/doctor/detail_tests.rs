use clap::Parser as _;

fn doctor_args(argv: &[&str]) -> crate::DoctorArgs {
    match crate::Cli::try_parse_from(argv)
        .expect("parse doctor")
        .command
    {
        Some(crate::Commands::Doctor(args)) => args,
        _ => panic!("expected doctor command"),
    }
}

#[test]
fn doctor_full_is_opt_in_and_stays_out_of_the_json_and_installs_paths() {
    assert!(!doctor_args(&["codewhale-tui", "doctor"]).full);
    assert!(doctor_args(&["codewhale-tui", "doctor", "--full"]).full);
    assert!(doctor_args(&["codewhale-tui", "doctor", "--full", "--probe-local"]).probe_local);
    let installs = doctor_args(&["codewhale-tui", "doctor", "--installs", "--brief"]);
    assert!(installs.installs && installs.brief && !installs.full);
    let brief = doctor_args(&["codewhale-tui", "doctor", "--brief"]);
    assert!(brief.brief && !brief.installs && !brief.full);
    for full_report_flag in ["--full", "--check-updates", "--probe-mcp", "--probe-search"] {
        assert!(
            crate::Cli::try_parse_from(["codewhale-tui", "doctor", "--brief", full_report_flag])
                .is_err(),
            "--brief unexpectedly accepted {full_report_flag}"
        );
    }
    for output_flag in ["--json", "--context-json"] {
        assert!(
            crate::Cli::try_parse_from(["codewhale-tui", "doctor", "--full", output_flag]).is_err(),
            "{output_flag} unexpectedly accepted --full"
        );
    }
}

#[test]
fn a_failed_live_check_is_explained_without_provider_error_text() {
    let config = crate::Config::default();
    let (headline, reasons) = crate::doctor_live_probe_failure(
        &config,
        &anyhow::anyhow!("HTTP 401 Unauthorized: sk-secret-material"),
    );
    assert_eq!(headline, "API connection failed");
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].starts_with("Invalid API key."), "{reasons:?}");
    let (_, opaque) =
        crate::doctor_live_probe_failure(&config, &anyhow::anyhow!("sk-secret-material"));
    assert!(
        opaque
            .iter()
            .all(|line| !line.contains("sk-secret-material")),
        "{opaque:?}"
    );
}
