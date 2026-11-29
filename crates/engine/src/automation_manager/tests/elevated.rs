use super::*;

fn elevated_due(
    manager: &AutomationManager,
    id: &str,
    allow_shell: Option<bool>,
    trust_mode: Option<bool>,
    auto_approve: Option<bool>,
) -> AutomationRecord {
    let mut automation =
        automation_record_with_settings(None, allow_shell, trust_mode, auto_approve);
    automation.id = id.to_owned();
    automation.created_at = Utc::now() - Duration::hours(2);
    automation.updated_at = Utc::now() - Duration::minutes(5);
    automation.next_run_at = Some(Utc::now() - Duration::minutes(1));
    manager.save_automation(&automation).expect("save fixture");
    automation
}

#[tokio::test]
async fn saved_automation_with_elevated_settings_is_paused_once_and_never_dispatched() -> Result<()>
{
    let root = tempfile::tempdir()?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let variants = [
        ("auto", None, None, Some(true)),
        ("trust", None, Some(true), None),
        ("shell", Some(true), None, None),
        ("all", Some(true), Some(true), Some(true)),
    ];
    let mut saved = Vec::new();
    for (id, allow_shell, trust_mode, auto_approve) in variants {
        saved.push(elevated_due(
            &manager,
            id,
            allow_shell,
            trust_mode,
            auto_approve,
        ));
    }
    let safe = fixture_due_automation(&manager, "safe", 1);
    let shared = Arc::new(Mutex::new(manager));
    let dispatched = Arc::new(std::sync::Mutex::new(Vec::new()));
    let tasks_root = root.path().join("tasks");
    fs::create_dir_all(&tasks_root)?;

    let tick = |shared: Arc<Mutex<AutomationManager>>,
                dispatched: Arc<std::sync::Mutex<Vec<String>>>| {
        let tasks_root = tasks_root.clone();
        async move {
            scheduler_tick_with(&shared, &tasks_root, move |run| {
                let dispatched = dispatched.clone();
                async move {
                    dispatched.lock().unwrap().push(run.automation_id.clone());
                    run
                }
            })
            .await
        }
    };
    tick(shared.clone(), dispatched.clone()).await?;
    assert_eq!(*dispatched.lock().unwrap(), vec![safe.id.clone()]);

    let after_first: Vec<_> = {
        let manager = shared.lock().await;
        saved
            .iter()
            .map(|before| {
                let after = manager.get_automation(&before.id).expect("stored record");
                assert_eq!(after.status, AutomationStatus::Paused, "{}", before.id);
                assert_eq!(after.next_run_at, None, "{}", before.id);
                assert_eq!(after.allow_shell, before.allow_shell, "{}", before.id);
                assert_eq!(after.trust_mode, before.trust_mode, "{}", before.id);
                assert_eq!(after.auto_approve, before.auto_approve, "{}", before.id);
                assert_eq!(after.revision, before.revision + 1, "{}", before.id);
                assert!(manager.list_runs(&before.id, None).unwrap().is_empty());
                after
            })
            .collect()
    };

    dispatched.lock().unwrap().clear();
    tick(shared.clone(), dispatched.clone()).await?;
    assert!(
        dispatched.lock().unwrap().iter().all(|id| id == &safe.id),
        "a paused automation is not offered to the dispatcher again"
    );
    let manager = shared.lock().await;
    for before in &after_first {
        assert_eq!(
            manager.get_automation(&before.id)?,
            *before,
            "the second tick leaves a paused record untouched"
        );
    }
    Ok(())
}

