use super::*;

#[test]
fn foreign_and_unbound_definitions_are_not_repaired_or_paused_by_a_tick() -> Result<()> {
    let root = tempfile::tempdir()?;
    let owner = AutomationManager::open_for_test(root.path().to_path_buf())?;
    let mut foreign = automation_record_with_settings(None, None, None, None);
    foreign.id = "foreign".into();
    foreign.next_run_at = None;
    owner.save_automation(&foreign)?;
    let mut legacy = foreign.clone();
    legacy.id = "legacy".into();
    legacy.execution_scope = None;
    legacy.rrule = "unparseable legacy schedule".into();
    owner.save_automation(&legacy)?;
    let before = [
        fs::read(owner.automation_path(&foreign.id)?)?,
        fs::read(owner.automation_path(&legacy.id)?)?,
    ];
    let mut other = AutomationManager::open(root.path().to_path_buf())?;
    other.execution_scope = Some(crate::task_manager::test_execution_scope("other"));
    assert!(other.collect_due_runs(Utc::now())?.is_empty());
    assert_eq!(fs::read(owner.automation_path(&foreign.id)?)?, before[0]);
    assert_eq!(fs::read(owner.automation_path(&legacy.id)?)?, before[1]);
    Ok(())
}

#[tokio::test]
async fn explicit_run_now_adopts_expired_legacy_once_but_does_not_rebind_old_admissions()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let receipts = root.path().join("executions");
    let tasks = fixture_tasks(&root.path().join("tasks"), &receipts).await?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let mut legacy = automation_record_with_settings(None, None, None, None);
    legacy.execution_scope = None;
    legacy.rrule = format!(
        "FREQ=ONCE;AT={}",
        (Utc::now() - Duration::hours(1)).to_rfc3339()
    );
    legacy.next_run_at = None;
    manager.save_automation(&legacy)?;
    let mut old = queued_run_for(&legacy);
    let mut formerly_bound = legacy.clone();
    formerly_bound.execution_scope = Some(crate::task_manager::test_execution_scope("test"));
    bind_run_dispatch(&mut old, &formerly_bound, &tasks.data_dir(), false)?;
    old.dispatch.as_mut().unwrap().execution_scope = None;
    manager.save_run(&old)?;
    let old_path = manager.run_path(&old)?;
    let before = fs::read(&old_path)?;
    let shared = Arc::new(Mutex::new(manager));
    let explicit = run_now_shared(&shared, &legacy.id, &tasks).await?;
    let id = explicit.task_id.context("explicit task")?;
    let task = crate::task_manager::wait_for_terminal_state(
        &tasks,
        &id,
        std::time::Duration::from_secs(10),
    )
    .await?;
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(
        task.owner_session_id.is_none(),
        "None visibility is valid for a new scoped automation"
    );
    assert_eq!(
        task.execution_scope.as_deref(),
        Some(tasks.execution_scope())
    );
    assert_eq!(
        tasks.get_task_for_active_runtime(&task.id).await?.id,
        task.id
    );
    scheduler_tick_shared(&shared, &tasks).await?;
    reconcile_run_statuses_shared(&shared, &tasks).await?;
    assert_eq!(fixture_executions(&receipts), vec![id]);
    assert_eq!(
        fs::read(old_path)?,
        before,
        "definition adoption cannot adopt an old occurrence"
    );
    let adopted = shared.lock().await.get_automation(&legacy.id)?;
    assert_eq!(
        adopted.execution_scope.as_deref(),
        Some(tasks.execution_scope())
    );
    assert_eq!(adopted.status, AutomationStatus::Paused);
    tasks.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn foreign_scoped_automation_and_unbound_trigger_never_dispatch_through_current_service()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let receipts = root.path().join("executions");
    let tasks = fixture_tasks(&root.path().join("tasks"), &receipts).await?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let mut foreign = fixture_due_automation(&manager, "foreign", 1);
    foreign.execution_scope = Some(crate::task_manager::test_execution_scope("foreign"));
    manager.save_automation(&foreign)?;
    let mut trigger = manager.create_trigger(CreateDelayedTriggerRequest {
        destination_thread_id: None,
        fire_at: Utc::now() + Duration::hours(1),
        message: "legacy continuation".into(),
        workspace: Some(root.path().to_path_buf()),
        owner_session_id: None,
        parent_trigger_id: None,
        disallowed_tools: Vec::new(),
    })?;
    trigger.execution_scope = None;
    trigger.fire_at = Utc::now() - Duration::seconds(1);
    manager.save_trigger(&trigger)?;
    let path = manager.trigger_path(&trigger.trigger_id)?;
    let before = fs::read(&path)?;
    let shared = Arc::new(Mutex::new(manager));
    scheduler_tick_shared(&shared, &tasks).await?;
    fire_due_triggers_shared(&shared, &tasks).await?;
    assert!(run_now_shared(&shared, &foreign.id, &tasks).await.is_err());
    assert!(fixture_executions(&receipts).is_empty());
    assert!(tasks.list_tasks(None).await?.is_empty());
    assert_eq!(fs::read(path)?, before);
    tasks.shutdown_and_wait().await?;
    Ok(())
}

