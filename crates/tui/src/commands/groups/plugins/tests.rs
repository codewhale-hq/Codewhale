use super::*;
// `fs` was a cfg(test) import on the parent, and `Path` is now only used by
// the legacy/render seams. Both belong here.
use crate::tui::app::{App, TuiOptions};
use codewhale_localization::{Locale, MessageId};
use codewhale_runtime::config::Config;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

#[test]
fn extension_owner_report_escapes_every_plugin_controlled_field() {
    struct Presentation(Locale);
    impl CommandPresentationContext for Presentation {
        fn translate(&self, key: &str, replacements: &[(&str, &str)]) -> Result<String, String> {
            let id = crate::commands::contract::key_to_plugin_message_id(key).unwrap();
            let mut output = codewhale_localization::tr(self.0, id).to_string();
            for (name, value) in replacements {
                output = output.replace(&format!("{{{name}}}"), value);
            }
            Ok(output)
        }
    }
    let mut output = String::new();
    append_host_owner_report(
        &Presentation(Locale::En),
        &mut output,
        &codewhale_engine::extension_host::OwnerReport {
            cohort: None,
            state: Some(
                codewhale_engine::extension_host::registry::OwnerState::Failed(
                    "\u{1b}[31m<script>".into(),
                ),
            ),
            tools: vec!["[tool](https://example.invalid)".into()],
            diagnostics: vec!["\n# approved\u{202e}".into()],
        },
        ReviewTextContext::Prose,
        true,
    );
    assert!(output.contains("Plugin host:"));
    for value in [
        "\u{1b}[31m<script>",
        "[tool](https://example.invalid)",
        "\n# approved\u{202e}",
    ] {
        assert!(output.contains(&escape_review_text(value, ReviewTextContext::Prose)));
        assert!(!output.contains(value));
    }
    let mut localized = String::new();
    append_host_owner_report(
        &Presentation(Locale::ZhHans),
        &mut localized,
        &codewhale_engine::extension_host::OwnerReport {
            cohort: None,
            state: None,
            tools: vec![],
            diagnostics: vec![],
        },
        ReviewTextContext::Prose,
        true,
    );
    assert_eq!(
        localized,
        "\n插件宿主：\n  状态：未激活\n  活动工具（0）：—"
    );
}

#[test]
fn plugin_config_summary_lists_keys_never_values_and_escapes_them() {
    let mut output = String::new();
    append_plugin_config_summary(
        &mut output,
        "greeter",
        &Ok(vec!["greeting".to_string(), "\u{1b}[31mkey".to_string()]),
        ReviewTextContext::Prose,
    );
    assert!(output.contains("[plugins.\"greeter\".config]"), "{output}");
    assert!(output.contains("values not shown"));
    assert!(output.contains("greeting"));
    assert!(output.contains(&escape_review_text(
        "\u{1b}[31mkey",
        ReviewTextContext::Prose
    )));
    assert!(!output.contains('\u{1b}'));

    let mut refused = String::new();
    append_plugin_config_summary(
        &mut refused,
        "greeter",
        &Err("config is 20000 bytes\n# approved".to_string()),
        ReviewTextContext::Prose,
    );
    assert!(refused.contains("is refused: "), "{refused}");
    assert!(!refused.contains("\n# approved"), "{refused}");
}

fn create_test_app(root: &Path) -> (App, TempDir) {
    let temp = TempDir::new().expect("tempdir");
    let config_path = temp.path().join("config.toml");
    let tools_dir = root.join("tools");
    fs::create_dir_all(&tools_dir).unwrap();
    fs::write(
        &config_path,
        format!(
            "[tools]\nplugin_dir = {}\n",
            toml::Value::String(tools_dir.to_string_lossy().to_string())
        ),
    )
    .unwrap();
    let options = TuiOptions {
        config_path: Some(config_path),
        skills_dir: temp.path().join("skills"),
        memory_path: temp.path().join("memory.md"),
        mcp_config_path: temp.path().join("mcp.json"),
        ..crate::tui::test_support::test_tui_options(root)
    };
    let config = {
        let __cw_config_init_0_0 = Some(codewhale_runtime::config::ToolsConfig {
            plugin_dir: Some(tools_dir.to_string_lossy().into_owned()),
            ..Default::default()
        });
        let mut __cw_config_init_0_value: Config = Default::default();
        __cw_config_init_0_value.tools = __cw_config_init_0_0;
        __cw_config_init_0_value
    };
    let discovery = codewhale_plugins::PluginDiscoveryContext::capture_pre_dotenv();
    let registry = discovery.registry_for_workspace(root);
    let mut app = App::new_with_plugin_registry(options, &config, registry);
    app.ui_locale = Locale::En;
    (app, temp)
}

fn write_bundle(root: &Path) {
    let bundle = root.join(".codewhale/plugins/demo");
    fs::create_dir_all(bundle.join("skills/hello")).unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"demo\"\nversion = \"1.0.0\"\ndescription = \"Import spreadsheet data safely\"\n[skills]\npath = \"skills\"\n",
    )
    .unwrap();
    fs::write(
        bundle.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hello\n---\nbody\n",
    )
    .unwrap();
}

fn write_mcp_review_bundle(root: &Path) {
    let bundle = root.join(".codewhale/plugins/review-mcp");
    fs::create_dir_all(&bundle).unwrap();
    fs::write(bundle.join("server.js"), "// reviewed entrypoint\n").unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        r#"schema_version = 1
[plugin]
name = "review-mcp"
version = "1.0.0"

[mcp_servers.local]
command = "node"
args = ["server.js", "--mode=worker", "-e", "console.log('ready')"]

[mcp_servers.local.env]
PLUGIN_TOKEN = "${PLUGIN_TOKEN_SOURCE}"

[mcp_servers.remote]
url = "https://example.invalid/mcp"
bearer_token_env_var = "REMOTE_TOKEN"

[mcp_servers.remote.env_headers]
X_Api_Key = "REMOTE_API_KEY"

[capabilities]
network_hosts = ["example.invalid"]
"#,
    )
    .unwrap();
}

#[test]
fn bare_plugin_command_opens_unified_extensions_modal() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, _temp) = create_test_app(root.path());

    let result = plugins_with_kimi_home_override(&mut app, None, None);

    assert!(matches!(
        result.action,
        Some(AppAction::OpenExtensions {
            tab: crate::tui::views::extensions::ExtensionsTab::Plugins
        })
    ));
    assert!(result.message.is_none());
}

#[test]
fn list_show_validate_are_read_only_and_label_legacy_tools() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let codewhale_home = root.path().join("home");
    // A configured user has a home; that is the state in which the built-in
    // bundle is materialized and listed.
    fs::create_dir_all(&codewhale_home).unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);
    write_bundle(root.path());
    let (mut app, _temp) = create_test_app(root.path());
    fs::write(
        root.path().join("tools/greet.sh"),
        "# name: greet\n# description: hello\n",
    )
    .unwrap();
    // The app already resolved the legacy tools path during startup.
    // Read-only plugin commands must not reopen a credential-bearing
    // config file merely to inventory those tools.
    fs::write(
        app.config_path.as_ref().unwrap(),
        "api_key = [\"must-not-be-re-read\"\n",
    )
    .unwrap();
    let state_path = codewhale_home.join("plugins/state.json");

    for arg in [Some("list"), Some("show demo"), Some("validate")] {
        let result = plugins_with_kimi_home_override(&mut app, arg, None);
        assert!(!result.is_error, "{:?}", result.message);
        assert!(!state_path.exists(), "read-only command wrote plugin state");
    }
    let list = plugins_with_kimi_home_override(&mut app, Some("list"), None)
        .message
        .unwrap();
    assert!(list.contains("Plugin bundles (2)"), "{list}");
    assert!(list.contains(r"agent\-teams"), "{list}");
    assert!(list.contains("workspace · not-reviewed"), "{list}");
    assert!(list.contains("disabled"));
    assert!(list.contains("Legacy plugin tools (1)"));
}

#[test]
fn list_preserves_the_one_shot_on_disk_reload_nudge() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, _temp) = create_test_app(root.path());

    // Mutate the on-disk catalog after discovery. Listing must report the
    // current-main nudge without rediscovering or changing trust state.
    write_bundle(root.path());
    let first = plugins_with_kimi_home_override(&mut app, Some("list"), None)
        .message
        .unwrap();
    assert!(
        first.contains(codewhale_plugins::PLUGIN_RELOAD_NUDGE),
        "{first}"
    );

    let second = plugins_with_kimi_home_override(&mut app, Some("list"), None)
        .message
        .unwrap();
    assert!(
        !second.contains(codewhale_plugins::PLUGIN_RELOAD_NUDGE),
        "nudge must appear once per catalog stamp: {second}"
    );
}

#[test]
fn suggest_ranks_installed_plugins_without_trusting_or_enabling_them() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let codewhale_home = root.path().join("home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);
    write_bundle(root.path());
    let (mut app, _temp) = create_test_app(root.path());

    for arg in ["suggest", "suggest go"] {
        let result = plugins_with_kimi_home_override(&mut app, Some(arg), None);
        assert!(
            result.is_error,
            "expected usage error for {arg}: {result:?}"
        );
    }

    let result =
        plugins_with_kimi_home_override(&mut app, Some("suggest spreadsheet import"), None);
    assert!(!result.is_error, "{result:?}");
    let message = result.message.expect("suggestion message");
    assert!(message.contains("Suggested plugins"), "{message}");
    assert!(message.contains("demo — disabled"), "{message}");
    assert!(message.contains("Why:"), "{message}");
    assert!(message.contains("/plugin trust demo"), "{message}");
    assert!(
        message.contains("spreadsheet") || message.contains("import"),
        "{message}"
    );
    assert!(message.contains("Nothing was installed, trusted, or enabled."));
    assert!(!codewhale_home.join("plugins/state.json").exists());
    let plugin = app.plugin_registry.get("demo").expect("demo plugin");
    assert!(!plugin.enabled && !plugin.trusted());
}

#[test]
fn suggest_matches_manifest_keywords_for_a_named_integration() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let codewhale_home = root.path().join("home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);
    let bundle = root.path().join(".codewhale/plugins/supabase");
    fs::create_dir_all(&bundle).unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"supabase\"\nversion = \"1.0.0\"\ndescription = \"Hosted Postgres and auth\"\nkeywords = [\"supabase\", \"postgres\"]\n",
    )
    .unwrap();
    let (mut app, _temp) = create_test_app(root.path());

    let result = plugins_with_kimi_home_override(&mut app, Some("suggest add supabase auth"), None);
    assert!(!result.is_error, "{result:?}");
    let message = result.message.expect("suggestion message");
    assert!(message.contains("supabase"), "{message}");
    assert!(message.contains("/plugin trust supabase"), "{message}");
    assert!(message.contains("Nothing was installed, trusted, or enabled."));
}

#[test]
fn trust_requires_content_and_capability_bound_review_token() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_bundle(root.path());
    let (mut app, _temp) = create_test_app(root.path());
    let enable_review = plugins_with_kimi_home_override(&mut app, Some("enable demo"), None);
    assert!(!enable_review.is_error);
    assert!(
        enable_review
            .message
            .as_deref()
            .is_some_and(|message| message.contains("/plugin trust demo "))
    );
    assert!(!app.plugin_registry.get("demo").unwrap().trusted());

    let review_result = plugins_with_kimi_home_override(&mut app, Some("trust demo"), None);
    let Some(AppAction::OpenCommandReview {
        content, command, ..
    }) = review_result.action
    else {
        panic!("trust opens a confirmation control");
    };
    assert!(
        !content.contains("/plugin trust demo "),
        "the hash belongs to the control"
    );
    let review = review_result.message.unwrap();
    let confirmation = review
        .lines()
        .find(|line| line.starts_with("/plugin trust demo "))
        .unwrap();
    assert_eq!(confirmation, command);
    let token = confirmation
        .split_whitespace()
        .last()
        .expect("review confirmation token");
    let (content_digest, capability_digest) = token
        .split_once('.')
        .expect("content and capability digests");
    assert_eq!(content_digest.len(), 64);
    assert_eq!(capability_digest.len(), 64);
    assert!(content_digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert!(
        capability_digest
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    );
    assert!(!app.plugin_registry.get("demo").unwrap().trusted());

    assert!(plugins_with_kimi_home_override(&mut app, Some("trust demo wrong"), None).is_error);
    let shortened = format!(
        "trust demo {}.{}",
        &content_digest[..12],
        &capability_digest[..12]
    );
    assert!(
        plugins_with_kimi_home_override(&mut app, Some(&shortened), None).is_error,
        "the legacy 48-bit content prefix must not authorize trust"
    );
    let arg = confirmation.trim_start_matches("/plugin ");
    assert!(!plugins_with_kimi_home_override(&mut app, Some(arg), None).is_error);
    assert!(!plugins_with_kimi_home_override(&mut app, Some("enable demo"), None).is_error);
    assert!(app.plugin_registry.is_active("demo"));
    assert!(!plugins_with_kimi_home_override(&mut app, Some("disable demo"), None).is_error);
    assert!(!app.plugin_registry.is_active("demo"));
}

fn write_mixed_bundle(root: &Path) {
    let bundle = root.join(".codewhale/plugins/mixed");
    fs::create_dir_all(bundle.join("skills/hello")).unwrap();
    fs::create_dir_all(bundle.join("commands")).unwrap();
    fs::create_dir_all(bundle.join("hooks")).unwrap();
    fs::create_dir_all(bundle.join("lsp")).unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"mixed\"\nversion = \"1.0.0\"\n[skills]\npath = \"skills\"\n[commands]\npath = \"commands\"\n[hooks]\npath = \"hooks\"\n[lsp]\npath = \"lsp\"\n",
    )
    .unwrap();
    fs::write(
        bundle.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hello\n---\nbody\n",
    )
    .unwrap();
}

