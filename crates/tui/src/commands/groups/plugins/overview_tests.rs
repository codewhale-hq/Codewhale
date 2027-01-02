use super::*;
use crate::tui::app::{App, McpUiAction};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_plugins::PluginRegistry;
use codewhale_plugins::activation::TestPolicyGuard;
use codewhale_runtime::config::Config;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn create_app(root: &Path) -> App {
    let registry = codewhale_plugins::PluginDiscoveryContext::capture_pre_dotenv()
        .registry_for_workspace(root);
    app_with_registry(root, registry)
}

fn app_with_registry(root: &Path, registry: std::sync::Arc<PluginRegistry>) -> App {
    let mut app = App::new_with_plugin_registry(
        crate::tui::test_support::test_tui_options(root),
        &Config::default(),
        registry,
    );
    app.ui_locale = Locale::En;
    app
}

#[cfg(test)]
fn run(app: &mut App, arg: &str) -> CommandResult {
    plugins_with_kimi_home_override(app, Some(arg), None)
}

#[cfg(test)]
fn message(app: &mut App, arg: &str) -> String {
    let result = run(app, arg);
    assert!(!result.is_error, "{arg}: {:?}", result.message);
    result.message.expect("command message")
}

fn review(result: CommandResult) -> (String, String, String, String) {
    let Some(AppAction::OpenCommandReview {
        title,
        content,
        details: Some(details),
        command,
    }) = result.action
    else {
        panic!("expected a two-page review: {:?}", result.message);
    };
    (title, content, details, command)
}

fn has_hash(text: &str) -> bool {
    text.split(|ch: char| !ch.is_ascii_hexdigit())
        .any(|run| run.len() >= 64)
}

fn write_everything_bundle(root: &Path) {
    let bundle = root.join(".codewhale/plugins/everything");
    for dir in ["skills/hello", "commands", "hooks", "native", "lsp"] {
        fs::create_dir_all(bundle.join(dir)).unwrap();
    }
    fs::write(
        bundle.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hello\n---\nbody\n",
    )
    .unwrap();
    fs::write(
        bundle.join("commands/deploy.md"),
        "---\ndescription: Deploy\n---\nDeploy\n",
    )
    .unwrap();
    fs::write(
        bundle.join("native/index.mjs"),
        "export function apply() {}\n",
    )
    .unwrap();
    fs::write(bundle.join("server.js"), "// server\n").unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        r#"schema_version = 1
[plugin]
name = "everything"
version = "1.2.3"
description = "Does a bit of everything"
author = "Example Author"

[skills]
path = "skills"

[commands]
path = "commands"

[hooks]
path = "hooks"

[native]
path = "native/index.mjs"

[lsp]
path = "lsp"

[mcp_servers.local]
command = "node"
args = ["server.js", "--mode=worker", "-e", "console.log('ready')"]
enabled_tools = ["read", "search"]
disabled_tools = ["drop"]

[mcp_servers.local.env]
PLUGIN_TOKEN = "${PLUGIN_TOKEN_SOURCE}"

[mcp_servers.remote]
url = "https://example.invalid/mcp"
bearer_token_env_var = "REMOTE_TOKEN"
enabled = false

[mcp_servers.remote.env_headers]
X_Api_Key = "REMOTE_API_KEY"

[capabilities]
network_hosts = ["example.invalid"]
filesystem_roots = ["workspace"]
lifecycle_mutation = true
host_services = ["workspace"]
"#,
    )
    .unwrap();
}

