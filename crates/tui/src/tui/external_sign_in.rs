use std::sync::Arc;

use anyhow::{Error, Result};
use codewhale_engine::external_agents::sign_in::AgentSignInOffer;
use codewhale_engine::fleet::agents::{ExecutorUnavailable, record_sign_in};
use codewhale_engine::runtime_threads::manager::RuntimeThreadManager;
use codewhale_localization::MessageId;
use tokio::sync::oneshot::{Receiver, error::TryRecvError};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::tui::app::{App, StatusToastLevel};
use crate::tui::history::HistoryCell;
use crate::tui::ui::AppTerminal;
use crate::tui::views::agent_sign_in::AgentSignInView;

const SIGN_IN_TRANSPORT: Option<&str> = Some("acp");

#[derive(Debug)]
pub struct TurnStartFailure {
    pub message: String,
    pub prompt: String,
    pub sign_in: Option<AgentSignInOffer>,
}

struct RunningSignIn {
    finished: Receiver<Result<()>>,
    cancel: CancellationToken,
    _cancel_on_drop: DropGuard,
}

#[derive(Default)]
pub struct SignInState {
    offer: Option<AgentSignInOffer>,
    running: Option<RunningSignIn>,
}

impl SignInState {
    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub(crate) fn cancel(&self) -> bool {
        self.running
            .as_ref()
            .map(|running| running.cancel.cancel())
            .is_some()
    }
}

pub(crate) async fn turn_start_failure(
    runtime: &RuntimeThreadManager,
    agent_id: &str,
    transport: Option<&str>,
    prompt: String,
    error: Error,
) -> TurnStartFailure {
    TurnStartFailure {
        sign_in: sign_in_for_error(runtime, agent_id, transport, &error).await,
        message: error.to_string(),
        prompt,
    }
}

pub(crate) async fn sign_in_for_error(
    runtime: &RuntimeThreadManager,
    agent_id: &str,
    transport: Option<&str>,
    error: &Error,
) -> Option<AgentSignInOffer> {
    if transport != Some("cli") && refusal_code(error) == Some(ExecutorUnavailable::NEEDS_SIGN_IN) {
        runtime
            .external_agent_sign_in_offer(agent_id, SIGN_IN_TRANSPORT, true)
            .await
            .inspect_err(|error| tracing::debug!(%error, agent_id, "reading an external agent's sign-in methods failed"))
            .ok()
            .filter(|offer| !offer.methods.is_empty())
    } else {
        None
    }
}

pub(crate) fn offer_sign_in(app: &mut App, offer: AgentSignInOffer, prompt: Option<String>) {
    let view = AgentSignInView::new(&offer, app.ui_locale);
    let Some(session) = app.external_agent.as_mut() else {
        return;
    };
    session.sign_in.offer = Some(offer);
    if let Some(prompt) = prompt {
        app.last_submitted_prompt = Some(prompt);
        app.restore_last_submitted_prompt_if_empty();
    }
    app.view_stack.push(view);
    app.needs_redraw = true;
}

pub(crate) fn begin_sign_in(app: &mut App, terminal: &mut AppTerminal, method_id: &str) {
    let Some(session) = app.external_agent.as_mut() else {
        return;
    };
    if session.sign_in.is_running() {
        return;
    }
    let Some(offer) = session.sign_in.offer.take() else {
        return;
    };
    let Some(method) = offer.method(method_id) else {
        return;
    };
    if method.needs_terminal() {
        let Some(mut command) = offer.terminal_command(method_id) else {
            return;
        };
        let handoff = crate::terminating_signals::ChildOwnsInterrupt::begin();
        let ran = crate::tui::external_editor::with_suspended_tui(
            terminal,
            app.use_mouse_capture,
            app.use_bracketed_paste,
            || command.status(),
        );
        drop(handoff);
        let result = match ran {
            Ok(status) if status.success() => {
                record_sign_in(&offer.agent_id, true);
                Ok(())
            }
            Ok(status) => Err(status.to_string()),
            Err(error) => Err(error.to_string()),
        };
        finish_terminal_sign_in(app, result);
        return;
    }
    start_agent_sign_in(app, &offer.agent_id, method_id);
}

