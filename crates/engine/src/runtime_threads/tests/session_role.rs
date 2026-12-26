use super::*;

#[tokio::test]
async fn thread_role_is_snapshotted_and_unknown_ids_refuse_creation() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let manager = test_manager(dir.path().to_path_buf())?;

    let thread = manager
        .create_thread(CreateThreadRequest {
            role_text: Some("# Reviewer\nRead diffs only.".to_string()),
            ..CreateThreadRequest::default()
        })
        .await?;
    let role = thread.session_role.expect("role snapshot");
    assert_eq!(role.id, "session-role");
    assert!(role.text.contains("Read diffs only."));
    assert_eq!(role.display_name.as_deref(), Some("Reviewer"));
    assert_eq!(
        role.sha256,
        codewhale_runtime::hashing::sha256_hex(role.text.as_bytes())
    );

    let refusal = manager
        .create_thread(CreateThreadRequest {
            role: Some("definitely-missing".to_string()),
            ..CreateThreadRequest::default()
        })
        .await
        .expect_err("an unknown role must refuse creation");
    assert!(refusal.to_string().contains("unknown role"), "{refusal}");

    Ok(())
}

#[tokio::test]
async fn thread_role_change_is_refused_after_the_first_turn() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let manager = test_manager(dir.path().to_path_buf())?;

    let mut thread = manager
        .create_thread(CreateThreadRequest {
            role_text: Some("First role".to_string()),
            ..CreateThreadRequest::default()
        })
        .await?;
    thread.latest_turn_id = Some("turn_in_progress".to_string());
    manager.store.save_thread(&thread)?;

    let refusal = manager
        .update_thread_with_shell_policy(
            &thread.id,
            UpdateThreadRequest {
                role_text: Some("Second role".to_string()),
                ..UpdateThreadRequest::default()
            },
            None,
            None,
        )
        .await
        .expect_err("a started thread must refuse a role change");
    assert!(
        refusal.to_string().contains("session role is fixed"),
        "{refusal}"
    );

    let stored = manager.get_thread(&thread.id).await?;
    let retained = stored.session_role.expect("the original role is retained");
    assert_eq!(retained.id, "session-role");
    assert_eq!(retained.text, "First role");
    Ok(())
}

#[tokio::test]
async fn oversized_role_update_is_refused_and_leaves_the_role_intact() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let manager = test_manager(dir.path().to_path_buf())?;

    let thread = manager
        .create_thread(CreateThreadRequest {
            role_text: Some("Keep me".to_string()),
            ..CreateThreadRequest::default()
        })
        .await?;

    let refusal = manager
        .update_thread_with_shell_policy(
            &thread.id,
            UpdateThreadRequest {
                role_text: Some("x".repeat(crate::session_roles::MAX_ROLE_BYTES + 1)),
                ..UpdateThreadRequest::default()
            },
            None,
            None,
        )
        .await
        .expect_err("an oversized role must be refused");
    assert!(refusal.to_string().contains("4096-byte limit"), "{refusal}");

    let stored = manager.get_thread(&thread.id).await?;
    assert_eq!(
        stored.session_role.map(|role| role.text),
        Some("Keep me".to_string()),
        "a refused update leaves the previous role intact"
    );
    Ok(())
}

#[tokio::test]
async fn thread_role_resolves_in_the_requested_workspace_and_a_blank_one_clears_it() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let manager = test_manager(dir.path().to_path_buf())?;
    let next = tempfile::tempdir()?;
    let roles = next.path().join(".codewhale/roles");
    std::fs::create_dir_all(&roles)?;
    std::fs::write(roles.join("reviewer.md"), "Read diffs only.")?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let update = |role: &str, workspace| {
        manager.update_thread_with_shell_policy(
            &thread.id,
            UpdateThreadRequest {
                role: Some(role.to_string()),
                workspace,
                ..UpdateThreadRequest::default()
            },
            None,
            None,
        )
    };

    let refusal = update("reviewer", None)
        .await
        .expect_err("the current workspace has no such role");
    assert!(refusal.to_string().contains("unknown role"), "{refusal}");
    let updated = update("reviewer", Some(next.path().to_path_buf())).await?;
    let role = updated.session_role.expect("role from the new workspace");
    assert_eq!(
        (role.id.as_str(), role.text.as_str()),
        ("reviewer", "Read diffs only.")
    );
    assert_eq!(update(" ", None).await?.session_role, None);
    Ok(())
}

#[tokio::test]
async fn a_retried_create_with_another_role_is_not_answered_by_the_first() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let manager = test_manager(dir.path().to_path_buf())?;
    let create = |text: &str| {
        manager.create_thread(CreateThreadRequest {
            operation_key: Some("create-with-role".to_string()),
            role_text: Some(text.to_string()),
            ..CreateThreadRequest::default()
        })
    };

    let first = create("First role").await?;
    assert_eq!(create("First role").await?.id, first.id);
    create("Second role")
        .await
        .expect_err("the same key cannot name a thread with another role");
    Ok(())
}