#[test]
fn page_one_states_every_access_fact_and_page_two_keeps_the_hashes() {
    let _lock = crate::test_support::lock_test_env();
    let _policy = TestPolicyGuard::extension_host(false);
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_everything_bundle(root.path());
    let mut app = create_app(root.path());

    let (title, content, details, command) = review(run(&mut app, "trust everything"));
    assert_eq!(title, "everything");
    for fact in [
        "everything · Version 1.2.3",
        "Does a bit of everything",
        "By Example Author",
        "Skills: everything:hello",
        "Commands: /deploy",
        "Connectors: local, remote",
        "Starts a program on this computer with your user permissions: node server.js --mode=worker -e \"console.log('ready')\"",
        "Reads these environment variables: PLUGIN_TOKEN_SOURCE",
        "Connects to https://example.invalid/mcp (off by default)",
        "Sends these environment variables to example.invalid: REMOTE_API_KEY, REMOTE_TOKEN",
        "Only these tools: read, search",
        "Not these tools: drop",
        "Asks to use these folders: workspace (not used by this version of Codewhale)",
        "Runs commands automatically (hooks: 1)",
        "Asks to run its own code with your user permissions (not used while the plugin host is off)",
        "Asks to change your plugins (not used by this version of Codewhale)",
        "workspace (Workspace files and commands): asked for, but not allowed",
        "Using its tools still follows your approval setting.",
        "This version of Codewhale doesn't use: language servers",
    ] {
        assert!(content.contains(fact), "missing {fact:?} in:\n{content}");
    }
    let at = |needle: &str| content.find(needle).unwrap_or(usize::MAX);
    assert!(
        at("What it can access") < at("Does a bit of everything")
            && at("Runs commands automatically") < at("Starts a program"),
        "{content}"
    );
    assert!(!has_hash(&content), "{content}");
    assert!(
        !content.contains(&*root.path().to_string_lossy()),
        "{content}"
    );
    assert!(!content.contains("cmd_plugin"), "{content}");
    assert!(!content.contains("component-inactive"), "{content}");
    assert!(!content.contains("Problems found"), "{content}");
    assert!(
        !content.contains("Runs its own code with your user permissions"),
        "{content}"
    );
    assert!(details.contains("[component-inactive]"), "{details}");

    let plugin = app.plugin_registry.get("everything").unwrap();
    assert!(details.contains(&plugin.content_hash), "{details}");
    assert!(details.contains(&plugin.capability_hash), "{details}");
    assert!(details.contains("Activation boundary:"), "{details}");
    assert_eq!(
        command,
        format!("/plugin trust everything {}", plugin.review_token())
    );
    assert!(!plugin.trusted());

    let shown = message(&mut app, "show everything");
    assert!(shown.contains("What it can access"), "{shown}");
    assert!(shown.contains("/plugin show everything details"), "{shown}");
    assert!(!has_hash(&shown), "{shown}");
    let full = message(&mut app, "show everything details");
    assert!(has_hash(&full), "{full}");
    assert!(full.contains("Activation boundary:"), "{full}");
}

#[test]
fn a_native_plugin_says_its_code_runs_while_the_host_is_on() {
    let _lock = crate::test_support::lock_test_env();
    let _policy = TestPolicyGuard::extension_host(true);
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_everything_bundle(root.path());
    let mut app = create_app(root.path());
    let (_, content, _, _) = review(run(&mut app, "trust everything"));
    assert!(
        content.contains("Runs its own code with your user permissions"),
        "{content}"
    );
    assert!(!content.contains("plugin host is off"), "{content}");
}

#[test]
fn a_host_used_by_anything_that_is_on_is_never_shown_only_as_off() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let bundle = root.path().join(".codewhale/plugins/hosts");
    fs::create_dir_all(&bundle).unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        r#"schema_version = 1
[plugin]
name = "hosts"
version = "1.0.0"

[providers.example-gateway]
base_url = "https://api.example.com/v1"

[providers.example-gateway.oauth]
issuer = "https://login.example.com"
authorization_endpoint = "https://login.example.com/authorize"
token_endpoint = "https://login.example.com/token"
client_id = "example"

[mcp_servers.beside_provider]
url = "https://api.example.com/mcp"
enabled = false

[mcp_servers.shared_off]
url = "https://shared.example.com/off"
enabled = false

[mcp_servers.shared_on]
url = "https://shared.example.com/on"

[mcp_servers.unused]
url = "https://unused.example.com/mcp"
enabled = false

