use super::*;
use codewhale_engine::fleet::{
    executor::{FleetExecutor, configured_codewhale_binary},
    store::{FleetScope, resolve_selected_fleet},
    task_spec::FleetTaskSpecDocument,
};
use codewhale_protocol::fleet::{
    FleetRetryPolicy, FleetRunId, FleetTaskSpec, FleetTaskWorkerProfile, FleetWorkspaceRequirements,
};
use std::{path::Path, time::Duration};

pub(super) fn project_ready(workspace: &Path) -> anyhow::Result<()> {
    FleetManager::require_workspace_trust(workspace)?;
    anyhow::ensure!(
        !resolve_selected_fleet(workspace)?
            .is_some_and(|fleet| fleet.scope == FleetScope::Workspace),
        "The workspace selects a Fleet. Use its approved members."
    );
    Ok(())
}

fn worker(route: &Route) -> FleetTaskWorkerProfile {
    match route {
        Route::Native {
            provider, model, ..
        } => FleetTaskWorkerProfile {
            provider: Some(provider.clone()),
            model: Some(model.clone()),
            route_version: Some(1),
            ..Default::default()
        },
        Route::External { id, transport } => FleetTaskWorkerProfile {
            external_agent: Some(id.clone()),
            external_agent_transport: transport.clone(),
            ..Default::default()
        },
    }
}

fn document(
    plan: &Plan,
    locale: Locale,
    created: &mut Vec<PathBuf>,
) -> anyhow::Result<FleetTaskSpecDocument> {
    project_ready(&plan.workspace)?;
    let batch = uuid::Uuid::new_v4().simple().to_string();
    let mut tasks = Vec::new();
    for (i, route) in plan.routes.iter().enumerate() {
        let id = format!("ask-{}-{}", &batch[..12], i + 1);
        let root =
            crate::tui::worktree_manager::comparison_checkout(&plan.workspace, &plan.base, &id)?;
        created.push(root.clone());
        anyhow::ensure!(
            crate::tui::worktree_manager::comparison_base(&plan.workspace.join(&root))?
                == plan.base,
            "Review the current base again"
        );
        tasks.push(FleetTaskSpec {
            id,
            name: route.label(),
            description: None,
            objective: None,
            instructions: plan.draft.clone(),
            worker: Some(worker(route)),
            workspace: Some(FleetWorkspaceRequirements {
                root: Some(root),
                ..Default::default()
            }),
            input_files: Vec::new(),
            context: Vec::new(),
            budget: None,
            tags: Vec::new(),
            expected_artifacts: Vec::new(),
            scorer: None,
            retry_policy: Some(FleetRetryPolicy {
                max_attempts: 1,
                ..Default::default()
            }),
            alert_policy: None,
            timeout_seconds: None,
            metadata: Default::default(),
        });
    }
    Ok(FleetTaskSpecDocument {
        name: Some(format!(
            "{} · {}",
            tr(locale, MessageId::AskSeveral),
            &plan.base[..12]
        )),
        labels: [("comparison_base".into(), plan.base.clone())].into(),
        security_policy: None,
        workers: Vec::new(),
        tasks,
        usage_ceiling: None,
    })
}

#[derive(Debug)]
struct RetainedCheckouts(Vec<String>);

impl std::fmt::Display for RetainedCheckouts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "/worktree · {}", self.0.join(", "))
    }
}

fn prepare(
    plan: Plan,
    locale: Locale,
    config: Config,
    max: usize,
) -> anyhow::Result<(FleetManager, FleetRunId, FleetExecutor, usize)> {
    let mut created = Vec::new();
    prepare_run(&plan, locale, config, max, &mut created).map_err(|err| {
        let retained = rollback(&plan, created);
        if retained.is_empty() {
            err
        } else {
            err.context(RetainedCheckouts(retained))
        }
    })
}

fn rollback(plan: &Plan, created: Vec<PathBuf>) -> Vec<String> {
    created
        .into_iter()
        .filter(|path| {
            crate::tui::worktree_manager::rollback_comparison_checkout(
                &plan.workspace,
                &plan.base,
                path,
            )
            .is_err()
        })
        .map(|path| path.display().to_string())
        .collect()
}

