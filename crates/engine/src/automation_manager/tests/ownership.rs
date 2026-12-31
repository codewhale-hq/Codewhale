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

#[test]
fn explicit_settlement_of_lost_owner_run_restores_scheduling_and_deletion() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store_a = root.path().join("store-a");
    let store_b = root.path().join("store-b");
    fs::create_dir_all(&store_a)?;
    fs::create_dir_all(&store_b)?;
    let scope_a = crate::task_manager::test_execution_scope("settle-scope-a");
    crate::task_manager::record_dead_test_owner(&store_a, &scope_a)?;
    let scope_b = crate::task_manager::test_execution_scope("settle-scope-b");

    let mut manager_a = AutomationManager::open(root.path().join("automations"))?;
    manager_a.execution_scope = Some(scope_a.clone());
    let mut automation = fixture_due_automation(&manager_a, "moved-settle", 1);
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
    manager_b.adopt_automation_if(&automation.id, None)?;

    let mut due_now = manager_b.get_automation(&automation.id)?;
    let due_at = Utc::now() - Duration::minutes(1);
    due_now.next_run_at = Some(due_at);
    manager_b.save_automation(&due_now)?;
    let proposed_b = new_run_record(&due_now.id, due_at, Utc::now());

    // Without the user action the foreign run stays untouched, holds the
    // schedule and blocks deletion.
    assert!(
        manager_b
            .claim_scheduled_run(&due_now, proposed_b.clone(), &store_b)?
            .is_none()
    );
    assert_eq!(
        fs::read(&run_a_path)?,
        run_a_bytes_before,
        "a lost-owner run is never settled automatically"
    );
    assert!(manager_b.delete_automation(&automation.id).is_err());
    let view = manager_b.get_automation_view(&automation.id)?;
    assert_eq!(view.blocking_foreign_runs.len(), 1);
    assert_eq!(view.blocking_foreign_runs[0].run_id, run_a.id);
    assert!(
        view.schedule_block_reason
            .as_deref()
            .is_some_and(|reason| reason.contains(&run_a.id))
    );

    // Explicit settlement marks only that foreign run failed with the reason.
    let settled = manager_b.settle_owner_lost_run(&automation.id, &run_a.id, None)?;
    assert_eq!(settled.status, AutomationRunStatus::Failed);
    assert_eq!(settled.error.as_deref(), Some(AUTOMATION_OWNER_LOST_REASON));
    assert_eq!(AUTOMATION_OWNER_LOST_REASON, "owner lost");
    assert!(settled.ended_at.is_some());
    let cleared = manager_b.get_automation_view(&automation.id)?;
    assert!(cleared.blocking_foreign_runs.is_empty());
    assert!(cleared.schedule_block_reason.is_none());
    assert!(
        manager_b
            .read_missed_state(&automation.id)?
            .schedule_block
            .is_none()
    );
    assert!(
        manager_b
            .settle_owner_lost_run(&automation.id, &run_a.id, None)
            .is_err(),
        "settled terminal run cannot be settled twice"
    );
    assert!(
        manager_b
            .settle_owner_lost_run(&automation.id, "missing-run", None)
            .is_err()
    );

    // The schedule fires again, and after that run finishes deletion succeeds.
    // Settlement updated the automation, so collect a fresh proposal instead
    // of replaying the pre-settlement snapshot the scheduler would reject.
    let (observed_b, proposed_b) = manager_b
        .collect_due_runs(Utc::now())?
        .into_iter()
        .find(|(record, _)| record.id == automation.id)
        .context("fresh due proposal after settlement")?;
    let claimed = manager_b
        .claim_scheduled_run(&observed_b, proposed_b, &store_b)?
        .context("schedule fires after settlement")?;
    let unfinished = manager_b
        .list_runs(&automation.id, None)?
        .into_iter()
        .filter(|run| {
            matches!(
                run.status,
                AutomationRunStatus::Queued | AutomationRunStatus::Running
            )
        })
        .count();
    assert_eq!(unfinished, 1, "one scheduled run cannot overlap another");
    let mut finished = claimed;
    finished.status = AutomationRunStatus::Completed;
    finished.ended_at = Some(Utc::now());
    manager_b.save_run(&finished)?;
    manager_b.delete_automation(&automation.id)?;
    Ok(())
}

