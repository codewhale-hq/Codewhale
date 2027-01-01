use serde_json::Value;

use crate::support::*;

const SHELLS: [&str; 5] = ["bash", "zsh", "fish", "powershell", "elvish"];

fn json(output: &Output) -> Value {
    serde_json::from_str(&output.stdout)
        .unwrap_or_else(|error| panic!("stdout is not JSON: {error}\n{}", output.dump()))
}

fn json_lines(output: &Output) -> Vec<Value> {
    output
        .stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("{line:?} is not JSON: {error}\n{}", output.dump()))
        })
        .collect()
}

#[test]
fn every_shell_completion_generates() {
    let sandbox = Sandbox::new();
    for shell in SHELLS {
        let output = sandbox.cli(&["completion", shell]);
        assert_eq!(output.code, Some(0), "{shell}\n{}", output.dump());
        assert!(
            output.stdout.contains("codewhale") && output.stdout.contains("codew"),
            "{shell} script does not cover both command names"
        );
    }
}

fn parse_completion(shell: &str) {
    let sandbox = Sandbox::new();
    let interpreter = ["/bin", "/usr/bin"]
        .map(|directory| format!("{directory}/{shell}"))
        .into_iter()
        .find(|path| std::path::Path::new(path).is_file())
        .unwrap_or_else(|| panic!("{shell} is required for completion tests"));
    let script = sandbox.sealed.home().join(shell);
    let completion = sandbox.cli(&["completion", shell]);
    assert_eq!(completion.code, Some(0), "{}", completion.dump());
    assert!(!completion.stdout.trim().is_empty());
    std::fs::write(&script, completion.stdout).expect("write script");
    let mut command = std::process::Command::new(interpreter);
    command
        .env_clear()
        .env("HOME", sandbox.sealed.home())
        .arg("-n")
        .arg(&script);
    let output = run(command, None, WAIT);
    assert_eq!(output.code, Some(0), "{shell} -n\n{}", output.dump());
}

#[test]
fn bash_completions_parse() {
    parse_completion("bash");
}

#[test]
fn zsh_completions_parse() {
    parse_completion("zsh");
}

#[test]
fn an_unknown_shell_is_rejected() {
    let output = Sandbox::new().cli(&["completion", "nosuchshell"]);
    assert_ne!(output.code, Some(0), "{}", output.dump());
    assert!(output.stderr.contains("nosuchshell"), "{}", output.dump());
}