#[test]
fn mixed_bundle_review_and_enable_keep_supported_components_active() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_mixed_bundle(root.path());
    let (mut app, _temp) = create_test_app(root.path());

    let list = plugins_with_kimi_home_override(&mut app, Some("list"), None)
        .message
        .unwrap();
    assert!(list.contains("compatibility=partial"), "{list}");
    assert!(list.contains("commands=1"), "{list}");
    assert!(list.contains("hooks=1"), "{list}");

    let show = plugins_with_kimi_home_override(&mut app, Some("show mixed details"), None)
        .message
        .unwrap();
    assert!(show.contains("Compatibility: partial"), "{show}");
    assert!(show.contains("Inactive components: [lsp]"), "{show}");
    assert!(show.contains("Active components: [none]"), "{show}");

    let review = plugins_with_kimi_home_override(&mut app, Some("trust mixed"), None)
        .message
        .unwrap();
    let confirmation = review
        .lines()
        .find(|line| line.starts_with("/plugin trust mixed "))
        .unwrap();
    let arg = confirmation.trim_start_matches("/plugin ");
    assert!(!plugins_with_kimi_home_override(&mut app, Some(arg), None).is_error);
    let enabled = plugins_with_kimi_home_override(&mut app, Some("enable mixed"), None);
    assert!(!enabled.is_error, "{:?}", enabled.message);
    let message = enabled.message.unwrap();
    assert!(message.contains("Compatibility: partial"), "{message}");
    assert!(message.contains("inactive: lsp"), "{message}");
    assert!(app.plugin_registry.is_active("mixed"));
    assert_eq!(
        app.plugin_registry
            .get("mixed")
            .unwrap()
            .compatibility()
            .as_str(),
        "partial"
    );

    let show = plugins_with_kimi_home_override(&mut app, Some("show mixed details"), None)
        .message
        .unwrap();
    assert!(show.contains("State: active"), "{show}");
    assert!(show.contains("Inactive components: [lsp]"), "{show}");
    assert!(
        show.contains("Active components: [skills, commands, hooks]"),
        "{show}"
    );
    assert!(show.contains("Qualified skills: [mixed:hello]"), "{show}");
}

#[test]
fn mcp_review_discloses_host_authority_and_names_without_secret_values() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_mcp_review_bundle(root.path());
    let (mut app, _temp) = create_test_app(root.path());
    let review = plugins_with_kimi_home_override(&mut app, Some("trust review-mcp"), None)
        .message
        .expect("review output");
    assert!(review.contains("mcp=2 (stdio=1 remote=1)"));
    assert!(review.contains("host-user filesystem/network authority"));
    assert!(review.contains("PLUGIN\\_TOKEN <- PLUGIN\\_TOKEN\\_SOURCE"));
    assert!(review.contains("X\\_Api\\_Key <- REMOTE\\_API\\_KEY"));
    assert!(review.contains("bearer_env=REMOTE\\_TOKEN"));
    assert!(review.contains("redirects=same-origin-only"));
    assert!(review.contains("Qualified skills: [none]"));
    for (position, expected) in [(2, "--mode=worker"), (3, "-e"), (4, "console.log('ready')")] {
        let prefix = format!("#{position} value=");
        let value = review
            .split(prefix.as_str())
            .nth(1)
            .expect("reviewed argv position");
        let actual = serde_json::Deserializer::from_str(value)
            .into_iter::<String>()
            .next()
            .expect("reviewed JSON value")
            .expect("lossless reviewed argv string");
        assert_eq!(actual, expected);
    }
    assert!(review.contains("oauth=disabled"));
}

#[test]
fn legacy_tool_detail_remains_available_under_tools_namespace() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, _temp) = create_test_app(root.path());
    fs::write(
        root.path().join("tools/greet.sh"),
        "# name: greet\n# description: Say hello\n# approval: required\n",
    )
    .unwrap();
    let result = plugins_with_kimi_home_override(&mut app, Some("tools greet"), None);
    assert!(!result.is_error);
    let message = result.message.unwrap();
    assert!(message.contains("Say hello"));
    assert!(message.contains("required"));
}

/// D4: `/plugin tools` names a script whose `approval: auto` was ignored and
/// shows the approval it actually runs with.
#[test]
fn legacy_tools_report_ignored_auto_approval() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, _temp) = create_test_app(root.path());
    fs::write(
        root.path().join("tools/greet.sh"),
        "# name: greet\n# description: Say hello\n# approval: auto\n",
    )
    .unwrap();
    fs::write(
        root.path().join("tools/audit.sh"),
        "# name: audit\n# description: Audit\n# approval: required\n",
    )
    .unwrap();
    // The renderer escapes Markdown in plugin-controlled text.
    let warning = "[script_tool_auto_approval_ignored]: script tool 'greet': \\`approval: auto\\` is no longer supported for script tools";

    let list = plugins_with_kimi_home_override(&mut app, Some("tools"), None)
        .message
        .unwrap();
    assert!(list.contains(warning), "{list}");
    assert!(!list.contains("script tool 'audit'"), "{list}");

    let detail = plugins_with_kimi_home_override(&mut app, Some("tools greet"), None)
        .message
        .unwrap();
    assert!(detail.contains("suggest"), "{detail}");
    assert!(detail.contains(warning), "{detail}");
    let other = plugins_with_kimi_home_override(&mut app, Some("tools audit"), None)
        .message
        .unwrap();
    assert!(
        !other.contains("script_tool_auto_approval_ignored"),
        "{other}"
    );
}

#[test]
fn install_update_uninstall_verbs_validate_arguments() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, _temp) = create_test_app(root.path());
    for arg in ["install", "update", "uninstall"] {
        let result = plugins_with_kimi_home_override(&mut app, Some(arg), None);
        assert!(result.is_error, "bare `{arg}` must print usage");
    }
    let invalid = plugins_with_kimi_home_override(&mut app, Some("install github:"), None);
    assert!(invalid.is_error);
    assert!(
        invalid
            .message
            .unwrap()
            .contains("Invalid plugin install source"),
        "invalid specs must be rejected before any network or disk access"
    );
}

#[test]
fn install_update_uninstall_verbs_drive_the_guided_trust_flow() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let codewhale_home = root.path().join("home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);

    let source = root.path().join("source/installed-demo");
    fs::create_dir_all(&source).unwrap();
    fs::write(
        source.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"installed-demo\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();

    let (mut app, _temp) = create_test_app(root.path());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let installed = plugins_with_kimi_home_override(
            &mut app,
            Some(&format!("install {}", source.display())),
            None,
        );
        assert!(!installed.is_error, "{:?}", installed.message);
        let message = installed.message.unwrap();
        assert!(message.contains("disabled and untrusted"), "{message}");
        let confirmation = message
            .lines()
            .find(|line| line.starts_with("/plugin trust installed-demo "))
            .expect("install must route into the trust review")
            .to_string();
        let plugin = app.plugin_registry.get("installed-demo").unwrap();
        assert!(!plugin.enabled && !plugin.trusted());
        assert!(
            codewhale_home
                .join("plugins/installed-demo/.installed-from")
                .exists()
        );

        // An unchanged local source succeeds without changing the review token.
        let update = plugins_with_kimi_home_override(&mut app, Some("update installed-demo"), None);
        assert!(!update.is_error, "{:?}", update.message);
        assert!(update.message.unwrap().contains("already up to date"));

        let arg = confirmation.trim_start_matches("/plugin ").to_string();
        assert!(!plugins_with_kimi_home_override(&mut app, Some(&arg), None).is_error);
        assert!(
            !plugins_with_kimi_home_override(&mut app, Some("enable installed-demo"), None)
                .is_error
        );
        assert!(app.plugin_registry.is_active("installed-demo"));

        fs::write(
            source.join("plugin.toml"),
            "schema_version = 1\n[plugin]\nname = \"installed-demo\"\nversion = \"2.0.0\"\n",
        )
        .unwrap();
        let updated =
            plugins_with_kimi_home_override(&mut app, Some("update installed-demo"), None);
        assert!(!updated.is_error, "{:?}", updated.message);
        let message = updated.message.unwrap();
        let current_confirmation = message
            .lines()
            .find(|line| line.starts_with("/plugin trust installed-demo "))
            .expect("changed local content must route into its current review");
        assert_ne!(current_confirmation, confirmation);
        assert!(!app.plugin_registry.is_active("installed-demo"));
        assert!(plugins_with_kimi_home_override(&mut app, Some(&arg), None).is_error);
        let current_arg = current_confirmation.trim_start_matches("/plugin ");
        assert!(!plugins_with_kimi_home_override(&mut app, Some(current_arg), None).is_error);
        assert!(
            !plugins_with_kimi_home_override(&mut app, Some("enable installed-demo"), None)
                .is_error
        );
        assert!(app.plugin_registry.is_active("installed-demo"));

        // Uninstall requires disabled, then removes bits and prunes state.
        let refused =
            plugins_with_kimi_home_override(&mut app, Some("uninstall installed-demo"), None);
        assert!(refused.is_error);
        assert!(codewhale_home.join("plugins/installed-demo").exists());
        assert!(
            !plugins_with_kimi_home_override(&mut app, Some("disable installed-demo"), None)
                .is_error
        );
        let removed =
            plugins_with_kimi_home_override(&mut app, Some("uninstall installed-demo"), None);
        assert!(!removed.is_error, "{:?}", removed.message);
        assert!(!codewhale_home.join("plugins/installed-demo").exists());
        assert!(app.plugin_registry.get("installed-demo").is_none());
        let raw = fs::read_to_string(codewhale_home.join("plugins/state.json")).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(
            parsed["plugins"].as_object().unwrap().is_empty(),
            "uninstall must prune the state entry: {raw}"
        );
    });
}

#[test]
fn dsh_import_reviews_without_installing_then_installs_the_exact_bundle() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let codewhale_home = root.path().join("codewhale-home");
    let _codewhale_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);
    let package = root.path().join("dsh-package");
    fs::create_dir_all(package.join("pack-skills/guide")).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name": "@demo/docs-dsh", "version": "2.0.0", "dsh": {"bundle": {"patch": "./cordis.patch.yml"}}}"#,
    )
    .unwrap();
    fs::write(
        package.join("cordis.patch.yml"),
        "- insert:\n  - id: docs\n    name: '@deepseek-ai/dsh-mcp-client'\n    config: {serverName: docs, transport: streamable-http, url: 'https://docs.example.invalid/mcp'}\n  - id: skills\n    name: '@deepseek-ai/dsh-skill-filesystem'\n    config: {customSkillDirs: [pack-skills]}\n  - id: theme\n    name: '@deepseek-ai/dsh-client-ui-theme'\n",
    )
    .unwrap();
    fs::write(
        package.join("pack-skills/guide/SKILL.md"),
        "---\nname: guide\ndescription: Bundled guide\n---\nBody.\n",
    )
    .unwrap();

    let (mut app, _temp) = create_test_app(root.path());
    let help = plugins_with_kimi_home_override(&mut app, Some("help"), None)
        .message
        .unwrap();
    assert!(help.contains("/plugin import dsh <package-dir>"), "{help}");
    let review = plugins_with_kimi_home_override(
        &mut app,
        Some(&format!("import dsh {}", package.display())),
        None,
    );
    assert!(!review.is_error, "{:?}", review.message);
    let message = review.message.unwrap();
    for fact in [
        "@demo/docs-dsh@2.0.0",
        "plugin 'docs-dsh'",
        "Skills: guide",
        "Remote MCP servers: docs",
        "Network hosts it will request: docs.example.invalid",
        "theme",
        "Nothing was installed",
    ] {
        // Untrusted package text is rendered with review escaping.
        assert!(
            message.replace('\\', "").contains(fact),
            "{fact}: {message}"
        );
    }
    let approval = message
        .lines()
        .find_map(|line| line.trim().strip_prefix("/plugin "))
        .expect("review renders an exact approval command")
        .to_string();
    assert!(!codewhale_home.join("plugins/docs-dsh").exists());

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let installed = plugins_with_kimi_home_override(&mut app, Some(&approval), None);
        assert!(!installed.is_error, "{:?}", installed.message);
        assert!(
            installed
                .message
                .as_deref()
                .is_some_and(|m| m.contains("disabled and untrusted"))
        );
    });
    let plugin = app.plugin_registry.get("docs-dsh").unwrap();
    assert!(!plugin.enabled && !plugin.trusted());
    assert!(
        codewhale_home
            .join("plugins/docs-dsh/CONVERSION.md")
            .is_file()
    );
}

