use super::*;
use crate::test_support::{EnvVarGuard, lock_test_env};

/// With the ambient config path pointing at a workspace-local
/// `.codewhale/config.toml` (a checkout the user works in), saving an
/// API key must write the user-global config under the isolated
/// `CODEWHALE_HOME`, never the project file. The `.git` marker stands in
/// for cwd-inside-the-workspace: chdir is process-global and unsafe in a
/// parallel test binary, and production classifies on either signal.
#[test]
fn api_key_save_rescopes_workspace_config_to_user_global() -> Result<()> {
    let _lock = lock_test_env();
    let temp = tempfile::tempdir()?;
    let workspace = temp.path().join("repo");
    fs::create_dir_all(workspace.join(".git"))?;
    let project_dir = workspace.join(".codewhale");
    fs::create_dir_all(&project_dir)?;
    let project_config = project_dir.join("config.toml");
    fs::write(&project_config, "approval_policy = \"never\"\n")?;

    let user_home = temp.path().join("user-global-home");
    let _home = EnvVarGuard::set("CODEWHALE_HOME", user_home.as_os_str());
    let _config = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", project_config.as_os_str());
    let _legacy_config = EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");
    // No explicit secret backend: under cfg(test) the save takes the
    // plaintext config-file path, which is exactly the surface this
    // regression guards.
    let _backend = EnvVarGuard::remove("CODEWHALE_SECRET_BACKEND");
    let _legacy_backend = EnvVarGuard::remove("DEEPSEEK_SECRET_BACKEND");

    let saved = save_api_key("workspace-rescope-test-key")?;

    let global_config = user_home.join("config.toml");
    // Compare canonicalized paths: the resolved config path runs through
    // `normalize_config_file_path`, which canonicalizes the parent, so on
    // macOS the lexical `/var/folders/…` tempdir and its canonical
    // `/private/var/folders/…` form are the same file. A lexical compare
    // both false-fails and false-passes on that symlink.
    let saved_path = match saved {
        SavedCredential::ConfigFile(path) => path,
        other => panic!("expected a config-file save, got {}", other.describe()),
    };
    assert_eq!(
        canonicalize_or_keep(&saved_path),
        canonicalize_or_keep(&global_config),
        "credential save must surface the user-global destination"
    );
    let global = fs::read_to_string(&global_config)?;
    assert!(
        global.contains("workspace-rescope-test-key"),
        "user-global config must hold the saved key: {global}"
    );
    let project = fs::read_to_string(&project_config)?;
    assert!(
        !project.contains("workspace-rescope-test-key"),
        "credential leaked into workspace config: {project}"
    );
    assert!(
        !project.contains("api_key"),
        "workspace config must stay credential-free: {project}"
    );
    Ok(())
}

/// Provider-table saves go through the same resolver: an OpenRouter key
/// saved with a workspace-scoped ambient config path must land in the
/// user-global document.
#[test]
fn provider_api_key_save_rescopes_workspace_config_to_user_global() -> Result<()> {
    let _lock = lock_test_env();
    let temp = tempfile::tempdir()?;
    let workspace = temp.path().join("repo");
    fs::create_dir_all(workspace.join(".git"))?;
    let project_dir = workspace.join(".codewhale");
    fs::create_dir_all(&project_dir)?;
    let project_config = project_dir.join("config.toml");
    fs::write(&project_config, "approval_policy = \"never\"\n")?;

    let user_home = temp.path().join("user-global-home");
    let _home = EnvVarGuard::set("CODEWHALE_HOME", user_home.as_os_str());
    let _config = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", project_config.as_os_str());
    let _legacy_config = EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");
    let _backend = EnvVarGuard::remove("CODEWHALE_SECRET_BACKEND");
    let _legacy_backend = EnvVarGuard::remove("DEEPSEEK_SECRET_BACKEND");

    let path = save_api_key_for(ProviderKind::Openrouter, "workspace-rescope-openrouter-key")?;

    // Canonicalized comparison: see the root-key test above.
    assert_eq!(
        canonicalize_or_keep(&path),
        canonicalize_or_keep(&user_home.join("config.toml")),
        "provider save must report the user-global destination"
    );
    let global = fs::read_to_string(&path)?;
    assert!(global.contains("workspace-rescope-openrouter-key"));
    let project = fs::read_to_string(&project_config)?;
    assert!(
        !project.contains("workspace-rescope-openrouter-key"),
        "credential leaked into workspace config: {project}"
    );
    Ok(())
}