fn prepare_run(
    plan: &Plan,
    locale: Locale,
    config: Config,
    max: usize,
    created: &mut Vec<PathBuf>,
) -> anyhow::Result<(FleetManager, FleetRunId, FleetExecutor, usize)> {
    let identity = config
        .active_provider_identity()
        .map_err(anyhow::Error::msg)?;
    let cap = config
        .max_subagents_for_provider(&identity)
        .min(max)
        .min(plan.routes.len());
    anyhow::ensure!(cap > 0, "Fleet is disabled");
    let workspace = plan.workspace.clone();
    let sessions = codewhale_engine::session_manager::default_sessions_dir()?;
    let doc = document(plan, locale, created)?;
    let prepared = FleetManager::prepare_one_off_run(&workspace, &config, doc)?;
    let coordination = codewhale_engine::tools::subagent::new_shared_subagent_manager_with_timeout(
        workspace.clone(),
        cap,
        config
            .max_admitted_subagents_for_provider(&identity)
            .max(cap),
        Duration::from_secs(config.subagent_heartbeat_timeout_secs_for_provider(&identity)),
        config.launch_concurrency_for_provider(&identity),
    );
    let fleet = config.fleet_config();
    let manager = FleetManager::open(&workspace)?
        .with_exec_config(fleet.exec.clone())
        .with_fleet_config(fleet)
        .with_sub_agent_manager(coordination)
        .with_route_config(config);
    let executor = FleetExecutor::new(&workspace).with_sessions_dir(sessions);
    let report = manager.create_prepared_cli_run(prepared, cap)?;
    Ok((manager, report.run_id, executor, cap))
}

