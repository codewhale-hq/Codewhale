use super::*;

#[tokio::test]
async fn task_with_deny_rules_refuses_a_destination_thread_that_lacks_them() -> Result<()> {
    let runtime = Arc::new(test_runtime_manager().await?);
    let open = runtime
        .create_thread(CreateThreadRequest::default())
        .await?;
    let mut record = sample_task_record();
    record.destination_thread_id = Some(open.id.clone());
    record.disallowed_tools = vec!["mcp_secret_*".to_string()];
    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(drain_task_events(rx));
    let executor = EngineTaskExecutor::new(runtime, TaskExecutionLimits::short_for_tests(), false);
    let result = executor
        .execute(ExecutionTask::from(&record), tx, CancellationToken::new())
        .await;
    assert_eq!(result.status, TaskStatus::Failed);
    assert!(
        result
            .error
            .as_deref()
            .is_some_and(|error| error.contains("deny rules")),
        "{:?}",
        result.error
    );
    Ok(())
}

#[tokio::test]
async fn task_without_a_folder_runs_in_the_folder_of_its_destination_thread() -> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    let project = root.path().join("project");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&project)?;
    let runtime = Arc::new(test_runtime_manager().await?);
    let thread = runtime
        .create_thread(CreateThreadRequest {
            workspace: Some(home.clone()),
            ..Default::default()
        })
        .await?;
    let mut config = test_config(root.path().join("state"));
    config.default_workspace = project.clone();
    let executor = Arc::new(EngineTaskExecutor::new(
        runtime,
        TaskExecutionLimits::short_for_tests(),
        false,
    ));
    let manager = TaskManager::start_with_executor(config, executor.clone()).await?;
    let request = |destination: Option<&str>, workspace: Option<&Path>| NewTaskRequest {
        destination_thread_id: destination.map(str::to_string),
        workspace: workspace.map(Path::to_path_buf),
        ..NewTaskRequest::from_prompt("morning brief")
    };
    let delivered = manager.add_task(request(Some(&thread.id), None)).await?;
    assert_eq!(delivered.workspace, home);
    let missing = manager.add_task(request(Some("thr_missing"), None)).await?;
    assert_eq!(missing.workspace, project);
    let ordinary = manager.add_task(request(None, None)).await?;
    assert_eq!(ordinary.workspace, project);
    let named = manager
        .add_task(request(Some(&thread.id), Some(&project)))
        .await?;
    assert_eq!(named.workspace, project);
    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(drain_task_events(rx));
    let refused = executor
        .execute(ExecutionTask::from(&named), tx, CancellationToken::new())
        .await;
    assert!(
        refused
            .error
            .as_deref()
            .is_some_and(|error| error.contains("outside the selected workspace")),
        "{:?}",
        refused.error
    );
    manager.shutdown_and_wait().await?;
    Ok(())
}