#[test]
fn settlement_refuses_a_live_owner_run_and_keeps_it_untouched() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = root.path().join("store");
    fs::create_dir_all(&store)?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let mut automation = fixture_due_automation(&manager, "live-owner", 1);
    automation.execution_scope = manager.execution_scope().map(str::to_owned);
    manager.save_automation(&automation)?;

    let mut live = new_run_record(&automation.id, Utc::now(), Utc::now());
    bind_run_dispatch(&mut live, &automation, &store, false)?;
    manager.save_run(&live)?;
    let live_path = manager.run_path(&live)?;
    let before = fs::read(&live_path)?;

    let error = manager
        .settle_owner_lost_run(&automation.id, &live.id, None)
        .expect_err("a run owned by this live runtime is not lost");
    assert!(
        error.to_string().contains("this live runtime"),
        "unexpected error: {error}"
    );
    assert_eq!(
        fs::read(&live_path)?,
        before,
        "live-owner run bytes stay untouched"
    );
    let stored = manager
        .list_runs(&automation.id, None)?
        .into_iter()
        .find(|run| run.id == live.id)
        .context("live run still listed")?;
    assert!(matches!(
        stored.status,
        AutomationRunStatus::Queued | AutomationRunStatus::Running
    ));
    assert!(stored.error.is_none());
    assert!(
        manager.delete_automation(&automation.id).is_err(),
        "a live run still blocks deletion"
    );
    Ok(())
}