pub(super) fn dispatch(
    app: &mut App,
    config: &Config,
    engine: &EngineHandle,
    plan: Plan,
) -> Result<(), &'static str> {
    let started = dispatch_completion_permit(app)?;
    let finished = dispatch_completion_permit(app)?;
    let config = config.clone();
    let max = app.max_subagents;
    let locale = app.ui_locale;
    let draft = plan.draft.clone();
    let expected = plan.routes.len();
    let workspace = plan.workspace.clone();
    let session = plan.session.clone();
    let origin = engine.clone();
    app.show_command_result(
        app.tr(MessageId::FleetResultQueued).into_owned(),
        StatusToastLevel::Info,
    );
    tokio::spawn(async move {
        let same = move |app: &App, engine: &EngineHandle| {
            app.workspace == workspace
                && app.current_session_id == session
                && engine.tx_op.same_channel(&origin.tx_op)
        };
        let (manager, run, executor, cap) =
            match owner_work(move || prepare(plan, locale, config, max)).await {
                Ok(ready) => ready,
                Err(reason) => {
                    started.send(Box::new(move |app, engine, _| {
                        if same(app, engine) {
                            if let Some(paths) = reason.downcast_ref::<RetainedCheckouts>() {
                                app.show_command_result(paths.to_string(), StatusToastLevel::Error);
                            } else {
                                error(app, reason);
                            }
                        }
                        Ok(())
                    }));
                    return;
                }
            };
        let id = run.0.clone();
        let at_start = same.clone();
        started.send(Box::new(move |app, engine, _| {
            if at_start(app, engine) {
                if app.view_stack.is_empty() {
                    app.view_stack.push(
                        crate::tui::views::fleet_missions::FleetMissionsView::with_mission(
                            app.workspace.clone(),
                            app.ui_locale,
                            app.fleet_board.clone(),
                            app.fleet_coordination_mode,
                            Some(id),
                        ),
                    );
                } else {
                    app.show_command_result(format!("Fleet · {id}"), StatusToastLevel::Info);
                }
                app.needs_redraw = true;
            }
            Ok(())
        }));
        let result = match manager
            .run_to_completion(
                &run,
                cap,
                executor,
                &configured_codewhale_binary(),
                None,
                Duration::from_secs(1),
            )
            .await
        {
            Ok((status, _))
                if status.completed == expected && status.failed == 0 && status.cancelled == 0 =>
            {
                owner_work(move || {
                    let ledger = manager.rebuild_state()?;
                    Ok(ledger.runs.get(&run.0).is_some_and(|row| {
                        crate::fleet_results::comparison_delivered(&ledger, row, expected)
                    }))
                })
                .await
            }
            Ok(_) => Ok(false),
            Err(reason) => Err(reason),
        };
        finished.send(Box::new(move |app, engine, _| {
            if same(app, engine) {
                match result {
                    Ok(true) => {
                        if app.input == draft {
                            app.clear_input_recoverable();
                        }
                        app.show_command_result(
                            format!("Fleet · {}", app.tr(MessageId::FleetResultFinished)),
                            StatusToastLevel::Success,
                        );
                    }
                    Ok(false) => message(app, MessageId::FleetResultRetryTask),
                    Err(reason) => error(app, reason),
                }
                app.needs_redraw = true;
            }
            Ok(())
        }));
    });
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fixture(home: &crate::test_support::SealedHome) -> anyhow::Result<Plan> {
        let workspace = home.home().join("sample");
        crate::test_support::trust_workspace(&workspace);
        let workspace = workspace.canonicalize()?;
        for args in [
            &["init", "-b", "main"][..],
            &["config", "user.email", "agent@test.invalid"],
            &["config", "user.name", "Test"],
            &["commit", "--allow-empty", "-m", "start"],
        ] {
            let output = codewhale_dependencies::Git::review_base(&workspace)?
                .args(args)
                .output()?;
            anyhow::ensure!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let base = crate::tui::worktree_manager::comparison_base(&workspace)?;
        Ok(Plan {
            workspace: workspace.clone(),
            session: None,
            draft: "draft-marker".into(),
            base,
            routes: ["codex", "claude"]
                .map(|id| Route::External {
                    id: id.into(),
                    transport: Some("cli".into()),
                })
                .to_vec(),
        })
    }

    #[test]
    fn setup_failure_removes_only_new_unchanged_worktrees() -> anyhow::Result<()> {
        use crate::tui::worktree_manager::comparison_checkout;
        let home = crate::test_support::SealedHome::new();
        let mut plan = fixture(&home)?;
        let workspace = plan.workspace.clone();
        let first = comparison_checkout(&workspace, &plan.base, "ask-first")?;
        let second = comparison_checkout(&workspace, &plan.base, "ask-second")?;
        std::fs::write(workspace.join(&second).join("keep.txt"), "local edit")?;
        assert!(comparison_checkout(&workspace, &plan.base, "ask-second").is_err());
        assert_eq!(
            rollback(&plan, vec![first.clone(), second.clone()]),
            [second.display().to_string()]
        );
        assert!(!workspace.join(first).exists());
        assert_eq!(
            std::fs::read_to_string(workspace.join(&second).join("keep.txt"))?,
            "local edit"
        );
        plan.routes.truncate(1);
        let err = prepare(plan, Locale::En, Config::default(), 2)
            .err()
            .unwrap();
        assert!(err.to_string().contains("at least two"), "{err}");
        assert_eq!(workspace.join(".cw-worktrees").read_dir()?.count(), 1);
        assert!(workspace.join(second).exists());
        Ok(())
    }

    #[tokio::test]
    async fn isolated_workers_receive_the_same_draft_once_and_report_separately()
    -> anyhow::Result<()> {
        let home = crate::test_support::SealedHome::new();
        let plan = fixture(&home)?;
        let executable = home.home().join("worker-fixture");
        std::fs::write(
            &executable,
            r#"#!/bin/sh
set -eu
case "$PWD" in */.cw-worktrees/ask-*) ;; *) exit 20 ;; esac
case "$*" in *"--permission-mode plan"*"draft-marker"*) ;; *) exit 21 ;; esac
printf '{"type":"metadata","meta":{"receipt_kind":"terminal","external_agent":"%s","visible_final_answer_chars":14,"visible_final_answer_excerpt":"result from %s"}}\n' "$2" "$2"
printf '%s\n' '{"type":"done"}'
"#,
        )?;
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700))?;
        let (manager, run_id, executor, cap) = prepare(plan, Locale::En, Config::default(), 2)?;
        tokio::time::timeout(
            Duration::from_secs(25),
            manager.run_to_completion(
                &run_id,
                cap,
                executor,
                executable.to_str().unwrap(),
                None,
                Duration::from_millis(50),
            ),
        )
        .await??;
        let mut state = manager.rebuild_state()?;
        let run = &state.runs[&run_id.0];
        assert_eq!(run.task_specs.len(), 2);
        let report = crate::fleet_results::render(
            &state,
            run,
            &codewhale_command_contract::fleet_lane::FleetReview {
                page: None,
                kind: codewhale_command_contract::fleet_lane::FleetReviewKind::Select,
                run_id: Some(run.id.0.clone()),
                task: None,
                details: true,
            },
            Locale::En,
        )?;
        let mut roots = BTreeSet::new();
        for task in &run.task_specs {
            assert!(roots.insert(task.workspace.as_ref().unwrap().root.as_ref().unwrap()));
            assert_eq!(task.instructions, "draft-marker");
            assert_eq!(
                state.task_result(&run.id, &task.id).unwrap().attempt,
                Some(1)
            );
        }
        for agent in ["codex", "claude"] {
            assert_eq!(
                report.matches(&format!("result from {agent}")).count(),
                1,
                "{report}"
            );
        }
        assert!(crate::fleet_results::comparison_delivered(&state, run, 2));
        assert!(!crate::fleet_results::comparison_delivered(&state, run, 3));
        state.latest_events.clear();
        assert!(!crate::fleet_results::comparison_delivered(&state, run, 2));
        Ok(())
    }
}
