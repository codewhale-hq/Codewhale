use super::tests::{fake_acp_agent, fake_agent_session};
use super::*;
use crate::tui::model_picker::ModelPickerView;
use crate::tui::ui::{
    apply_loaded_session_config_snapshot, apply_model_picker_choice,
    apply_provider_picker_custom_provider, apply_provider_picker_setup_confirmed,
    apply_validated_profile_config, dispatch_user_message, switch_profile, switch_provider,
    validated_profile_default_route,
};
use codewhale_config::ProviderKind;
use codewhale_engine::core::engine::{MockEngineHandle, mock_engine_handle};
use codewhale_engine::core::ops::{Op, TurnSpec};
use codewhale_engine::reasoning_preference::ReasoningEffort;
use codewhale_engine::test_support::{EnvVarGuard, TestEnvLock, lock_test_env};

const KEY: &str = "fixture-mistral-key";

struct Session {
    app: App,
    config: Config,
    engine: MockEngineHandle,
    runtime: Arc<RuntimeThreadManager>,
    config_path: PathBuf,
    _vars: Vec<EnvVarGuard>,
    _dir: tempfile::TempDir,
    _lock: TestEnvLock,
}

impl Session {
    async fn open() -> Self {
        let lock = lock_test_env();
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical root");
        let home = root.join(".codewhale");
        let config_path = home.join("config.toml");
        std::fs::create_dir_all(&home).expect("home");
        let vars = vec![
            EnvVarGuard::set("CODEWHALE_HOME", &home),
            EnvVarGuard::set("CODEWHALE_CONFIG_PATH", &config_path),
            EnvVarGuard::set("DEEPSEEK_CONFIG_PATH", &config_path),
            EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file"),
            EnvVarGuard::set("CODEWHALE_RUNTIME_DIR", root.join("runtime")),
            EnvVarGuard::set(
                codewhale_engine::fleet::agents::CUSTOM_AGENTS_ENV,
                fake_acp_agent(&root),
            ),
            EnvVarGuard::remove("MISTRAL_API_KEY"),
        ];
        let mut config = Config::default();
        config
            .set_provider_api_key_override(
                &config.test_identity_for_kind(ProviderKind::Deepseek),
                Some("fixture-deepseek-key".to_string()),
            )
            .expect("DeepSeek key");
        let session = fake_agent_session(&config, &root).await;
        let runtime = Arc::clone(&session.runtime);
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(&root),
        );
        app.ui_locale = codewhale_localization::Locale::En;
        app.external_agent = Some(session);
        app.add_message(HistoryCell::System {
            content: "said to the agent".to_string(),
        });
        Self {
            app,
            config,
            engine: mock_engine_handle(),
            runtime,
            config_path,
            _vars: vars,
            _dir: dir,
            _lock: lock,
        }
    }

    async fn confirm_mistral_key(&mut self, context_window: Option<u32>) -> bool {
        let identity = self.config.test_identity_for_kind(ProviderKind::Mistral);
        Box::pin(apply_provider_picker_setup_confirmed(
            true,
            &mut self.app,
            &mut self.engine.handle,
            &mut self.config,
            identity,
            KEY.to_string(),
            "mistral-large-latest".to_string(),
            context_window,
            None,
        ))
        .await
    }

    fn thread_id(&self) -> String {
        let session = self.app.external_agent.as_ref().expect("agent session");
        session.thread_id.clone()
    }

    fn transcript(&self) -> String {
        self.app
            .history
            .iter()
            .filter_map(|cell| match cell {
                HistoryCell::System { content } => Some(content.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn assert_left(&self) {
        assert!(self.app.external_agent.is_none());
        let transcript = self.transcript();
        assert!(!transcript.contains("said to the agent"), "{transcript}");
        assert!(
            transcript.contains("Switched back to Codewhale"),
            "{transcript}"
        );
    }

    async fn close(self) {
        let _ = self.runtime.shutdown_and_wait().await;
    }
}

fn on_a_large_stack<F: Future<Output = ()>>(run: impl FnOnce() -> F + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime")
                .block_on(run());
        })
        .expect("test thread")
        .join()
        .expect("test thread panicked");
}

#[test]
fn a_confirmed_key_leaves_the_agent_and_the_next_message_goes_to_the_provider() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        assert!(session.confirm_mistral_key(None).await);
        session.assert_left();
        assert_eq!(session.app.api_provider, ProviderKind::Mistral);

        dispatch_user_message(
            &mut session.app,
            &session.config,
            &session.engine.handle,
            QueuedMessage::new("hello".to_string(), None),
        )
        .await
        .expect("dispatch");
        let mut sent_to = None;
        while let Ok(op) = session.engine.rx_op.try_recv() {
            if let Op::SendMessage(TurnSpec { route, .. }) = op {
                sent_to = Some(route.identity.provider);
            }
        }
        assert_eq!(sent_to, Some(ProviderKind::Mistral));
        session.close().await;
    });
}