#[test]
fn settling_one_of_two_foreign_runs_keeps_the_other_blocking() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store_a = root.path().join("store-a");
    let store_b = root.path().join("store-b");
    fs::create_dir_all(&store_a)?;
    fs::create_dir_all(&store_b)?;
    let scope_a = crate::task_manager::test_execution_scope("two-scope-a");
    crate::task_manager::record_dead_test_owner(&store_a, &scope_a)?;
    let scope_b = crate::task_manager::test_execution_scope("two-scope-b");

    let mut manager_a = AutomationManager::open(root.path().join("automations"))?;
    manager_a.execution_scope = Some(scope_a.clone());
    let mut automation = fixture_due_automation(&manager_a, "two-blockers", 1);
    automation.execution_scope = Some(scope_a.clone());
    manager_a.save_automation(&automation)?;
    let proposed_a = manager_a.collect_due_runs(Utc::now())?.remove(0);
    let first = manager_a
        .claim_scheduled_run(&proposed_a.0, proposed_a.1, &store_a)?
        .context("first foreign run")?;
    let mut second = new_run_record(&automation.id, Utc::now(), Utc::now());
    bind_run_dispatch(&mut second, &automation, &store_a, false)?;
    second.status = AutomationRunStatus::Running;
    second.ended_at = None;
    manager_a.save_run(&second)?;

    let mut manager_b = AutomationManager::open(root.path().join("automations"))?;
    manager_b.execution_scope = Some(scope_b.clone());
    manager_b.adopt_automation_if(&automation.id, None)?;
    let mut due_now = manager_b.get_automation(&automation.id)?;
    let due_at = Utc::now() - Duration::minutes(1);
    due_now.next_run_at = Some(due_at);
    manager_b.save_automation(&due_now)?;

    let view = manager_b.get_automation_view(&automation.id)?;
    assert_eq!(view.blocking_foreign_runs.len(), 2);
    let (observed, proposed) = manager_b
        .collect_due_runs(Utc::now())?
        .into_iter()
        .find(|(record, _)| record.id == automation.id)
        .context("due proposal with two blockers")?;
    assert!(
        manager_b
            .claim_scheduled_run(&observed, proposed, &store_b)?
            .is_none(),
        "two foreign runs hold the schedule"
    );

    let settled_first = manager_b.settle_owner_lost_run(&automation.id, &first.id, None)?;
    assert_eq!(settled_first.status, AutomationRunStatus::Failed);
    let remaining = manager_b.get_automation_view(&automation.id)?;
    assert_eq!(remaining.blocking_foreign_runs.len(), 1);
    assert_eq!(remaining.blocking_foreign_runs[0].run_id, second.id);
    let reason = remaining
        .schedule_block_reason
        .as_deref()
        .context("remaining blocker reason")?;
    assert!(reason.contains(&second.id), "{reason}");
    assert!(!reason.contains(&first.id), "{reason}");
    let block_state = manager_b.read_missed_state(&automation.id)?;
    let block = block_state
        .schedule_block
        .as_ref()
        .context("persisted remaining blocker")?;
    assert_eq!(block.blocking_runs.len(), 1);
    assert_eq!(block.blocking_runs[0].run_id, second.id);

    let (observed, proposed) = manager_b
        .collect_due_runs(Utc::now())?
        .into_iter()
        .find(|(record, _)| record.id == automation.id)
        .context("due proposal with one blocker")?;
    assert!(
        manager_b
            .claim_scheduled_run(&observed, proposed, &store_b)?
            .is_none(),
        "the second unfinished foreign run still holds the schedule"
    );
    assert_eq!(
        manager_b
            .list_runs(&automation.id, None)?
            .into_iter()
            .filter(|run| matches!(
                run.status,
                AutomationRunStatus::Queued | AutomationRunStatus::Running
            ))
            .count(),
        1,
        "still only the remaining foreign run is unfinished"
    );

    let settled_second = manager_b.settle_owner_lost_run(&automation.id, &second.id, None)?;
    assert_eq!(settled_second.status, AutomationRunStatus::Failed);
    let cleared = manager_b.get_automation_view(&automation.id)?;
    assert!(cleared.blocking_foreign_runs.is_empty());
    assert!(cleared.schedule_block_reason.is_none());
    assert!(
        manager_b
            .read_missed_state(&automation.id)?
            .schedule_block
            .is_none()
    );
    let (observed, proposed) = manager_b
        .collect_due_runs(Utc::now())?
        .into_iter()
        .find(|(record, _)| record.id == automation.id)
        .context("due proposal after both settlements")?;
    let claimed = manager_b
        .claim_scheduled_run(&observed, proposed, &store_b)?
        .context("schedule fires after both foreign runs settle")?;
    let unfinished: Vec<_> = manager_b
        .list_runs(&automation.id, None)?
        .into_iter()
        .filter(|run| {
            matches!(
                run.status,
                AutomationRunStatus::Queued | AutomationRunStatus::Running
            )
        })
        .collect();
    assert_eq!(unfinished.len(), 1, "no overlapping scheduled run");
    assert_eq!(unfinished[0].id, claimed.id);
    Ok(())
}

#[test]
fn stale_enqueue_receipt_never_overwrites_owner_lost_settlement() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store_a = root.path().join("store-a");
    fs::create_dir_all(&store_a)?;
    let scope_a = crate::task_manager::test_execution_scope("stale-scope-a");
    crate::task_manager::record_dead_test_owner(&store_a, &scope_a)?;
    let scope_b = crate::task_manager::test_execution_scope("stale-scope-b");

    let mut manager_a = AutomationManager::open(root.path().join("automations"))?;
    manager_a.execution_scope = Some(scope_a.clone());
    let mut automation = fixture_due_automation(&manager_a, "stale-receipt", 1);
    automation.execution_scope = Some(scope_a.clone());
    manager_a.save_automation(&automation)?;
    let mut run = new_run_record(&automation.id, Utc::now(), Utc::now());
    bind_run_dispatch(&mut run, &automation, &store_a, true)?;
    manager_a.save_run(&run)?;
    // Snapshot an old dispatcher still holds while its enqueue await resumes.
    let mut stale = run.clone();
    stale.status = AutomationRunStatus::Running;
    stale.error = None;
    stale.ended_at = None;
    stale.dispatch.as_mut().expect("dispatch").accepted = true;

    let mut manager_b = AutomationManager::open(root.path().join("automations"))?;
    manager_b.execution_scope = Some(scope_b.clone());
    manager_b.adopt_automation_if(&automation.id, None)?;
    let settled = manager_b.settle_owner_lost_run(&automation.id, &run.id, None)?;
    assert_eq!(settled.status, AutomationRunStatus::Failed);
    assert_eq!(settled.error.as_deref(), Some(AUTOMATION_OWNER_LOST_REASON));

    manager_a.finish_scheduled_run(&stale, Utc::now())?;
    let stored = manager_a
        .list_runs(&automation.id, None)?
        .into_iter()
        .find(|candidate| candidate.id == run.id)
        .context("settled run still listed")?;
    assert_eq!(stored.status, AutomationRunStatus::Failed);
    assert_eq!(
        stored.error.as_deref(),
        Some(AUTOMATION_OWNER_LOST_REASON),
        "a late dispatcher receipt must not overwrite the settlement"
    );
    Ok(())
}

