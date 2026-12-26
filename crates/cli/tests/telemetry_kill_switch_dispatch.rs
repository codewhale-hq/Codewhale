//! The kill switch has to reach the in-process runtime that would emit.
//!
//! The single `codewhale` binary resolves dispatcher overrides, states the
//! telemetry floor in its environment, and then calls `codewhale_tui::run`.
//! That runtime re-resolves telemetry before it can arm. These tests drive the
//! real binary through the keyless `features list` command and use the local
//! dry-run sink as the end-to-end observable: an enabled positive control must
//! write session events, while a kill switch must create no telemetry state.

#![cfg(unix)]

use std::fs;
use std::process::Command;

use codewhale_config::{SetupState, TELEMETRY_NOTICE_VERSION};
use tempfile::TempDir;

/// `CODEWHALE_TELEMETRY=0` beats `--telemetry true`, end to end.
///
/// The positive control proves the runtime is enabled before the kill switch is
/// applied, so the zero-state assertion cannot pass vacuously.
#[test]
fn env_off_beats_cli_on_end_to_end() {
    // Positive control first: the flag reaches the in-process runtime and
    // arms its dry-run sink, so the assertion below is about the floor and not
    // about a command that never crossed the dispatch boundary.
    let on = dispatch_and_read_telemetry(None);
    let dry_run = on
        .dry_run
        .expect("current consent plus `--telemetry true` must write the dry-run sink");
    assert!(
        dry_run.contains("\"event\":\"session_start\"")
            && dry_run.contains("\"event\":\"session_end\""),
        "the real in-process runtime must record a complete session: {dry_run}"
    );

    let off = dispatch_and_read_telemetry(Some("0"));
    assert!(
        !off.telemetry_dir_exists && off.dry_run.is_none(),
        "`CODEWHALE_TELEMETRY=0` must beat `--telemetry true` before the runtime arms"
    );
}

/// A real endpoint must remain queued locally instead of becoming short-CLI
/// network latency. The next interactive session owns delivery.
#[test]
fn short_cli_exit_persists_without_network_delivery() {
    let evidence = dispatch_and_read_telemetry_with_endpoint(None, None, None, false);
    let pending = evidence
        .pending
        .expect("short CLI must seal its pending telemetry before process exit");
    assert!(
        pending.contains("\"event\":\"session_start\"")
            && pending.contains("\"event\":\"session_end\""),
        "the pending buffer must contain the complete short CLI session: {pending}"
    );
    assert!(
        evidence.dry_run.is_none(),
        "a configured endpoint must stay pending rather than use the dry-run sink"
    );
}

/// A value the resolver cannot parse resolves to off, rather than falling
/// through to the flag.
#[test]
fn an_unparseable_telemetry_env_value_keeps_the_in_process_runtime_off() {
    let evidence = dispatch_and_read_telemetry(Some("maybe"));
    assert!(
        !evidence.telemetry_dir_exists && evidence.dry_run.is_none(),
        "a typo in the kill switch must never arm the in-process runtime"
    );
}