#[test]
fn a_partly_saved_setup_keeps_its_warning_after_leaving_the_agent() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        assert!(session.confirm_mistral_key(Some(0)).await);
        session.assert_left();
        let transcript = session.transcript();
        assert!(
            transcript.contains("failed to save context window"),
            "{transcript}"
        );
        session.close().await;
    });
}

#[test]
fn a_profile_switch_leaves_the_agent() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        let next = session.config.clone();
        let route = validated_profile_default_route(&next).expect("profile route");
        apply_validated_profile_config(&mut session.app, &mut session.config, "work", next, &route);
        session.assert_left();
        assert_eq!(session.app.config_profile.as_deref(), Some("work"));
        session.close().await;
    });
}

#[test]
fn a_busy_agent_refuses_a_profile_switch() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        let agent = session.app.external_agent.as_mut().expect("agent session");
        agent.active_turn_id = Some("turn_1".to_string());
        Box::pin(switch_profile(
            &mut session.app,
            &mut session.engine.handle,
            &mut session.config,
            "work".to_string(),
        ))
        .await;
        assert!(session.app.external_agent.is_some());
        assert_eq!(session.app.config_profile, None);
        assert!(
            session
                .app
                .status_toasts
                .iter()
                .any(|toast| toast.text.contains("Wait for the current turn to finish"))
        );
        session.close().await;
    });
}

#[test]
fn choosing_the_model_already_in_use_leaves_the_agent() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        let identity = session
            .config
            .test_identity_for_kind(ProviderKind::Deepseek);
        let model = session.app.model.clone();
        let applied = Box::pin(apply_model_picker_choice(
            &mut session.app,
            &mut session.engine.handle,
            &mut session.config,
            model.clone(),
            Some(identity),
            ReasoningEffort::Auto,
            model,
            ReasoningEffort::Auto,
            false,
        ))
        .await;
        assert!(applied);
        session.assert_left();
        session.close().await;
    });
}

#[test]
fn a_refused_switch_keeps_the_agent() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        let identity = session.config.test_identity_for_kind(ProviderKind::Mistral);
        let switched = Box::pin(switch_provider(
            &mut session.app,
            &mut session.engine.handle,
            &mut session.config,
            identity,
            None,
        ))
        .await;
        assert!(!switched);
        assert!(session.app.external_agent.is_some());
        assert!(session.transcript().contains("said to the agent"));
        session.close().await;
    });
}

#[test]
fn a_busy_agent_refuses_the_change_before_anything_is_saved() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        let agent = session.app.external_agent.as_mut().expect("agent session");
        agent.active_turn_id = Some("turn_1".to_string());
        assert!(!session.confirm_mistral_key(None).await);
        let added = Box::pin(apply_provider_picker_custom_provider(
            &mut session.app,
            &mut session.engine.handle,
            &mut session.config,
            "my_thing".to_string(),
            "https://api.example.com/v1".to_string(),
            Some("vendor/model".to_string()),
            None,
        ))
        .await;
        assert!(!added);
        let saved = std::fs::read_to_string(&session.config_path).unwrap_or_default();
        assert!(!saved.contains("mistral") && !saved.contains("my_thing"));
        assert!(!saved.contains(KEY));
        assert!(session.app.external_agent.is_some());
        assert!(
            session
                .app
                .status_toasts
                .iter()
                .any(|toast| toast.text.contains("Wait for the current turn to finish"))
        );
        session.close().await;
    });
}

#[test]
fn opening_a_saved_conversation_leaves_the_agent_once_it_is_idle() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        let mut saved = codewhale_engine::session_manager::create_saved_session(
            &[codewhale_models::Message {
                role: "user".into(),
                content: vec![codewhale_models::ContentBlock::Text {
                    text: "saved question".to_string(),
                    cache_control: None,
                }],
            }],
            &session.app.model,
            &session.app.workspace,
            0,
            None,
        );
        saved.fleet_coordination_mode = true;
        let next_config = session.config.clone();

        let agent = session.app.external_agent.as_mut().expect("agent session");
        agent.active_turn_id = Some("turn_1".to_string());
        let refused = apply_loaded_session_config_snapshot(
            &mut session.app,
            &mut session.config,
            saved.clone(),
            next_config.clone(),
            false,
        )
        .await;
        assert!(refused.is_err());
        assert!(session.app.external_agent.is_some());
        assert!(session.transcript().contains("said to the agent"));

        let agent = session.app.external_agent.as_mut().expect("agent session");
        agent.active_turn_id = None;
        let loaded = apply_loaded_session_config_snapshot(
            &mut session.app,
            &mut session.config,
            saved,
            next_config,
            false,
        )
        .await;
        assert!(loaded.is_ok());
        assert!(session.app.external_agent.is_none());
        assert_eq!(session.app.api_messages.len(), 1);
        assert!(session.app.fleet_coordination_mode);
        assert!(!session.transcript().contains("said to the agent"));
        session.close().await;
    });
}