[capabilities]
network_hosts = ["api.example.com", "shared.example.com", "unused.example.com"]
"#,
    )
    .unwrap();
    let mut app = create_app(root.path());
    let (_, content, _, _) = review(run(&mut app, "trust hosts"));
    let connections = content
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("Connects to "))
        .collect::<Vec<_>>();
    assert_eq!(
        connections,
        [
            "Connects to https://api.example.com/mcp (off by default)",
            "Connects to https://shared.example.com/off (off by default)",
            "Connects to https://shared.example.com/on",
            "Connects to https://unused.example.com/mcp (off by default)",
            "Connects to api.example.com, login.example.com",
        ],
        "{content}"
    );
}

#[test]
fn page_one_counts_problems_and_page_two_lists_them() {
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let _home = crate::test_support::SealedHome::at(&home);
    write_everything_bundle(root.path());
    let base = create_app(root.path());
    let state_path = base.plugin_registry.state_path().unwrap().to_path_buf();
    let workspace = base.plugin_registry.workspace().to_path_buf();
    let mut plugin = base.plugin_registry.get("everything").unwrap().clone();
    let entry = plugin.canonical_root.join("native/missing.mjs");
    plugin
        .diagnostics
        .push(codewhale_plugins::types::PluginDiagnostic::error(
            "native-entry-invalid",
            format!("native entry {}: not found", entry.display()),
            Some(entry),
        ));
    let registry = std::sync::Arc::new(PluginRegistry::from_discovery(
        vec![plugin],
        Vec::new(),
        state_path,
        workspace.clone(),
        None,
    ));
    let mut app = app_with_registry(&workspace, registry);
    let (_, content, details, _) = review(run(&mut app, "trust everything"));
    let shown = message(&mut app, "show everything");
    for page in [&content, &shown] {
        assert!(page.contains("Problems found: 1."), "{page}");
        assert!(!page.contains("missing.mjs"), "{page}");
        assert!(!page.contains("native-entry-invalid"), "{page}");
    }
    assert!(details.contains("[native-entry-invalid]"), "{details}");
    assert!(details.contains("missing.mjs"), "{details}");
}

#[test]
fn a_failed_host_is_a_problem_on_page_one_and_its_error_stays_on_page_two() {
    use codewhale_engine::extension_host::OwnerReport;
    use codewhale_engine::extension_host::registry::OwnerState;

    let _lock = crate::test_support::lock_test_env();
    let _policy = TestPolicyGuard::extension_host(false);
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_everything_bundle(root.path());
    let mut app = create_app(root.path());
    let error = "Error: Cannot find module '/Users/example/plugin/missing.mjs'";
    let log = "failed to activate: /Users/example/plugin/log.mjs";
    for locale in Locale::shipped_complete() {
        app.ui_locale = *locale;
        let mut bundle = app.command_contexts_with_config(None);
        let mut parts = bundle
            .contexts(CommandCapabilities::PRESENTATION.union(CommandCapabilities::PLUGIN))
            .into_parts();
        let presentation = parts.presentation.as_deref_mut().unwrap();
        let plugin = parts.plugin.as_deref().unwrap();
        let detail = plugin.detail("everything").unwrap();
        let about = plugin.about("everything");
        let problem = tr(*locale, MessageId::CmdPluginPageProblems).replace("{count}", "1");
        for (state, is_problem) in [
            (Some(OwnerState::Failed(error.into())), true),
            (Some(OwnerState::Faulted(error.into())), true),
            (Some(OwnerState::Active), false),
            (None, false),
        ] {
            let report = OwnerReport {
                cohort: None,
                state,
                tools: vec!["live_tool".into()],
                diagnostics: vec![log.into()],
            };
            for context in [ReviewTextContext::Plain, ReviewTextContext::Prose] {
                let page = overview::render_bundle_overview(
                    presentation,
                    &detail,
                    about.as_ref(),
                    Some(&report),
                    false,
                    context,
                );
                assert_eq!(
                    page.contains(&problem),
                    is_problem,
                    "{}: {page}",
                    locale.tag()
                );
                assert!(!page.contains("/Users/example"), "{}: {page}", locale.tag());
                assert!(!page.contains("{reason}"), "{}: {page}", locale.tag());
                assert!(
                    page.contains(&escape_review_text("live_tool", context)),
                    "{}: {page}",
                    locale.tag()
                );
                if is_problem {
                    let failed = tr(*locale, MessageId::SubagentsStatusFailed);
                    assert!(page.contains(failed.as_ref()), "{}: {page}", locale.tag());
                }
            }
            let mut details = String::new();
            append_host_owner_report(
                presentation,
                &mut details,
                &report,
                ReviewTextContext::Plain,
                true,
            );
            assert_eq!(details.contains(error), is_problem, "{details}");
            assert!(details.contains(log), "{details}");
        }
    }
}

