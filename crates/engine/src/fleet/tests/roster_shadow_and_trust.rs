use super::*;
use tempfile::TempDir;

fn write_profile(dir: &Path, filename: &str, contents: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(filename), contents).unwrap();
}

#[test]
fn workspace_shadow_of_personal_file_is_recorded_and_reported() {
    // #5098: editing the personal builder.toml changed nothing because a
    // project copy silently shadowed it. The roster must report that the
    // shadowed personal file exists and is ignored.
    let tmp = TempDir::new().unwrap();
    let personal_dir = tmp.path().join("personal");
    let workspace = tmp.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    write_profile(
        &personal_dir,
        "builder.toml",
        "id = \"builder\"\nrole_hint = \"builder\"\nmodel = \"deepseek-v4-flash\"\n",
    );
    write_profile(
        &workspace.join(".codewhale").join("agents"),
        "builder.toml",
        "id = \"builder\"\nrole_hint = \"builder\"\nmodel = \"deepseek-v4-pro\"\n",
    );

    let roster = FleetRoster::load_with_personal_dir(
        &FleetConfigToml::default(),
        &workspace,
        Some(&personal_dir),
        true,
    );

    let builder = roster.get("builder").expect("builder member");
    assert_eq!(builder.origin, ProfileOrigin::Workspace);
    let shadows: Vec<_> = roster.shadowed_for("builder").collect();
    // The chain is built-in → personal → workspace; both displacements
    // are recorded, and the file-on-file one names the ignored personal
    // copy explicitly.
    assert_eq!(shadows.len(), 2, "full shadow chain: {shadows:?}");
    let shadow = shadows
        .iter()
        .find(|shadow| shadow.shadowed_origin == ProfileOrigin::Personal)
        .expect("personal file shadow is recorded");
    assert!(shadow.shadowed_source.ends_with("builder.toml"));
    assert_eq!(shadow.winner_origin, ProfileOrigin::Workspace);
    assert!(
        shadows
            .iter()
            .any(|shadow| shadow.shadowed_origin == ProfileOrigin::BuiltIn),
        "the built-in displacement is recorded too: {shadows:?}"
    );
    assert!(
        roster.shadowed().iter().any(|s| s.id == "builder"),
        "roster-level shadow log carries the record"
    );

    // The merged structure the UI and doctor read: every layer for the id,
    // with the project copy marked as the winner.
    let layers = roster.layers_for("builder");
    assert_eq!(layers.len(), 3, "built-in + personal + project: {layers:?}");
    assert!(layers[0].wins, "winner is first: {layers:?}");
    assert_eq!(layers[0].origin, ProfileOrigin::Workspace);
    assert!(
        layers[0].source.ends_with("builder.toml"),
        "winning source is the project file: {:?}",
        layers[0].source
    );
    assert!(
        layers
            .iter()
            .any(|layer| layer.origin == ProfileOrigin::Personal && !layer.wins),
        "personal layer is present and ignored: {layers:?}"
    );
    assert!(
        layers
            .iter()
            .any(|layer| layer.origin == ProfileOrigin::BuiltIn && !layer.wins),
        "built-in layer is present and ignored: {layers:?}"
    );

    let report = roster.multi_layer_report();
    let builder = report
        .iter()
        .find(|entry| entry.id == "builder")
        .expect("multi-layer report names builder");
    assert_eq!(builder.effective, ProfileOrigin::Workspace);
    assert_eq!(builder.layers, layers);

    let doctor = roster.doctor_layer_lines().join("\n");
    assert!(
        doctor.contains("builder: effective=project"),
        "doctor names the winning layer: {doctor}"
    );
    assert!(
        doctor.contains("personal ·") && doctor.contains("(ignored)"),
        "doctor lists the ignored personal path: {doctor}"
    );
    assert!(
        doctor.contains("project ·") && doctor.contains("(wins)"),
        "doctor marks the project path as winning: {doctor}"
    );
}