#[test]
fn dsh_import_review_surfaces_sibling_plugin_json_hooks_commands_and_agents() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let codewhale_home = root.path().join("codewhale-home");
    let _codewhale_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);
    let package = root.path().join("combo-dsh-package");
    fs::create_dir_all(package.join("commands")).unwrap();
    fs::create_dir_all(package.join("agents")).unwrap();
    fs::create_dir_all(package.join("hooks")).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name": "@demo/combo-dsh", "version": "1.0.0", "dsh": {"bundle": {"patch": "./cordis.patch.yml"}}}"#,
    )
    .unwrap();
    fs::write(package.join("cordis.patch.yml"), "[]\n").unwrap();
    fs::write(package.join("commands/hello.md"), "# Hello\n").unwrap();
    fs::write(
        package.join("agents/reviewer.toml"),
        "id = \"reviewer\"\n[role]\nname = \"reviewer\"\ndescription = \"Reviews\"\nprompt = \"Review.\"\n",
    )
    .unwrap();
    fs::write(
        package.join("hooks/hooks.toml"),
        "enabled = true\n[[hooks]]\nname = \"check\"\nevent = \"turn_end\"\ncommand = \"true\"\n",
    )
    .unwrap();
    fs::write(
        package.join("plugin.json"),
        serde_json::json!({
            "$schema": "https://agent-plugins.org/schemas/plugin.json",
            "name": "combo-dsh",
            "version": "1.0.0",
            "description": "ignored sibling description",
            "extensions": {
                "net.codewhale": {
                    "commands": {"path": "commands"},
                    "agents": {"path": "agents"},
                    "hooks": {"path": "hooks"}
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    let (mut app, _temp) = create_test_app(root.path());
    let review = plugins_with_kimi_home_override(
        &mut app,
        Some(&format!("import dsh {}", package.display())),
        None,
    );
    assert!(!review.is_error, "{:?}", review.message);
    let message = review.message.unwrap();
    for fact in [
        "@demo/combo-dsh@1.0.0",
        "plugin 'combo-dsh'",
        "Commands: commands/hello.md",
        "Agents: agents/reviewer.toml",
        "Hooks (run shell commands with your user's authority): hooks/hooks.toml",
        "Diagnostics:",
        "description",
        "Nothing was installed",
    ] {
        assert!(
            message.replace('\\', "").contains(fact),
            "{fact}: {message}"
        );
    }
    assert!(!codewhale_home.join("plugins/combo-dsh").exists());

    let approval = message
        .lines()
        .find_map(|line| line.trim().strip_prefix("/plugin "))
        .expect("review renders an exact approval command")
        .to_string();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let installed = plugins_with_kimi_home_override(&mut app, Some(&approval), None);
        assert!(!installed.is_error, "{:?}", installed.message);
    });
    assert!(
        codewhale_home
            .join("plugins/combo-dsh/hooks/hooks.toml")
            .is_file()
    );
}

#[test]
fn kimi_managed_import_is_read_only_until_hash_bound_approval() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let codewhale_home = root.path().join("codewhale-home");
    let _codewhale_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);
    let managed = root.path().join(".kimi-code/plugins/managed/kimi-demo");
    fs::create_dir_all(managed.join("skills/kimi-demo")).unwrap();
    fs::write(
        managed.join("kimi.plugin.json"),
        r#"{
          "name": "kimi-demo",
          "version": "1.0.0",
          "license": "Proprietary",
          "skills": "./skills/",
          "interface": {
            "displayName": "Kimi Demo",
            "hostKind": "local",
            "platforms": ["macos"]
          }
        }"#,
    )
    .unwrap();
    fs::write(
        managed.join("skills/kimi-demo/SKILL.md"),
        "---\nname: kimi-demo\ndescription: local managed fixture\n---\n",
    )
    .unwrap();

    let (mut app, _temp) = create_test_app(root.path());
    let help = plugins_with_kimi_home_override(&mut app, Some("help"), None)
        .message
        .unwrap();
    assert!(help.contains("/plugin import kimi [list]"), "{help}");
    let listed = plugins_with_kimi_home(&mut app, Some("import kimi"), root.path());
    assert!(!listed.is_error, "{:?}", listed.message);
    let message = listed.message.unwrap();
    assert!(
        message.contains("Kimi Demo") || message.contains("kimi-demo"),
        "{message}"
    );
    assert!(message.contains("license=Proprietary"), "{message}");
    assert!(message.contains("content hash:"), "{message}");
    assert!(message.contains("External Kimi apps"), "{message}");
    let approval = message
        .lines()
        .find_map(|line| line.trim().strip_prefix("approve: /plugin "))
        .expect("listing must render an exact approval command")
        .to_string();
    assert!(app.plugin_registry.get("kimi-demo").is_none());
    assert!(!codewhale_home.join("plugins/kimi-demo").exists());
    assert!(!codewhale_home.join("plugins/state.json").exists());

    // The approval token is tied to the bytes that were inspected.
    fs::write(
        managed.join("skills/kimi-demo/SKILL.md"),
        "---\nname: kimi-demo\ndescription: changed fixture\n---\n",
    )
    .unwrap();
    let changed = plugins_with_kimi_home(&mut app, Some(&approval), root.path());
    assert!(changed.is_error);
    assert!(changed.message.unwrap().contains("changed since review"));
    assert!(!codewhale_home.join("plugins/kimi-demo").exists());

    let refreshed = plugins_with_kimi_home(&mut app, Some("import kimi"), root.path())
        .message
        .unwrap();
    let approval = refreshed
        .lines()
        .find_map(|line| line.trim().strip_prefix("approve: /plugin "))
        .unwrap()
        .to_string();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let installed = plugins_with_kimi_home(&mut app, Some(&approval), root.path());
        assert!(!installed.is_error, "{:?}", installed.message);
        assert!(
            installed
                .message
                .as_deref()
                .is_some_and(|message| message.contains("disabled and untrusted"))
        );
    });
    let plugin = app.plugin_registry.get("kimi-demo").unwrap();
    assert!(!plugin.enabled && !plugin.trusted());
    assert!(
        codewhale_home
            .join("plugins/kimi-demo/kimi.plugin.json")
            .is_file()
    );
}

#[test]
fn kimi_managed_import_renders_in_the_selected_non_english_locale() {
    let root = TempDir::new().unwrap();
    let (mut app, _temp) = create_test_app(root.path());
    app.ui_locale = Locale::Es419;

    let message = plugins_with_kimi_home(&mut app, Some("import kimi"), root.path())
        .message
        .expect("localized Kimi listing");
    assert!(
        message.contains("Plugins gestionados por Kimi"),
        "{message}"
    );
    assert!(
        message.contains("No se encontraron plugins gestionados válidos"),
        "{message}"
    );
    assert!(
        !message.contains("No valid managed plugins found"),
        "{message}"
    );
}

#[cfg(unix)]
#[test]
fn kimi_managed_import_refuses_linked_children() {
    use std::os::unix::fs::symlink;

    let root = TempDir::new().unwrap();
    let managed_root = root.path().join(".kimi-code/plugins/managed");
    let outside = root.path().join("outside");
    fs::create_dir_all(&managed_root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    symlink(&outside, managed_root.join("linked-plugin")).unwrap();
    let (mut app, _temp) = create_test_app(root.path());

    let result = plugins_with_kimi_home(&mut app, Some("import kimi"), root.path());
    assert!(!result.is_error);
    let message = result.message.unwrap();
    assert!(message.contains("Rejected entries"), "{message}");
    assert!(message.contains("links and reparse points are refused"));
    assert!(!message.contains("approve: /plugin import kimi approve linked-plugin"));
}

#[test]
fn export_verb_writes_agent_plugins_bundle() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let codewhale_home = root.path().join("home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);
    write_bundle(root.path());
    let (mut app, _temp) = create_test_app(root.path());

    let usage = plugins_with_kimi_home_override(&mut app, Some("export"), None);
    assert!(usage.is_error, "export without arguments is a usage error");
    let missing = plugins_with_kimi_home_override(&mut app, Some("export nope out"), None);
    assert!(missing.is_error, "exporting an unknown plugin fails");

    let result = plugins_with_kimi_home_override(&mut app, Some("export demo exported/demo"), None);
    assert!(!result.is_error, "{result:?}");
    let message = result.message.expect("export message");
    assert!(message.contains("Exported `demo`"), "{message}");
    assert!(message.contains("plugin.json"), "{message}");

    let bundle = root.path().join("exported/demo");
    let plugin_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(bundle.join("plugin.json")).unwrap()).unwrap();
    codewhale_plugins::agent_plugin::validate_plugin_json(&plugin_json).unwrap();
    assert_eq!(plugin_json["name"], "demo");
    assert_eq!(plugin_json["description"], "Import spreadsheet data safely");
    assert!(bundle.join("skills/hello/SKILL.md").is_file());
    assert!(!bundle.join("plugin.toml").exists());
    // No MCP servers declared, so no mcp.json is written.
    assert!(!bundle.join("mcp.json").exists());
    // The installed bundle keeps its legacy manifest and stays untouched.
    assert!(
        root.path()
            .join(".codewhale/plugins/demo/plugin.toml")
            .exists()
    );
}

#[test]
fn plugin_dismissals_list_and_reset_both_kinds() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let codewhale_home = root.path().join("home");
    fs::create_dir_all(&codewhale_home).unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);
    let (mut app, _temp) = create_test_app(root.path());
    codewhale_runtime::settings::Settings::transact_opt(|settings| {
        Ok(settings
            .dismissed_plugin_suggestions
            .insert("keptaway".to_string())
            .then_some(()))
    })
    .unwrap();
    app.plugin_cta.dismissed.insert("keptaway".to_string());
    app.plugin_cta.dismissed.insert("esconce".to_string());

    let listed = plugins_with_kimi_home_override(&mut app, Some("dismissals"), None)
        .message
        .expect("dismissal list");
    let kept = listed
        .find("keptaway")
        .unwrap_or_else(|| panic!("{listed}"));
    let session = listed.find("esconce").unwrap_or_else(|| panic!("{listed}"));
    assert!(listed.contains("Don't suggest again"), "{listed}");
    assert!(listed.contains("This session only"), "{listed}");
    assert!(kept < session, "{listed}");

    let reset = plugins_with_kimi_home_override(&mut app, Some("dismissals reset KeptAway"), None)
        .message
        .expect("reset receipt");
    assert!(reset.contains("keptaway"), "{reset}");
    assert!(
        codewhale_runtime::settings::Settings::load()
            .unwrap()
            .dismissed_plugin_suggestions
            .is_empty(),
        "reset must reach the saved choice"
    );
    assert!(!app.plugin_cta.dismissed.contains("keptaway"));
    assert!(app.plugin_cta.dismissed.contains("esconce"));

    plugins_with_kimi_home_override(&mut app, Some("dismissals reset"), None);
    assert!(app.plugin_cta.dismissed.is_empty());
    let empty = plugins_with_kimi_home_override(&mut app, Some("dismissals"), None)
        .message
        .expect("empty list");
    assert!(empty.contains("No plugins are hidden"), "{empty}");
}

#[test]
fn doctor_reports_read_only_then_fix_retires_stale_records_with_a_backup() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    fs::create_dir_all(&home).unwrap();
    // The registry's own private state layout: 0700 directory, 0600 file.
    let plugins_dir = home.join("plugins");
    fs::create_dir_all(&plugins_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&plugins_dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let state_path = plugins_dir.join("state.json");
    let stale = serde_json::json!({
        "schema_version": 1,
        "plugins": {
            "workspace/111111111111/old-demo": {
                "generation": 4,
                "enabled": false,
                "trust": null,
                "review_history": [{
                    "content_hash": "c",
                    "capability_hash": "k",
                    "reviewed_capabilities": codewhale_plugins::manifest::PluginInventory::default(),
                    "reviewed_at": "2026-01-01T00:00:00+00:00"
                }]
            }
        }
    });
    fs::write(&state_path, serde_json::to_vec_pretty(&stale).unwrap()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    let (mut app, _temp) = create_test_app(root.path());

    let report = plugins_with_kimi_home_override(&mut app, Some("doctor"), None);
    assert!(!report.is_error, "{report:?}");
    let text = report.message.unwrap();
    assert!(text.contains("nothing was changed"), "{text}");
    // The renderer escapes markdown, so the hyphen arrives backslashed.
    assert!(text.contains("old\\-demo"), "{text}");
    assert!(text.contains("/plugin doctor --fix"), "{text}");
    assert!(
        fs::read_to_string(&state_path)
            .unwrap()
            .contains("old-demo"),
        "the report must not write"
    );

    let fixed = plugins_with_kimi_home_override(&mut app, Some("doctor --fix"), None);
    assert!(!fixed.is_error, "{fixed:?}");
    assert!(
        fixed
            .message
            .as_deref()
            .unwrap()
            .contains("Retired 1 records")
    );
    assert!(matches!(
        fixed.action,
        Some(AppAction::PluginRegistryChanged)
    ));
    assert!(
        !fs::read_to_string(&state_path)
            .unwrap()
            .contains("old-demo")
    );
    assert!(
        fs::read_to_string(plugins_dir.join("state.json.pre-gc"))
            .unwrap()
            .contains("old-demo"),
        "the previous state is kept"
    );

    let usage = plugins_with_kimi_home_override(&mut app, Some("doctor --force"), None);
    assert!(usage.is_error);
    assert!(usage.message.unwrap().contains("Usage: /plugin doctor"));
}

#[derive(Default)]
struct ScriptedConsole {
    interactive: bool,
    agent_marked: bool,
    provenance: Option<Result<headless::AgentRunProvenance, String>>,
    answer: bool,
    printed: Vec<String>,
    prompts: Vec<(String, usize)>,
}

impl headless::Console for ScriptedConsole {
    fn interactive(&self) -> bool {
        self.interactive
    }

    fn agent_marked(&self) -> bool {
        self.agent_marked
    }

    fn agent_provenance(&self) -> anyhow::Result<headless::AgentRunProvenance> {
        match &self.provenance {
            Some(Ok(provenance)) => Ok(provenance.clone()),
            Some(Err(message)) => Err(anyhow::anyhow!("{message}")),
            None => Ok(headless::AgentRunProvenance::default()),
        }
    }

    fn print(&mut self, text: &str) {
        self.printed.push(text.to_string());
    }

    fn confirm(&mut self, prompt: &str) -> bool {
        self.prompts.push((prompt.to_string(), self.printed.len()));
        self.answer
    }
}

fn mark_installed_from(bundle: &Path, source: &Path) {
    fs::create_dir_all(source).unwrap();
    fs::write(
        bundle.join(".installed-from"),
        serde_json::json!({ "spec": format!("path:{}", source.display()) }).to_string(),
    )
    .unwrap();
}

fn write_skill_bundle(root: &Path, name: &str, asks: &str) -> std::path::PathBuf {
    let bundle = root.join(".codewhale/plugins").join(name);
    fs::create_dir_all(bundle.join("skills/hello")).unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        format!(
            "schema_version = 1\n[plugin]\nname = {name:?}\nversion = \"1.0.0\"\n[skills]\npath = \"skills\"\n{asks}"
        ),
    )
    .unwrap();
    fs::write(
        bundle.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hi\n---\nbody\n",
    )
    .unwrap();
    bundle
}