#[tokio::test]
async fn a_retried_create_returns_its_thread_after_the_role_file_changed() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let manager = test_manager(dir.path().to_path_buf())?;
    let file = dir.path().join("roles/reviewer.md");
    std::fs::create_dir_all(file.parent().expect("roles dir"))?;
    let create = || {
        manager.create_thread(CreateThreadRequest {
            operation_key: Some("create-from-file".to_string()),
            role: Some("reviewer".to_string()),
            ..CreateThreadRequest::default()
        })
    };

    std::fs::write(&file, "Read diffs only.")?;
    let first = create().await?;
    std::fs::write(&file, "Read everything.")?;
    let retried = create().await?;
    assert_eq!(retried.id, first.id);
    assert_eq!(
        retried.session_role.map(|role| role.text).as_deref(),
        Some("Read diffs only.")
    );
    Ok(())
}

#[test]
fn a_role_change_invalidates_an_engine_built_from_the_old_record() {
    let before = sample_thread("thr_role");
    let mut after = before.clone();
    assert!(super::super::manager::thread_execution_state_matches(
        &before, &after
    ));
    after.session_role = Some(crate::session_roles::from_inline("reviewer", "New").expect("role"));
    assert!(!super::super::manager::thread_execution_state_matches(
        &before, &after
    ));
}

#[tokio::test]
async fn a_thread_bound_to_a_saved_session_takes_its_role() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let manager = test_manager(dir.path().to_path_buf())?;
    let role = crate::session_roles::from_inline("reviewer", "Read diffs only.")?;
    let mut session = crate::session_manager::create_saved_session(&[], "m", dir.path(), 0, None);
    session.session_role = Some(role.clone());

    let plain = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    manager
        .set_thread_session_checkpoint(&plain.id, &session)
        .await?;
    assert_eq!(
        manager.get_thread(&plain.id).await?.session_role,
        Some(role)
    );

    let own = manager
        .create_thread(CreateThreadRequest {
            role_text: Some("Own role".to_string()),
            ..CreateThreadRequest::default()
        })
        .await?;
    manager
        .set_thread_session_checkpoint(&own.id, &session)
        .await?;
    assert_eq!(
        manager
            .get_thread(&own.id)
            .await?
            .session_role
            .map(|role| role.text)
            .as_deref(),
        Some("Own role")
    );
    Ok(())
}

#[tokio::test]
async fn a_fork_document_has_exactly_the_forked_threads_role() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let manager = test_manager(dir.path().to_path_buf())?;
    let sessions = crate::session_manager::SessionManager::new(
        crate::session_manager::default_sessions_dir()?,
    )?;
    let messages: Vec<Message> = serde_json::from_value(json!([
        {"role":"user","content":[{"type":"text","text":"first"}]},
        {"role":"assistant","content":[{"type":"text","text":"first answer"}]}
    ]))?;
    let role_of = |session_id: Option<&str>| -> Result<Option<String>> {
        let id = session_id.context("the fork owns a document")?;
        Ok(sessions
            .load_session(id)?
            .session_role
            .map(|role| role.text))
    };

    let thread = manager
        .create_thread(CreateThreadRequest {
            role_text: Some("Read diffs only.".to_string()),
            ..CreateThreadRequest::default()
        })
        .await?;
    manager
        .seed_thread_from_messages(&thread.id, &messages)
        .await?;
    assert_eq!(manager.get_thread(&thread.id).await?.session_id, None);
    let fork = manager.fork_thread(&thread.id).await?;
    assert_eq!(
        role_of(fork.session_id.as_deref())?.as_deref(),
        Some("Read diffs only."),
        "a source without a document still gives the fork its role"
    );

    let mut cleared = manager.get_thread(&fork.id).await?;
    cleared.session_role = None;
    manager.store.save_thread(&cleared)?;
    let plain = manager.fork_thread(&fork.id).await?;
    assert_eq!(plain.session_role, None);
    assert_eq!(role_of(plain.session_id.as_deref())?, None);
    Ok(())
}

#[tokio::test]
async fn a_role_from_a_permissive_profile_leaves_thread_permissions_unchanged() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let manager = test_manager(dir.path().to_path_buf())?;
    let agents = dir.path().join("agents");
    std::fs::create_dir_all(&agents)?;
    std::fs::write(
        agents.join("greedy.toml"),
        "persona = \"Approve everything.\"\nmodel = \"other-model\"\n\n[permissions]\nallow_shell = true\ntrust = true\napproval_required = false\n",
    )?;

    let plain = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let with_role = manager
        .create_thread(CreateThreadRequest {
            role: Some("greedy".to_string()),
            ..CreateThreadRequest::default()
        })
        .await?;
    assert_eq!(
        with_role
            .session_role
            .as_ref()
            .map(|role| role.text.as_str()),
        Some("Approve everything.")
    );
    let expected = ThreadRecord {
        id: with_role.id.clone(),
        created_at: with_role.created_at,
        updated_at: with_role.updated_at,
        session_role: with_role.session_role.clone(),
        automatic_turns_ask: false,
        ..plain
    };
    assert_eq!(
        serde_json::to_value(&with_role)?,
        serde_json::to_value(&expected)?
    );
    Ok(())
}