/// An explicit durable enable uses the Settings transition to clear old no.
/// The optional versioned compatibility command still rejects old versions.
#[test]
fn config_set_true_reenables_a_historical_decline_through_settings() {
    let fixture = TempDir::new().expect("fixture root");
    let home = fixture.path().join("home");
    let codewhale_home = fixture.path().join("codewhale-home");
    let workspace = fixture.path().join("workspace");
    for dir in [&home, &codewhale_home, &workspace] {
        fs::create_dir_all(dir).expect("create fixture dir");
    }

    let mut state = SetupState::default();
    state.record_telemetry_notice("1", false);
    let state_path = codewhale_home.join("setup_state.json");
    state
        .save_to(&state_path)
        .expect("write historical decline");

    let config_path = fixture.path().join("config.toml");
    fs::write(&config_path, "telemetry_endpoint = \"\"\n").expect("write config");

    let command = || {
        let mut command = Command::new(codewhale_binary());
        command
            .current_dir(&workspace)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").expect("PATH"))
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("CODEWHALE_HOME", &codewhale_home)
            .env("CODEWHALE_SECRET_BACKEND", "file")
            .arg("--config")
            .arg(&config_path);
        command
    };
    let before = fs::read(&state_path).unwrap();
    let declined = command()
        .env("CODEWHALE_TELEMETRY", "true")
        .args(["--telemetry", "true", "features", "list"])
        .output()
        .expect("run with a historical sidecar-only decline");
    assert!(declined.status.success());
    assert!(!codewhale_home.join("telemetry").exists());
    assert_eq!(
        fs::read(&state_path).unwrap(),
        before,
        "default-on and run-scoped on must preserve the old explicit no"
    );
    let output = command()
        .args(["config", "set", "telemetry", "true"])
        .output()
        .expect("run config set");
    assert!(
        output.status.success(),
        "config set failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        fs::read_to_string(&config_path)
            .expect("read config")
            .contains("telemetry = true")
    );
    let state = SetupState::load_from(&state_path).expect("read setup state");
    assert!(state.telemetry_accepted(TELEMETRY_NOTICE_VERSION));
    assert!(!state.telemetry_opted_out());

    let outdated = command()
        .args(["config", "telemetry", "--accept-notice", "3"])
        .output()
        .expect("attempt outdated consent");
    assert!(!outdated.status.success());
    assert!(
        !SetupState::load_from(&state_path)
            .expect("read enabled state")
            .telemetry_opted_out()
    );

    let accepted = command()
        .args([
            "config",
            "telemetry",
            "--accept-notice",
            TELEMETRY_NOTICE_VERSION,
        ])
        .output()
        .expect("accept current notice");
    assert!(
        accepted.status.success(),
        "current notice acceptance failed: {}",
        String::from_utf8_lossy(&accepted.stderr)
    );
    let state = SetupState::load_from(&state_path).expect("read accepted state");
    assert!(state.telemetry_accepted(TELEMETRY_NOTICE_VERSION));
    assert!(!state.telemetry_opted_out());
}