#[test]
fn codew_is_the_same_program() {
    let sandbox = Sandbox::new();
    let codewhale = crate::qa_harness::harness::Harness::codewhale_binary();
    let link = sandbox.sealed.home().join("codew");
    std::os::unix::fs::symlink(&codewhale, &link).expect("link codew");
    let mut command = std::process::Command::new(&link);
    command
        .arg("--version")
        .env_clear()
        .env("HOME", sandbox.sealed.home());
    let short = run(command, None, WAIT);
    let long = sandbox.cli(&["--version"]);
    assert_eq!(short.code, Some(0), "{}", short.dump());
    let version = |text: &str| {
        text.split_whitespace()
            .skip(1)
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(version(&short.stdout), version(&long.stdout));
}

#[test]
fn informational_commands_stay_quiet_beside_legacy_state() {
    let sandbox = Sandbox::new();
    std::fs::create_dir_all(sandbox.sealed.home().join(".deepseek/sessions"))
        .expect("legacy state");
    std::fs::remove_dir_all(sandbox.state()).expect("no current state");
    for args in [
        &["--help"][..],
        &["--version"],
        &["completion", "bash"],
        &["help", "exec"],
    ] {
        let output = sandbox.cli(args);
        assert_eq!(output.code, Some(0), "{args:?}\n{}", output.dump());
        assert!(
            output.stderr.trim().is_empty(),
            "{args:?} wrote to stderr\n{}",
            output.stderr
        );
        assert!(
            !sandbox.state().exists(),
            "{args:?} created {}",
            sandbox.state().display()
        );
    }
}

#[test]
fn a_missing_prompt_file_fails_with_valid_json() {
    let sandbox = Sandbox::trusted();
    let output = sandbox.cli(&["exec", "--json", "--prompt-file", "missing.txt"]);
    assert_ne!(output.code, Some(0), "{}", output.dump());
    let report = json(&output);
    assert_eq!(report["success"], false, "{}", output.dump());
    assert!(output.all().contains("missing.txt"), "{}", output.dump());

    let stream = sandbox.cli(&[
        "exec",
        "--output-format",
        "stream-json",
        "--prompt-file",
        "missing.txt",
    ]);
    assert_ne!(stream.code, Some(0), "{}", stream.dump());
    assert!(
        json_lines(&stream)
            .iter()
            .any(|event| event["type"] == "error"),
        "{}",
        stream.dump()
    );
}

#[test]
fn a_missing_prompt_file_is_not_an_infrastructure_failure() {
    let sandbox = Sandbox::trusted();
    let output = sandbox.cli(&["exec", "--json", "--prompt-file", "missing.txt"]);
    assert_ne!(output.code, Some(0), "{}", output.dump());
    let report = json(&output);
    let reason = report["termination_reason"].as_str().unwrap_or_default();
    let category = report["error_category"].as_str().unwrap_or_default();
    assert!(
        !reason.contains("infrastructure") && !category.is_empty() && category != "internal",
        "a wrong filename is reported as {reason:?}/{category:?}\n{}",
        output.dump()
    );
}

#[test]
fn an_unknown_session_is_named_in_the_error() {
    let sandbox = Sandbox::trusted();
    for args in [
        &["sessions", "export", "nosuchsession"][..],
        &["receipts", "nosuchsession"],
    ] {
        let output = sandbox.cli(args);
        assert_ne!(output.code, Some(0), "{args:?}\n{}", output.dump());
        assert!(
            output.stderr.contains("nosuchsession"),
            "{args:?}\n{}",
            output.dump()
        );
    }
}

#[test]
fn a_session_search_without_matches_succeeds() {
    let sandbox = Sandbox::trusted();
    sandbox.write_session(0, "Quarterly planning", &[("user", "seeded")]);
    let hit = sandbox.cli(&["sessions", "list", "--search", "quarterly"]);
    assert!(hit.stdout.contains("Quarterly planning"), "{}", hit.dump());
    let output = sandbox.cli(&["sessions", "list", "--search", "zzz-no-such-title"]);
    assert_eq!(output.code, Some(0), "{}", output.dump());
    assert!(!output.stdout.contains("Quarterly"), "{}", output.dump());
    assert!(!output.stdout.trim().is_empty(), "{}", output.dump());
}

#[test]
fn an_impossible_subagent_limit_is_rejected() {
    let sandbox = Sandbox::trusted();
    let mut accepted = Vec::new();
    for limit in ["0", "129"] {
        let flag = format!("--max-subagents={limit}");
        for command in [
            &["doctor", "--json"][..],
            &["sessions"],
            &["exec", "fixture:answer"],
        ] {
            let mut args = vec![flag.as_str()];
            args.extend_from_slice(command);
            let output = sandbox.cli(&args);
            if output.code == Some(0) || !output.stderr.contains("max-subagents") {
                accepted.push(format!("{}: {}", args.join(" "), output.dump()));
            }
        }
    }
    assert!(accepted.is_empty(), "accepted: {accepted:#?}");
}

#[test]
fn the_subagent_limits_at_the_edges_are_accepted() {
    let sandbox = Sandbox::trusted();
    for limit in ["1", "128"] {
        let output = sandbox.cli(&["--max-subagents", limit, "doctor", "--json"]);
        assert_eq!(output.code, Some(0), "{limit}\n{}", output.dump());
        json(&output);
    }
}

fn holds(value: &Value, wanted: &dyn Fn(&Value) -> bool) -> bool {
    wanted(value)
        || match value {
            Value::Object(map) => map.values().any(|value| holds(value, wanted)),
            Value::Array(items) => items.iter().any(|value| holds(value, wanted)),
            _ => false,
        }
}

#[test]
fn doctor_reports_the_subagent_limit_of_this_run() {
    let sandbox = Sandbox::trusted();
    let output = sandbox.cli(&["--max-subagents", "97", "doctor", "--json"]);
    assert_eq!(output.code, Some(0), "{}", output.dump());
    assert!(
        holds(&json(&output), &|value| value == 97),
        "no field reports the effective limit 97\n{}",
        output.dump()
    );
}

#[test]
fn doctor_reports_the_permission_mode_of_this_run() {
    let sandbox = Sandbox::trusted();
    let output = sandbox.cli(&["--permission-mode", "plan", "doctor", "--json"]);
    assert_eq!(output.code, Some(0), "{}", output.dump());
    assert!(
        holds(&json(&output), &|value| value
            .as_str()
            .is_some_and(|text| text.eq_ignore_ascii_case("plan"))),
        "no field reports plan mode\n{}",
        output.dump()
    );
}

#[test]
fn doctor_does_not_call_an_unprobed_fleet_broken() {
    let sandbox = Sandbox::trusted();
    let output = sandbox.cli(&["doctor", "--full"]);
    let line = output
        .stdout
        .lines()
        .find(|line| line.to_lowercase().contains("operate/fleet:"))
        .unwrap_or_else(|| panic!("no Fleet line\n{}", output.dump()));
    assert!(
        !line.contains("needs action"),
        "workers and roster are ready, only the credential was not checked: {line}"
    );
}

#[test]
fn nested_help_matches_the_help_flag() {
    let sandbox = Sandbox::new();
    let mut wrong = Vec::new();
    for path in [
        &["agents", "list"][..],
        &["sessions", "list"],
        &["sessions", "export"],
        &["mcp", "list"],
        &["config", "list"],
        &["plugins", "list"],
    ] {
        let mut nested = vec!["help"];
        nested.extend_from_slice(path);
        let mut flag = path.to_vec();
        flag.push("--help");
        let nested = sandbox.cli(&nested);
        let flag = sandbox.cli(&flag);
        assert_eq!(flag.code, Some(0), "{path:?} --help\n{}", flag.dump());
        let expected = completion::advertised(&flag.stdout).flags;
        let shown = completion::advertised(&nested.stdout).flags;
        if nested.code != Some(0) || !expected.is_subset(&shown) {
            wrong.push(format!(
                "codewhale help {}: exit {:?} {}",
                path.join(" "),
                nested.code,
                nested.stderr.lines().next().unwrap_or_default()
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn listing_help_does_not_offer_the_resume_operation_key() {
    let sandbox = Sandbox::new();
    let leaking: Vec<_> = [
        &["agents", "list", "--help"][..],
        &["mcp", "list", "--help"],
        &["sessions", "list", "--help"],
    ]
    .into_iter()
    .filter(|args| sandbox.cli(args).stdout.contains("--operation-key"))
    .collect();
    assert!(leaking.is_empty(), "{leaking:?}");
}

#[test]
fn bash_completes_every_advertised_option_of_the_main_commands() {
    let sandbox = Sandbox::new();
    completion::install_bash_script(&sandbox);
    let mut absent = Vec::new();
    for path in [
        &["exec"][..],
        &["doctor"],
        &["serve"],
        &["receipts"],
        &["mcp"],
        &["plugins"],
        &["features"],
        &["sandbox"],
        &["sessions"],
        &["sessions", "export"],
    ] {
        absent.extend(completion::missing(&sandbox, path).1);
    }
    assert!(
        absent.is_empty(),
        "{} entries are in --help but not in bash completion:\n{}",
        absent.len(),
        absent.join("\n")
    );
}

#[test]
fn every_shell_completes_the_doctor_options() {
    let sandbox = Sandbox::new();
    let mut absent = Vec::new();
    for shell in SHELLS {
        let script = sandbox.cli(&["completion", shell]).stdout;
        for option in ["brief", "fix", "prompt-file"] {
            let written = [format!("--{option}"), format!("-l {option}")];
            if !written.iter().any(|form| script.contains(form.as_str())) {
                absent.push(format!("{shell}: --{option}"));
            }
        }
    }
    assert!(absent.is_empty(), "{absent:#?}");
}

#[test]
fn resume_without_a_terminal_talks_about_resume() {
    let sandbox = Sandbox::trusted();
    let id = sandbox.exec_session("fixture:answer seeded");
    let output = sandbox.cli_with_stdin(&["resume", &id], Some(""));
    assert_ne!(output.code, Some(0), "{}", output.dump());
    let text = output.stderr.to_lowercase();
    assert!(
        !text.contains("exec prompt from stdin is empty") && text.contains("resume"),
        "{}",
        output.dump()
    );
}

#[test]
fn a_piped_prompt_continues_a_resumed_session() {
    let sandbox = Sandbox::trusted();
    let id = sandbox.exec_session("fixture:answer first");
    let output = sandbox.cli_with_stdin(
        &["exec", "--auto", "--resume", &id],
        Some("fixture:answer second"),
    );
    assert_eq!(output.code, Some(0), "{}", output.dump());
    assert!(
        output.stdout.contains("fixture answer second"),
        "{}",
        output.dump()
    );
    assert_eq!(sandbox.only_session_id(), id);
}

#[test]
fn wrapped_help_examples_are_not_option_declarations() {
    let help = "Options:\n      --mobile  Start mobile\n  -q, --qr\n          Requires\n          --mobile)\n      --key <KEY>\n          Prefer auth set\n          --api-key-stdin`\n";
    let actual = completion::advertised(help);
    let expected = ["--mobile", "--qr", "--key"].map(str::to_owned);
    assert_eq!(actual.flags, expected.into_iter().collect());
}