/// Two runtimes sharing a store must not reconcile each other's receipts: a
/// foreign-scope pending run stays byte-identical and its binding is never
/// probed by the local process.
#[tokio::test]
async fn reconcile_leaves_foreign_scope_run_receipts_untouched() -> Result<()> {
    let root = tempfile::tempdir()?;
    let receipts = root.path().join("executions");
    let tasks = fixture_tasks(&root.path().join("tasks"), &receipts).await?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let automation = fixture_due_automation(&manager, "owned", 1);
    let mut foreign = queued_run_for(&automation);
    bind_run_dispatch(&mut foreign, &automation, &tasks.data_dir(), false)?;
    foreign
        .dispatch
        .as_mut()
        .context("bound dispatch")?
        .execution_scope = Some(crate::task_manager::test_execution_scope("foreign"));
    manager.save_run(&foreign)?;
    let path = manager.run_path(&foreign)?;
    let before = fs::read(&path)?;

    let shared = Arc::new(Mutex::new(manager));
    reconcile_run_statuses_shared(&shared, &tasks).await?;

    assert_eq!(
        fs::read(&path)?,
        before,
        "a foreign-scope receipt is not touched by local reconciliation"
    );
    let stored = shared
        .lock()
        .await
        .list_runs(&automation.id, None)?
        .into_iter()
        .find(|run| run.id == foreign.id)
        .context("foreign receipt still listed")?;
    assert_eq!(stored.status, AutomationRunStatus::Queued);
    assert!(stored.error.is_none());
    tasks.shutdown_and_wait().await?;
    Ok(())
}

/// An accepted run whose bound task vanished from the store is a finished
/// fact: the receipt goes terminally Failed once instead of being retried
/// every tick forever.
#[tokio::test]
async fn accepted_run_with_missing_bound_task_settles_failed() -> Result<()> {
    let root = tempfile::tempdir()?;
    let receipts = root.path().join("executions");
    let tasks = fixture_tasks(&root.path().join("tasks"), &receipts).await?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let automation = fixture_due_automation(&manager, "orphan", 1);
    let mut run = queued_run_for(&automation);
    bind_run_dispatch(&mut run, &automation, &tasks.data_dir(), false)?;
    run.dispatch.as_mut().context("bound dispatch")?.accepted = true;
    manager.save_run(&run)?;

    let shared = Arc::new(Mutex::new(manager));
    reconcile_run_statuses_shared(&shared, &tasks).await?;

    let stored = shared
        .lock()
        .await
        .list_runs(&automation.id, None)?
        .into_iter()
        .find(|row| row.id == run.id)
        .context("settled receipt still listed")?;
    assert_eq!(stored.status, AutomationRunStatus::Failed);
    assert!(stored.ended_at.is_some());
    assert!(
        stored
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("missing"),
        "terminal receipt names the cause: {:?}",
        stored.error
    );
    let failed_at = stored.ended_at.context("ended_at set")?;
    reconcile_run_statuses_shared(&shared, &tasks).await?;
    let settled = shared
        .lock()
        .await
        .list_runs(&automation.id, None)?
        .into_iter()
        .find(|row| row.id == run.id)
        .context("settled receipt still listed")?;
    assert_eq!(
        settled.ended_at,
        Some(failed_at),
        "settled once, idempotent"
    );
    tasks.shutdown_and_wait().await?;
    Ok(())
}

