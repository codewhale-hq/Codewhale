use super::*;

#[tokio::test]
async fn scheduler_wakes_for_subminute_trigger_before_its_tick() -> Result<()> {
    let tempdir = tempfile::tempdir()?;
    let task_manager = TaskManager::start_with_executor(
        automation_task_config(tempdir.path().join("tasks")),
        std::sync::Arc::new(AutomationNoopExecutor),
    )
    .await?;
    let mut manager = AutomationManager::open(tempdir.path().join("automations"))?;
    manager.bind_task_manager(&task_manager)?;
    let shared = Arc::new(Mutex::new(manager));
    let cancel = CancellationToken::new();
    let handle = spawn_scheduler(
        Arc::clone(&shared),
        Arc::clone(&task_manager),
        cancel.clone(),
        AutomationSchedulerConfig {
            tick_interval_secs: 60,
        },
    );

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let start = std::time::Instant::now();
    let trigger = {
        let guard = shared.lock().await;
        guard.create_trigger(CreateDelayedTriggerRequest {
            destination_thread_id: None,
            fire_at: Utc::now() + Duration::milliseconds(60),
            message: "sub-second notify wakeup".to_string(),
            workspace: None,
            owner_session_id: Some("session-notify".to_string()),
            parent_trigger_id: None,
            disallowed_tools: Vec::new(),
        })?
    };

    let mut fired = None;
    while start.elapsed() < std::time::Duration::from_secs(10) {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        let current = shared.lock().await.get_trigger(&trigger.trigger_id)?;
        if current.status == DelayedTriggerStatus::Fired {
            fired = Some(current);
            break;
        }
    }
    let elapsed = start.elapsed();

    cancel.cancel();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), handle).await;
    task_manager.shutdown();

    let fired = fired.expect("sub-minute trigger must fire via Notify before the 60s tick");
    assert!(
        elapsed < std::time::Duration::from_secs(10),
        "expected wakeup and fire well before the 60s tick, took {elapsed:?}"
    );
    assert!(fired.task_id.is_some());
    Ok(())
}

#[tokio::test]
async fn scheduler_pauses_before_retrying_a_due_trigger_it_could_not_fire() -> Result<()> {
    let tempdir = tempfile::tempdir()?;
    let task_manager = TaskManager::start_with_executor(
        automation_task_config(tempdir.path().join("tasks")),
        std::sync::Arc::new(AutomationNoopExecutor),
    )
    .await?;
    let mut manager = AutomationManager::open(tempdir.path().join("automations"))?;
    manager.bind_task_manager(&task_manager)?;
    let mut trigger = manager.create_trigger(CreateDelayedTriggerRequest {
        destination_thread_id: None,
        fire_at: Utc::now() + Duration::seconds(30),
        message: "blocked".to_string(),
        workspace: None,
        owner_session_id: Some("session-blocked".to_string()),
        parent_trigger_id: None,
        disallowed_tools: Vec::new(),
    })?;
    trigger.fire_at = Utc::now() - Duration::seconds(5);
    manager.save_trigger(&trigger)?;
    let mut dispatch_lock = manager.open_lock("dispatch.lock")?;
    let held = dispatch_lock.try_write()?;
    let shared = Arc::new(Mutex::new(manager));
    let max_wait = std::time::Duration::from_secs(60);

    fire_due_triggers_shared(&shared, &task_manager).await?;
    assert_eq!(
        shared.lock().await.get_trigger(&trigger.trigger_id)?.status,
        DelayedTriggerStatus::Pending
    );
    assert_eq!(
        scheduler_wait_duration(&shared, max_wait).await,
        DUE_TRIGGER_RETRY_DELAY
    );

    drop(held);
    trigger.fire_at = Utc::now() + Duration::seconds(20);
    shared.lock().await.save_trigger(&trigger)?;
    let upcoming = scheduler_wait_duration(&shared, max_wait).await;
    assert!(upcoming <= std::time::Duration::from_secs(20));
    assert!(upcoming > DUE_TRIGGER_RETRY_DELAY);
    task_manager.shutdown();
    Ok(())
}