pub(crate) fn start_agent_sign_in(app: &mut App, agent_id: &str, method_id: &str) {
    let Some(session) = app.external_agent.as_mut() else {
        return;
    };
    let runtime = Arc::clone(&session.runtime);
    let cancel = CancellationToken::new();
    let (tx, finished) = tokio::sync::oneshot::channel();
    session.sign_in.running = Some(RunningSignIn {
        finished,
        _cancel_on_drop: cancel.clone().drop_guard(),
        cancel: cancel.clone(),
    });
    let agent_id = agent_id.to_string();
    let method_id = method_id.to_string();
    tokio::spawn(async move {
        let result = runtime
            .sign_in_external_agent(&agent_id, SIGN_IN_TRANSPORT, &method_id, cancel)
            .await;
        let _ = tx.send(result);
    });
    app.is_loading = true;
    say(app, MessageId::AgentSignInWaiting, StatusToastLevel::Info);
}

pub(crate) fn poll_sign_in(app: &mut App) -> bool {
    let Some(session) = app.external_agent.as_mut() else {
        return false;
    };
    let Some(running) = session.sign_in.running.as_mut() else {
        return false;
    };
    let result = match running.finished.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Closed) => Err(ExecutorUnavailable::new(
            ExecutorUnavailable::SIGN_IN_CANCELLED,
            "sign-in stopped",
        )
        .into()),
    };
    session.sign_in.running = None;
    app.is_loading = false;
    match result {
        Ok(()) => say(app, MessageId::AgentSignInSucceeded, StatusToastLevel::Info),
        Err(error) => match refusal_code(&error) {
            Some(ExecutorUnavailable::SIGN_IN_CANCELLED) => say(
                app,
                MessageId::AgentSignInCancelled,
                StatusToastLevel::Warning,
            ),
            Some(ExecutorUnavailable::SIGN_IN_TIMED_OUT) => {
                say(app, MessageId::AgentSignInTimedOut, StatusToastLevel::Error);
            }
            _ => show(app, error.to_string(), StatusToastLevel::Error),
        },
    }
    true
}

fn finish_terminal_sign_in(app: &mut App, result: Result<(), String>) {
    match result {
        Ok(()) => say(app, MessageId::AgentSignInSucceeded, StatusToastLevel::Info),
        Err(status) => {
            let text = text(app, MessageId::AgentSignInCommandFailed).replace("{status}", &status);
            show(app, text, StatusToastLevel::Error);
        }
    }
}

fn refusal_code(error: &Error) -> Option<&'static str> {
    error
        .downcast_ref::<ExecutorUnavailable>()
        .map(|refusal| refusal.code)
}

pub(crate) fn text(app: &App, id: MessageId) -> String {
    let agent = app
        .external_agent
        .as_ref()
        .map(|session| session.agent_name.as_str())
        .unwrap_or_default();
    app.tr(id).replace("{agent}", agent)
}

fn say(app: &mut App, id: MessageId, level: StatusToastLevel) {
    let text = text(app, id);
    show(app, text, level);
}