#[test]
fn importing_a_conversation_leaves_the_agent_once_it_is_idle() {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("runtime")
                .block_on(async {
                    let mut session = Session::open().await;
                    let container = || {
                        let journal =
                            codewhale_runtime::session_tree::SessionJournal::from_messages(
                                vec![codewhale_models::Message {
                                    role: "user".into(),
                                    content: vec![codewhale_models::ContentBlock::Text {
                                        text: "from another agent".to_string(),
                                        cache_control: None,
                                    }],
                                }],
                                0,
                            );
                        codewhale_runtime::session_tree::SessionImportContainer::new(
                            "other-agent".to_string(),
                            &journal,
                            None,
                        )
                    };
                    let import = crate::commands::contract::import_session_container;

                    let agent = session.app.external_agent.as_mut().expect("agent session");
                    agent.active_turn_id = Some("turn_1".to_string());
                    let before = session.app.current_session_id.clone();
                    assert!(import(&mut session.app, container()).is_err());
                    assert_eq!(session.app.current_session_id, before);

                    let agent = session.app.external_agent.as_mut().expect("agent session");
                    agent.active_turn_id = None;
                    assert!(import(&mut session.app, container()).is_ok());
                    assert!(session.app.external_agent.is_none());
                    assert_eq!(session.app.api_messages.len(), 1);
                    session.close().await;
                });
        })
        .expect("test thread")
        .join()
        .expect("test thread panicked");
}

#[tokio::test]
async fn a_new_session_with_the_same_agent_opens_a_new_conversation() {
    let mut session = Session::open().await;
    let first = session.thread_id();
    let switch = async |session: &mut Session, new_session: bool| {
        Box::pin(switch_to_external_agent(
            &mut session.app,
            &session.config,
            "fake-agent".to_string(),
            "Fake Agent".to_string(),
            new_session,
        ))
        .await
    };
    assert!(switch(&mut session, false).await);
    assert_eq!(session.thread_id(), first);

    let agent = session.app.external_agent.as_mut().expect("agent session");
    agent.active_turn_id = Some("turn_1".to_string());
    assert!(!switch(&mut session, true).await);
    assert_eq!(session.thread_id(), first);

    let agent = session.app.external_agent.as_mut().expect("agent session");
    agent.active_turn_id = None;
    assert!(switch(&mut session, true).await);
    assert_ne!(session.thread_id(), first);
    assert!(!session.transcript().contains("said to the agent"));
    session.close().await;
}

#[tokio::test]
async fn starting_an_agent_closes_the_model_picker_left_underneath() {
    let mut session = Session::open().await;
    let picker = ModelPickerView::new(&session.app, &session.config);
    session.app.view_stack.push(picker);
    for (agent, left_open) in [("no-such-agent", true), ("fake-agent", false)] {
        Box::pin(select_external_agent(
            &mut session.app,
            &session.config,
            agent.to_string(),
            agent.to_string(),
            true,
        ))
        .await;
        assert_eq!(!session.app.view_stack.is_empty(), left_open, "{agent}");
    }
    session.close().await;
}