#[tokio::test]
async fn active_foreign_dispatch_blocks_settlement_and_new_scheduled_runs() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store_a = root.path().join("store-a");
    let store_b = root.path().join("store-b");
    fs::create_dir_all(&store_a)?;
    fs::create_dir_all(&store_b)?;
    let receipts = root.path().join("executions");
    let tasks = fixture_tasks(&root.path().join("tasks"), &receipts).await?;
    let scope_b = crate::task_manager::test_execution_scope("busy-scope-b");

    let mut manager_a = AutomationManager::open(root.path().join("automations"))?;
    manager_a.bind_task_manager(&tasks)?;
    let scope_a = manager_a.execution_scope().context("scope a")?.to_owned();
    let mut automation = fixture_due_automation(&manager_a, "busy-dispatch", 1);
    automation.execution_scope = Some(scope_a);
    manager_a.save_automation(&automation)?;
    let shared_a = Arc::new(Mutex::new(manager_a));

    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let release_rx = Arc::new(tokio::sync::Mutex::new(Some(release_rx)));
    let tick = tokio::spawn({
        let shared_a = Arc::clone(&shared_a);
        let tasks = tasks.clone();
        let mut entered_tx = Some(entered_tx);
        async move {
            scheduler_tick_with(&shared_a, &tasks.data_dir(), move |mut run| {
                let tasks = tasks.clone();
                let entered_tx = entered_tx.take();
                let release_rx = Arc::clone(&release_rx);
                async move {
                    if let Some(entered_tx) = entered_tx {
                        let _ = entered_tx.send(run.clone());
                    }
                    if let Some(release_rx) = release_rx.lock().await.take() {
                        let _ = release_rx.await;
                    }
                    enqueue_run_task(&mut run, &tasks).await;
                    run
                }
            })
            .await
        }
    });
    let claimed = tokio::time::timeout(std::time::Duration::from_secs(5), entered_rx)
        .await
        .context("first enqueue did not start")?
        .context("enqueue signal")?;
    let run_a_path = shared_a.lock().await.run_path(&claimed)?;
    let before = fs::read(&run_a_path)?;

    let mut manager_b = AutomationManager::open(root.path().join("automations"))?;
    manager_b.execution_scope = Some(scope_b.clone());
    manager_b.adopt_automation_if(&automation.id, None)?;
    let mut due_now = manager_b.get_automation(&automation.id)?;
    due_now.next_run_at = Some(Utc::now() - Duration::minutes(1));
    manager_b.save_automation(&due_now)?;

    let error = manager_b
        .settle_owner_lost_run(&automation.id, &claimed.id, None)
        .expect_err("active dispatch protects the in-flight run");
    assert!(
        error.to_string().contains("dispatcher is busy"),
        "unexpected error: {error}"
    );
    assert_eq!(
        fs::read(&run_a_path)?,
        before,
        "an active dispatch run stays untouched"
    );

    // The second runtime's scheduler cannot race the held dispatch lock to
    // start an overlapping scheduled occurrence.
    let shared_b = Arc::new(Mutex::new(manager_b));
    scheduler_tick_with(&shared_b, &store_b, |_run| async {
        panic!("second runtime must not dispatch while the first is active")
    })
    .await?;
    assert!(fixture_executions(&receipts).is_empty());
    assert_eq!(
        shared_b.lock().await.list_runs(&automation.id, None)?.len(),
        1,
        "no second scheduled run was claimed"
    );

    let _ = release_tx.send(());
    tick.await.context("scheduler task join")??;
    let task_id = claimed.task_id.clone().context("claimed task id")?;
    let task = crate::task_manager::wait_for_terminal_state(
        &tasks,
        &task_id,
        std::time::Duration::from_secs(10),
    )
    .await?;
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(fixture_executions(&receipts), vec![task_id.clone()]);
    let stored = shared_a.lock().await.list_runs(&automation.id, None)?;
    assert_eq!(stored.len(), 1, "one run only");
    assert!(matches!(
        stored[0].status,
        AutomationRunStatus::Queued | AutomationRunStatus::Running | AutomationRunStatus::Completed
    ));
    assert!(stored[0].error.is_none());
    assert!(
        stored[0]
            .dispatch
            .as_ref()
            .is_some_and(|dispatch| dispatch.accepted)
    );
    Ok(())
}