#[test]
fn refused_settings_are_a_problem_on_page_one_and_explained_on_page_two() {
    use codewhale_engine::extension_host::{
        ExtensionHostManager, ExtensionHostOptions, TestManagerGuard,
    };

    let _lock = crate::test_support::lock_test_env();
    let _policy = TestPolicyGuard::extension_host(true);
    let manager = std::sync::Arc::new(ExtensionHostManager::new(ExtensionHostOptions::default()));
    let _manager = TestManagerGuard::install(std::sync::Arc::clone(&manager));
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let bundle = root.path().join(".codewhale/plugins/quiet");
    fs::create_dir_all(bundle.join("skills/hello")).unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"quiet\"\nversion = \"1.0.0\"\n[skills]\npath = \"skills\"\n",
    )
    .unwrap();
    fs::write(
        bundle.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hello\n---\nbody\n",
    )
    .unwrap();
    let mut app = create_app(root.path());
    for (value, refused) in [("Hi".to_string(), false), ("x".repeat(20_000), true)] {
        let config = toml::Table::from_iter([("greeting".to_string(), toml::Value::String(value))]);
        let settings = codewhale_config::extension_host::PluginSettings {
            config: Some(config),
        };
        manager.set_plugin_settings(&[("quiet".to_string(), settings)].into(), None);
        let (page, page_details) =
            crate::commands::contract::plugin_review_pages(&mut app, "quiet").unwrap();
        let shown = message(&mut app, "show quiet");
        for page in [&page, &shown] {
            assert_eq!(page.contains("Problems found: 1."), refused, "{page}");
            assert!(!page.contains("byte limit"), "{page}");
            assert!(!page.contains("config.toml"), "{page}");
        }
        let shown_details = message(&mut app, "show quiet details");
        assert_eq!(
            page_details.contains("byte limit"),
            refused,
            "{page_details}"
        );
        assert_eq!(
            page_details.contains("greeting"),
            !refused,
            "{page_details}"
        );
        assert_eq!(
            shown_details.contains("is refused"),
            refused,
            "{shown_details}"
        );
    }
}

#[test]
fn a_skill_only_plugin_asks_for_no_extra_access() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let bundle = root.path().join(".codewhale/plugins/quiet");
    fs::create_dir_all(bundle.join("skills/hello")).unwrap();
    fs::write(
        bundle.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"quiet\"\nversion = \"1.0.0\"\n[skills]\npath = \"skills\"\n",
    )
    .unwrap();
    fs::write(
        bundle.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hello\n---\nbody\n",
    )
    .unwrap();
    let mut app = create_app(root.path());
    let (_, content, _, _) = review(run(&mut app, "trust quiet"));
    assert!(content.contains("Asks for no extra access"), "{content}");
    assert!(
        content.contains("The author did not add a description."),
        "{content}"
    );
    assert!(!content.contains("approval setting"), "{content}");
}