#[test]
fn managed_auto_review_disabled_replaces_user_table_and_refuses_auto_policy() -> Result<()> {
    let _lock = lock_test_env();
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    fs::create_dir_all(&home)?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.as_os_str());
    let user_config = home.join("config.toml");
    let managed_config = temp.path().join("managed.toml");
    let _managed = EnvVarGuard::set("CODEWHALE_MANAGED_CONFIG_PATH", managed_config.as_os_str());
    let _policy = EnvVarGuard::remove("CODEWHALE_APPROVAL_POLICY");
    let _legacy_policy = EnvVarGuard::remove("DEEPSEEK_APPROVAL_POLICY");

    fs::write(
        &user_config,
        r#"
[[auto_review.allow]]
tool = "read"
reason = "user allow"
"#,
    )?;
    fs::write(
        &managed_config,
        r#"
[auto_review]
disabled = true
"#,
    )?;

    let loaded = Config::load(Some(user_config.clone()), None)?;
    assert!(loaded.auto_review_disabled());
    assert!(
        loaded
            .auto_review
            .as_ref()
            .is_some_and(|cfg| cfg.allow.is_empty() && cfg.block.is_empty()),
        "managed [auto_review] table must replace the user table"
    );

    fs::write(&user_config, "approval_policy = \"auto\"\n")?;
    let file_err = Config::load(Some(user_config.clone()), None)
        .expect_err("approval_policy = auto must fail when auto_review.disabled = true");
    assert!(
        file_err.to_string().contains("auto_review.disabled = true"),
        "unexpected error for config approval_policy: {file_err:#}"
    );

    fs::write(&user_config, "")?;
    let _env_policy = EnvVarGuard::set("CODEWHALE_APPROVAL_POLICY", "auto");
    let env_err = Config::load(Some(user_config), None)
        .expect_err("CODEWHALE_APPROVAL_POLICY=auto must fail when auto_review.disabled = true");
    assert!(
        env_err.to_string().contains("auto_review.disabled = true"),
        "unexpected error for CODEWHALE_APPROVAL_POLICY: {env_err:#}"
    );
    Ok(())
}

