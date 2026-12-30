async fn close_in_mode(manager: &SessionManager, id: &str, mode: &str) -> Result<()> {
    let mut saved = manager
        .load_session_snapshot_bounded(id, codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES)?;
    saved.metadata.mode = Some(mode.into());
    saved.metadata.updated_at = chrono::Utc::now();
    manager.save_session(&saved)?;
    Ok(())
}

fn reopened_mode(manager: &SessionManager, id: &str) -> Result<Option<String>> {
    Ok(manager
        .load_session_snapshot_bounded(id, codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES)?
        .metadata
        .mode)
}

#[tokio::test]
async fn mounted_resume_reopens_in_the_mode_the_session_was_closed_in() -> Result<()> {
    let _env = lock_offline_runtime_env();
    let _runtime_override = EnvVarGuard::remove("CODEWHALE_RUNTIME_DIR");
    let _legacy_runtime_override = EnvVarGuard::remove("DEEPSEEK_RUNTIME_DIR");
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.join("home"));
    let workspace = root.join("workspace");
    std::fs::create_dir(&workspace)?;
    let manager = SessionManager::default_location()?;
    let id = source(&manager, &workspace)?.0.metadata.id;
    let cli = cli(&workspace);
    for (closed_in, reopens_in) in [
        ("plan", "plan"),
        ("agent", "agent"),
        ("plan", "plan"),
        ("yolo", "agent"),
    ] {
        close_in_mode(&manager, &id, closed_in).await?;
        resume(&cli, &workspace, &id).await?;
        assert_eq!(
            reopened_mode(&manager, &id)?.as_deref(),
            Some(reopens_in),
            "closed in {closed_in}"
        );
    }
    Ok(())
}