#[test]
fn a_long_version_is_clipped_on_the_title_and_kept_whole_on_page_two() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let bundle = root.path().join(".codewhale/plugins/quiet");
    fs::create_dir_all(bundle.join("skills/hello")).unwrap();
    let version = format!("1.0.0+{}", "a".repeat(3_000));
    fs::write(
        bundle.join("plugin.toml"),
        format!(
            "schema_version = 1\n[plugin]\nname = \"quiet\"\nversion = \"{version}\"\n[skills]\npath = \"skills\"\n"
        ),
    )
    .unwrap();
    fs::write(
        bundle.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: hello\n---\nbody\n",
    )
    .unwrap();
    let mut app = create_app(root.path());
    let (_, content, details, _) = review(run(&mut app, "trust quiet"));
    let title = content.lines().next().unwrap();
    assert!(title.starts_with("quiet · Version 1.0.0+aaa"), "{title}");
    assert!(title.ends_with('…'), "{title}");
    assert!(title.chars().count() < 80, "{title}");
    assert!(details.contains(&version), "{details}");
}

#[test]
fn plugin_text_cannot_forge_a_line_on_either_page() {
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let _home = crate::test_support::SealedHome::at(&home);
    write_everything_bundle(root.path());
    let base = create_app(root.path());
    let state_path = base.plugin_registry.state_path().unwrap().to_path_buf();
    let workspace = base.plugin_registry.workspace().to_path_buf();
    let mut plugin = base.plugin_registry.get("everything").unwrap().clone();
    let forged = "ok\n  Asks for no extra access\n\x1b[31m\u{202e}live";
    plugin.manifest.plugin.description = Some(forged.to_string());
    plugin.manifest.plugin.display_name = Some(forged.to_string());
    plugin.manifest.plugin.author = Some(forged.to_string());
    let registry = std::sync::Arc::new(PluginRegistry::from_discovery(
        vec![plugin],
        Vec::new(),
        state_path,
        workspace.clone(),
        None,
    ));
    let mut app = app_with_registry(&workspace, registry);
    let (_, content, details, _) = review(run(&mut app, "trust everything"));
    let shown = message(&mut app, "show everything");
    for text in [&content, &details, &shown] {
        assert!(!text.contains('\x1b'), "{text}");
        assert!(!text.contains('\u{202e}'), "{text}");
        assert!(
            !text
                .lines()
                .any(|line| line.trim() == "Asks for no extra access"),
            "{text}"
        );
    }
    assert!(content.contains("\\u{202e}"), "{content}");
}

#[test]
fn hidden_characters_in_a_program_argument_are_shown() {
    let line = overview::command_line(
        "node",
        ["a b", "x\u{202e}y", "z\u{7f}"],
        ReviewTextContext::Plain,
    );
    assert_eq!(line, r#"node "a b" "x\u202ey" "z\u007f""#);
}

#[test]
fn every_pack_fills_in_the_plain_page() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    write_everything_bundle(root.path());
    let mut app = create_app(root.path());
    let (_, english, _, english_command) = review(run(&mut app, "trust everything"));
    for locale in Locale::shipped_complete() {
        app.ui_locale = *locale;
        let (_, content, _, command) = review(run(&mut app, "trust everything"));
        assert_eq!(command, english_command);
        assert_eq!(
            content.lines().count(),
            english.lines().count(),
            "{}: {content}",
            locale.tag()
        );
        for id in [
            MessageId::CmdPluginPageWhatItDoes,
            MessageId::CmdPluginPageWhatItAdds,
            MessageId::CmdPluginPageWhatItCanAccess,
            MessageId::CmdPluginPageStatusHeading,
        ] {
            assert!(
                content.contains(tr(*locale, id).as_ref()),
                "{}: {content}",
                locale.tag()
            );
        }
        for fact in [
            "node server.js --mode=worker",
            "PLUGIN_TOKEN_SOURCE",
            "https://example.invalid/mcp",
            "REMOTE_API_KEY, REMOTE_TOKEN",
        ] {
            assert!(content.contains(fact), "{}: {content}", locale.tag());
        }
        assert!(!content.contains('{'), "{}: {content}", locale.tag());
    }
}