struct TwoRuntimes {
    root: tempfile::TempDir,
    automation: AutomationRecord,
    run: AutomationRunRecord,
    run_path: PathBuf,
    adopter: AutomationManager,
}

fn run_owned_by_another_runtime(
    root: tempfile::TempDir,
    owner: &SharedTaskManager,
) -> Result<TwoRuntimes> {
    let mut manager_a = AutomationManager::open(root.path().join("automations"))?;
    manager_a.bind_task_manager(owner)?;
    let mut automation = fixture_due_automation(&manager_a, "two-runtimes", 1);
    automation.execution_scope = Some(owner.execution_scope().to_owned());
    manager_a.save_automation(&automation)?;
    let proposed = manager_a.collect_due_runs(Utc::now())?.remove(0);
    let run = manager_a
        .claim_scheduled_run(&proposed.0, proposed.1, &owner.data_dir())?
        .context("claim under the first runtime")?;
    let run_path = manager_a.run_path(&run)?;
    let mut adopter = AutomationManager::open(root.path().join("automations"))?;
    adopter.execution_scope = Some(crate::task_manager::test_execution_scope("adopter"));
    let automation = adopter.adopt_automation_if(&automation.id, None)?;
    Ok(TwoRuntimes {
        root,
        automation,
        run,
        run_path,
        adopter,
    })
}