fn show(app: &mut App, text: String, level: StatusToastLevel) {
    app.add_message(HistoryCell::System {
        content: text.clone(),
    });
    app.show_event_notice(text, level);
    app.needs_redraw = true;
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use crate::test_support::{EnvVarGuard, lock_offline_runtime_env};
    use codewhale_engine::fleet::agents::{FIXTURE_AGENT_ENV, FIXTURE_AGENT_ID};
    use codewhale_runtime::config::Config;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{buffer::Buffer, layout::Rect};

    use super::*;
    use crate::tui::external_agent::{
        create_external_agent_session, dispatch_external_turn, drain_external_agent_events,
        interrupt_external_turn,
    };
    use crate::tui::views::{ModalKind, ModalView, ViewAction, ViewEvent};

    fn install_fixture(root: &Path, plan: &str) -> PathBuf {
        let script = root.join("acp-sign-in-agent.mjs");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../engine/tests/fixtures/acp-sign-in-agent.mjs"),
            &script,
        )
        .expect("copy the fixture agent");
        std::fs::write(root.join("sign-in-plan.json"), plan).expect("write the plan");
        script
    }

    fn authentications(root: &Path) -> usize {
        std::fs::read_to_string(root.join("sign-in-received.jsonl"))
            .unwrap_or_default()
            .matches(r#""method":"authenticate""#)
            .count()
    }

    async fn app_with_fixture(root: &Path) -> App {
        let config = Config::default();
        let options = crate::tui::app::TuiOptions {
            model: "deepseek-chat".to_string(),
            workspace: root.to_path_buf(),
            config_path: None,
            config_profile: None,
            allow_shell: false,
            use_mouse_capture: false,
            use_bracketed_paste: false,
            max_subagents: 1,
            skills_dir: root.join("skills"),
            memory_path: root.join("memory"),
            mcp_config_path: root.join("mcp.json"),
            use_memory: false,
            start_in_agent_mode: false,
            skip_onboarding: true,
            yolo: false,
            resume_session_id: None,
            initial_input: None,
            startup_notice: None,
        };
        let mut app = App::new(options, &config);
        app.external_agent = Some(
            create_external_agent_session(
                &config,
                root.to_path_buf(),
                "ask",
                "agent",
                FIXTURE_AGENT_ID.to_string(),
                Some("Fixture".to_string()),
                Arc::new(codewhale_plugins::PluginRegistry::default()),
            )
            .await
            .expect("a fixture session"),
        );
        app
    }

    async fn drain_until(app: &mut App, done: impl Fn(&App) -> bool) {
        for _ in 0..800 {
            drain_external_agent_events(app, Default::default());
            if done(app) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the external agent never reached the expected state");
    }

    fn system_text(app: &App) -> String {
        app.history
            .iter()
            .filter_map(|cell| match cell {
                HistoryCell::System { content } => Some(content.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn drawn(view: &AgentSignInView) -> String {
        let area = Rect::new(0, 0, 100, 24);
        let mut buffer = Buffer::empty(area);
        view.render(area, &mut buffer);
        buffer.content().iter().map(|cell| cell.symbol()).collect()
    }

    fn press(view: &mut AgentSignInView, code: KeyCode) -> ViewAction {
        view.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[tokio::test]
    async fn a_person_can_choose_a_sign_in_and_gets_their_message_back() {
        if codewhale_engine::fleet::agents::resolve("node")
            .await
            .is_none()
        {
            return;
        }
        let _env = lock_offline_runtime_env();
        let temp = tempfile::tempdir().expect("tempdir");
        let _runtime = EnvVarGuard::set("CODEWHALE_RUNTIME_DIR", temp.path().join("runtime"));
        let _agent = EnvVarGuard::set(FIXTURE_AGENT_ENV, install_fixture(temp.path(), "{}"));
        let mut app = app_with_fixture(temp.path()).await;

        dispatch_external_turn(
            &mut app,
            crate::tui::app::QueuedMessage::new("first message".to_string(), None),
        )
        .expect("dispatch");
        drain_until(&mut app, |app| !app.is_loading).await;
        assert_eq!(app.view_stack.top_kind(), Some(ModalKind::AgentSignIn));
        assert!(system_text(&app).contains("needs you to sign in"));
        assert_eq!(app.input, "first message");
        assert_eq!(authentications(temp.path()), 0);

        let mut boxed = app.view_stack.pop().expect("the sign-in card");
        let view = boxed
            .as_any_mut()
            .downcast_mut::<AgentSignInView>()
            .expect("the sign-in view");
        assert!(drawn(view).contains("Fixture browser sign-in"));
        assert!(drawn(view).contains("Not now"));
        view.on_became_top(Instant::now());
        assert!(matches!(
            press(view, KeyCode::Enter),
            ViewAction::Emit(ViewEvent::StatusToast { .. })
        ));
        press(view, KeyCode::Down);
        assert!(drawn(view).contains("FIXTURE_MODE=guided"));
        let small = Rect::new(0, 0, 40, 8);
        view.render(small, &mut Buffer::empty(small));
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        assert!(
            matches!(
                press(view, KeyCode::Enter),
                ViewAction::Emit(ViewEvent::StatusToast { .. })
            ),
            "a command that is not fully shown cannot be started"
        );
        drawn(view);
        press(view, KeyCode::Down);
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        assert!(matches!(press(view, KeyCode::Enter), ViewAction::Close));
        assert!(matches!(press(view, KeyCode::Esc), ViewAction::Close));
        press(view, KeyCode::Down);
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        assert!(matches!(
            press(view, KeyCode::Enter),
            ViewAction::EmitAndClose(ViewEvent::AgentSignInChosen { id }) if id == "browser"
        ));

        start_agent_sign_in(&mut app, FIXTURE_AGENT_ID, "browser");
        assert!(app.is_loading);
        assert!(system_text(&app).contains("Press Esc to cancel"));
        drain_until(&mut app, |app| !app.is_loading).await;
        assert!(system_text(&app).contains("Signed in to"));
        assert_eq!(app.input, "first message");
        assert_eq!(authentications(temp.path()), 1);

        let runtime = Arc::clone(&app.external_agent.as_ref().unwrap().runtime);
        let _ = runtime.shutdown_and_wait().await;
    }

    #[tokio::test]
    async fn escape_cancels_a_running_sign_in_and_an_agent_without_one_shows_no_card() {
        if codewhale_engine::fleet::agents::resolve("node")
            .await
            .is_none()
        {
            return;
        }
        let _env = lock_offline_runtime_env();
        let temp = tempfile::tempdir().expect("tempdir");
        let _runtime = EnvVarGuard::set("CODEWHALE_RUNTIME_DIR", temp.path().join("runtime"));
        let _agent = EnvVarGuard::set(
            FIXTURE_AGENT_ENV,
            install_fixture(temp.path(), r#"{"outcome":"hang"}"#),
        );
        let mut app = app_with_fixture(temp.path()).await;
        start_agent_sign_in(&mut app, FIXTURE_AGENT_ID, "browser");
        drain_until(&mut app, |_| authentications(temp.path()) == 1).await;
        let engine = codewhale_engine::core::engine::mock_engine_handle();
        assert!(!crate::tui::ui::escape_cancel_request(
            &mut app,
            &engine.handle,
            &mut String::new(),
            &mut codewhale_tui_kit::streaming::StreamDisplayClock::new(Duration::from_millis(33)),
        ));
        assert!(!engine.handle.is_cancelled());
        assert!(!app.is_loading);
        drain_until(&mut app, |app| {
            !app.external_agent.as_ref().unwrap().sign_in.is_running()
        })
        .await;
        assert!(system_text(&app).contains("sign-in was cancelled"));
        assert!(!interrupt_external_turn(&mut app));

        install_fixture(temp.path(), r#"{"no_methods":true}"#);
        dispatch_external_turn(
            &mut app,
            crate::tui::app::QueuedMessage::new("again".to_string(), None),
        )
        .expect("dispatch");
        drain_until(&mut app, |app| !app.is_loading).await;
        assert_eq!(app.view_stack.top_kind(), None);
        assert!(system_text(&app).contains("needs you to sign in"));

        let runtime = Arc::clone(&app.external_agent.as_ref().unwrap().runtime);
        let _ = runtime.shutdown_and_wait().await;
    }
}