#[test]
fn auto_review_reviewer_model_parses_validates_merges_and_ignores_subagents() -> Result<()> {
    let _lock = lock_test_env();
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    fs::create_dir_all(&home)?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.as_os_str());
    let _managed = EnvVarGuard::remove("CODEWHALE_MANAGED_CONFIG_PATH");
    let user_config = home.join("config.toml");

    fs::write(
        &user_config,
        r#"
[auto_review]
reviewer_model = "claude-sonnet-5-5"

[subagents]
reviewer_model = "subagent-only-model"
"#,
    )?;
    let loaded = Config::load(Some(user_config.clone()), None)?;
    assert_eq!(
        loaded.auto_review_reviewer_model(),
        Some("claude-sonnet-5-5")
    );

    fs::write(
        &user_config,
        r#"
[subagents]
reviewer_model = "subagent-only-model"
"#,
    )?;
    let without_ar_model = Config::load(Some(user_config.clone()), None)?;
    assert_eq!(without_ar_model.auto_review_reviewer_model(), None);

    fs::write(
        &user_config,
        r#"
[auto_review]
reviewer_model = "  "
"#,
    )?;
    let empty_err = Config::load(Some(user_config.clone()), None)
        .expect_err("blank auto_review.reviewer_model must fail validation");
    assert!(
        empty_err.to_string().contains("reviewer_model"),
        "{empty_err:#}"
    );

    fs::write(
        &user_config,
        r#"
[auto_review]
reviewer_model = "bad model\nid"
"#,
    )?;
    let ws_err = Config::load(Some(user_config.clone()), None)
        .expect_err("whitespace in auto_review.reviewer_model must fail validation");
    assert!(ws_err.to_string().contains("reviewer_model"), "{ws_err:#}");

    fs::write(
        &user_config,
        r#"
[auto_review]
reviewer_model = "gpt-5.5"

[profiles.fast]
[profiles.fast.auto_review]
reviewer_model = "gpt-5.6"
"#,
    )?;
    let profiled = Config::load(Some(user_config.clone()), Some("fast"))?;
    assert_eq!(profiled.auto_review_reviewer_model(), Some("gpt-5.6"));

    let managed_config = temp.path().join("managed.toml");
    let _managed_set =
        EnvVarGuard::set("CODEWHALE_MANAGED_CONFIG_PATH", managed_config.as_os_str());
    fs::write(
        &managed_config,
        r#"
[auto_review]
reviewer_model = "managed-reviewer"
"#,
    )?;
    let managed_loaded = Config::load(Some(user_config.clone()), Some("fast"))?;
    assert_eq!(
        managed_loaded.auto_review_reviewer_model(),
        Some("managed-reviewer")
    );
    drop(_managed_set);
    let _ = fs::remove_file(&managed_config);

    fs::write(
        &user_config,
        r#"
[auto_review]
environment = [
    "trusted git remote: origin = https://github.com/org/repo",
    "trusted staging host: https://staging.example.internal",
]
"#,
    )?;
    let env_loaded = Config::load(Some(user_config.clone()), None)?;
    assert_eq!(
        env_loaded.auto_review_environment(),
        &[
            "trusted git remote: origin = https://github.com/org/repo".to_string(),
            "trusted staging host: https://staging.example.internal".to_string(),
        ]
    );

    fs::write(
        &user_config,
        r#"
[auto_review]
environment = ["   "]
"#,
    )?;
    let blank_env_err = Config::load(Some(user_config.clone()), None)
        .expect_err("blank auto_review.environment entry must fail validation");
    assert!(
        blank_env_err
            .to_string()
            .contains("auto_review.environment"),
        "{blank_env_err:#}"
    );

    fs::write(
        &user_config,
        r#"
[auto_review]
environment = ["bad\nline"]
"#,
    )?;
    let control_env_err = Config::load(Some(user_config.clone()), None)
        .expect_err("control chars in auto_review.environment must fail validation");
    assert!(
        control_env_err
            .to_string()
            .contains("auto_review.environment"),
        "{control_env_err:#}"
    );

    fs::write(
        &user_config,
        r#"
[auto_review]
environment = ["user remote: github.com/acme/repo"]
"#,
    )?;
    let _managed_env_set =
        EnvVarGuard::set("CODEWHALE_MANAGED_CONFIG_PATH", managed_config.as_os_str());
    fs::write(
        &managed_config,
        r#"
[auto_review]
environment = ["managed remote: github.internal/corp/repo"]
"#,
    )?;
    let managed_env = Config::load(Some(user_config), None)?;
    assert_eq!(
        managed_env.auto_review_environment(),
        &["managed remote: github.internal/corp/repo".to_string()]
    );

    let review_shell_dir = tempfile::tempdir()?;
    let review_shell_user = review_shell_dir.path().join("config.toml");
    let review_shell_managed = review_shell_dir.path().join("managed.toml");
    let _managed_unset = EnvVarGuard::remove("CODEWHALE_MANAGED_CONFIG_PATH");
    fs::write(
        &review_shell_user,
        r#"
[auto_review]
review_all_shell = true
"#,
    )?;
    let default_cfg = Config::default();
    assert!(!default_cfg.auto_review_review_all_shell());
    let loaded_review_shell = Config::load(Some(review_shell_user.clone()), None)?;
    assert!(loaded_review_shell.auto_review_review_all_shell());

    let _managed_override = EnvVarGuard::set(
        "CODEWHALE_MANAGED_CONFIG_PATH",
        review_shell_managed.as_os_str(),
    );
    fs::write(
        &review_shell_managed,
        r#"
[auto_review]
review_all_shell = false
"#,
    )?;
    let managed_override_cfg = Config::load(Some(review_shell_user), None)?;
    assert!(!managed_override_cfg.auto_review_review_all_shell());
    Ok(())
}

#[test]
fn config_with_retired_verify_tool_flag_still_loads() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config_path = dir.path().join("config.toml");
    fs::write(&config_path, "[features]\nverify_tool = false\n")?;
    let loaded = Config::load(Some(config_path), None)?;
    assert_eq!(loaded.features(), Features::with_defaults());
    Ok(())
}