#[tokio::test]
async fn settlement_refuses_a_run_whose_owner_lives_in_another_runtime() -> Result<()> {
    let root = tempfile::tempdir()?;
    let owner = fixture_tasks(&root.path().join("tasks-a"), &root.path().join("ran")).await?;
    let fixture = run_owned_by_another_runtime(root, &owner)?;
    let before = fs::read(&fixture.run_path)?;
    let revision = fixture
        .adopter
        .get_automation(&fixture.automation.id)?
        .revision;

    let error = fixture
        .adopter
        .settle_owner_lost_run(&fixture.automation.id, &fixture.run.id, None)
        .expect_err("the owner still holds its execution lease");
    assert!(error.to_string().contains("still running"), "{error}");
    assert_eq!(fs::read(&fixture.run_path)?, before);
    assert_eq!(
        fixture
            .adopter
            .get_automation(&fixture.automation.id)?
            .revision,
        revision
    );
    assert_eq!(
        fixture
            .adopter
            .get_automation_view(&fixture.automation.id)?
            .blocking_foreign_runs
            .len(),
        1,
        "the refused run is still reported"
    );
    assert!(
        fixture
            .adopter
            .delete_automation(&fixture.automation.id)
            .is_err()
    );
    owner.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn settlement_after_the_other_runtime_exits_restores_schedule_and_delete() -> Result<()> {
    let root = tempfile::tempdir()?;
    let owner = fixture_tasks(&root.path().join("tasks-a"), &root.path().join("ran")).await?;
    let fixture = run_owned_by_another_runtime(root, &owner)?;
    let (id, run_id) = (&fixture.automation.id, &fixture.run.id);
    assert!(
        fixture
            .adopter
            .settle_owner_lost_run(id, run_id, None)
            .is_err()
    );
    owner.shutdown_and_wait().await?;
    drop(owner);

    let settled = fixture.adopter.settle_owner_lost_run(id, run_id, None)?;
    assert_eq!(settled.status, AutomationRunStatus::Failed);
    assert_eq!(settled.error.as_deref(), Some(AUTOMATION_OWNER_LOST_REASON));

    let mut due = fixture.adopter.get_automation(id)?;
    due.next_run_at = Some(Utc::now() - Duration::minutes(1));
    fixture.adopter.save_automation(&due)?;
    let (observed, proposed) = fixture.adopter.collect_due_runs(Utc::now())?.remove(0);
    let store_b = fixture.root.path().join("tasks-b");
    fs::create_dir_all(&store_b)?;
    let mut fired = fixture
        .adopter
        .claim_scheduled_run(&observed, proposed, &store_b)?
        .context("the schedule fires after settlement")?;
    fired.status = AutomationRunStatus::Completed;
    fired.ended_at = Some(Utc::now());
    fixture.adopter.save_run(&fired)?;
    fixture.adopter.delete_automation(id)?;
    Ok(())
}

fn bound_task_fixture(fixture: &TwoRuntimes, status: TaskStatus) -> Result<serde_json::Value> {
    let dispatch = fixture.run.dispatch.as_ref().context("dispatch")?;
    Ok(serde_json::json!({
        "schema_version": 1,
        "id": fixture.run.task_id,
        "prompt": dispatch.request.prompt,
        "model": "fixture",
        "workspace": fixture.root.path(),
        "mode": "agent",
        "allow_shell": false,
        "trust_mode": false,
        "auto_approve": false,
        "tool_calls": [],
        "timeline": [],
        "status": status,
        "created_at": Utc::now(),
        "execution_scope": dispatch.execution_scope,
    }))
}

#[tokio::test]
async fn settlement_refuses_a_queued_task_that_can_resume_after_restart() -> Result<()> {
    let root = tempfile::tempdir()?;
    let receipts = root.path().join("ran");
    let store = root.path().join("tasks-a");
    let owner = fixture_tasks(&store, &receipts).await?;
    let fixture = run_owned_by_another_runtime(root, &owner)?;
    owner.shutdown_and_wait().await?;
    drop(owner);

    let task_id = fixture.run.task_id.as_deref().context("bound task")?;
    let task_path = store.join("tasks").join(format!("{task_id}.json"));
    let task = bound_task_fixture(&fixture, TaskStatus::Queued)?;
    fs::write(&task_path, serde_json::to_vec(&task)?)?;
    let before = fs::read(&fixture.run_path)?;
    let (id, run_id) = (&fixture.automation.id, &fixture.run.id);
    for result in [
        fixture.adopter.settle_owner_lost_run(id, run_id, None),
        fixture.adopter.settle_confirmed_lost_run(id, run_id, None),
    ] {
        let error = result.expect_err("queued work is still executable");
        assert!(error.to_string().contains("still queued"), "{error}");
        assert!(!error.is::<RunOwnerUnverified>());
        assert_eq!(fs::read(&fixture.run_path)?, before);
    }
    assert!(fixture.adopter.delete_automation(id).is_err());

    let restarted = fixture_tasks(&store, &receipts).await?;
    let finished = crate::task_manager::wait_for_terminal_state(
        &restarted,
        task_id,
        std::time::Duration::from_secs(10),
    )
    .await?;
    assert_eq!(finished.status, TaskStatus::Completed);
    assert_eq!(fixture_executions(&receipts), vec![task_id.to_owned()]);
    restarted.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn settlement_refuses_when_the_owner_cannot_be_determined() -> Result<()> {
    let root = tempfile::tempdir()?;
    let owner = fixture_tasks(&root.path().join("tasks-a"), &root.path().join("ran")).await?;
    let fixture = run_owned_by_another_runtime(root, &owner)?;
    let store = owner.data_dir();
    owner.shutdown_and_wait().await?;
    drop(owner);
    let refuse = |expected: &str| -> Result<()> {
        let before = fs::read(&fixture.run_path)?;
        let error = fixture
            .adopter
            .settle_owner_lost_run(&fixture.automation.id, &fixture.run.id, None)
            .expect_err("uncertain ownership is not proof of death");
        let message = error.to_string();
        assert!(message.contains("owner cannot be determined"), "{message}");
        assert!(message.contains(expected), "{message}");
        assert!(!error.is::<RunOwnerUnverified>());
        let confirmed = fixture
            .adopter
            .settle_confirmed_lost_run(&fixture.automation.id, &fixture.run.id, None)
            .expect_err("confirmation cannot override conflicting or incomplete records");
        assert!(confirmed.to_string().contains(expected), "{confirmed}");
        assert_eq!(fs::read(&fixture.run_path)?, before);
        Ok(())
    };

    let task_id = fixture.run.task_id.clone().context("bound task")?;
    let dispatch = fixture.run.dispatch.clone().context("dispatch")?;
    let scope = dispatch.execution_scope.clone().context("scope")?;
    let mut task = bound_task_fixture(&fixture, TaskStatus::Running)?;
    task["execution_generation"] = "0".repeat(32).into();
    let task_path = store.join("tasks").join(format!("{task_id}.json"));
    fs::write(&task_path, serde_json::to_vec(&task)?)?;
    refuse("running task")?;
    task["execution_generation"] =
        crate::task_manager::record_dead_test_owner(&store, &scope)?.into();
    fs::write(&task_path, serde_json::to_vec(&task)?)?;

    let owners = store.join("execution-owners");
    let parked = store.join("parked-owners");
    fs::rename(&owners, &parked)?;
    refuse("no ownership records")?;
    assert!(!owners.exists(), "the check creates nothing in the store");
    fs::create_dir(&owners)?;
    refuse("no record of it")?;
    fs::remove_dir(&owners)?;
    fs::rename(&parked, &owners)?;

    let settled =
        fixture
            .adopter
            .settle_owner_lost_run(&fixture.automation.id, &fixture.run.id, None)?;
    assert_eq!(settled.status, AutomationRunStatus::Failed);
    Ok(())
}

#[tokio::test]
async fn a_person_can_settle_a_run_whose_store_is_gone_but_never_a_live_one() -> Result<()> {
    let root = tempfile::tempdir()?;
    let owner = fixture_tasks(&root.path().join("tasks-a"), &root.path().join("ran")).await?;
    let fixture = run_owned_by_another_runtime(root, &owner)?;
    let (id, run_id) = (&fixture.automation.id, &fixture.run.id);

    let before = fs::read(&fixture.run_path)?;
    let live = fixture
        .adopter
        .settle_confirmed_lost_run(id, run_id, None)
        .expect_err("confirmation never overrides a live owner");
    assert!(live.to_string().contains("still running"), "{live}");
    assert!(!live.is::<RunOwnerUnverified>());
    assert_eq!(fs::read(&fixture.run_path)?, before);

    let store = owner.data_dir();
    owner.shutdown_and_wait().await?;
    drop(owner);
    fs::remove_dir_all(&store)?;

    let refused = fixture
        .adopter
        .settle_owner_lost_run(id, run_id, None)
        .expect_err("a missing store is not proof");
    assert!(refused.is::<RunOwnerUnverified>(), "{refused}");
    assert_eq!(fs::read(&fixture.run_path)?, before);
    assert!(fixture.adopter.delete_automation(id).is_err());

    let settled = fixture
        .adopter
        .settle_confirmed_lost_run(id, run_id, None)?;
    assert_eq!(settled.status, AutomationRunStatus::Failed);
    assert_eq!(settled.error.as_deref(), Some(AUTOMATION_OWNER_LOST_REASON));

    let mut due = fixture.adopter.get_automation(id)?;
    due.next_run_at = Some(Utc::now() - Duration::minutes(1));
    fixture.adopter.save_automation(&due)?;
    assert_eq!(fixture.adopter.collect_due_runs(Utc::now())?.len(), 1);
    fixture.adopter.delete_automation(id)?;
    Ok(())
}
