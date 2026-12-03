use std::{fs, path::Path, process::Command};

fn run(root: &Path, config: Option<&str>, args: &[&str]) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_codewhale"));
    cmd.current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("CODEWHALE_HOME", root.join("state"))
        .env("CODEWHALE_CONFIG_PATH", root.join("environment.toml"))
        .env("DEEPSEEK_CONFIG_PATH", root.join("older.toml"))
        .env("CODEWHALE_SECRET_BACKEND", "file")
        .env("CODEWHALE_TELEMETRY", "off")
        .env("NO_ANIMATIONS", "1");
    if let Some(path) = config {
        cmd.args(["--config", path]);
    }
    let out = cmd.args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn explicit_config_scopes_saved_preferences_and_the_tui_settings_reader() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("state")).unwrap();
    let home_settings = root.join("state/settings.toml");
    let home_bytes = "default_mode = 'agent'\nlow_motion = true\n";
    fs::write(&home_settings, home_bytes).unwrap();
    for file in ["config.toml", "demo.toml", "environment.toml", "older.toml"] {
        fs::write(root.join(file), "telemetry = false\n").unwrap();
    }
    let canonical = Some("config.toml");
    let demo = Some("demo.toml");
    run(root, canonical, &["config", "set", "calm", "false"]);
    run(root, None, &["config", "set", "calm", "true"]);
    run(root, demo, &["config", "set", "low_motion", "false"]);
    run(root, demo, &["config", "set", "default_mode", "plan"]);
    assert!(run(root, demo, &["config", "list"]).contains("low_motion = false"));
    let get = |key| {
        let output = run(root, demo, &["config", "get", key, "--json"]);
        serde_json::from_str::<serde_json::Value>(&output).unwrap()
    };
    let saved = get("low_motion");
    assert_eq!(saved["configured_value"], "false");
    assert_eq!(saved["effective_value"], "true");
    assert_eq!(saved["source"], "env");
    let list: Vec<serde_json::Value> =
        serde_json::from_str(&run(root, demo, &["config", "list", "--json"])).unwrap();
    assert!(list.contains(&saved));
    assert_eq!(
        run(root, canonical, &["config", "get", "calm"]).trim(),
        "false"
    );
    assert_eq!(run(root, None, &["config", "get", "calm"]).trim(), "true");
    let doctor: serde_json::Value =
        serde_json::from_str(&run(root, demo, &["doctor", "--json"])).unwrap();
    assert_eq!(
        doctor["setup"]["runtime_posture"]["default_mode"]["value"],
        "plan"
    );
    run(root, demo, &["config", "unset", "motion"]);
    assert!(get("low_motion")["configured_value"].is_null());
    assert_eq!(get("low_motion")["effective_value"], "true");
    run(root, demo, &["config", "unset", "default_mode"]);
    assert_eq!(get("default_mode")["source"], "default");
    assert!(
        !fs::read_to_string(root.join("demo.toml.settings.toml"))
            .unwrap()
            .contains("low_motion")
    );
    assert_eq!(fs::read_to_string(&home_settings).unwrap(), home_bytes);
    assert!(!root.join("older.toml.settings.toml").exists());
}
