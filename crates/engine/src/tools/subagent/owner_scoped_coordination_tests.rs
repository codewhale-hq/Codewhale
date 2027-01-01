use super::*;

fn admit(manager: &mut SubAgentManager, lexical: &Path) {
    let (canonical, file) =
        codewhale_util::workspace_dir::open_workspace_directory(lexical).unwrap();
    manager
        .admit_coordination_workspace(lexical.to_path_buf(), canonical, Arc::new(file))
        .unwrap();
}

pub(super) fn writer(id: &str, workspace: &Path, root: &str) -> AgentWorkerSpec {
    let mut spec = super::tests::make_worker_spec(id, workspace.to_path_buf());
    spec.agent_type = FleetRole::Builder;
    spec.runtime_profile = WorkerRuntimeProfile::for_role(FleetRole::Builder);
    spec.launch_manifest = Some(ChildLaunchManifest {
        activation: None,
        owner_session: "owner".into(),
        child_id: id.into(),
        profile: spec.runtime_profile.clone(),
        prompt: spec.objective.clone(),
        cwd: Some(workspace.display().to_string()),
        worktree: false,
        writable_roots: vec![root.into()],
        writable_files: Vec::new(),
        coordination_contracts: Vec::new(),
        expected_artifact: None,
        deliverables: Vec::new(),
        resume_identity: Some(id.into()),
        generation: 1,
        resume_from_agent_id: None,
        worktree_root: None,
    });
    spec
}

#[test]
fn one_actor_keeps_original_claim_bytes_and_admits_disjoint_owner_roots() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap();
    let original = root.join("original");
    let selected = root.join("selected");
    fs::create_dir_all(original.join("src")).unwrap();
    fs::create_dir_all(selected.join("src")).unwrap();
    let authority = new_exclusive_runtime_subagent_manager(original.clone(), 2).unwrap();
    let mut manager = authority.try_write().unwrap();
    admit(&mut manager, &original);
    admit(&mut manager, &selected);
    let independent = SubAgentManager::new(selected.clone(), 2)
        .with_state_path(default_state_path(&selected).unwrap());
    assert!(independent.store_authority.is_some());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let state_directory = default_state_path(&selected)
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let mode = fs::metadata(&state_directory).unwrap().permissions().mode();
        fs::set_permissions(&state_directory, fs::Permissions::from_mode(0o000)).unwrap();
        let unreadable =
            manager.preflight_worker_coordination(&writer("selected", &selected, "src"));
        fs::set_permissions(&state_directory, fs::Permissions::from_mode(mode)).unwrap();
        assert!(unreadable.is_err(), "an unlistable store must fail closed");
    }
    let refused = manager
        .preflight_worker_coordination(&writer("selected", &selected, "src"))
        .unwrap_err();
    assert!(refused.contains("another Codewhale session"), "{refused}");
    drop(independent);
    manager
        .preflight_worker_coordination(&writer("original", &original, "src"))
        .unwrap();
    manager
        .register_worker_with_coordination(writer("original", &original, "src"))
        .unwrap();
    assert_eq!(manager.coordination.schema_version, 1);
    assert!(manager.coordination.claim_scopes.is_none());
    manager
        .preflight_worker_coordination(&writer("selected", &selected, "src"))
        .unwrap();
    manager
        .register_worker_with_coordination(writer("selected", &selected, "src"))
        .unwrap();
    assert_eq!(manager.coordination.schema_version, 2);
    assert_eq!(manager.coordination.write_claims.len(), 2);
    assert_eq!(manager.max_agents, 2);
    assert_eq!(manager.state_root, original);
    manager
        .validate_write_scope("selected", &["src/output.txt".into()])
        .unwrap();
    assert!(
        manager
            .validate_write_scope("selected", &["outside.txt".into()])
            .is_err()
    );
    assert!(
        manager
            .coordination
            .write_claims
            .iter()
            .all(|claim| claim.claim.roots == ["src"])
    );
}

#[test]
fn restored_attribution_requires_matching_held_owner_readmission() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap();
    let original = root.join("original");
    let selected = root.join("selected");
    fs::create_dir_all(&original).unwrap();
    fs::create_dir_all(&selected).unwrap();
    let mut old = SubAgentManager::new(original.clone(), 2);
    admit(&mut old, &original);
    admit(&mut old, &selected);
    old.register_worker_with_coordination(writer("selected", &selected, "."))
        .unwrap();
    let encoded = serde_json::to_vec(&old.coordination).unwrap();
    let mut next = SubAgentManager::new(original.clone(), 2);
    next.coordination = serde_json::from_slice(&encoded).unwrap();
    next.coordination.validate_replay().unwrap();
    next.worker_records = old.worker_records.clone();
    next.worker_origins = old.worker_origins.clone();
    next.worker_origin_schema = old.worker_origin_schema;
    assert!(
        next.validate_write_scope("selected", &["output.txt".into()])
            .is_err()
    );
    admit(&mut next, &original);
    admit(&mut next, &selected);
    next.validate_write_scope("selected", &["output.txt".into()])
        .unwrap();
    fs::rename(&selected, root.join("retired")).unwrap();
    fs::create_dir(&selected).unwrap();
    assert!(
        next.validate_write_scope("selected", &["output.txt".into()])
            .unwrap_err()
            .contains("identity changed")
    );
    assert!(
        next.expand_write_claim("selected", vec!["new".into()], Vec::new(), Vec::new())
            .is_err()
    );
}

#[cfg(unix)]
#[test]
fn aliased_and_nested_selected_roots_cannot_evade_file_overlap() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap();
    let original = root.join("original");
    let selected = root.join("selected");
    fs::create_dir_all(&original).unwrap();
    fs::create_dir_all(selected.join("src")).unwrap();
    let alias = root.join("alias");
    std::os::unix::fs::symlink(&selected, &alias).unwrap();
    let mut manager = SubAgentManager::new(original.clone(), 3);
    admit(&mut manager, &original);
    admit(&mut manager, &selected);
    admit(&mut manager, &alias);
    admit(&mut manager, &selected.join("src"));
    manager
        .register_worker_with_coordination(writer("first", &selected, "src"))
        .unwrap();
    assert!(
        manager
            .preflight_worker_coordination(&writer("alias", &alias, "src"))
            .is_err()
    );
    assert!(
        manager
            .preflight_worker_coordination(&writer("nested", &selected.join("src"), "."))
            .is_err()
    );
    assert_eq!(manager.coordination.write_claims.len(), 1);
}