#[test]
fn adopted_automation_surfaces_foreign_unfinished_runs_and_logs_once_per_run() -> Result<()> {
    use std::io::{Read as _, Seek as _, SeekFrom};

    let root = tempfile::tempdir()?;
    let store_a = root.path().join("store-a");
    let store_b = root.path().join("store-b");
    fs::create_dir_all(&store_a)?;
    fs::create_dir_all(&store_b)?;

    let scope_a = crate::task_manager::test_execution_scope("scope-a");
    let scope_b = crate::task_manager::test_execution_scope("scope-b");

    let mut manager_a = AutomationManager::open(root.path().join("automations"))?;
    manager_a.execution_scope = Some(scope_a.clone());
    let mut automation = fixture_due_automation(&manager_a, "moved", 1);
    automation.execution_scope = Some(scope_a.clone());
    manager_a.save_automation(&automation)?;

    let proposed_a = manager_a.collect_due_runs(Utc::now())?.remove(0);
    let run_a = manager_a
        .claim_scheduled_run(&proposed_a.0, proposed_a.1, &store_a)?
        .context("claim run under scope A")?;
    let run_a_path = manager_a.run_path(&run_a)?;
    let run_a_bytes_before = fs::read(&run_a_path)?;

    let mut manager_b = AutomationManager::open(root.path().join("automations"))?;
    manager_b.execution_scope = Some(scope_b.clone());
    let events = Arc::new(std::sync::Mutex::new(
        Vec::<(String, serde_json::Value)>::new(),
    ));
    let captured_events = Arc::clone(&events);
    manager_b.set_thread_event_sink(ThreadEventSink(Arc::new(move |_thread, event, payload| {
        captured_events
            .lock()
            .expect("events lock")
            .push((event.to_string(), payload));
    })));
    let mut with_dest = manager_b.get_automation(&automation.id)?;
    with_dest.destination_thread_id = Some("thread-b".into());
    manager_b.save_automation(&with_dest)?;

    let adopted = manager_b.adopt_automation_if(&automation.id, None)?;
    assert_eq!(adopted.execution_scope.as_deref(), Some(scope_b.as_str()));

    let adopted_view = manager_b.record_view(adopted.clone());
    assert!(adopted_view.scheduled_here);
    assert_eq!(
        adopted_view.execution_ownership,
        AutomationExecutionOwnership::Owned
    );
    assert_eq!(adopted_view.blocking_foreign_runs.len(), 1);
    assert_eq!(adopted_view.blocking_foreign_runs[0].run_id, run_a.id);
    assert_eq!(
        adopted_view.blocking_foreign_runs[0].status,
        AutomationRunStatus::Queued
    );
    assert_eq!(
        adopted_view.blocking_foreign_runs[0]
            .execution_scope
            .as_deref(),
        Some(scope_a.as_str())
    );
    let reason = adopted_view
        .schedule_block_reason
        .as_deref()
        .context("schedule_block_reason present on adopt view")?;
    assert!(reason.contains("1 unfinished run"), "{reason}");
    assert!(reason.contains(&run_a.id), "{reason}");
    assert!(reason.contains(&scope_a), "{reason}");

    let get_view = manager_b.get_automation_view(&automation.id)?;
    assert_eq!(get_view.blocking_foreign_runs.len(), 1);
    assert_eq!(
        get_view.schedule_block_reason,
        adopted_view.schedule_block_reason
    );
    let listed_views = manager_b.list_automation_views()?;
    let list_view = listed_views
        .iter()
        .find(|view| view.record.id == automation.id)
        .context("listed automation")?;
    assert_eq!(list_view.blocking_foreign_runs.len(), 1);
    assert_eq!(
        list_view.schedule_block_reason,
        adopted_view.schedule_block_reason
    );

    let updated_event = events
        .lock()
        .expect("events lock")
        .iter()
        .find(|(event, _)| event == "automation.updated")
        .map(|(_, payload)| payload.clone())
        .context("automation.updated emitted")?;
    assert_eq!(
        updated_event["blocking_foreign_runs"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert!(
        updated_event["schedule_block_reason"]
            .as_str()
            .is_some_and(|text| text.contains(&run_a.id))
    );

    let mut due_now = manager_b.get_automation(&automation.id)?;
    let due_at = Utc::now() - Duration::minutes(1);
    due_now.next_run_at = Some(due_at);
    manager_b.save_automation(&due_now)?;
    let proposed_b = new_run_record(&due_now.id, due_at, Utc::now());

    let mut output = tempfile::tempfile()?;
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_env_filter(tracing_subscriber::EnvFilter::new("warn"))
        .with_writer(std::sync::Mutex::new(output.try_clone()?))
        .finish();
    tracing::subscriber::with_default(subscriber, || -> Result<()> {
        assert!(
            manager_b
                .claim_scheduled_run(&due_now, proposed_b.clone(), &store_b)?
                .is_none()
        );
        assert!(
            manager_b
                .claim_scheduled_run(&due_now, proposed_b.clone(), &store_b)?
                .is_none()
        );

        let mut run_a2 = new_run_record(&automation.id, due_at - Duration::hours(1), Utc::now());
        run_a2.status = AutomationRunStatus::Running;
        bind_run_dispatch(
            &mut run_a2,
            &manager_a
                .get_automation(&automation.id)
                .unwrap_or(due_now.clone()),
            &store_a,
            false,
        )?;
        run_a2
            .dispatch
            .as_mut()
            .context("dispatch")?
            .execution_scope = Some(scope_a.clone());
        manager_a.save_run(&run_a2)?;

        assert!(
            manager_b
                .claim_scheduled_run(&due_now, proposed_b.clone(), &store_b)?
                .is_none()
        );
        assert!(
            manager_b
                .claim_scheduled_run(&due_now, proposed_b.clone(), &store_b)?
                .is_none()
        );
        Ok(())
    })?;

    output.seek(SeekFrom::Start(0))?;
    let mut logs = String::new();
    output.read_to_string(&mut logs)?;
    let first_run_logs = logs
        .lines()
        .filter(|line| line.contains(&format!("run_id={}", run_a.id)))
        .count();
    assert_eq!(
        first_run_logs, 1,
        "expected 1 warning for first run:\n{logs}"
    );
    let warn_lines = logs
        .lines()
        .filter(|line| line.contains("WARN") && line.contains("another runtime store"))
        .count();
    assert_eq!(
        warn_lines, 2,
        "expected 1 warning per distinct blocking run:\n{logs}"
    );

    assert_eq!(
        fs::read(&run_a_path)?,
        run_a_bytes_before,
        "foreign-scope run must remain untouched"
    );
    let after_hold = manager_b.get_automation_view(&automation.id)?;
    assert_eq!(after_hold.blocking_foreign_runs.len(), 2);
    assert!(
        after_hold
            .schedule_block_reason
            .as_deref()
            .is_some_and(|text| text.contains("2 unfinished runs") && text.contains(&scope_a))
    );
    assert_eq!(
        manager_b.get_automation(&automation.id)?.next_run_at,
        Some(due_at)
    );
    assert!(manager_b.delete_automation(&automation.id).is_err());

    let mut settled_a = run_a.clone();
    settled_a.status = AutomationRunStatus::Completed;
    settled_a.ended_at = Some(Utc::now());
    manager_a.save_run(&settled_a)?;
    for run in manager_a.list_runs(&automation.id, None)? {
        if matches!(
            run.status,
            AutomationRunStatus::Queued | AutomationRunStatus::Running
        ) {
            let mut finished = run;
            finished.status = AutomationRunStatus::Completed;
            finished.ended_at = Some(Utc::now());
            manager_a.save_run(&finished)?;
        }
    }

    let cleared_view = manager_b.get_automation_view(&automation.id)?;
    assert!(cleared_view.blocking_foreign_runs.is_empty());
    assert!(cleared_view.schedule_block_reason.is_none());

    let claimed = manager_b.claim_scheduled_run(&due_now, proposed_b, &store_b)?;
    assert!(claimed.is_some());
    assert!(
        manager_b
            .read_missed_state(&automation.id)?
            .schedule_block
            .is_none()
    );
    Ok(())
}

#[test]
fn local_unfinished_run_holds_schedule_without_foreign_block_or_warning() -> Result<()> {
    use std::io::{Read as _, Seek as _, SeekFrom};

    let root = tempfile::tempdir()?;
    let store = root.path().join("store");
    fs::create_dir_all(&store)?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let automation = fixture_due_automation(&manager, "local-hold", 1);
    let proposed = manager.collect_due_runs(Utc::now())?.remove(0);
    let _active = manager
        .claim_scheduled_run(&proposed.0, proposed.1, &store)?
        .context("claim local run")?;

    let mut due_now = manager.get_automation(&automation.id)?;
    let due_at = Utc::now() - Duration::minutes(1);
    due_now.next_run_at = Some(due_at);
    manager.save_automation(&due_now)?;
    let next = new_run_record(&due_now.id, due_at, Utc::now());

    let mut output = tempfile::tempfile()?;
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_env_filter(tracing_subscriber::EnvFilter::new("warn"))
        .with_writer(std::sync::Mutex::new(output.try_clone()?))
        .finish();
    tracing::subscriber::with_default(subscriber, || -> Result<()> {
        assert!(
            manager
                .claim_scheduled_run(&due_now, next, &store)?
                .is_none()
        );
        Ok(())
    })?;

    output.seek(SeekFrom::Start(0))?;
    let mut logs = String::new();
    output.read_to_string(&mut logs)?;
    assert!(
        !logs.contains("another runtime store"),
        "local unfinished run should not log foreign block warning:\n{logs}"
    );
    let view = manager.get_automation_view(&automation.id)?;
    assert!(view.blocking_foreign_runs.is_empty());
    assert!(view.schedule_block_reason.is_none());
    assert!(manager.delete_automation(&automation.id).is_err());
    Ok(())
}