#[test]
fn listing_shows_an_unswept_elevated_automation_as_paused_with_the_reason() -> Result<()> {
    let root = tempfile::tempdir()?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let elevated = elevated_due(&manager, "elevated", None, None, Some(true));
    let safe = fixture_due_automation(&manager, "safe", 1);

    let listed = manager.list_automation_views()?;
    let view = listed
        .iter()
        .find(|view| view.record.id == elevated.id)
        .expect("listed");
    assert_eq!(view.record.status, AutomationStatus::Paused);
    assert!(!view.scheduled_here);
    assert_eq!(view.paused_reason, Some(ELEVATED_AUTOMATION_PAUSE_REASON));
    assert_eq!(view.record.auto_approve, Some(true));
    let json = serde_json::to_value(view)?;
    assert_eq!(json["status"], "paused");
    assert_eq!(json["paused_reason"], ELEVATED_AUTOMATION_PAUSE_REASON);
    assert_eq!(
        manager.get_automation(&elevated.id)?.status,
        AutomationStatus::Active,
        "reading never rewrites the stored record"
    );
    let single = manager.get_automation_view(&elevated.id)?;
    assert_eq!(single.paused_reason, Some(ELEVATED_AUTOMATION_PAUSE_REASON));

    let safe_view = listed
        .iter()
        .find(|view| view.record.id == safe.id)
        .expect("listed");
    assert_eq!(safe_view.record.status, AutomationStatus::Active);
    assert_eq!(safe_view.paused_reason, None);
    assert!(
        serde_json::to_value(safe_view)?
            .get("paused_reason")
            .is_none()
    );
    Ok(())
}

#[test]
fn elevated_automation_resumes_only_after_its_elevated_settings_are_removed() -> Result<()> {
    let root = tempfile::tempdir()?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let mut elevated = elevated_due(&manager, "elevated", Some(true), Some(true), Some(true));
    elevated.status = AutomationStatus::Paused;
    elevated.next_run_at = None;
    manager.save_automation(&elevated)?;

    let refused = manager
        .resume_automation(&elevated.id)
        .expect_err("resume while elevated is refused");
    assert_eq!(refused.to_string(), ELEVATED_AUTOMATION_PAUSE_REASON);
    let still = manager.get_automation(&elevated.id)?;
    assert_eq!(still.status, AutomationStatus::Paused);
    assert_eq!(still.auto_approve, Some(true));

    let partly_removed = manager.update_automation(
        &elevated.id,
        UpdateAutomationRequest {
            auto_approve: Some(false),
            trust_mode: Some(false),
            ..UpdateAutomationRequest::default()
        },
    )?;
    assert_eq!(partly_removed.status, AutomationStatus::Paused);
    assert_eq!(
        partly_removed.elevated_pause_reason(),
        Some(ELEVATED_AUTOMATION_PAUSE_REASON)
    );
    assert!(manager.resume_automation(&elevated.id).is_err());

    let edited = manager.update_automation(
        &elevated.id,
        UpdateAutomationRequest {
            allow_shell: Some(false),
            ..UpdateAutomationRequest::default()
        },
    )?;
    assert_eq!(edited.status, AutomationStatus::Paused);
    assert_eq!(edited.elevated_pause_reason(), None);
    assert_eq!(
        manager.get_automation_view(&elevated.id)?.paused_reason,
        None
    );

    let resumed = manager.resume_automation(&elevated.id)?;
    assert_eq!(resumed.status, AutomationStatus::Active);
    assert!(resumed.next_run_at.is_some());
    Ok(())
}

#[test]
fn removing_elevated_settings_and_resuming_in_one_edit_is_accepted() -> Result<()> {
    let root = tempfile::tempdir()?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let mut elevated = elevated_due(&manager, "elevated", None, None, Some(true));
    elevated.status = AutomationStatus::Paused;
    elevated.next_run_at = None;
    manager.save_automation(&elevated)?;

    let resumed = manager.update_automation(
        &elevated.id,
        UpdateAutomationRequest {
            auto_approve: Some(false),
            status: Some(AutomationStatus::Active),
            ..UpdateAutomationRequest::default()
        },
    )?;
    assert_eq!(resumed.status, AutomationStatus::Active);
    assert!(resumed.next_run_at.is_some());
    Ok(())
}