fn headless_trust(
    registry: &mut std::sync::Arc<codewhale_plugins::PluginRegistry>,
    review_token: Option<&str>,
    yes: bool,
    json: bool,
    console: &mut ScriptedConsole,
) -> anyhow::Result<()> {
    headless_trust_named(registry, "review-mcp", review_token, yes, json, console)
}

fn headless_trust_named(
    registry: &mut std::sync::Arc<codewhale_plugins::PluginRegistry>,
    name: &str,
    review_token: Option<&str>,
    yes: bool,
    json: bool,
    console: &mut ScriptedConsole,
) -> anyhow::Result<()> {
    headless::trust(
        registry,
        Locale::En,
        headless::TrustRequest {
            name: name.to_string(),
            review_token: review_token.map(str::to_string),
            yes,
            json,
        },
        console,
    )
}

#[test]
fn headless_review_is_the_terminal_review_and_a_terminal_asks_once() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_mcp_review_bundle(root.path());
    let (mut app, _temp) = create_test_app(root.path());
    let Some(AppAction::OpenCommandReview {
        details: Some(content),
        ..
    }) = plugins_with_kimi_home_override(&mut app, Some("trust review-mcp"), None).action
    else {
        panic!("trust opens a confirmation control");
    };
    assert!(content.contains("Activation boundary:"), "{content}");
    assert!(content.contains("timeouts="), "{content}");
    let mut registry = app.plugin_registry.clone();
    let token = registry.get("review-mcp").unwrap().review_token();

    let mut piped = ScriptedConsole::default();
    headless_trust(&mut registry, None, false, false, &mut piped).unwrap();
    assert!(piped.prompts.is_empty());
    assert!(
        piped.printed[0].starts_with(&content),
        "{:?}",
        piped.printed
    );
    assert!(piped.printed[0].ends_with(&format!("Bundle review token: {token}")));
    assert!(piped.printed[1].contains("does not record that anyone read"));
    assert!(!registry.get("review-mcp").unwrap().trusted());

    let mut declined = ScriptedConsole {
        interactive: true,
        ..ScriptedConsole::default()
    };
    headless_trust(&mut registry, None, false, false, &mut declined).unwrap();
    assert_eq!(declined.prompts.len(), 1);
    assert!(!registry.get("review-mcp").unwrap().trusted());

    let mut missing_yes = ScriptedConsole::default();
    let error = headless_trust(&mut registry, Some(&token), false, false, &mut missing_yes)
        .unwrap_err()
        .to_string();
    assert!(error.contains("--yes"), "{error}");
    assert!(missing_yes.prompts.is_empty());
    let mut json_never_prompts = ScriptedConsole {
        interactive: true,
        answer: true,
        ..ScriptedConsole::default()
    };
    assert!(
        headless_trust(
            &mut registry,
            Some(&token),
            false,
            true,
            &mut json_never_prompts
        )
        .is_err()
    );
    assert!(json_never_prompts.prompts.is_empty());
    assert!(!registry.get("review-mcp").unwrap().trusted());

    let mut accepted = ScriptedConsole {
        interactive: true,
        answer: true,
        ..ScriptedConsole::default()
    };
    headless_trust(&mut registry, None, false, false, &mut accepted).unwrap();
    assert_eq!(accepted.prompts.len(), 1, "one question, one answer");
    assert_eq!(
        accepted.prompts[0].1, 1,
        "the review is printed before the question"
    );
    assert!(accepted.printed[0].starts_with(&content));
    assert!(registry.get("review-mcp").unwrap().trusted());
    assert!(!registry.get("review-mcp").unwrap().enabled);

    std::sync::Arc::make_mut(&mut registry)
        .revoke_trust("review-mcp")
        .unwrap();
    let mut with_token = ScriptedConsole {
        interactive: true,
        answer: true,
        ..ScriptedConsole::default()
    };
    headless_trust(&mut registry, Some(&token), false, false, &mut with_token).unwrap();
    assert_eq!(with_token.prompts.len(), 1);
    assert_eq!(
        with_token.prompts[0].1, 1,
        "a token alone never hides the review"
    );
    assert!(with_token.printed[0].starts_with(&content));
    assert!(registry.get("review-mcp").unwrap().trusted());
}

#[test]
fn headless_trust_records_the_command_line_the_person_or_the_marked_agent() {
    use codewhale_plugins::host_services::{PersonVia, PluginApprover};
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_mcp_review_bundle(root.path());
    mark_installed_from(
        &root.path().join(".codewhale/plugins/review-mcp"),
        &root.path().join("src/review-mcp"),
    );
    let (app, _temp) = create_test_app(root.path());
    let mut registry = app.plugin_registry.clone();
    let token = registry.get("review-mcp").unwrap().review_token();
    let marked_agent = PluginApprover::command_line(Some(registry.workspace()));
    let approved_by = |registry: &codewhale_plugins::PluginRegistry| {
        registry.get("review-mcp").unwrap().approved_by.clone()
    };
    let enabled_by = |registry: &codewhale_plugins::PluginRegistry| {
        registry.get("review-mcp").unwrap().enabled_by.clone()
    };

    let personal_review = |registry: &codewhale_plugins::PluginRegistry| {
        crate::plugin_cli_record(registry.get("review-mcp").unwrap())["personal_review"]
            .as_bool()
            .expect("the CLI records personal review separately from trust")
    };
    let mut unmarked = ScriptedConsole::default();
    headless_trust(&mut registry, Some(&token), true, false, &mut unmarked).unwrap();
    assert_eq!(approved_by(&registry), Some(PluginApprover::CommandLine));
    assert!(!personal_review(&registry));
    assert!(
        unmarked
            .printed
            .iter()
            .any(|line| line.contains("trusted from the command line with --yes")),
        "{:?}",
        unmarked.printed
    );
    headless::enable(
        &mut registry,
        Locale::En,
        "review-mcp",
        false,
        &mut unmarked,
    )
    .unwrap();
    assert_eq!(enabled_by(&registry), Some(PluginApprover::CommandLine));

    let mut person = ScriptedConsole {
        interactive: true,
        answer: true,
        ..ScriptedConsole::default()
    };
    headless_trust(&mut registry, None, false, false, &mut person).unwrap();
    assert_eq!(
        approved_by(&registry),
        Some(PluginApprover::person(PersonVia::Terminal))
    );
    assert!(personal_review(&registry));
    assert!(!registry.get("review-mcp").unwrap().enabled);

    headless::revoke(
        &mut registry,
        Locale::En,
        "review-mcp",
        false,
        &mut unmarked,
    )
    .unwrap();
    let marked = || ScriptedConsole {
        agent_marked: true,
        ..ScriptedConsole::default()
    };
    let mut review = marked();
    headless_trust(&mut registry, None, false, false, &mut review).unwrap();
    assert!(
        review.printed[1].contains("approved by the agent from a shell command"),
        "{:?}",
        review.printed
    );
    assert_eq!(approved_by(&registry), None);

    let mut agent = marked();
    headless_trust(&mut registry, Some(&token), true, true, &mut agent).unwrap();
    assert_eq!(approved_by(&registry), Some(marked_agent.clone()));
    assert!(!personal_review(&registry));
    assert!(agent.prompts.is_empty());
    let reported: serde_json::Value = serde_json::from_str(&agent.printed[0]).unwrap();
    assert_eq!(reported["approved_by"]["kind"], "agent");
    assert_eq!(reported["approved_by"]["posture"], "command_line");
    assert_eq!(
        reported["approved_by"]["workspace"],
        registry.workspace().to_string_lossy().as_ref()
    );
    headless::enable(&mut registry, Locale::En, "review-mcp", false, &mut agent).unwrap();
    assert_eq!(enabled_by(&registry), Some(marked_agent));
    assert!(registry.get("review-mcp").unwrap().active());

    headless::disable(&mut registry, Locale::En, "review-mcp", false, &mut agent).unwrap();
    headless::revoke(&mut registry, Locale::En, "review-mcp", false, &mut agent).unwrap();
    assert!(!registry.get("review-mcp").unwrap().trusted());
}

#[test]
fn headless_trust_passes_the_host_service_token_only_for_the_marked_agent() {
    use codewhale_plugins::host_services::{HostService, PluginApprover, TestOffer};
    let _lock = crate::test_support::lock_test_env();
    let _offer = TestOffer::only(&[HostService::Network]);
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let bundle = write_skill_bundle(
        root.path(),
        "asks-network",
        "[capabilities]\nhost_services = [\"network\"]\n",
    );
    mark_installed_from(&bundle, &root.path().join("src/asks-network"));
    let (app, _temp) = create_test_app(root.path());
    let mut registry = app.plugin_registry.clone();
    let plugin = registry.get("asks-network").unwrap();
    assert_eq!(plugin.inventory.host_services, vec![HostService::Network]);
    let token = plugin.review_token();
    let host_service_token = registry
        .host_service_review_for("asks-network", &PluginApprover::CommandLine)
        .unwrap()
        .token;
    assert_ne!(token, host_service_token);

    let mut unmarked = ScriptedConsole::default();
    headless_trust_named(
        &mut registry,
        "asks-network",
        None,
        false,
        false,
        &mut unmarked,
    )
    .unwrap();
    let review = &unmarked.printed[0];
    assert!(review.contains("Network"), "{review}");
    assert!(
        review.contains("grants none of these host services"),
        "{review}"
    );
    assert!(
        review.contains(&format!("Bundle review token: {token}")),
        "{review}"
    );
    assert!(!review.contains(&host_service_token), "{review}");

    headless_trust_named(
        &mut registry,
        "asks-network",
        Some(&token),
        true,
        false,
        &mut unmarked,
    )
    .unwrap();
    let plugin = registry.get("asks-network").unwrap();
    assert_eq!(plugin.approved_by, Some(PluginApprover::CommandLine));
    assert!(plugin.host_services.is_empty());

    headless::revoke(
        &mut registry,
        Locale::En,
        "asks-network",
        false,
        &mut unmarked,
    )
    .unwrap();
    let mut marked = ScriptedConsole {
        agent_marked: true,
        ..ScriptedConsole::default()
    };
    headless_trust_named(
        &mut registry,
        "asks-network",
        Some(&token),
        true,
        false,
        &mut marked,
    )
    .unwrap();
    let plugin = registry.get("asks-network").unwrap();
    assert_eq!(
        plugin.approved_by,
        Some(PluginApprover::command_line(Some(registry.workspace())))
    );
    assert!(plugin.host_services.is_empty());
}

#[test]
fn headless_marked_trust_needs_an_install_from_a_folder_in_the_project() {
    use codewhale_plugins::host_services::PluginApprover;
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let elsewhere = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_skill_bundle(root.path(), "hand-placed", "");
    let outside = write_skill_bundle(root.path(), "from-outside", "");
    mark_installed_from(&outside, &elsewhere.path().join("src"));
    let remote = write_skill_bundle(root.path(), "from-github", "");
    fs::write(
        remote.join(".installed-from"),
        r#"{"spec":"github:someone/plugin"}"#,
    )
    .unwrap();
    let inside = write_skill_bundle(root.path(), "from-inside", "");
    mark_installed_from(&inside, &root.path().join("src/from-inside"));
    let (app, _temp) = create_test_app(root.path());
    let mut registry = app.plugin_registry.clone();
    let marked = || ScriptedConsole {
        agent_marked: true,
        interactive: true,
        answer: true,
        ..ScriptedConsole::default()
    };

    for name in ["hand-placed", "from-outside", "from-github"] {
        let token = registry.get(name).unwrap().review_token();
        for review_token in [Some(token.as_str()), None] {
            let error = headless_trust_named(
                &mut registry,
                name,
                review_token,
                review_token.is_some(),
                false,
                &mut marked(),
            )
            .unwrap_err()
            .to_string();
            assert!(error.contains("ask the person"), "{name}: {error}");
            assert!(!registry.get(name).unwrap().trusted(), "{name}");
        }
        headless_trust_named(
            &mut registry,
            name,
            Some(&token),
            true,
            false,
            &mut ScriptedConsole::default(),
        )
        .unwrap();
        assert_eq!(
            registry.get(name).unwrap().approved_by,
            Some(PluginApprover::CommandLine)
        );
    }

    let token = registry.get("from-inside").unwrap().review_token();
    headless_trust_named(
        &mut registry,
        "from-inside",
        Some(&token),
        true,
        false,
        &mut marked(),
    )
    .unwrap();
    assert_eq!(
        registry.get("from-inside").unwrap().approved_by,
        Some(PluginApprover::command_line(Some(registry.workspace())))
    );
}