#[test]
fn missing_preference_defaults_on_without_inventing_acceptance() {
    for version in [None, Some("1"), Some("4")] {
        let evidence = dispatch_and_read_telemetry_with_endpoint(None, Some(""), version, false);
        let batch: serde_json::Value = serde_json::from_str(
            evidence
                .dry_run
                .as_ref()
                .expect("default-on writes dry run")
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(batch["schema_version"], 4);
        assert_eq!(batch["notice_version"], 6);
        assert!(batch.get("consent_version").is_none());
        let state = evidence.setup.expect("disclosure display marker");
        assert_eq!(
            state.telemetry_notice_shown_for.as_deref(),
            Some(TELEMETRY_NOTICE_VERSION)
        );
        assert_eq!(state.telemetry_notice_decided_for.as_deref(), version);
        assert!(!state.telemetry_accepted(TELEMETRY_NOTICE_VERSION));
        assert!(evidence.stderr.contains("on by default"));
        assert!(evidence.stderr.contains("Codewhale processes"));
        assert!(!evidence.stderr.contains("PostHog"));
        assert!(
            evidence
                .stderr
                .contains("codewhale config set telemetry false")
        );
    }
}

struct Layers {
    fixture: TempDir,
    managed_by_env: bool,
}

impl Layers {
    fn new(config: &str, managed: Option<&str>) -> Self {
        let fixture = TempDir::new().expect("fixture root");
        for dir in ["home", "codewhale-home", "workspace"] {
            fs::create_dir_all(fixture.path().join(dir)).expect("create fixture dir");
        }
        let managed_path = fixture.path().join("managed.toml");
        if let Some(managed) = managed {
            fs::write(&managed_path, managed).expect("write managed config");
        }
        let layers = Self {
            managed_by_env: managed.is_some() && !config.contains("MANAGED"),
            fixture,
        };
        layers.write_config(&format!(
            "telemetry_endpoint = \"\"\n{}",
            config.replace("MANAGED", &managed_path.display().to_string())
        ));
        layers
    }

    fn write_config(&self, config: &str) {
        fs::write(self.fixture.path().join("config.toml"), config).expect("write config");
    }

    fn telemetry(&self, name: &str) -> std::path::PathBuf {
        self.fixture
            .path()
            .join("codewhale-home/telemetry")
            .join(name)
    }

    fn command(&self, args: &[&str]) -> Command {
        let root = self.fixture.path();
        let mut command = Command::new(codewhale_binary());
        command
            .current_dir(root.join("workspace"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").expect("PATH"))
            .env("HOME", root.join("home"))
            .env("USERPROFILE", root.join("home"))
            .env("CODEWHALE_HOME", root.join("codewhale-home"))
            .env("CODEWHALE_SECRET_BACKEND", "file")
            .arg("--config")
            .arg(root.join("config.toml"))
            .args(args)
            .stdin(std::process::Stdio::null());
        if self.managed_by_env {
            command.env("CODEWHALE_MANAGED_CONFIG_PATH", root.join("managed.toml"));
        }
        command
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        self.command(args).output().expect("run codewhale")
    }

    fn first_line(&self, args: &[&str]) -> String {
        String::from_utf8_lossy(&self.run(args).stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .to_string()
    }
}

#[test]
fn reporting_turned_off_in_a_managed_file_or_the_selected_profile_reaches_the_runtime() {
    let profile = "[profiles.quiet]\ntelemetry = false\n[profiles.loud]\ntelemetry = true\n";
    let named = "managed_config_path = \"MANAGED\"\n";
    let named_in_profile = "[profiles.work]\nmanaged_config_path = \"MANAGED\"\n";
    let off = "telemetry = false\n";
    let managed_off = "Off (managed configuration)";
    let run_off = "Off (environment, flag or selected profile)";
    let default_on = "On (default)";
    for (label, config, managed, args, source, status) in [
        ("no other layer", "", None, vec![], "default", default_on),
        (
            "profile not selected",
            profile,
            None,
            vec![],
            "default",
            default_on,
        ),
        (
            "managed on",
            "",
            Some("telemetry = true\n"),
            vec![],
            "",
            default_on,
        ),
        (
            "profile on",
            profile,
            None,
            vec!["--profile", "loud"],
            "",
            default_on,
        ),
        (
            "managed off from the environment",
            "",
            Some(off),
            vec![],
            "config",
            managed_off,
        ),
        (
            "managed off named by the config",
            named,
            Some(off),
            vec![],
            "config",
            managed_off,
        ),
        (
            "managed off named by the selected profile",
            named_in_profile,
            Some(off),
            vec!["--profile", "work"],
            "config",
            run_off,
        ),
        (
            "managed off beats the flag",
            "",
            Some(off),
            vec!["--telemetry", "true"],
            "config",
            managed_off,
        ),
        (
            "profile off",
            profile,
            None,
            vec!["--profile", "quiet"],
            "config",
            run_off,
        ),
        (
            "profile off beats the flag",
            profile,
            None,
            vec!["--profile", "quiet", "--telemetry", "true"],
            "config",
            run_off,
        ),
        (
            "the flag alone",
            "",
            None,
            vec!["--telemetry", "false"],
            "cli",
            run_off,
        ),
    ] {
        let on = status == default_on;
        let layers = Layers::new(config, managed);
        let with = |command: &[&'static str]| [args.as_slice(), command].concat();
        let features = layers.run(&with(&["features", "list"]));
        let stderr = String::from_utf8_lossy(&features.stderr);
        assert!(features.status.success(), "{label}: {stderr}");
        assert_eq!(layers.telemetry("").exists(), on, "{label}");
        assert_eq!(stderr.contains("on by default"), on, "{label}");
        let doctor = layers.run(&with(&["doctor", "--json"]));
        let doctor: serde_json::Value =
            serde_json::from_slice(&doctor.stdout).expect("doctor JSON");
        let doctor = find_key(&doctor, "telemetry").expect("doctor telemetry row");
        assert_eq!(doctor["value"], on, "{label}");
        if !source.is_empty() {
            assert_eq!(doctor["source"], source, "{label}");
        }
        let status = format!("Usage reporting: {status}");
        let pending = layers.first_line(&with(&["config", "telemetry", "--show-pending"]));
        assert_eq!(pending, status, "{label}");
        let get = layers.first_line(&with(&["config", "get", "telemetry"]));
        assert_eq!(get, status, "{label}");
    }
}

#[test]
fn a_profile_named_after_the_subcommand_is_honored_by_the_runtime() {
    let config = "[profiles.quiet]\ntelemetry = false\n[profiles.loud]\ntelemetry = true\n";
    for (profile, reports) in [("loud", true), ("quiet", false)] {
        let layers = Layers::new(config, None);
        layers.run(&["rc", "--profile", profile]);
        assert_eq!(layers.telemetry("").exists(), reports, "{profile}");
    }
}

#[test]
fn a_blank_managed_path_variable_changes_nothing() {
    for name in [
        "CODEWHALE_MANAGED_CONFIG_PATH",
        "DEEPSEEK_MANAGED_CONFIG_PATH",
    ] {
        let layers = Layers::new("", None);
        let output = layers
            .command(&["features", "list"])
            .env(name, " ")
            .output()
            .expect("run codewhale");
        assert!(output.status.success());
        assert!(layers.telemetry("").exists(), "{name}");
    }
}

#[test]
fn a_managed_or_profile_off_never_skips_the_erase_of_a_personal_opt_out() {
    let profile = "[profiles.quiet]\ntelemetry = false\n";
    for (label, managed, args) in [
        ("no other layer", None, vec![]),
        ("managed off", Some("telemetry = false\n"), vec![]),
        ("profile off", None, vec!["--profile", "quiet"]),
    ] {
        let mut layers = Layers::new(profile, managed);
        let managed_by_env = std::mem::replace(&mut layers.managed_by_env, false);
        layers.run(&["features", "list"]);
        assert!(layers.telemetry("install_id.json").exists(), "{label}");
        let state_path = layers
            .fixture
            .path()
            .join("codewhale-home/setup_state.json");
        SetupState::update_at(&state_path, |state| {
            state.record_telemetry_notice(TELEMETRY_NOTICE_VERSION, false);
        })
        .expect("record a decline");
        layers.managed_by_env = managed_by_env;
        layers.run(&[args.as_slice(), &["features", "list"]].concat());
        assert!(!layers.telemetry("install_id.json").exists(), "{label}");
        assert!(layers.telemetry("disabled").exists(), "{label}");
    }
}

#[test]
fn a_project_config_command_keeps_a_personal_opt_out() {
    let layers = Layers::new("telemetry = false\n", None);
    fs::create_dir_all(layers.telemetry("")).expect("telemetry folder");
    layers.run(&["features", "list"]);
    assert!(layers.telemetry("disabled").exists());
    layers.run(&["config", "export", "--project", "--portable"]);
    assert!(layers.telemetry("disabled").exists());
    assert!(!layers.telemetry("install_id.json").exists());
}

#[test]
fn turning_reporting_on_where_policy_keeps_it_off_says_so() {
    let quiet = "[profiles.quiet]\ntelemetry = false\n";
    let named = "[profiles.work]\nmanaged_config_path = \"MANAGED\"\n";
    let off = Some("telemetry = false\n");
    let accept = [
        "config",
        "telemetry",
        "--accept-notice",
        TELEMETRY_NOTICE_VERSION,
    ];
    let set = ["config", "set", "telemetry", "true"];
    for (label, config, managed, args, stays_off) in [
        ("no policy", "", None, vec![], false),
        ("managed off", "", off, vec![], true),
        (
            "quiet profile",
            quiet,
            None,
            vec!["--profile", "quiet"],
            true,
        ),
        (
            "managed off named by the profile",
            named,
            off,
            vec!["--profile", "work"],
            true,
        ),
    ] {
        for command in [&set, &accept] {
            let layers = Layers::new(config, managed);
            let output = layers.run(&[args.as_slice(), command.as_slice()].concat());
            let text = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success(), "{label}");
            assert_eq!(
                text.contains("stays off here"),
                stays_off,
                "{label}: {text}"
            );
            assert_eq!(
                text.contains("on next launch"),
                !stays_off,
                "{label}: {text}"
            );
        }
    }
}

fn find_key<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map
            .get(key)
            .filter(|found| found.get("value").is_some())
            .or_else(|| map.values().find_map(|child| find_key(child, key))),
        serde_json::Value::Array(items) => items.iter().find_map(|child| find_key(child, key)),
        _ => None,
    }
}

struct DispatchEvidence {
    telemetry_dir_exists: bool,
    dry_run: Option<String>,
    pending: Option<String>,
    setup: Option<SetupState>,
    stderr: String,
}

/// Run the real dispatcher into a keyless in-process command and report the
/// telemetry state it actually left behind.
fn dispatch_and_read_telemetry(telemetry_env: Option<&str>) -> DispatchEvidence {
    dispatch_and_read_telemetry_with_endpoint(
        telemetry_env,
        Some(""),
        Some(TELEMETRY_NOTICE_VERSION),
        true,
    )
}

fn dispatch_and_read_telemetry_with_endpoint(
    telemetry_env: Option<&str>,
    endpoint: Option<&str>,
    consent_version: Option<&str>,
    cli_on: bool,
) -> DispatchEvidence {
    let fixture = TempDir::new().expect("fixture root");
    let home = fixture.path().join("home");
    let codewhale_home = fixture.path().join("codewhale-home");
    let workspace = fixture.path().join("workspace");
    for dir in [&home, &codewhale_home, &workspace] {
        fs::create_dir_all(dir).expect("create fixture dir");
    }

    if let Some(version) = consent_version {
        let mut state = SetupState::default();
        state.record_telemetry_notice(version, true);
        state
            .save_to(&codewhale_home.join("setup_state.json"))
            .expect("write fixture consent");
    }

    let config_path = fixture.path().join("config.toml");
    let mut config = String::new();
    if let Some(endpoint) = endpoint {
        config.push_str(&format!("telemetry_endpoint = {endpoint:?}\n"));
    }
    fs::write(&config_path, config).expect("write config");

    let mut command = Command::new(codewhale_binary());
    command
        .current_dir(&workspace)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").expect("PATH"))
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("CODEWHALE_HOME", &codewhale_home)
        .env("CODEWHALE_SECRET_BACKEND", "file")
        .env(
            "CODEWHALE_RELEASE_BASE_URL",
            "https://example.invalid/releases",
        )
        .arg("--config")
        .arg(&config_path);
    if cli_on {
        command.args(["--telemetry", "true"]);
    }
    command.args(["features", "list"]);
    if let Some(value) = telemetry_env {
        command.env("CODEWHALE_TELEMETRY", value);
    }
    let output = command.output().expect("run codewhale dispatcher");
    assert!(
        output.status.success(),
        "the in-process feature command must succeed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("feature\tstage\tenabled"),
        "the real in-process feature command must have run\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let telemetry_dir = codewhale_home.join("telemetry");
    let dry_run = match fs::read_to_string(telemetry_dir.join("dryrun.jsonl")) {
        Ok(contents) => Some(contents),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("read telemetry dry-run sink: {error}"),
    };
    let pending = fs::read_dir(telemetry_dir.join("spool"))
        .ok()
        .and_then(|entries| {
            let bodies: Vec<String> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
                .filter_map(|path| fs::read_to_string(path).ok())
                .collect();
            (!bodies.is_empty()).then(|| bodies.join("\n"))
        });
    DispatchEvidence {
        telemetry_dir_exists: telemetry_dir.exists(),
        dry_run,
        pending,
        setup: SetupState::load_from(&codewhale_home.join("setup_state.json")),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn codewhale_binary() -> std::path::PathBuf {
    std::env::var_os("CARGO_BIN_EXE_codewhale")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_BIN_EXE_codewhale")))
}