#[test]
fn agent_teams_never_claims_an_old_review_and_asks_before_it_is_turned_back_on() {
    let _lock = crate::test_support::lock_test_env();
    let _policy = TestPolicyGuard::extension_host(true);
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    let mut app = create_app(root.path());

    for arg in ["list", "show agent-teams", "show agent-teams details"] {
        let text = message(&mut app, arg);
        assert!(text.contains("comes with Codewhale"), "{arg}: {text}");
        assert!(text.contains("on by default"), "{arg}: {text}");
        assert!(!text.contains("0.10.3"), "{arg}: {text}");
        assert!(!text.contains("not recorded"), "{arg}: {text}");
    }

    message(&mut app, "disable agent-teams");
    assert!(!app.plugin_registry.get("agent-teams").unwrap().enabled);
    let (_, _, _, command) = review(run(&mut app, "enable agent-teams"));
    assert!(!app.plugin_registry.get("agent-teams").unwrap().enabled);
    message(&mut app, command.strip_prefix("/plugin ").unwrap());
    message(&mut app, "enable agent-teams");
    assert!(app.plugin_registry.is_active("agent-teams"));
    let reviewed = message(&mut app, "show agent-teams details");
    assert!(reviewed.contains("approved by you"), "{reviewed}");

    let plugin = app.plugin_registry.get("agent-teams").unwrap();
    let id = plugin.id.as_str().to_string();
    let state_path = app.plugin_registry.state_path().unwrap().to_path_buf();
    let mut state: serde_json::Value =
        serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
    let entry = state["plugins"][&id].as_object_mut().unwrap();
    entry.remove("enabled_by");
    entry["trust"]
        .as_object_mut()
        .unwrap()
        .remove("approved_by");
    if let Some(history) = entry
        .get_mut("review_history")
        .and_then(|value| value.as_array_mut())
    {
        for item in history {
            if let Some(item) = item.as_object_mut() {
                item.remove("approved_by");
            }
        }
    }
    fs::write(&state_path, serde_json::to_vec_pretty(&state).unwrap()).unwrap();
    message(&mut app, "reload");
    let older = message(&mut app, "show agent-teams details");
    assert!(
        older.contains("approver not recorded (reviewed before 0.10.3)"),
        "{older}"
    );
}