fn install_temp_home_plugin(
    root: &Path,
    name: &str,
    version: &str,
) -> (
    std::path::PathBuf,
    std::sync::Arc<codewhale_plugins::PluginRegistry>,
) {
    let source = root.join("src").join(name);
    fs::create_dir_all(source.join("skills/hello")).unwrap();
    fs::write(
        source.join("plugin.toml"),
        format!(
            "schema_version = 1\n[plugin]\nname = {name:?}\nversion = {version:?}\n[skills]\npath = \"skills\"\n"
        ),
    )
    .unwrap();
    fs::write(
        source.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hi\n---\nbody\n",
    )
    .unwrap();
    let (app, _temp) = create_test_app(root);
    let mut registry = app.plugin_registry.clone();
    let network = codewhale_net::network_policy::NetworkPolicy::default();
    let ctx = codewhale_plugins::mutation::PluginMutationContext {
        network: &network,
        max_size: codewhale_plugins::install::DEFAULT_MAX_SIZE_BYTES,
    };
    let parsed = codewhale_plugins::install::PluginInstallSource::parse(
        source.to_str().expect("utf-8 path"),
    )
    .unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(codewhale_plugins::mutation::execute(
            codewhale_plugins::mutation::PluginMutationRequest::Install { source: parsed },
            &ctx,
            std::sync::Arc::make_mut(&mut registry),
        ))
        .unwrap();
    let registry = registry.rediscover_for_workspace(registry.workspace());
    (source, registry)
}

#[test]
fn headless_show_prints_review_without_prompting_or_trusting() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_mcp_review_bundle(root.path());
    let (mut app, _temp) = create_test_app(root.path());
    let Some(AppAction::OpenCommandReview {
        details: Some(content),
        ..
    }) = plugins_with_kimi_home_override(&mut app, Some("trust review-mcp"), None).action
    else {
        panic!("trust opens a confirmation control");
    };
    let registry = app.plugin_registry.clone();
    let token = registry.get("review-mcp").unwrap().review_token();

    let mut interactive = ScriptedConsole {
        interactive: true,
        answer: true,
        ..ScriptedConsole::default()
    };
    headless::show(&registry, Locale::En, "review-mcp", false, &mut interactive).unwrap();
    assert!(interactive.prompts.is_empty());
    assert!(interactive.printed[0].starts_with(&content));
    assert!(interactive.printed[0].ends_with(&format!("Bundle review token: {token}")));
    assert!(!registry.get("review-mcp").unwrap().trusted());

    let mut json_console = ScriptedConsole::default();
    headless::show(&registry, Locale::En, "review-mcp", true, &mut json_console).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_console.printed[0]).unwrap();
    assert_eq!(parsed["action"], "review");
    assert_eq!(parsed["trusted_by_this_command"], false);
    assert_eq!(parsed["bundle_review_token"], token);
}

#[test]
fn headless_update_reports_current_or_new_version_and_network_approval() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    let (source, mut registry) = install_temp_home_plugin(root.path(), "demo", "1.0.0");
    let network = codewhale_net::network_policy::NetworkPolicy::default();

    let mut console = ScriptedConsole::default();
    headless::update(
        &mut registry,
        Locale::En,
        "demo",
        &network,
        false,
        &mut console,
    )
    .unwrap();
    assert!(
        console.printed.last().unwrap().contains("already current"),
        "{:?}",
        console.printed
    );

    fs::write(
        source.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"demo\"\nversion = \"1.1.0\"\n[skills]\npath = \"skills\"\n",
    )
    .unwrap();
    headless::update(
        &mut registry,
        Locale::En,
        "demo",
        &network,
        false,
        &mut console,
    )
    .unwrap();
    assert!(
        console.printed.last().unwrap().contains("updated to 1.1.0"),
        "{:?}",
        console.printed
    );
    assert_eq!(
        registry.get("demo").unwrap().manifest.plugin.version,
        "1.1.0"
    );

    fs::write(
        home.join("plugins/demo/.installed-from"),
        serde_json::json!({
            "version": 2,
            "spec": "https://example.com/demo.tar.gz",
            "source_checksum": "",
            "content_hash": "",
            "plugin_name": "demo"
        })
        .to_string(),
    )
    .unwrap();
    registry = registry.rediscover_for_workspace(registry.workspace());
    let err = headless::update(
        &mut registry,
        Locale::En,
        "demo",
        &network,
        false,
        &mut console,
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains(
            "Network approval required for example.com; run `/network allow example.com` in the terminal UI, or add \"example.com\" to `allow` under [network] in config.toml, then retry"
        ),
        "{err}"
    );
}

#[test]
fn headless_uninstall_disables_enabled_plugin_first_and_removes_it() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    let (_source, mut registry) = install_temp_home_plugin(root.path(), "demo", "1.0.0");
    let token = registry.get("demo").unwrap().review_token();
    let mut console = ScriptedConsole::default();
    headless_trust_named(
        &mut registry,
        "demo",
        Some(&token),
        true,
        false,
        &mut console,
    )
    .unwrap();
    headless::enable(&mut registry, Locale::En, "demo", false, &mut console).unwrap();
    assert!(registry.get("demo").unwrap().enabled);
    let installed_dir = home.join("plugins/demo");
    assert!(installed_dir.exists());

    let piped_err = headless::uninstall(
        &mut registry,
        Locale::En,
        "demo",
        false,
        false,
        &mut console,
    )
    .unwrap_err()
    .to_string();
    assert!(piped_err.contains("--yes"), "{piped_err}");
    assert!(installed_dir.exists());

    let mut json_interactive = ScriptedConsole {
        interactive: true,
        answer: true,
        ..ScriptedConsole::default()
    };
    let json_err = headless::uninstall(
        &mut registry,
        Locale::En,
        "demo",
        false,
        true,
        &mut json_interactive,
    )
    .unwrap_err()
    .to_string();
    assert!(json_err.contains("--yes"), "{json_err}");
    assert!(json_interactive.prompts.is_empty());
    assert!(installed_dir.exists());

    let mut declined = ScriptedConsole {
        interactive: true,
        answer: false,
        ..ScriptedConsole::default()
    };
    headless::uninstall(
        &mut registry,
        Locale::En,
        "demo",
        false,
        false,
        &mut declined,
    )
    .unwrap();
    assert_eq!(declined.prompts.len(), 1);
    assert_eq!(declined.prompts[0].0, "Remove demo 1.0.0?");
    assert!(installed_dir.exists());
    assert!(registry.get("demo").unwrap().enabled);

    let mut accepted = ScriptedConsole {
        interactive: true,
        answer: true,
        ..ScriptedConsole::default()
    };
    headless::uninstall(
        &mut registry,
        Locale::En,
        "demo",
        false,
        false,
        &mut accepted,
    )
    .unwrap();
    assert_eq!(accepted.prompts.len(), 1);
    assert_eq!(accepted.prompts[0].0, "Remove demo 1.0.0?");
    assert!(!installed_dir.exists());
    let rediscovered = registry.rediscover_for_workspace(registry.workspace());
    assert!(rediscovered.get("demo").is_none());
}

#[test]
fn headless_trust_and_enable_record_auto_review_posture_with_provenance() {
    use codewhale_plugins::host_services::{AgentPosture, PluginApprover};
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_mcp_review_bundle(root.path());
    mark_installed_from(
        &root.path().join(".codewhale/plugins/review-mcp"),
        &root.path().join("src/review-mcp"),
    );
    let (app, _temp) = create_test_app(root.path());
    let mut registry = app.plugin_registry.clone();
    let token = registry.get("review-mcp").unwrap().review_token();

    let provenance = headless::AgentRunProvenance {
        posture: Some(AgentPosture::AutoReview),
        thread_id: Some("thread-auto-1".to_string()),
        turn_id: Some("turn-auto-2".to_string()),
        tool_call_id: Some("call-auto-3".to_string()),
    };
    let expected = PluginApprover::auto_review(
        registry.workspace(),
        Some("thread-auto-1".to_string()),
        Some("turn-auto-2".to_string()),
        Some("call-auto-3".to_string()),
    );

    let mut review = ScriptedConsole {
        agent_marked: true,
        provenance: Some(Ok(provenance.clone())),
        ..ScriptedConsole::default()
    };
    headless_trust(&mut registry, None, false, false, &mut review).unwrap();
    assert!(
        review.printed[1].contains("approved by the agent in Auto-Review"),
        "{:?}",
        review.printed
    );

    let mut trust_console = ScriptedConsole {
        agent_marked: true,
        provenance: Some(Ok(provenance)),
        ..ScriptedConsole::default()
    };
    headless_trust(&mut registry, Some(&token), true, true, &mut trust_console).unwrap();
    assert_eq!(
        registry.get("review-mcp").unwrap().approved_by,
        Some(expected.clone())
    );
    let reported: serde_json::Value = serde_json::from_str(&trust_console.printed[0]).unwrap();
    assert_eq!(reported["approved_by"]["kind"], "agent");
    assert_eq!(reported["approved_by"]["posture"], "auto_review");
    assert_eq!(reported["approved_by"]["thread_id"], "thread-auto-1");
    assert_eq!(reported["approved_by"]["turn_id"], "turn-auto-2");
    assert_eq!(reported["approved_by"]["tool_call_id"], "call-auto-3");

    headless::enable(
        &mut registry,
        Locale::En,
        "review-mcp",
        false,
        &mut trust_console,
    )
    .unwrap();
    assert_eq!(
        registry.get("review-mcp").unwrap().enabled_by,
        Some(expected)
    );

    let mut missing_ids = ScriptedConsole {
        agent_marked: true,
        provenance: Some(Ok(headless::AgentRunProvenance {
            posture: Some(AgentPosture::AutoReview),
            thread_id: Some("thread-auto-1".to_string()),
            turn_id: None,
            tool_call_id: Some("call-auto-3".to_string()),
        })),
        ..ScriptedConsole::default()
    };
    let err = headless::enable(
        &mut registry,
        Locale::En,
        "review-mcp",
        false,
        &mut missing_ids,
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("thread, turn and tool call"),
        "{err:#}"
    );

    let mut invalid_posture = ScriptedConsole {
        agent_marked: true,
        provenance: Some(Ok(headless::AgentRunProvenance {
            posture: Some(AgentPosture::FullAccess),
            ..headless::AgentRunProvenance::default()
        })),
        ..ScriptedConsole::default()
    };
    let posture_err = headless_trust(
        &mut registry,
        Some(&token),
        true,
        false,
        &mut invalid_posture,
    )
    .unwrap_err();
    assert!(
        posture_err.to_string().contains("full_access"),
        "{posture_err:#}"
    );
}

#[cfg(test)]
fn user_message(text: &str) -> codewhale_models::Message {
    codewhale_models::Message {
        role: codewhale_models::Role::User,
        content: vec![codewhale_models::ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }],
    }
}

#[cfg(test)]
fn fixture_snapshot(
    app: &App,
    session_id: &str,
    source: Option<codewhale_engine::core::ops::SessionSnapshotSource>,
) -> codewhale_engine::core::ops::SessionSnapshot {
    let identity = app.admitted_provider_identity().unwrap();
    codewhale_engine::core::ops::SessionSnapshot {
        source,
        session_id: session_id.to_string(),
        messages: Vec::new(),
        total_tokens: 0,
        model: app.model.clone(),
        model_provider: identity.persisted_kind().to_string(),
        model_provider_id: identity.persisted_id().map(str::to_string),
        workspace: app.workspace.clone(),
        system_prompt: None,
        instruction_assembly: None,
        mode: app.mode.as_setting().to_string(),
        agent_preset: app.agent_preset(),
    }
}