#[test]
fn returning_through_another_agent_restores_the_chat_before_the_next_send() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        session.app.external_agent = None;
        session
            .runtime
            .shutdown_and_wait()
            .await
            .expect("stop initial agent");
        drop(session.runtime);
        session.app.clear_history();
        session.app.current_session_id = Some("native-chat".into());
        session.app.session_title = Some("Earlier chat".into());
        session.app.push_api_message(codewhale_models::Message {
            role: "user".into(),
            content: vec![codewhale_models::ContentBlock::Text {
                text: "prior question".into(),
                cache_control: None,
            }],
        });
        session.app.add_message(HistoryCell::User {
            content: "prior question".into(),
        });
        session
            .app
            .submit_rewrites_by_cell
            .insert(0, "prior rewrite".into());
        for turn in 0..2 {
            assert!(
                Box::pin(switch_to_external_agent(
                    &mut session.app,
                    &session.config,
                    "fake-agent".into(),
                    "Fake Agent".into(),
                    true,
                ))
                .await,
                "switch {turn} failed: {:?}",
                session.app.status_toasts.back().map(|toast| &toast.text)
            );
            assert_eq!(
                session.app.current_session_id.as_deref(),
                Some("native-chat")
            );
            assert!(session.app.submit_rewrites_by_cell.is_empty());
            assert!(
                !session
                    .app
                    .history
                    .iter()
                    .any(|cell| matches!(cell, HistoryCell::User { .. }))
            );
            session.app.add_message(HistoryCell::User {
                content: format!("external {turn}"),
            });
        }
        session.runtime = Arc::clone(&session.app.external_agent.as_ref().unwrap().runtime);
        assert!(session.confirm_mistral_key(None).await);
        session.assert_left();
        assert_eq!(
            session.app.current_session_id.as_deref(),
            Some("native-chat")
        );
        assert_eq!(session.app.session_title.as_deref(), Some("Earlier chat"));
        assert_eq!(session.app.submit_rewrites_by_cell[&0], "prior rewrite");
        let questions = session
            .app
            .history
            .iter()
            .filter_map(|cell| match cell {
                HistoryCell::User { content } => Some(content.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(questions, ["prior question"]);
        assert_eq!(session.app.api_messages.len(), 1);
        assert!(session.transcript().contains("different provider"));
        assert!(session.transcript().contains("/new"));
        session.close().await;
    });
}

#[test]
fn a_changed_native_owner_keeps_its_own_transcript_and_identity() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        session.app.current_session_id = Some("old".into());
        let native = NativeTranscript::park(&mut session.app);
        session
            .app
            .external_agent
            .as_mut()
            .unwrap()
            .native_transcript = Some(native);
        session
            .app
            .set_current_session_id(Some("replacement".into()));
        session.app.session_title = Some("Replacement".into());
        session.app.push_api_message(codewhale_models::Message {
            role: "user".into(),
            content: vec![codewhale_models::ContentBlock::Text {
                text: "current owner".into(),
                cache_control: None,
            }],
        });
        leave_external_agent(&mut session.app, "new-model");
        session.assert_left();
        assert_eq!(
            session.app.current_session_id.as_deref(),
            Some("replacement")
        );
        assert_eq!(session.app.session_title.as_deref(), Some("Replacement"));
        assert!(session.app.history.iter().any(
            |cell| matches!(cell, HistoryCell::User { content } if content == "current owner")
        ));
        session.close().await;
    });
}

#[test]
fn clearing_a_chat_while_using_an_agent_discards_the_parked_transcript() {
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        session.app.current_session_id = Some("before".into());
        let native = NativeTranscript::park(&mut session.app);
        session
            .app
            .external_agent
            .as_mut()
            .unwrap()
            .native_transcript = Some(native);
        session.app.clear_history();
        session.app.current_session_id = Some("fresh".into());
        leave_external_agent(&mut session.app, "new-model");
        session.assert_left();
        assert_eq!(session.app.current_session_id.as_deref(), Some("fresh"));
        assert!(!session.transcript().contains("/new"));
        session.close().await;
    });
}

#[test]
fn queued_fleet_tasks_and_edits_stay_native_after_switching_to_an_agent() {
    use crate::tui::ui::{
        dispatch_user_message_with_recovery, message_from_submitted_input,
        send_queued_message_at_index_now,
    };
    on_a_large_stack(|| async {
        let mut session = Session::open().await;
        let app = &mut session.app;
        let mut task = QueuedMessage::new("sensitive native task".into(), None);
        task.fleet_coordination = true;
        task.fleet_mission = Some(29);
        app.queue_message(QueuedMessage::new("earlier".into(), None));
        app.queue_message(task.clone());
        app.held_restored_queue = 2;
        send_queued_message_at_index_now(app, &session.config, &session.engine.handle, 1)
            .await
            .unwrap();
        assert_eq!(app.held_restored_queue, 2);
        assert_eq!(app.queued_messages[1], task);
        assert!(app.pop_last_queued_into_draft());
        app.input.clear();
        let (draft, recovery) = message_from_submitted_input(app, "edited task".into());
        assert_eq!(draft.fleet_mission, task.fleet_mission);
        assert!(draft.fleet_coordination);
        dispatch_user_message_with_recovery(
            app,
            &session.config,
            &session.engine.handle,
            draft,
            recovery,
        )
        .await
        .unwrap();
        assert!(app.queued_draft_was_held);
        assert_eq!(app.input, "edited task");
        assert_eq!(app.queued_draft.as_ref().unwrap().fleet_mission, Some(29));
        let agent = app.external_agent.as_ref().unwrap();
        assert!(agent.turn_start_rx.is_none());
        assert!(agent.active_turn_id.is_none());
        session.close().await;
    });
}