#[test]
fn a_recommended_connector_is_shown_before_it_is_added() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let mut app = create_app(root.path());
    let config_path = app.mcp_config_path.clone();
    let config = Config::default();
    let fresh = MessageId::CmdPluginPageConnectorFreshBrowser;
    let signed_in = MessageId::CmdPluginPageConnectorBrowser;
    for (id, title, access, other) in [
        ("playwright", "Playwright Browser", fresh, signed_in),
        ("chrome-devtools", "Chrome DevTools", signed_in, fresh),
    ] {
        let shown = crate::commands::execute_with_config(
            &format!("/mcp recommendations {id}"),
            &mut app,
            &config,
        );
        assert!(!shown.is_error, "{:?}", shown.message);
        let (name, content, details, command) = review(shown);
        assert_eq!(name, title);
        assert_eq!(command, format!("/mcp add recommended {id}"));
        assert!(details.contains("package:"), "{details}");

        let added = crate::commands::execute_with_config(&command, &mut app, &config);
        let Some(AppAction::Mcp(McpUiAction::AddStdio {
            name,
            command: program,
            args,
        })) = added.action
        else {
            panic!("the confirmed command adds the connector");
        };
        assert_eq!(name, id);
        let line = format!("{program} {}", args.join(" "));
        assert!(content.contains(&line), "{line}\n{content}");
        for id in [
            MessageId::CmdPluginPageFirstRunDownload,
            access,
            MessageId::CmdPluginPageToolApproval,
        ] {
            assert!(
                content.contains(tr(Locale::En, id).as_ref()),
                "{id:?}\n{content}"
            );
        }
        assert!(
            !content.contains(tr(Locale::En, other).as_ref()),
            "{content}"
        );
    }
    let list = crate::commands::execute_with_config("/mcp recommendations", &mut app, &config);
    assert_eq!(
        list.action,
        Some(AppAction::Mcp(McpUiAction::RefreshCatalog)),
        "looking may only read a newer list"
    );
    assert!(
        list.message
            .is_some_and(|text| text.contains("/mcp add recommended playwright"))
    );

    let held = codewhale_engine::mcp::connector_catalog::held();
    let limited = held
        .catalog
        .connections
        .iter()
        .max_by_key(|connection| connection.enabled_tools.len())
        .expect("a bundled service");
    let shown = crate::commands::execute_with_config(
        &format!("/mcp recommendations {}", limited.id),
        &mut app,
        &config,
    );
    let Some(AppAction::OpenCommandReview {
        title,
        content,
        details: None,
        command,
    }) = shown.action
    else {
        panic!("a service opens for review: {:?}", shown.message);
    };
    assert_eq!(title, limited.name);
    let parts = [&limited.summary, &limited.url];
    for part in parts.into_iter().chain(limited.enabled_tools.first()) {
        assert!(content.contains(part), "{part}\n{content}");
    }
    let added = crate::commands::execute_with_config(&command, &mut app, &config);
    assert_eq!(
        added.action,
        Some(AppAction::Mcp(McpUiAction::AddCatalog {
            connection: Box::new(limited.clone())
        }))
    );
    let moved = crate::commands::execute_with_config(
        &format!(
            "/mcp add recommended {} https://mcp.old.example/mcp",
            limited.id
        ),
        &mut app,
        &config,
    );
    assert!(
        matches!(moved.action, Some(AppAction::OpenCommandReview { command: again, .. }) if again == command),
        "an address other than the reviewed one is shown again, not added"
    );
    assert!(
        !config_path.exists(),
        "looking at a suggestion adds nothing"
    );
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
#[test]
fn a_claude_plugin_lists_its_hooks_and_names_what_is_left_out() {
    let _lock = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let bundle = root.path().join(".codewhale/plugins/guard");
    for (path, text) in [
        (".claude-plugin/plugin.json", r#"{"name":"guard"}"#),
        (
            "hooks/hooks.json",
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"sh \"${CLAUDE_PLUGIN_ROOT}/check.sh\" | tee -a log"}]}]}}"#,
        ),
        (
            ".mcp.json",
            r#"{"mcpServers":{
                "local":{"command":"serve","env":{"MODE":"fast","PORT":"${GUARD_PORT:-80}","KEY":"${GUARD_KEY}"}},
                "web":{"type":"http","url":"https://example.com/mcp","headers":{"X-Client":"guard"}}
            }}"#,
        ),
        ("check.sh", "exit 0\n"),
        ("themes/night.json", "{}"),
    ] {
        let path = bundle.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let mut app = create_app(root.path());

    let (_, content, details, _) = review(run(&mut app, "trust guard"));
    let hook = "PreToolUse (Bash): sh \"${CLAUDE_PLUGIN_ROOT}/check.sh\" | tee -a log";
    for fact in [
        "Runs commands automatically (hooks: 1)",
        hook,
        "Reads these environment variables: GUARD_KEY, GUARD_PORT",
        "This version of Codewhale doesn't use: themes",
    ] {
        assert!(content.contains(fact), "missing {fact:?} in:\n{content}");
    }
    for fact in [
        hook,
        "KEY <- GUARD_KEY",
        "MODE = fast",
        "PORT = ${GUARD_PORT:-80}",
        "headers=[X-Client = guard]",
        "Not used: themes. Claude themes do not apply to Codewhale.",
        "hooks: They run in the OS sandbox without network access",
        "connectors (`local`): They run in the OS sandbox",
    ] {
        assert!(details.contains(fact), "missing {fact:?} in:\n{details}");
    }
    assert!(!details.contains("MODE <- "), "{details}");
}
