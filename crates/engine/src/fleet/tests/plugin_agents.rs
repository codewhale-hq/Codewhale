use std::fs;

use codewhale_plugins::discovery::{DiscoveryConfig, discover_with_config};
use tempfile::TempDir;

use super::*;

#[test]
fn a_plugins_markdown_agents_load_and_cannot_replace_a_built_in() {
    let tmp = TempDir::new().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let workspace = base.join("project");
    fs::create_dir_all(&workspace).unwrap();
    codewhale_plugins::registry::ensure_private_plugin_state_directory(&base.join("plugins"))
        .unwrap();
    for (path, text) in [
        (".claude-plugin/plugin.json", r#"{"name":"demo"}"#),
        (
            "agents/auditor.md",
            "---\nname: auditor\ndescription: Audits code\ntools: Read, Grep\neffort: high\nmaxTurns: 4\nmodel: opus\n---\nRead ${CLAUDE_PLUGIN_ROOT}/rules.md first.\n",
        ),
        (
            "agents/explore.md",
            "---\nname: explore\ndescription: Another explorer\n---\nLook around.\n",
        ),
        (
            "agents/observer.md",
            "---\nname: observer\ndescription: Watches\ndisallowedTools: Write, Edit, Bash\n---\nWatch.\n",
        ),
        ("agents/README.md", "# Notes for people\n"),
        ("rules.md", "Be kind.\n"),
    ] {
        let path = base.join("plugins/demo").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let discovery = DiscoveryConfig {
        workspace: workspace.clone(),
        user_plugins_dir: base.join("plugins"),
        workspace_plugins_dir: base.join("workspace-plugins"),
        builtin_plugin_dirs: Vec::new(),
        state_path: base.join("plugins/state.json"),
    };
    let mut registry = discover_with_config(&discovery);
    registry.trust("demo").unwrap();
    registry.enable("demo").unwrap();
    let registry = discover_with_config(&discovery);

    let roster = FleetRoster::load_with_personal_dir_and_plugins(
        &FleetConfigToml::default(),
        &workspace,
        None,
        None,
        true,
        Some(&registry),
        false,
    );

    assert!(
        roster.profile_load_issues().is_empty(),
        "{:?}",
        roster.profile_load_issues()
    );
    let auditor = roster.get("auditor").expect("the plugin's agent loads");
    assert_eq!(auditor.origin, ProfileOrigin::Plugin);
    assert!(auditor.plugin_authority.is_some());
    assert_eq!(auditor.profile.role.name, "explore");
    assert_eq!(auditor.profile.model, None);
    assert!(auditor.profile.reasoning_effort.is_some());
    let staged = registry.get("demo").unwrap().staged_root.clone().unwrap();
    // Shown without the Windows `\\?\` prefix, which other programs refuse.
    let shown = crate::mcp::strip_windows_verbatim_for_child(&staged);
    assert_eq!(
        auditor.profile.role.instructions.as_deref(),
        Some(format!("Read {}/rules.md first.", shown.to_string_lossy()).as_str())
    );
    assert_eq!(
        roster.get("observer").unwrap().profile.role.name,
        "explore",
        "an agent that may not write or run commands is read-only"
    );

    for (selector, id) in [
        ("auditor", "auditor"),
        ("demo:auditor", "auditor"),
        ("demo.explore", "demo.explore"),
        ("demo:explore", "demo.explore"),
    ] {
        let member = roster
            .resolve_member(selector)
            .unwrap_or_else(|error| panic!("{selector}: {error}"))
            .unwrap_or_else(|| panic!("{selector} finds nothing"));
        assert_eq!(member.id, id, "{selector}");
        assert_eq!(member.origin, ProfileOrigin::Plugin, "{selector}");
    }
    let own = roster.resolve_member("explore").unwrap();
    assert!(own.is_none_or(|member| member.origin == ProfileOrigin::BuiltIn));
}