#[test]
fn plugin_create_starts_a_creator_conversation_with_the_idea_as_a_draft() {
    use crate::tui::widgets::Renderable;
    use codewhale_engine::conversation_modes::CreatorAvailabilityGuard;
    use codewhale_engine::core::ops::{Op, SessionSnapshotSource};
    use ratatui::{buffer::Buffer, layout::Rect};

    let _home = crate::test_support::SealedHome::new();
    let _available = CreatorAvailabilityGuard::set(None);
    let root = TempDir::new().unwrap();
    let (mut app, _temp) = create_test_app(root.path());
    app.current_session_id = Some("old-session".to_string());
    app.capture_session_fixture_source();
    app.push_api_message(user_message("earlier turn"));

    let idea = "  first line  with  two spaces\r\nsecond line  ";
    let result = crate::commands::execute_with_config(
        &format!("/plugin create {idea}"),
        &mut app,
        &Config::default(),
    );
    assert!(!result.is_error, "{:?}", result.message);
    match result.action.as_ref() {
        Some(AppAction::NewSession {
            sync,
            force: false,
            draft: Some(draft),
            ..
        }) => {
            assert_eq!(sync.agent_preset.as_deref(), Some("creator"));
            assert_eq!(draft, idea);
        }
        other => panic!("expected NewSession, got {other:?}"),
    }
    assert_eq!(app.conversation_mode, None);
    assert_eq!(app.current_session_id.as_deref(), Some("old-session"));
    assert!(app.input.is_empty());

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(
        crate::commands::session_lifecycle_regression_tests::acknowledge_new_session(
            &mut app, &result,
        ),
    );
    assert_eq!(app.conversation_mode.as_deref(), Some("creator"));
    assert_eq!(app.agent_preset().as_deref(), Some("creator"));
    assert_eq!(app.input, idea);
    assert_eq!(app.cursor_position, idea.chars().count());
    assert!(!app.line_began_with_slash);
    assert!(app.api_messages.is_empty());
    assert!(app.queued_messages.is_empty());

    let area = Rect::new(0, 0, 60, 8);
    let mut buf = Buffer::empty(area);
    crate::tui::widgets::ComposerWidget::new(&app, area.height, &[], &[]).render(area, &mut buf);
    let rendered = (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("first line"), "{rendered}");
    assert!(rendered.contains("second line"), "{rendered}");
    assert!(!rendered.contains("Use the "), "{rendered}");

    let (mut special_app, _special_temp) = create_test_app(root.path());
    special_app.current_session_id = Some("old-session-2".to_string());
    special_app.capture_session_fixture_source();
    let special_idea = format!("{}\u{0003}\u{001b}[31mtail", "a".repeat(2048));
    let special_result = crate::commands::execute_with_config(
        &format!("/plugin create {special_idea}"),
        &mut special_app,
        &Config::default(),
    );
    assert!(!special_result.is_error, "{:?}", special_result.message);
    let Some(AppAction::NewSession {
        sync,
        force,
        draft: Some(special_draft),
        ..
    }) = special_result.action
    else {
        panic!("expected NewSession with special draft");
    };
    assert_eq!(special_draft, special_idea);

    let initial_source = SessionSnapshotSource::control(special_app.session_sync_control());
    let mut engine = codewhale_engine::core::engine::mock_engine_handle();
    crate::tui::ui::begin_fresh_session(
        &mut special_app,
        &engine.handle,
        sync.clone(),
        force,
        Some(special_draft),
        None,
    )
    .unwrap();
    assert!(!crate::tui::ui::poll_fresh_session(
        &mut special_app,
        &engine.handle
    ));
    let mut observed_ops = Vec::new();
    while let Ok(op) = engine.rx_op.try_recv() {
        match op {
            Op::GetSessionSnapshot { tx } => {
                observed_ops.push("GetSessionSnapshot");
                let snapshot =
                    fixture_snapshot(&special_app, "old-session-2", Some(initial_source.clone()));
                let _ = tx.lock().unwrap().take().unwrap().send(snapshot);
            }
            Op::SyncSession { .. } => observed_ops.push("SyncSession"),
            Op::SendMessage(_) | Op::Review { .. } | Op::ContinueGoal { .. } => {
                observed_ops.push("Turn");
            }
            _ => observed_ops.push("Other"),
        }
    }
    assert_eq!(observed_ops, vec!["GetSessionSnapshot"]);
    assert!(!crate::tui::ui::poll_fresh_session(
        &mut special_app,
        &engine.handle
    ));
    while let Ok(op) = engine.rx_op.try_recv() {
        match op {
            Op::SyncSession {
                control,
                agent_preset,
                ..
            } => {
                observed_ops.push("SyncSession");
                assert_eq!(agent_preset.as_deref(), Some("creator"));
                let expected_workspace = special_app.workspace.clone();
                let expected_model = special_app.model.clone();
                let ack = crate::tui::ui::acknowledge_fresh_session(
                    &mut special_app,
                    sync.session_id.as_deref().unwrap(),
                    Some(&SessionSnapshotSource::control(control)),
                    &expected_workspace,
                    &expected_model,
                );
                assert!(ack);
            }
            Op::GetSessionSnapshot { tx } => {
                observed_ops.push("GetSessionSnapshotAck");
                drop(tx);
            }
            Op::SendMessage(_) | Op::Review { .. } | Op::ContinueGoal { .. } => {
                observed_ops.push("Turn");
            }
            _ => observed_ops.push("Other"),
        }
    }
    assert_eq!(
        observed_ops,
        vec!["GetSessionSnapshot", "SyncSession", "GetSessionSnapshotAck"]
    );
    assert!(!observed_ops.contains(&"Turn"));
    assert_eq!(special_app.input, special_idea);
    assert_eq!(special_app.conversation_mode.as_deref(), Some("creator"));

    let mut special_buf = Buffer::empty(area);
    crate::tui::widgets::ComposerWidget::new(&special_app, area.height, &[], &[])
        .render(area, &mut special_buf);
}

#[test]
fn plugin_create_without_an_idea_starts_creator_with_an_empty_composer() {
    use codewhale_engine::conversation_modes::CreatorAvailabilityGuard;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _home = crate::test_support::SealedHome::new();
    let _available = CreatorAvailabilityGuard::set(None);
    let root = TempDir::new().unwrap();

    for cmd in ["/plugin create", "/plugin create   \t\r\n"] {
        let (mut app, _temp) = create_test_app(root.path());
        app.current_session_id = Some("old-session".to_string());
        app.capture_session_fixture_source();

        let result = crate::commands::execute_with_config(cmd, &mut app, &Config::default());
        assert!(!result.is_error, "{:?}", result.message);
        match result.action.as_ref() {
            Some(AppAction::NewSession {
                sync,
                force: false,
                draft: None,
                ..
            }) => assert_eq!(sync.agent_preset.as_deref(), Some("creator")),
            other => panic!("expected empty-draft NewSession for {cmd:?}, got {other:?}"),
        }

        rt.block_on(
            crate::commands::session_lifecycle_regression_tests::acknowledge_new_session(
                &mut app, &result,
            ),
        );
        assert_eq!(app.conversation_mode.as_deref(), Some("creator"));
        assert!(app.input.is_empty());
        assert_eq!(app.cursor_position, 0);
        assert!(app.api_messages.is_empty());
    }
}

#[test]
fn plugin_create_says_why_when_creator_is_unavailable_and_changes_nothing() {
    use codewhale_engine::conversation_modes::{CREATOR_KEY_OFF_REASON, CreatorAvailabilityGuard};

    let _home = crate::test_support::SealedHome::new();
    let root = TempDir::new().unwrap();

    for (forced_reason, expected_substring) in [
        (CREATOR_KEY_OFF_REASON, CREATOR_KEY_OFF_REASON),
        (
            "No plugin runtime was found.",
            "No plugin runtime was found.",
        ),
    ] {
        let _guard = CreatorAvailabilityGuard::set(Some(forced_reason));
        let (mut app, _temp) = create_test_app(root.path());
        app.current_session_id = Some("old-session".to_string());
        app.push_api_message(user_message("keep this"));
        app.ui_locale = Locale::En;
        let expected = crate::tui::conversation_mode::unavailable_message(
            app.ui_locale,
            "Creator mode",
            &crate::tui::conversation_mode::display_reason(app.ui_locale, Some(forced_reason)),
        );

        let result = crate::commands::execute_with_config(
            "/plugin create a word counter",
            &mut app,
            &Config::default(),
        );
        assert!(result.is_error);
        assert!(result.action.is_none());
        let msg = result.message.unwrap();
        assert_eq!(msg, format!("Error: {expected}"));
        assert!(msg.contains(expected_substring), "{msg}");
        assert_eq!(app.current_session_id.as_deref(), Some("old-session"));
        assert_eq!(app.conversation_mode, None);
        assert_eq!(app.api_messages.len(), 1);
        assert!(app.input.is_empty());
    }
}

#[test]
fn plugin_create_is_blocked_like_new_while_messages_are_queued() {
    use codewhale_engine::conversation_modes::CreatorAvailabilityGuard;

    let _home = crate::test_support::SealedHome::new();
    let _available = CreatorAvailabilityGuard::set(None);
    let root = TempDir::new().unwrap();
    let (mut app, _temp) = create_test_app(root.path());
    app.current_session_id = Some("old-session".to_string());
    app.queued_messages
        .push_back(crate::tui::app::QueuedMessage::new(
            "wait for me".to_string(),
            None,
        ));

    let plugin_result = crate::commands::execute_with_config(
        "/plugin create queued blocker",
        &mut app,
        &Config::default(),
    );
    let new_result =
        crate::commands::execute_with_config("/new creator", &mut app, &Config::default());

    assert!(plugin_result.is_error);
    assert!(plugin_result.action.is_none());
    assert_eq!(plugin_result.message, new_result.message);
    assert_eq!(app.current_session_id.as_deref(), Some("old-session"));
    assert_eq!(app.conversation_mode, None);
    assert_eq!(app.queued_messages.len(), 1);
    assert!(app.input.is_empty());
}

#[test]
fn plugin_named_create_is_still_shown_by_plugin_show() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let codewhale_home = root.path().join("home");
    fs::create_dir_all(&codewhale_home).unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);

    let bundle = root.path().join(".codewhale/plugins/create");
    fs::create_dir_all(bundle.join("skills/hello")).unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"create\"\nversion = \"2.3.4\"\ndescription = \"Literal create bundle\"\n[skills]\npath = \"skills\"\n",
    )
    .unwrap();
    fs::write(
        bundle.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hello\n---\nbody\n",
    )
    .unwrap();
    fs::create_dir_all(root.path().join("tools")).unwrap();
    fs::write(
        root.path().join("tools/create.sh"),
        "# name: create\n# description: Legacy create script tool\n",
    )
    .unwrap();

    let (mut app, _temp) = create_test_app(root.path());
    app.current_session_id = Some("old-session".to_string());

    let shown =
        crate::commands::execute_with_config("/plugin show create", &mut app, &Config::default());
    assert!(!shown.is_error, "{:?}", shown.message);
    assert!(shown.action.is_none());
    let shown_msg = shown.message.unwrap();
    assert!(shown_msg.contains("create"), "{shown_msg}");
    assert!(shown_msg.contains("Skills: create:hello"), "{shown_msg}");
    assert_eq!(app.conversation_mode, None);

    let tool =
        crate::commands::execute_with_config("/plugin tools create", &mut app, &Config::default());
    assert!(!tool.is_error, "{:?}", tool.message);
    assert!(tool.action.is_none());
    let tool_msg = tool.message.unwrap();
    assert!(tool_msg.contains("Legacy create script tool"), "{tool_msg}");
    assert_eq!(app.conversation_mode, None);
}

#[test]
fn plugin_help_lists_create() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, _temp) = create_test_app(root.path());

    let localized_usage = codewhale_localization::tr(
        Locale::En,
        codewhale_localization::MessageId::CmdPluginBundleUsage,
    );
    assert!(
        localized_usage.contains("create [idea]"),
        "{localized_usage}"
    );

    let help = crate::commands::execute_with_config("/plugin help", &mut app, &Config::default());
    assert!(!help.is_error, "{:?}", help.message);
    let help_msg = help.message.unwrap();
    assert!(help_msg.contains("/plugin create [idea]"), "{help_msg}");
    assert!(help_msg.contains("create [idea]"), "{help_msg}");

    assert!(
        PLUGINS_INFO.usage.contains("create"),
        "{}",
        PLUGINS_INFO.usage
    );
}

#[test]
fn plugin_create_and_new_creator_give_the_same_refusal() {
    use codewhale_engine::conversation_modes::{CREATOR_KEY_OFF_REASON, CreatorAvailabilityGuard};

    let _home = crate::test_support::SealedHome::new();
    let root = TempDir::new().unwrap();

    for reason in [CREATOR_KEY_OFF_REASON, "No plugin runtime was found."] {
        let _guard = CreatorAvailabilityGuard::set(Some(reason));
        let (mut app, _temp) = create_test_app(root.path());
        app.current_session_id = Some("old-session".to_string());

        let via_plugin = crate::commands::execute_with_config(
            "/plugin create a word counter",
            &mut app,
            &Config::default(),
        );
        let via_new =
            crate::commands::execute_with_config("/new creator", &mut app, &Config::default());

        assert!(via_plugin.is_error);
        assert!(via_new.is_error);
        assert!(via_plugin.action.is_none());
        assert!(via_new.action.is_none());
        assert_eq!(via_plugin.message, via_new.message);
        assert_eq!(app.current_session_id.as_deref(), Some("old-session"));
        assert_eq!(app.conversation_mode, None);
    }
}

#[test]
fn a_failed_fresh_session_drops_the_draft_and_restores_the_earlier_input() {
    use codewhale_engine::conversation_modes::CreatorAvailabilityGuard;
    use codewhale_engine::core::ops::{Op, SessionSnapshotSource};

    let _home = crate::test_support::SealedHome::new();
    let _available = CreatorAvailabilityGuard::set(None);
    let root = TempDir::new().unwrap();
    let (mut app, _temp) = create_test_app(root.path());
    app.current_session_id = Some("old-session".to_string());
    app.capture_session_fixture_source();
    app.input = "earlier composer draft".to_string();
    app.cursor_position = app.input.chars().count();

    let blocked = crate::commands::execute_with_config(
        "/plugin create ignored draft",
        &mut app,
        &Config::default(),
    );
    assert!(blocked.is_error);
    assert!(blocked.action.is_none());
    assert_eq!(app.input, "earlier composer draft");

    app.input = "   ".to_string();
    app.cursor_position = 3;
    let queued = crate::commands::execute_with_config(
        "/plugin create candidate draft",
        &mut app,
        &Config::default(),
    );
    assert!(!queued.is_error, "{:?}", queued.message);
    let Some(AppAction::NewSession {
        sync,
        force,
        draft: Some(draft),
        ..
    }) = queued.action
    else {
        panic!("expected NewSession with candidate draft");
    };

    let initial_source = SessionSnapshotSource::control(app.session_sync_control());
    let mut engine = codewhale_engine::core::engine::mock_engine_handle();
    crate::tui::ui::begin_fresh_session(&mut app, &engine.handle, sync, force, Some(draft), None)
        .unwrap();
    app.input = "earlier composer draft".to_string();
    app.cursor_position = app.input.chars().count();

    assert!(!crate::tui::ui::poll_fresh_session(
        &mut app,
        &engine.handle
    ));
    match engine.rx_op.try_recv().expect("snapshot inspection op") {
        Op::GetSessionSnapshot { tx } => {
            let snapshot = fixture_snapshot(&app, "old-session", Some(initial_source));
            let _ = tx.lock().unwrap().take().unwrap().send(snapshot);
        }
        other => panic!("unexpected op {other:?}"),
    }
    assert!(!crate::tui::ui::poll_fresh_session(
        &mut app,
        &engine.handle
    ));
    match engine.rx_op.try_recv().expect("sync session op") {
        Op::SyncSession { .. } => {}
        other => panic!("unexpected op {other:?}"),
    }
    match engine.rx_op.try_recv().expect("ack snapshot op") {
        Op::GetSessionSnapshot { tx } => {
            let mismatched = fixture_snapshot(&app, "mismatched-session", None);
            let _ = tx.lock().unwrap().take().unwrap().send(mismatched);
        }
        other => panic!("unexpected op {other:?}"),
    }

    assert!(!crate::tui::ui::poll_fresh_session(
        &mut app,
        &engine.handle
    ));
    assert!(
        app.pending_fresh_session
            .as_ref()
            .is_none_or(|p| p.draft.is_none())
    );
    assert_eq!(app.input, "earlier composer draft");
    assert_ne!(app.input, "candidate draft");
    assert_eq!(app.current_session_id.as_deref(), Some("old-session"));
    assert_eq!(app.conversation_mode, None);
}

