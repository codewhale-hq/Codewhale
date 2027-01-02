const ITEM_INDEX: &str = "item-index.json";

async fn resume(cli: &Cli, workspace: &Path, id: &str) -> Result<()> {
    let (_, resumed) = prepare_mounted_session(
        cli,
        prepare_interactive_config(cli, &config(), true)?,
        id.to_string(),
        MountedHistoryIntent::Resume,
        plugins(workspace),
    )
    .await?;
    assert_eq!(resumed, id);
    Ok(())
}

async fn held_session(
    cli: &Cli,
    workspace: &Path,
    items: usize,
) -> Result<(SavedSession, PathBuf)> {
    let manager = SessionManager::default_location()?;
    let id = source(&manager, workspace)?.0.metadata.id;
    resume(cli, workspace, &id).await?;
    let saved = manager
        .load_session_snapshot_bounded(&id, codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES)?;
    let store = saved
        .metadata
        .runtime_store
        .as_ref()
        .context("canonical saved binding")?
        .data_dir
        .clone();
    let template = std::fs::read_dir(store.join("items"))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .find(|path| path.extension().is_some_and(|ext| ext == "json"))
        .context("seeded item")?;
    let mut item: serde_json::Value = serde_json::from_slice(&std::fs::read(template)?)?;
    for index in 0..items {
        let id = format!("item_generated{index:06}");
        item["id"] = id.clone().into();
        std::fs::write(
            store.join("items").join(format!("{id}.json")),
            serde_json::to_vec(&item)?,
        )?;
    }
    match std::fs::remove_file(store.join(ITEM_INDEX)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    Ok((saved, store))
}

fn stored_items(store: &Path) -> Result<usize> {
    Ok(std::fs::read_dir(store.join("items"))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .count())
}

#[tokio::test]
async fn mounted_resume_saves_the_item_index_for_the_next_launch() -> Result<()> {
    let _env = lock_offline_runtime_env();
    let _runtime_override = EnvVarGuard::remove("CODEWHALE_RUNTIME_DIR");
    let _legacy_runtime_override = EnvVarGuard::remove("DEEPSEEK_RUNTIME_DIR");
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.join("home"));
    let workspace = root.join("workspace");
    std::fs::create_dir(&workspace)?;
    let cli = cli(&workspace);
    let (saved, store) = held_session(&cli, &workspace, 64).await?;
    let id = saved.metadata.id;

    resume(&cli, &workspace, &id).await?;

    let index: serde_json::Value = serde_json::from_slice(
        &std::fs::read(store.join(ITEM_INDEX)).context("the resume saved no item index")?,
    )?;
    let stored = stored_items(&store)?;
    assert!(stored > 64);
    assert_eq!(
        index["by_item"].as_object().map(|map| map.len()),
        Some(stored)
    );

    let prepared = prepare_interactive_config(&cli, &config(), true)?;
    let runtime = RuntimeThreadManager::open_existing_session(
        prepared.config.clone(),
        workspace.clone(),
        manager_config(&prepared.config, &workspace, &id),
        plugins(&workspace),
        saved.metadata.runtime_store.as_ref().unwrap(),
    )?;
    let threads = runtime
        .list_threads(ThreadListFilter::IncludeArchived, None)
        .await?;
    runtime.reset_whole_store_scan_file_reads();
    let detail = runtime.get_thread_detail(&threads[0].id).await?;
    assert_eq!(detail.items.len(), stored);
    assert_eq!(runtime.whole_store_scan_file_reads().1, 0);
    runtime.shutdown_and_wait().await
}

#[tokio::test]
async fn mounted_resume_needs_no_item_records_to_admit_a_settled_thread() -> Result<()> {
    let _env = lock_offline_runtime_env();
    let _runtime_override = EnvVarGuard::remove("CODEWHALE_RUNTIME_DIR");
    let _legacy_runtime_override = EnvVarGuard::remove("DEEPSEEK_RUNTIME_DIR");
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.join("home"));
    let workspace = root.join("workspace");
    std::fs::create_dir(&workspace)?;
    let cli = cli(&workspace);
    let (saved, store) = held_session(&cli, &workspace, 0).await?;
    std::fs::write(store.join("items").join("item_damaged.json"), "{")?;

    resume(&cli, &workspace, &saved.metadata.id).await?;
    let index: serde_json::Value = serde_json::from_slice(
        &std::fs::read(store.join(ITEM_INDEX)).context("the resume saved no item index")?,
    )?;
    let indexed = index["by_item"].as_object().context("no item map")?;
    assert_eq!(indexed.len(), stored_items(&store)? - 1);
    assert!(!indexed.contains_key("item_damaged"));
    Ok(())
}

#[tokio::test]
async fn mounted_resume_promotes_legacy_messages_without_archiving_other_conversations()
-> Result<()> {
    let _env = lock_offline_runtime_env();
    let _runtime_override = EnvVarGuard::remove("CODEWHALE_RUNTIME_DIR");
    let _legacy_runtime_override = EnvVarGuard::remove("DEEPSEEK_RUNTIME_DIR");
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.join("home"));
    let workspace = root.join("workspace");
    std::fs::create_dir(&workspace)?;
    let manager = SessionManager::default_location()?;
    let (mut saved, path) = source(&manager, &workspace)?;
    saved.journal = None;
    saved.leaf_id = None;
    saved.schema_version = 1;
    saved.metadata.message_count = 0;
    saved.metadata.publication_id = None;
    std::fs::write(&path, serde_json::to_vec(&saved)?)?;
    let mut unrelated = Vec::new();
    for _ in 0..54 {
        let mut other = saved.clone();
        other.metadata.id = uuid::Uuid::new_v4().to_string();
        other.metadata.message_count = other.messages.len();
        let bytes = serde_json::to_vec(&other)?;
        let other_path = path.with_file_name(format!("{}.json", other.metadata.id));
        std::fs::write(&other_path, &bytes)?;
        unrelated.push((other_path, bytes));
    }
    resume(&cli(&workspace), &workspace, &saved.metadata.id).await?;
    let reopened = manager.load_session_snapshot(&saved.metadata.id)?;
    assert_eq!(reopened.messages, saved.messages);
    assert_eq!(reopened.metadata.message_count, saved.messages.len());
    assert!(reopened.metadata.runtime_store.is_some());
    for (other_path, bytes) in &unrelated {
        assert_eq!(std::fs::read(other_path)?, *bytes);
    }
    manager.cleanup_old_sessions_keeping(Some(&saved.metadata.id))?;
    assert!(
        manager
            .list_sessions()?
            .iter()
            .any(|session| session.archived)
    );
    Ok(())
}