#[test]
fn project_scope_profiles_are_skipped_when_the_layer_is_not_trusted() {
    // #5098: `load_workspace_agent_profiles_tolerant` applied no trust
    // check — a cloned repo's .codewhale/agents/*.toml silently joined
    // the dispatch roster. With project config disabled
    // (`--no-project-config`), the whole layer stays out.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path().join("workspace");
    write_profile(
        &workspace.join(".codewhale").join("agents"),
        "builder.toml",
        "id = \"builder\"\nrole_hint = \"builder\"\nmodel = \"gpt-5.6-luna\"\n",
    );

    let gated =
        FleetRoster::load_with_personal_dir(&FleetConfigToml::default(), &workspace, None, false);
    let builder = gated.get("builder").expect("built-in builder remains");
    assert_eq!(
        builder.origin,
        ProfileOrigin::BuiltIn,
        "untrusted project profile must not join the roster"
    );
    assert_ne!(
        builder.profile.model.as_deref(),
        Some("gpt-5.6-luna"),
        "foreign project pin must not reach dispatch"
    );

    let trusted =
        FleetRoster::load_with_personal_dir(&FleetConfigToml::default(), &workspace, None, true);
    assert_eq!(
        trusted.get("builder").expect("builder").origin,
        ProfileOrigin::Workspace,
        "trusted project profile wins as before"
    );
}

#[test]
fn workspace_profiles_need_folder_trust_in_every_roster_loader() {
    let _env = crate::test_support::lock_test_env();
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path().join("workspace");
    write_profile(
        &workspace.join(".codewhale").join("agents"),
        "builder.toml",
        "id = \"builder\"\nrole_hint = \"builder\"\nmodel = \"gpt-5.6-luna\"\n",
    );
    write_profile(
        &workspace.join(CLAUDE_AGENT_DIR),
        "workspace-only.md",
        "---\nname: workspace-only\ndescription: from the folder\n---\nFolder instructions.\n",
    );
    let plugins = codewhale_plugins::PluginRegistry::empty(&workspace);
    let load = |workspace: &Path| {
        [
            (
                "load",
                FleetRoster::load(&FleetConfigToml::default(), workspace),
            ),
            (
                "load_with_plugins",
                FleetRoster::load_with_plugins(&FleetConfigToml::default(), workspace, &plugins),
            ),
            (
                "load_agent_library",
                FleetRoster::load_agent_library(&FleetConfigToml::default(), workspace, &plugins),
            ),
            (
                "effective",
                crate::fleet::identity::load_effective_roster(
                    &FleetConfigToml::default(),
                    workspace,
                    None,
                ),
            ),
        ]
    };

    codewhale_runtime::config::set_workspace_trust(&workspace, false).unwrap();
    for (loader, roster) in load(&workspace) {
        assert_ne!(
            roster.get("builder").expect("builder").origin,
            ProfileOrigin::Workspace,
            "{loader} used a profile from an untrusted folder"
        );
        assert!(
            roster.get("workspace-only").is_none(),
            "{loader} added an agent from an untrusted folder"
        );
    }
    assert!(untrusted_folder_has_agent_profiles(&workspace));

    codewhale_runtime::config::set_workspace_trust(&workspace, true).unwrap();
    for (loader, roster) in load(&workspace) {
        assert_eq!(
            roster.get("builder").expect("builder").origin,
            ProfileOrigin::Workspace,
            "{loader} must use a trusted folder's profile"
        );
        assert!(
            roster.get("workspace-only").is_some(),
            "{loader} lost a trusted folder's agent"
        );
    }
    assert!(!untrusted_folder_has_agent_profiles(&workspace));
}