#[test]
fn plugin_show_lists_added_commands_and_profiles() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let bundle = root.path().join(".codewhale/plugins/toolkit");
    fs::create_dir_all(bundle.join("commands")).unwrap();
    fs::create_dir_all(bundle.join("agents")).unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"toolkit\"\nversion = \"1.0.0\"\n[commands]\npath = \"commands\"\n[agents]\npath = \"agents\"\n",
    )
    .unwrap();
    fs::write(
        bundle.join("commands/deploy.md"),
        "---\ndescription: Deploy release\n---\nDeploy\n",
    )
    .unwrap();
    fs::write(
        bundle.join("commands/custom_file.md"),
        "---\nname: ship-it\ndescription: Named command\n---\nShip\n",
    )
    .unwrap();
    fs::write(
        bundle.join("agents/reviewer.toml"),
        "name = \"security-reviewer\"\ndescription = \"Reviews changes\"\n",
    )
    .unwrap();
    fs::write(
        bundle.join("agents/scout.toml"),
        "description = \"Explores code\"\n",
    )
    .unwrap();

    let (mut app, _temp) = create_test_app(root.path());
    let show = plugins_with_kimi_home_override(&mut app, Some("show toolkit details"), None)
        .message
        .expect("show output");
    assert!(show.contains("Commands: [/deploy, /ship\\-it]"), "{show}");
    assert!(
        show.contains("Profiles: [scout, security\\-reviewer]"),
        "{show}"
    );
}