#[test]
fn editing_an_elevated_automation_never_leaves_it_active() -> Result<()> {
    let root = tempfile::tempdir()?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let elevated = elevated_due(&manager, "elevated", Some(true), None, None);

    let edited = manager.update_automation(
        &elevated.id,
        UpdateAutomationRequest {
            name: Some("Renamed".into()),
            ..UpdateAutomationRequest::default()
        },
    )?;
    assert_eq!(edited.status, AutomationStatus::Paused);
    assert_eq!(edited.next_run_at, None);
    assert_eq!(edited.allow_shell, Some(true));
    Ok(())
}

#[tokio::test]
async fn queued_run_bound_with_elevated_settings_fails_instead_of_retrying() -> Result<()> {
    let tempdir = tempfile::tempdir()?;
    let task_manager = TaskManager::start_with_executor(
        automation_task_config(tempdir.path().join("tasks")),
        Arc::new(AutomationNoopExecutor),
    )
    .await?;
    let safe = automation_record_with_settings(None, None, None, None);
    let mut run = queued_run_for(&safe);
    bind_run_dispatch(&mut run, &safe, &task_manager.data_dir(), false)?;
    let task_id = run.task_id.clone().expect("task id");
    run.dispatch
        .as_mut()
        .expect("dispatch")
        .request
        .auto_approve = Some(true);

    enqueue_run_task(&mut run, &task_manager).await;

    assert_eq!(run.status, AutomationRunStatus::Failed);
    assert!(run.ended_at.is_some());
    assert!(
        run.error
            .as_deref()
            .is_some_and(|error| error.contains("Full Access, trust or shell")),
        "{:?}",
        run.error
    );
    assert!(task_manager.get_task(&task_id).await.is_err());
    task_manager.shutdown();
    Ok(())
}

#[tokio::test]
async fn run_admitted_with_elevated_settings_before_the_refusal_still_reports_its_task()
-> Result<()> {
    let tempdir = tempfile::tempdir()?;
    let task_manager = TaskManager::start_with_executor(
        automation_task_config(tempdir.path().join("tasks")),
        Arc::new(AutomationNoopExecutor),
    )
    .await?;
    let safe = automation_record_with_settings(None, None, None, None);
    let mut run = queued_run_for(&safe);
    bind_run_dispatch(&mut run, &safe, &task_manager.data_dir(), false)?;
    let task_id = run.task_id.clone().expect("task id");
    {
        let dispatch = run.dispatch.as_mut().expect("dispatch");
        dispatch.request.auto_approve = Some(true);
        dispatch.request.permission_posture = Some("full_access".into());
        task_manager
            .recover_task_admission(dispatch.request.clone(), task_id.clone())
            .await?;
        dispatch.accepted = true;
    }

    enqueue_run_task(&mut run, &task_manager).await;

    assert!(run.error.is_none(), "{:?}", run.error);
    assert_eq!(
        run.thread_id,
        task_manager.get_task(&task_id).await?.thread_id
    );
    task_manager.shutdown();
    Ok(())
}

#[test]
fn removing_settings_from_an_unswept_elevated_automation_keeps_it_paused() -> Result<()> {
    let root = tempfile::tempdir()?;
    let manager = AutomationManager::open_for_test(root.path().join("automations"))?;
    let elevated = elevated_due(&manager, "elevated", Some(true), Some(true), Some(true));
    assert_eq!(
        manager.get_automation(&elevated.id)?.status,
        AutomationStatus::Active
    );

    let edited = manager.update_automation(
        &elevated.id,
        UpdateAutomationRequest {
            allow_shell: Some(false),
            trust_mode: Some(false),
            auto_approve: Some(false),
            ..UpdateAutomationRequest::default()
        },
    )?;
    assert_eq!(edited.status, AutomationStatus::Paused);
    assert_eq!(edited.next_run_at, None);
    assert_eq!(edited.elevated_pause_reason(), None);

    let resumed = manager.resume_automation(&elevated.id)?;
    assert_eq!(resumed.status, AutomationStatus::Active);
    Ok(())
}