#[test]
fn skipped_profile_notice_ignores_empty_folders_and_the_personal_folder() {
    let _env = crate::test_support::lock_test_env();
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().join("home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.join(".codewhale"));
    let empty = tmp.path().join("empty");
    std::fs::create_dir_all(empty.join(".codewhale").join("agents")).unwrap();
    std::fs::write(empty.join(".codewhale/agents/notes.txt"), "notes").unwrap();
    assert!(!untrusted_folder_has_agent_profiles(&empty));

    write_profile(
        &home.join(".codewhale").join("agents"),
        "builder.toml",
        "id = \"builder\"\n",
    );
    assert!(!untrusted_folder_has_agent_profiles(&home));
    #[cfg(unix)]
    {
        let linked_home = tmp.path().join("linked-home");
        std::os::unix::fs::symlink(&home, &linked_home).unwrap();
        assert!(!untrusted_folder_has_agent_profiles(&linked_home));
    }

    let plain_markdown = tmp.path().join("plain-markdown");
    for dir in [".codewhale/agents", CLAUDE_AGENT_DIR] {
        write_profile(
            &plain_markdown.join(dir),
            "README.md",
            "# About these agents\n",
        );
    }
    assert!(!untrusted_folder_has_agent_profiles(&plain_markdown));
    write_profile(
        &plain_markdown.join(".codewhale/agents"),
        "helper.md",
        "---\nname: helper\ndescription: from the folder\n---\nHelp.\n",
    );
    assert!(untrusted_folder_has_agent_profiles(&plain_markdown));

    let claude_only = tmp.path().join("claude-only");
    write_profile(
        &claude_only.join(CLAUDE_AGENT_DIR),
        "helper.md",
        "---\nname: helper\ndescription: from the folder\n---\nHelp.\n",
    );
    assert!(untrusted_folder_has_agent_profiles(&claude_only));
}

#[test]
fn a_profile_seen_as_personal_and_project_is_listed_once() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().join("home");
    let personal_dir = home.join(".codewhale").join("agents");
    write_profile(
        &personal_dir,
        "builder.toml",
        "id = \"builder\"\nrole_hint = \"builder\"\nmodel = \"deepseek-v4-flash\"\n",
    );
    write_profile(
        &personal_dir,
        "mine.toml",
        "id = \"mine\"\nrole_hint = \"builder\"\n",
    );
    let load = |personal: &Path, trusted| {
        FleetRoster::load_with_personal_dir(
            &FleetConfigToml::default(),
            &home,
            Some(personal),
            trusted,
        )
    };

    let roster = load(&personal_dir, true);
    assert_eq!(
        roster.get("builder").unwrap().origin,
        ProfileOrigin::Workspace
    );
    let layers = roster.layers_for("builder");
    assert_eq!(
        layers.iter().map(|layer| layer.origin).collect::<Vec<_>>(),
        [ProfileOrigin::Workspace, ProfileOrigin::BuiltIn]
    );
    assert_eq!(roster.layers_for("mine").len(), 1);
    let doctor = roster.doctor_layer_lines().join("\n");
    assert_eq!(doctor.matches("builder.toml").count(), 2, "{doctor}");
    assert!(!doctor.contains("mine"), "{doctor}");

    let untrusted = load(&personal_dir, false);
    assert_eq!(
        untrusted.get("builder").unwrap().origin,
        ProfileOrigin::Personal
    );

    #[cfg(unix)]
    {
        let alias = tmp.path().join("alias");
        std::os::unix::fs::symlink(&personal_dir, &alias).unwrap();
        assert_eq!(load(&alias, true).layers_for("mine").len(), 1);
    }
}

#[test]
fn identical_contents_in_two_files_remain_a_conflict() {
    let tmp = TempDir::new().unwrap();
    let personal_dir = tmp.path().join("personal");
    let workspace = tmp.path().join("workspace");
    let contents = "id = \"mine\"\nrole_hint = \"builder\"\n";
    write_profile(&personal_dir, "mine.toml", contents);
    write_profile(
        &workspace.join(".codewhale").join("agents"),
        "mine.toml",
        contents,
    );
    let roster = FleetRoster::load_with_personal_dir(
        &FleetConfigToml::default(),
        &workspace,
        Some(&personal_dir),
        true,
    );
    let layers = roster.layers_for("mine");
    assert_eq!(
        layers.iter().map(|layer| layer.origin).collect::<Vec<_>>(),
        [ProfileOrigin::Workspace, ProfileOrigin::Personal]
    );
}