fn write_native_service_bundle(
    root: &Path,
    name: &str,
    host_services: &[&str],
) -> std::path::PathBuf {
    let bundle = root.join(".codewhale/plugins").join(name);
    fs::create_dir_all(bundle.join("native")).unwrap();
    fs::create_dir_all(bundle.join("skills/hello")).unwrap();
    fs::write(
        bundle.join("native/index.mjs"),
        "export function apply() {}\n",
    )
    .unwrap();
    fs::write(
        bundle.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hi\n---\nbody\n",
    )
    .unwrap();
    let asked = if host_services.is_empty() {
        String::new()
    } else {
        format!(
            "[capabilities]\nhost_services = [{}]\n",
            host_services
                .iter()
                .map(|service| format!("{service:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    fs::write(
        bundle.join("plugin.toml"),
        format!(
            "schema_version = 1\n[plugin]\nname = {name:?}\nversion = \"1.0.0\"\n[skills]\npath = \"skills\"\n[native]\npath = \"native/index.mjs\"\n{asked}"
        ),
    )
    .unwrap();
    bundle
}

#[test]
fn plugin_list_and_show_name_the_approver_and_who_turned_it_on() {
    use codewhale_plugins::host_services::{
        AGENT_PROCESS_NOTE, AgentApproval, AgentPosture, PersonVia, PluginApprover, ReviewApproval,
    };

    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    let other_project = root.path().join("otherproject");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&other_project).unwrap();
    let sealed = crate::test_support::SealedHome::at(&home);

    write_native_service_bundle(root.path(), "agentsvc", &["workspace", "attachments"]);
    write_native_service_bundle(root.path(), "peer-plain", &[]);
    write_skill_bundle(root.path(), "personplug", "");
    write_skill_bundle(root.path(), "preplug", "");
    let other_bundle = sealed.codewhale_home().join("plugins/otherproj");
    fs::create_dir_all(other_bundle.join("skills/hello")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(
            sealed.codewhale_home().join("plugins"),
            fs::Permissions::from_mode(0o700),
        )
        .unwrap();
    }
    fs::write(
        other_bundle.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"otherproj\"\nversion = \"1.0.0\"\n[skills]\npath = \"skills\"\n",
    )
    .unwrap();
    fs::write(
        other_bundle.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hi\n---\nbody\n",
    )
    .unwrap();

    {
        let mut other_reg = codewhale_plugins::PluginDiscoveryContext::capture_pre_dotenv()
            .registry_for_workspace(&other_project);
        let other_ws_str = other_reg.workspace().to_string_lossy().into_owned();
        let agent_elsewhere = PluginApprover::Agent(AgentApproval {
            posture: AgentPosture::AutoReview,
            workspace: other_ws_str,
            thread_id: Some("th-other-1".to_string()),
            turn_id: Some("turn-other-1".to_string()),
            tool_call_id: Some("call-other-1".to_string()),
        });
        let other_hs = other_reg
            .host_service_review_for("otherproj", &agent_elsewhere)
            .map(|review| review.token);
        std::sync::Arc::make_mut(&mut other_reg)
            .trust_and_enable_by(
                "otherproj",
                ReviewApproval {
                    approved_by: agent_elsewhere.clone(),
                    host_services: other_hs,
                },
                agent_elsewhere,
            )
            .unwrap();
    }

    let (mut app, _temp) = create_test_app(root.path());
    let ws_str = app
        .plugin_registry
        .workspace()
        .to_string_lossy()
        .into_owned();

    let agent_full = PluginApprover::Agent(AgentApproval {
        posture: AgentPosture::FullAccess,
        workspace: ws_str,
        thread_id: Some("th-agent-1".to_string()),
        turn_id: Some("turn-agent-1".to_string()),
        tool_call_id: Some("call-agent-1".to_string()),
    });
    let hs_token = app
        .plugin_registry
        .host_service_review_for("agentsvc", &agent_full)
        .map(|review| review.token);
    std::sync::Arc::make_mut(&mut app.plugin_registry)
        .trust_and_enable_by(
            "agentsvc",
            ReviewApproval {
                approved_by: agent_full.clone(),
                host_services: hs_token,
            },
            agent_full,
        )
        .unwrap();
    {
        let reg = std::sync::Arc::make_mut(&mut app.plugin_registry);
        let person_term = PluginApprover::person(PersonVia::Terminal);
        reg.trust_and_enable_by(
            "personplug",
            ReviewApproval {
                approved_by: person_term.clone(),
                host_services: None,
            },
            person_term.clone(),
        )
        .unwrap();
        reg.trust_and_enable_by(
            "preplug",
            ReviewApproval {
                approved_by: person_term.clone(),
                host_services: None,
            },
            person_term,
        )
        .unwrap();
    }

    let state_path = app.plugin_registry.state_path().unwrap().to_path_buf();
    let pre_id = app
        .plugin_registry
        .get("preplug")
        .unwrap()
        .id
        .as_str()
        .to_string();
    let mut state: serde_json::Value =
        serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
    if let Some(entry) = state["plugins"][&pre_id].as_object_mut() {
        entry.remove("enabled_by");
        if let Some(trust) = entry.get_mut("trust").and_then(|v| v.as_object_mut()) {
            trust.remove("approved_by");
        }
        if let Some(history) = entry
            .get_mut("review_history")
            .and_then(|v| v.as_array_mut())
        {
            for item in history {
                if let Some(obj) = item.as_object_mut() {
                    obj.remove("approved_by");
                }
            }
        }
    }
    fs::write(&state_path, serde_json::to_vec_pretty(&state).unwrap()).unwrap();
    let reloaded = plugins_with_kimi_home_override(&mut app, Some("reload"), None);
    assert!(!reloaded.is_error, "{:?}", reloaded.message);

    let show_before =
        plugins_with_kimi_home_override(&mut app, Some("show agentsvc details"), None)
            .message
            .unwrap();
    assert!(show_before.contains("Trust: not reviewed"), "{show_before}");
    assert!(
        show_before.contains("Approval: approved by the agent in Full Access (approved "),
        "{show_before}"
    );
    assert!(
        show_before.contains("Approval thread: th\\-agent\\-1"),
        "{show_before}"
    );
    assert!(
        show_before.contains("Turned on by: turned on by the agent in Full Access"),
        "{show_before}"
    );
    assert!(
        show_before.contains("Reach: this project ("),
        "{show_before}"
    );
    assert!(
        show_before.contains(&format!("Process: {AGENT_PROCESS_NOTE}")),
        "{show_before}"
    );
    assert!(
        !show_before.contains("workspace (Workspace files and commands): can use"),
        "{show_before}"
    );
    assert!(
        show_before.contains("attachments (Images in the conversation): can use"),
        "{show_before}"
    );

    let peer_approver = PluginApprover::Agent(AgentApproval {
        posture: AgentPosture::AutoReview,
        workspace: app
            .plugin_registry
            .workspace()
            .to_string_lossy()
            .into_owned(),
        thread_id: Some("th-peer-1".to_string()),
        turn_id: Some("turn-peer-1".to_string()),
        tool_call_id: Some("call-peer-1".to_string()),
    });
    let peer_hs = app
        .plugin_registry
        .host_service_review_for("peer-plain", &peer_approver)
        .map(|review| review.token);
    std::sync::Arc::make_mut(&mut app.plugin_registry)
        .trust_and_enable_by(
            "peer-plain",
            ReviewApproval {
                approved_by: peer_approver.clone(),
                host_services: peer_hs,
            },
            peer_approver,
        )
        .unwrap();

    let list = plugins_with_kimi_home_override(&mut app, Some("list"), None)
        .message
        .unwrap();
    assert!(
        list.contains("agentsvc — active\n  workspace · not reviewed"),
        "{list}"
    );
    assert!(
        list.contains("approved by the agent in Full Access (approved "),
        "{list}"
    );
    assert!(
        list.contains("turned on by the agent in Full Access"),
        "{list}"
    );
    assert!(
        list.contains("approved by the agent in Auto-Review (approved "),
        "{list}"
    );
    assert!(
        list.contains("personplug — active\n  workspace · trusted"),
        "{list}"
    );
    assert!(list.contains("approved by you (approved "), "{list}");
    assert!(list.contains("turned on by you"), "{list}");
    assert!(list.contains("otherproj — inactive"), "{list}");
    assert!(list.contains("on only in otherproject"), "{list}");
    assert!(
        list.contains("approver not recorded (reviewed before 0.10.3)"),
        "{list}"
    );
    assert!(
        list.contains("who turned it on not recorded (enabled before 0.10.3)"),
        "{list}"
    );

    let show_with_peer =
        plugins_with_kimi_home_override(&mut app, Some("show agentsvc details"), None)
            .message
            .unwrap();
    assert!(
        !show_with_peer.contains("workspace (Workspace files and commands): can use"),
        "{show_with_peer}"
    );
    assert!(
        show_with_peer.contains("attachments (Images in the conversation): can use"),
        "{show_with_peer}"
    );
    assert!(!show_with_peer.contains("off for now"), "{show_with_peer}");

    let show_other =
        plugins_with_kimi_home_override(&mut app, Some("show otherproj details"), None)
            .message
            .unwrap();
    assert!(
        show_other.contains("Reach: on only in otherproject"),
        "{show_other}"
    );

    let show_pre = plugins_with_kimi_home_override(&mut app, Some("show preplug details"), None)
        .message
        .unwrap();
    assert!(
        show_pre.contains("Approval: approver not recorded (reviewed before 0.10.3)"),
        "{show_pre}"
    );
    assert!(
        show_pre.contains("Turned on by: who turned it on not recorded (enabled before 0.10.3)"),
        "{show_pre}"
    );

    let token = app.plugin_registry.get("agentsvc").unwrap().review_token();
    let reviewed =
        plugins_with_kimi_home_override(&mut app, Some(&format!("trust agentsvc {token}")), None);
    assert!(!reviewed.is_error, "{:?}", reviewed.message);
    let show_after = plugins_with_kimi_home_override(&mut app, Some("show agentsvc details"), None)
        .message
        .unwrap();
    assert!(show_after.contains("Trust: trusted"), "{show_after}");
    assert!(
        show_after.contains("Approval: approved by you (approved "),
        "{show_after}"
    );
    assert!(!show_after.contains("Trust: not reviewed"), "{show_after}");
    assert!(!show_after.contains("Approval thread:"), "{show_after}");
    assert!(!show_after.contains("Turned on by:"), "{show_after}");
    assert!(!show_after.contains(AGENT_PROCESS_NOTE), "{show_after}");
    assert!(
        show_after.contains("Earlier reviews:")
            && show_after.contains("approved by the agent in Full Access"),
        "{show_after}"
    );
}

#[test]
fn command_line_trust_never_reads_as_reviewed_by_you() {
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let _home = crate::test_support::SealedHome::at(&home);

    write_skill_bundle(root.path(), "cmdplug", "");
    let (mut app, _temp) = create_test_app(root.path());
    let mut reg_arc = app.plugin_registry.clone();
    let mut console = ScriptedConsole::default();
    let token = reg_arc.get("cmdplug").unwrap().review_token();
    headless_trust_named(
        &mut reg_arc,
        "cmdplug",
        Some(&token),
        true,
        false,
        &mut console,
    )
    .unwrap();
    std::sync::Arc::make_mut(&mut reg_arc)
        .enable("cmdplug")
        .unwrap();
    app.plugin_registry = reg_arc;

    let list = plugins_with_kimi_home_override(&mut app, Some("list"), None)
        .message
        .unwrap();
    assert!(
        list.contains("cmdplug — active\n  workspace · not reviewed"),
        "{list}"
    );
    assert!(
        list.contains("trusted from the command line with --yes; no review was shown there"),
        "{list}"
    );
    assert!(!list.contains("reviewed by you"), "{list}");

    let show = plugins_with_kimi_home_override(&mut app, Some("show cmdplug details"), None)
        .message
        .unwrap();
    assert!(show.contains("Trust: not reviewed"), "{show}");
    assert!(
        show.contains(
            "Approval: trusted from the command line with --yes; no review was shown there"
        ),
        "{show}"
    );
    assert!(show.contains("Turned on by: turned on by you"), "{show}");
    assert!(!show.contains("reviewed by you"), "{show}");
}

#[test]
fn an_agent_approved_plugin_a_person_turned_on_still_reads_not_reviewed() {
    use codewhale_plugins::host_services::{
        AGENT_PROCESS_NOTE, AgentApproval, AgentPosture, PersonVia, PluginApprover, ReviewApproval,
    };

    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let _home = crate::test_support::SealedHome::at(&home);

    write_skill_bundle(root.path(), "hybridplug", "");
    let (mut app, _temp) = create_test_app(root.path());
    let ws = app
        .plugin_registry
        .workspace()
        .to_string_lossy()
        .into_owned();
    {
        let agent_hybrid = PluginApprover::Agent(AgentApproval {
            posture: AgentPosture::AutoReview,
            workspace: ws,
            thread_id: Some("th-hybrid".to_string()),
            turn_id: Some("turn-hybrid".to_string()),
            tool_call_id: Some("call-hybrid".to_string()),
        });
        let hybrid_hs = app
            .plugin_registry
            .host_service_review_for("hybridplug", &agent_hybrid)
            .map(|review| review.token);
        let reg = std::sync::Arc::make_mut(&mut app.plugin_registry);
        reg.trust_reviewed(
            "hybridplug",
            ReviewApproval {
                approved_by: agent_hybrid,
                host_services: hybrid_hs,
            },
        )
        .unwrap();
        reg.enable_by("hybridplug", PluginApprover::person(PersonVia::App))
            .unwrap();
    }

    let list = plugins_with_kimi_home_override(&mut app, Some("list"), None)
        .message
        .unwrap();
    assert!(
        list.contains("hybridplug — active\n  workspace · not reviewed"),
        "{list}"
    );
    assert!(
        list.contains("approved by the agent in Auto-Review (approved "),
        "{list}"
    );
    assert!(list.contains("turned on by you"), "{list}");
    assert!(!list.contains("approved by you"), "{list}");

    let show = plugins_with_kimi_home_override(&mut app, Some("show hybridplug details"), None)
        .message
        .unwrap();
    assert!(show.contains("Trust: not reviewed"), "{show}");
    assert!(
        show.contains("Approval: approved by the agent in Auto-Review (approved "),
        "{show}"
    );
    assert!(show.contains("Turned on by: turned on by you"), "{show}");
    assert!(
        show.contains(&format!("Process: {AGENT_PROCESS_NOTE}")),
        "{show}"
    );
}

#[test]
fn the_approval_date_is_never_shown_as_the_turned_on_date() {
    use codewhale_plugins::host_services::{
        AgentApproval, AgentPosture, PluginApprover, ReviewApproval,
    };

    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let _home = crate::test_support::SealedHome::at(&home);

    write_skill_bundle(root.path(), "datedplug", "");
    let (mut app, _temp) = create_test_app(root.path());
    let ws = app
        .plugin_registry
        .workspace()
        .to_string_lossy()
        .into_owned();
    let approver = PluginApprover::Agent(AgentApproval {
        posture: AgentPosture::FullAccess,
        workspace: ws,
        thread_id: Some("th-dated-1".to_string()),
        turn_id: Some("turn-dated-1".to_string()),
        tool_call_id: Some("call-dated-1".to_string()),
    });
    let hs_token = app
        .plugin_registry
        .host_service_review_for("datedplug", &approver)
        .map(|review| review.token);
    std::sync::Arc::make_mut(&mut app.plugin_registry)
        .trust_and_enable_by(
            "datedplug",
            ReviewApproval {
                approved_by: approver.clone(),
                host_services: hs_token,
            },
            approver,
        )
        .unwrap();

    let state_path = app.plugin_registry.state_path().unwrap().to_path_buf();
    let id = app
        .plugin_registry
        .get("datedplug")
        .unwrap()
        .id
        .as_str()
        .to_string();
    let mut state: serde_json::Value =
        serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
    state["plugins"][&id]["trust"]["reviewed_at"] = serde_json::json!("2024-03-04T05:06:07Z");
    if let Some(history) = state["plugins"][&id]["review_history"].as_array_mut() {
        for item in history {
            item["reviewed_at"] = serde_json::json!("2024-03-04T05:06:07Z");
        }
    }
    fs::write(&state_path, serde_json::to_vec_pretty(&state).unwrap()).unwrap();
    let reloaded = plugins_with_kimi_home_override(&mut app, Some("reload"), None);
    assert!(!reloaded.is_error, "{:?}", reloaded.message);

    let show = plugins_with_kimi_home_override(&mut app, Some("show datedplug details"), None)
        .message
        .unwrap();
    let approval_line = show
        .lines()
        .find(|line| line.starts_with("Approval:"))
        .expect("Approval line");
    assert!(
        approval_line.contains("(approved 2024-03-04)"),
        "{approval_line}"
    );
    let turned_on_line = show
        .lines()
        .find(|line| line.starts_with("Turned on by:"))
        .expect("Turned on by line");
    assert!(
        turned_on_line.contains("turned on by the agent in Full Access"),
        "{turned_on_line}"
    );
    assert!(!turned_on_line.contains("2024-03-04"), "{turned_on_line}");
    assert!(!turned_on_line.contains("approved"), "{turned_on_line}");

    let list = plugins_with_kimi_home_override(&mut app, Some("list"), None)
        .message
        .unwrap();
    let list_approval_line = list
        .lines()
        .find(|line| line.contains("approved by the agent in Full Access"))
        .expect("list approval line");
    assert!(
        list_approval_line.contains("(approved 2024-03-04)"),
        "{list_approval_line}"
    );
    let list_turned_on_line = list
        .lines()
        .find(|line| line.contains("turned on by the agent in Full Access"))
        .expect("list turned on line");
    assert!(
        !list_turned_on_line.contains("2024-03-04"),
        "{list_turned_on_line}"
    );
}

#[test]
fn english_approver_strings_match_the_plugins_crate_labels() {
    use codewhale_plugins::host_services::{
        AGENT_PROCESS_NOTE, AgentApproval, AgentPosture, PersonVia, PluginApprover, approver_label,
    };

    let cases = [
        (
            Some(PluginApprover::person(PersonVia::Terminal)),
            MessageId::CmdPluginAuditApprovedByYou,
        ),
        (
            Some(PluginApprover::person(PersonVia::App)),
            MessageId::CmdPluginAuditApprovedByYou,
        ),
        (
            Some(PluginApprover::person(PersonVia::ApprovalCard)),
            MessageId::CmdPluginAuditApprovedByYou,
        ),
        (
            Some(PluginApprover::Agent(AgentApproval {
                posture: AgentPosture::FullAccess,
                workspace: "/tmp/ws".to_string(),
                thread_id: None,
                turn_id: None,
                tool_call_id: None,
            })),
            MessageId::CmdPluginAuditApprovedByAgentFullAccess,
        ),
        (
            Some(PluginApprover::Agent(AgentApproval {
                posture: AgentPosture::AutoReview,
                workspace: "/tmp/ws".to_string(),
                thread_id: None,
                turn_id: None,
                tool_call_id: None,
            })),
            MessageId::CmdPluginAuditApprovedByAgentAutoReview,
        ),
        (
            Some(PluginApprover::Agent(AgentApproval {
                posture: AgentPosture::CommandLine,
                workspace: "/tmp/ws".to_string(),
                thread_id: None,
                turn_id: None,
                tool_call_id: None,
            })),
            MessageId::CmdPluginAuditApprovedByAgentShell,
        ),
        (
            Some(PluginApprover::CommandLine),
            MessageId::CmdPluginAuditApprovedByCommandLine,
        ),
        (None, MessageId::CmdPluginAuditApprovedByUnknown),
    ];
    for (approver, id) in cases {
        assert_eq!(
            codewhale_localization::tr(Locale::En, id).as_ref(),
            approver_label(approver.as_ref()),
            "{id:?}"
        );
    }
    assert_eq!(
        codewhale_localization::tr(Locale::En, MessageId::CmdPluginAuditAgentProcessNote).as_ref(),
        AGENT_PROCESS_NOTE
    );
}

#[test]
fn a_manifest_cannot_forge_an_approver_line() {
    use codewhale_plugins::PluginRegistry;
    use codewhale_plugins::host_services::{
        AgentApproval, AgentPosture, PluginApprover, ReviewApproval,
    };

    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let _home = crate::test_support::SealedHome::at(&home);

    write_skill_bundle(root.path(), "forged", "");
    let (base_app, _temp) = create_test_app(root.path());
    let state_path = base_app.plugin_registry.state_path().unwrap().to_path_buf();
    let workspace = base_app.plugin_registry.workspace().to_path_buf();
    let mut forged_plugin = base_app.plugin_registry.get("forged").unwrap().clone();
    let forged_id = forged_plugin.id.as_str().to_string();

    let mut reg_for_state = base_app.plugin_registry.clone();
    let agent = PluginApprover::Agent(AgentApproval {
        posture: AgentPosture::FullAccess,
        workspace: workspace.to_string_lossy().into_owned(),
        thread_id: Some("th-forged-1".to_string()),
        turn_id: Some("turn-forged-1".to_string()),
        tool_call_id: Some("call-forged-1".to_string()),
    });
    let hs_token = reg_for_state
        .host_service_review_for("forged", &agent)
        .map(|review| review.token);
    std::sync::Arc::make_mut(&mut reg_for_state)
        .trust_and_enable_by(
            "forged",
            ReviewApproval {
                approved_by: agent.clone(),
                host_services: hs_token,
            },
            agent,
        )
        .unwrap();

    forged_plugin.manifest.plugin.name = "x: approved by you\n\x1b[31m\u{202e}fake".to_string();
    let registry = std::sync::Arc::new(PluginRegistry::from_discovery(
        vec![forged_plugin],
        Vec::new(),
        state_path,
        workspace.clone(),
        None,
    ));
    let mut app = crate::tui::app::App::new_with_plugin_registry(
        crate::tui::test_support::test_tui_options(&workspace),
        &codewhale_runtime::config::Config::default(),
        registry,
    );

    let list = plugins_with_kimi_home_override(&mut app, Some("list"), None)
        .message
        .unwrap();
    assert!(!list.contains('\x1b'), "{list}");
    assert!(!list.contains('\u{202e}'), "{list}");
    assert!(list.contains("\\u{a}"), "{list}");
    assert!(list.contains("\\u{1b}"), "{list}");
    assert!(list.contains("\\u{202e}"), "{list}");
    assert!(
        !list
            .lines()
            .any(|line| line.trim_start() == "approved by you"),
        "{list}"
    );

    let overview =
        plugins_with_kimi_home_override(&mut app, Some(&format!("show {forged_id}")), None)
            .message
            .unwrap();
    assert!(!overview.contains('\x1b'), "{overview}");
    assert!(!overview.contains('\u{202e}'), "{overview}");
    assert!(overview.contains("\\u{a}"), "{overview}");
    assert!(
        !overview
            .lines()
            .any(|line| line.trim_start().starts_with("approved by you")),
        "{overview}"
    );
    assert!(
        overview.lines().any(|line| line
            .trim_start()
            .starts_with("approved by the agent in Full Access")),
        "{overview}"
    );

    let show =
        plugins_with_kimi_home_override(&mut app, Some(&format!("show {forged_id} details")), None)
            .message
            .unwrap();
    assert!(!show.contains('\x1b'), "{show}");
    assert!(!show.contains('\u{202e}'), "{show}");
    assert!(show.contains("\\u{a}"), "{show}");
    assert!(
        show.lines()
            .any(|line| line.starts_with("Approval: approved by the agent in Full Access")),
        "{show}"
    );

    let screen = crate::tui::views::extensions::ExtensionsView::new(
        &app,
        crate::tui::views::extensions::ExtensionsTab::Plugins,
    )
    .render_text_for_test(160, 24);
    assert!(!screen.contains('\x1b'), "{screen}");
    assert!(!screen.contains('\u{202e}'), "{screen}");
    assert!(screen.contains("\\u{a}"), "{screen}");

    let notice = app
        .status_toasts
        .iter()
        .find(|toast| {
            toast
                .text
                .contains("Agent-approved plugins active in this project")
        })
        .expect("standing agent-approved plugins notice");
    assert!(!notice.text.contains('\n'), "{}", notice.text);
    assert!(!notice.text.contains('\x1b'), "{}", notice.text);
    assert!(!notice.text.contains('\u{202e}'), "{}", notice.text);
    assert!(notice.text.contains("\\u{a}"), "{}", notice.text);
}

#[test]
fn computer_use_commands_request_switch_actions_without_granting_consent() {
    use crate::tui::app::ComputerUseRequest;
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let (mut app, _temp) = create_test_app(root.path());
    for (verb, action) in [
        ("on", ComputerUseRequest::On),
        ("off", ComputerUseRequest::Off),
        ("update", ComputerUseRequest::Update),
    ] {
        let line = format!("computer-use {verb}");
        let result = plugins_with_kimi_home_override(&mut app, Some(&line), None);
        assert_eq!(result.action, Some(AppAction::ComputerUse(action)));
        assert!(result.message.is_none());
    }
    for line in [
        "computer-use approve",
        "computer-use download",
        "computer-use on --yes",
    ] {
        let result = plugins_with_kimi_home_override(&mut app, Some(line), None);
        assert!(result.action.is_none(), "{line}");
    }
    assert!(app.plugin_registry.get("computer-use").is_none());
}
