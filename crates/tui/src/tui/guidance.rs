//! One quiet budget for everything Codewhale volunteers.
//!
//! Unasked guidance, including plugin offers, draws on a single allowance per
//! session and obeys the `contextual_tips` setting. Help, the slash menu and
//! receipts for something the person just did are not guidance and never
//! consult this. Neither does the one line, written under one request ever, that
//! says what Codewhale may do without asking.

use std::time::{Duration, Instant};

use crate::tui::app::{App, StatusToastKind, StatusToastLevel};
use crate::tui::footer_hints::{PERMISSION_CYCLE, retired};
use crate::tui::history::{HistoryCell, ToolCell};
use codewhale_execpolicy::ApprovalMode;
use codewhale_localization::MessageId;

const APPROVALS_BEFORE_LESSON: u32 = 3;
const LONG_TURN: Duration = Duration::from_secs(10 * 60);
const TURNS_BEFORE_SUGGESTION_LESSON: u32 = 5;
const MANY_FILES: usize = 10;
const LESSON_NOTICE_MS: u64 = 12_000;

/// One line left in the conversation when something the person just lived
/// through has an easier way. Triggers count events; none reads the prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lesson {
    Permissions,
    Fleet,
    Undo,
    Suggestions,
}

impl Lesson {
    /// Key in `footer_hint_uses`: each showing counts once and using the
    /// feature retires it.
    const fn key(self) -> &'static str {
        match self {
            Self::Permissions => "lesson_permissions",
            Self::Fleet => "lesson_fleet",
            Self::Undo => "lesson_undo",
            Self::Suggestions => "lesson_suggestions",
        }
    }
}

const NEXT_STEP_EXAMPLE: &str = "example_fleet";
const FIRST_PERMISSION: &str = "first_permission";

#[derive(Debug)]
pub struct Guidance {
    enabled: bool,
    spent: bool,
    mcp_failure_noted: bool,
    approvals: u32,
    turns: u32,
    pending: Option<Lesson>,
    /// Shown during a turn; joins the conversation when the turn ends.
    unwritten: Option<String>,
    example_in_composer: bool,
    had_agents: bool,
    /// Time this turn spent behind an open prompt, which is not work.
    waited: Duration,
    waiting_since: Option<Instant>,
    permission_unexplained: bool,
    permission_for_session: Option<ApprovalMode>,
    permission_line: Option<String>,
}

impl Guidance {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            spent: false,
            mcp_failure_noted: false,
            approvals: 0,
            turns: 0,
            pending: None,
            unwritten: None,
            example_in_composer: false,
            had_agents: false,
            waited: Duration::ZERO,
            waiting_since: None,
            permission_unexplained: false,
            permission_for_session: None,
            permission_line: None,
        }
    }

    pub(crate) fn with_unchosen_permission(mut self, unchosen: bool) -> Self {
        self.permission_unexplained = unchosen;
        self
    }

    pub(crate) fn permission_chosen(&mut self) {
        self.permission_unexplained = false;
    }

    pub(crate) fn permission_set_for_session(&mut self, mode: ApprovalMode) {
        self.permission_for_session = Some(mode);
    }

    pub(crate) fn is_permission_line(&self, cell: &HistoryCell) -> bool {
        matches!(cell, HistoryCell::System { content } if self.permission_line.as_ref() == Some(content))
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn available(&self) -> bool {
        self.enabled && !self.spent
    }

    pub(crate) fn spend(&mut self) {
        self.spent = true;
    }

    /// `/undo` now means the new request, so a lesson about the last one goes.
    pub(crate) fn begin_turn(&mut self) {
        self.pending = self.pending.filter(|lesson| *lesson != Lesson::Undo);
        self.had_agents = false;
        self.waited = Duration::ZERO;
        self.waiting_since = None;
    }

    fn note_waiting(&mut self, waiting: bool) {
        if waiting {
            self.waiting_since.get_or_insert_with(Instant::now);
        } else if let Some(since) = self.waiting_since.take() {
            self.waited += since.elapsed();
        }
    }
}

impl App {
    /// A preference change never acknowledges errors, approvals, or recovery
    /// notices, and turning guidance back on does not refill the session.
    pub fn set_contextual_tips_enabled(&mut self, enabled: bool) {
        self.guidance.enabled = enabled;
        if !enabled {
            self.status_toasts
                .retain(|toast| toast.kind != StatusToastKind::PluginSuggestion);
            self.plugin_cta.phase = crate::tui::plugin_suggestions::PluginCtaPhase::Hidden;
            self.guidance.pending = None;
            self.guidance.unwritten = None;
            if self.guidance.example_in_composer {
                self.prediction.clear();
            }
        }
        self.needs_redraw = true;
    }

    /// Nothing waiting or suggested here follows the person elsewhere.
    pub(crate) fn guidance_leaves_conversation(&mut self) {
        self.guidance.begin_turn();
        self.guidance.approvals = 0;
        self.guidance.pending = None;
        self.guidance.unwritten = None;
        self.prediction.clear();
    }

    /// Name the diagnostic for the first failed MCP call of the session. Later
    /// failures speak for themselves in the transcript.
    pub(crate) fn note_mcp_failure(&mut self) {
        if !self.guidance.enabled || std::mem::replace(&mut self.guidance.mcp_failure_noted, true) {
            return;
        }
        let notice = self
            .tr(MessageId::McpFailureValidateHint)
            .replace("{command}", "/mcp validate");
        self.show_input_hint(notice);
    }

    pub(crate) fn note_memory_saved(&mut self) {
        let notice = self
            .tr(MessageId::MemorySavedNotice)
            .replace("{command}", "/memory");
        self.show_input_hint(notice);
    }

    pub(crate) fn clear_input_with_receipt(&mut self) {
        self.clear_input_recoverable();
        if self.clear_undo_buffer.is_some() {
            let notice = self
                .tr(MessageId::ComposerClearedRestorable)
                .replace("{chord}", "Ctrl+Z");
            self.show_draft_hint(notice);
        }
    }

    pub(crate) fn note_request_decided(&mut self, approved: bool) {
        if !approved {
            return;
        }
        self.guidance.approvals = self.guidance.approvals.saturating_add(1);
        if self.guidance.approvals == APPROVALS_BEFORE_LESSON
            && !self.footer_hint_uses.contains_key(PERMISSION_CYCLE)
        {
            self.queue_lesson(Lesson::Permissions);
        }
    }

    pub(crate) fn note_turn_completed(&mut self, can_undo: bool, model_suggests: bool) {
        let files = self.files_changed_this_turn();
        if can_undo {
            self.note_files_changed(files);
        }
        if files > 0 && !model_suggests {
            self.offer_next_step();
        }
    }

    pub(crate) fn note_suggestions_available(&mut self, available: bool, enabled: bool) {
        self.guidance.turns = self.guidance.turns.saturating_add(1);
        if available
            && !enabled
            && self.guidance.pending.is_none()
            && self.guidance.turns >= TURNS_BEFORE_SUGGESTION_LESSON
        {
            self.queue_lesson(Lesson::Suggestions);
        }
    }

    fn files_changed_this_turn(&self) -> usize {
        (self.ocean_turn_history_start..self.virtual_cell_count())
            .filter_map(|index| match self.cell_at_virtual_index(index) {
                Some(HistoryCell::Tool(ToolCell::PatchSummary(patch))) => patch.receipt.as_ref(),
                _ => None,
            })
            .flat_map(|receipt| receipt.files.iter().map(|file| file.path.as_str()))
            .collect::<std::collections::HashSet<_>>()
            .len()
    }

    fn note_files_changed(&mut self, files: usize) {
        if files >= MANY_FILES {
            self.queue_lesson(Lesson::Undo);
        }
    }

    /// Stop teaching a command once it has been run.
    pub(crate) fn note_taught_command_used(&mut self, input: &str) {
        let keys: &[&str] = match input.split_whitespace().next() {
            Some("/fleet") => &[Lesson::Fleet.key(), NEXT_STEP_EXAMPLE],
            Some("/undo") => &[Lesson::Undo.key()],
            _ => return,
        };
        for key in keys {
            while !retired(&self.footer_hint_uses, key) {
                self.note_footer_hint_used(key);
            }
        }
    }

    fn queue_lesson(&mut self, lesson: Lesson) {
        if self.guidance.available() && !retired(&self.footer_hint_uses, lesson.key()) {
            self.guidance.pending = Some(lesson);
        }
    }

    /// Show the waiting lesson once nothing is asking the person for anything.
    pub(crate) fn show_pending_lesson(&mut self) {
        let asking = !self.view_stack.is_empty() || self.pending_user_input_prompt.is_some();
        self.explain_permission_once();
        if self.is_loading && self.guidance.available() {
            self.guidance.note_waiting(asking);
            self.guidance.had_agents |= crate::tui::subagent_routing::running_agent_count(self) > 0;
            if !asking
                && !self.guidance.had_agents
                && !self.fleet_coordination_mode
                && self
                    .turn_started_at
                    .is_some_and(|started| started.elapsed() >= LONG_TURN + self.guidance.waited)
            {
                self.queue_lesson(Lesson::Fleet);
            }
        }
        if (self.guidance.pending.is_none() && self.guidance.unwritten.is_none())
            || asking
            || self.turn_error_posted
        {
            return;
        }
        if !self.is_loading
            && let Some(content) = self.guidance.unwritten.take()
        {
            self.add_message(HistoryCell::System { content });
            self.needs_redraw = true;
        }
        let Some(lesson) = self.guidance.pending.take() else {
            return;
        };
        if !self.guidance.available() {
            return;
        }
        let content = match lesson {
            Lesson::Permissions => {
                use crate::tui::shell_key_routing::{ShellBindingId, binding};
                self.tr(MessageId::LessonPermissions)
                    .replace("{count}", &self.guidance.approvals.to_string())
                    .replace(
                        "{key}",
                        binding(ShellBindingId::PermissionCycle).footer_chord,
                    )
            }
            Lesson::Fleet => self
                .tr(MessageId::LessonFleet)
                .replace("{command}", "/fleet"),
            Lesson::Undo => self.tr(MessageId::LessonUndo).replace("{command}", "/undo"),
            Lesson::Suggestions => self
                .tr(MessageId::LessonSuggestions)
                .replace("{command}", "/config prompt_suggestion on --save"),
        };
        self.guidance.spend();
        self.note_footer_hint_used(lesson.key());
        if lesson == Lesson::Suggestions {
            self.note_footer_hint_used(lesson.key());
        }
        if self.is_loading {
            self.show_input_feedback(&content, StatusToastLevel::Info, LESSON_NOTICE_MS);
            self.guidance.unwritten = Some(content);
        } else {
            self.add_message(HistoryCell::System { content });
        }
        self.needs_redraw = true;
    }

    fn explain_permission_once(&mut self) {
        if !self.guidance.permission_unexplained || !self.is_loading {
            return;
        }
        let owed = self.footer_hint_uses.contains_key(FIRST_PERMISSION);
        if retired(&self.footer_hint_uses, FIRST_PERMISSION)
            || (self.launch.saved_sessions > 0 && !owed)
        {
            self.guidance.permission_unexplained = false;
            return;
        }
        if !owed {
            self.note_footer_hint_used(FIRST_PERMISSION);
        }
        if self.dispatch_in_flight
            || self.approval_policy_locked()
            || self.guidance.permission_for_session == Some(self.agent_approval_baseline())
        {
            return;
        }
        let line = match crate::tui::discovery::permission_line(self) {
            MessageId::PermissionLineAcceptEdits => MessageId::FirstPermissionAcceptEdits,
            MessageId::PermissionLineAsk => MessageId::FirstPermissionAsk,
            _ => return,
        };
        use crate::tui::shell_key_routing::{ShellBindingId, binding};
        let content = self.tr(line).replace(
            "{key}",
            binding(ShellBindingId::PermissionCycle).footer_chord,
        );
        self.guidance.permission_unexplained = false;
        while !retired(&self.footer_hint_uses, FIRST_PERMISSION) {
            self.note_footer_hint_used(FIRST_PERMISSION);
        }
        self.guidance.permission_line = Some(content.clone());
        self.add_message(HistoryCell::System { content });
        self.needs_redraw = true;
    }

    fn goal_is_running(&self) -> bool {
        self.goal.objective.is_some()
            && self.goal.status == codewhale_engine::tools::goal::GoalStatus::Active
    }

    /// After work that changed files, offer a next step in the empty composer.
    fn offer_next_step(&mut self) {
        if !self.guidance.available()
            || self.guidance.pending.is_some()
            || self.fleet_coordination_mode
            || self.goal_is_running()
            || self.prediction.offered().is_some()
            || !self.input.is_empty()
            || !self.view_stack.is_empty()
            || self.pending_user_input_prompt.is_some()
            || !self.queued_messages.is_empty()
            || retired(&self.footer_hint_uses, NEXT_STEP_EXAMPLE)
        {
            return;
        }
        self.guidance.spend();
        self.note_footer_hint_used(NEXT_STEP_EXAMPLE);
        self.guidance.example_in_composer = true;
        let example = format!("/fleet {}", self.tr(MessageId::SuggestTeamReview));
        self.prediction.offer(example);
        self.needs_redraw = true;
    }

    /// The suggestion as the empty composer shows it. A suggested team says
    /// what it costs; Tab still inserts the command alone.
    pub(crate) fn suggestion_line(&self, suggestion: &str) -> String {
        if suggestion.starts_with("/fleet ") {
            format!("{suggestion}  Tab · {}", self.tr(MessageId::UsesMoreTokens))
        } else {
            suggestion.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(std::path::PathBuf::from(".")),
        );
        app.view_stack = crate::tui::views::ViewStack::new();
        app.footer_hint_uses.clear();
        app.guidance = Guidance::new(true);
        app
    }

    fn lessons(app: &App) -> Vec<String> {
        app.history
            .iter()
            .filter_map(|cell| match cell {
                HistoryCell::System { content } => Some(content.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_third_approval_teaches_the_permission_key_once() {
        let mut app = app();
        for _ in 0..2 {
            app.note_request_decided(true);
            app.show_pending_lesson();
        }
        assert!(lessons(&app).is_empty());
        app.note_request_decided(true);
        app.show_pending_lesson();
        assert_eq!(
            lessons(&app),
            ["You've approved 3 requests. Shift+Tab changes when Codewhale asks."]
        );
        app.note_files_changed(MANY_FILES);
        app.show_pending_lesson();
        assert_eq!(lessons(&app).len(), 1, "one per session");
    }

    const EDITS_LINE: &str = "Codewhale can edit files in this folder without asking. \
        It asks before most commands. Press Shift+Tab to change this.";

    fn first_request_app(tips: bool) -> App {
        let mut app = app();
        app.guidance = Guidance::new(tips).with_unchosen_permission(true);
        app.launch.saved_sessions = 0;
        app.launch.edits_in_place = true;
        app.mode = codewhale_config::AppMode::Agent;
        app.set_agent_runtime_baseline(true, false, ApprovalMode::AcceptEdits);
        app
    }

    fn send(app: &mut App, text: &str) {
        app.is_loading = true;
        app.add_message(HistoryCell::User {
            content: text.to_string(),
        });
        app.unanswered_submission = Some(crate::tui::app::UnansweredSubmission {
            message: crate::tui::app::QueuedMessage::new(text.to_string(), None),
            history_cell: app.history.len() - 1,
        });
        app.show_pending_lesson();
        app.turn_error_posted = false;
        app.guidance.begin_turn();
        app.show_pending_lesson();
    }

    fn answer(app: &mut App) {
        app.unanswered_submission = None;
        app.is_loading = false;
        app.show_pending_lesson();
    }

    #[test]
    fn the_first_request_says_once_what_happens_without_asking() {
        for tips in [true, false] {
            let mut app = first_request_app(tips);
            app.show_pending_lesson();
            assert!(lessons(&app).is_empty(), "nothing has been asked yet");
            send(&mut app, "explain this repo");
            assert_eq!(lessons(&app), [EDITS_LINE], "said as the request starts");
            answer(&mut app);
            app.show_pending_lesson();
            assert_eq!(lessons(&app), [EDITS_LINE]);
            assert_eq!(app.guidance.available(), tips, "it costs no lesson");

            app.guidance = Guidance::new(tips).with_unchosen_permission(true);
            send(&mut app, "and the tests");
            answer(&mut app);
            assert_eq!(lessons(&app).len(), 1, "a later start does not repeat it");
        }
    }

    const ASK_LINE: &str = "Codewhale asks before editing files and before most commands. \
        Press Shift+Tab to change this.";

    #[test]
    fn the_first_request_line_matches_the_folder_whatever_is_open() {
        let mut app = first_request_app(true);
        app.launch.edits_in_place = false;
        app.view_stack.push(crate::tui::views::HelpView::new());
        send(&mut app, "explain this repo");
        assert_eq!(lessons(&app), [ASK_LINE]);
    }

    #[test]
    fn a_rejected_key_gives_the_message_back_and_leaves_it_nowhere_else() {
        for rewritten in [false, true] {
            let mut app = first_request_app(true);
            app.is_loading = true;
            app.add_message(HistoryCell::User {
                content: "explain this repo".into(),
            });
            let history_cell = app.history.len() - 1;
            let mut message =
                crate::tui::app::QueuedMessage::new("explain this repo".to_string(), None);
            if rewritten {
                message.apply_submit_rewrite("a hook's words".into());
                app.add_message(HistoryCell::System {
                    content: "a hook's words".into(),
                });
            }
            app.unanswered_submission = Some(crate::tui::app::UnansweredSubmission {
                message,
                history_cell,
            });
            app.show_pending_lesson();
            app.guidance.begin_turn();
            assert!(lessons(&app).contains(&EDITS_LINE.to_string()));

            let mut envelope =
                codewhale_error_taxonomy::ErrorEnvelope::fatal_auth("invalid API key");
            envelope.code = codewhale_error_taxonomy::CREDENTIAL_REJECTED_UNSENT_CODE.to_string();
            crate::tui::ui::apply_engine_error_to_app(&mut app, envelope);
            app.show_pending_lesson();

            assert_eq!(app.input, "explain this repo");
            assert!(
                !app.history
                    .iter()
                    .any(|cell| matches!(cell, HistoryCell::User { .. })),
                "{:?}",
                app.history
            );
            let left = format!("{:?}", app.history);
            assert!(!left.contains("explain this repo"), "{left}");
            assert!(!left.contains("a hook's words"), "{left}");
            assert!(
                !app.status_toasts
                    .iter()
                    .any(|toast| toast.text.contains("explain this repo"))
            );

            send(&mut app, "explain this repo");
            answer(&mut app);
            let said = lessons(&app);
            assert_eq!(said.iter().filter(|line| *line == EDITS_LINE).count(), 1);
        }
    }

    #[test]
    fn a_request_that_never_left_still_owes_the_line() {
        use crate::tui::ui::{DispatchRecovery, build_dispatch_error_closure};
        let mut app = first_request_app(true);
        let config = codewhale_runtime::config::Config::default();
        let engine = codewhale_engine::core::engine::mock_engine_handle();
        let prepare = crate::tui::ui::prepare_user_dispatch(
            &mut app,
            &config,
            crate::tui::app::QueuedMessage::new("explain this repo".to_string(), None),
        )
        .expect("prepare");
        app.dispatch_in_flight = true;
        app.show_pending_lesson();
        let fail =
            build_dispatch_error_closure(prepare, DispatchRecovery::Immediate, "offline".into());
        assert!(fail(&mut app, &engine.handle, &config).is_err());
        app.show_pending_lesson();
        assert!(lessons(&app).is_empty());
        assert_eq!(app.input, "explain this repo");

        send(&mut app, "explain this repo");
        answer(&mut app);
        send(&mut app, "and the tests");
        answer(&mut app);
        assert_eq!(lessons(&app), [EDITS_LINE]);
    }

    #[test]
    fn a_first_request_in_plan_leaves_the_line_for_the_first_edit_session() {
        let mut app = first_request_app(true);
        app.mode = codewhale_config::AppMode::Plan;
        send(&mut app, "plan a change");
        answer(&mut app);
        assert!(lessons(&app).is_empty(), "Plan edits nothing");

        for expected in [1, 0] {
            let uses = app.footer_hint_uses.clone();
            app = first_request_app(true);
            app.footer_hint_uses = uses;
            app.launch.saved_sessions = 1;
            send(&mut app, "make the change");
            answer(&mut app);
            assert_eq!(lessons(&app).len(), expected);
        }
    }

    #[test]
    fn switching_to_work_during_a_plan_request_says_the_line_then() {
        let mut app = first_request_app(true);
        app.mode = codewhale_config::AppMode::Plan;
        send(&mut app, "plan a change");
        assert!(lessons(&app).is_empty());
        app.mode = codewhale_config::AppMode::Agent;
        app.show_pending_lesson();
        assert_eq!(lessons(&app), [EDITS_LINE]);
    }

    #[test]
    fn a_saved_permission_or_an_earlier_session_needs_no_explanation() {
        let chosen: fn(&mut App) = |app| {
            app.guidance = Guidance::new(true).with_unchosen_permission(false);
        };
        let returning: fn(&mut App) = |app| app.launch.saved_sessions = 1;
        for setup in [chosen, returning] {
            let mut app = first_request_app(true);
            setup(&mut app);
            send(&mut app, "explain this repo");
            answer(&mut app);
            assert!(lessons(&app).is_empty());
        }
    }

    #[test]
    fn pressing_the_permission_key_without_saving_a_permission_settles_nothing() {
        let mut app = first_request_app(true);
        app.footer_hint_uses.insert(PERMISSION_CYCLE.into(), 1);
        send(&mut app, "explain this repo");
        assert_eq!(lessons(&app), [EDITS_LINE]);
    }

    fn settings_home() -> impl Sized {
        let env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().expect("settings home");
        let path = home.path().join("config.toml");
        std::fs::write(&path, "").expect("empty config");
        let config = crate::test_support::EnvVarGuard::set("DEEPSEEK_CONFIG_PATH", path);
        (config, home, env)
    }

    #[test]
    fn a_picked_permission_needs_no_explanation() {
        let _home = settings_home();
        let mut app = first_request_app(true);
        assert!(app.select_approval_posture(ApprovalMode::Suggest));
        assert!(!app.footer_hint_uses.contains_key(PERMISSION_CYCLE));
        send(&mut app, "explain this repo");
        answer(&mut app);
        let said = lessons(&app);
        assert!(
            !said.iter().any(|line| line.starts_with("Codewhale ")),
            "{said:?}"
        );
    }

    #[test]
    fn a_permission_saved_for_the_next_start_leaves_this_session_explained() {
        let _home = settings_home();
        assert!(app_as_started().guidance.permission_unexplained);
        let mut app = first_request_app(true);
        let result = crate::commands::set_config_value(&mut app, "permission_posture", "ask", true);
        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(app.approval_mode, ApprovalMode::AcceptEdits);
        send(&mut app, "explain this repo");
        assert_eq!(lessons(&app), [EDITS_LINE]);

        let restarted = app_as_started();
        assert_eq!(restarted.agent_approval_baseline(), ApprovalMode::Suggest);
        assert!(!restarted.guidance.permission_unexplained);
    }

    fn app_as_started() -> App {
        crate::tui::test_support::test_app_with_options(crate::tui::test_support::test_tui_options(
            std::path::PathBuf::from("."),
        ))
    }

    #[test]
    fn a_permission_for_one_session_leaves_the_line_for_a_later_one() {
        use codewhale_engine::runtime_options::PermissionMode;
        let flag: fn(&mut App) = |app| app.apply_cli_permission_mode(Some(PermissionMode::Ask));
        let set: fn(&mut App) = |app| {
            let result = crate::commands::set_config_value(app, "approval_mode", "ask", false);
            assert!(!result.is_error, "{:?}", result.message);
        };
        let policy: fn(&mut App) = |app| app.mark_approval_policy_locked();
        for choose in [flag, set, policy] {
            let _home = settings_home();
            let mut app = first_request_app(true);
            choose(&mut app);
            send(&mut app, "explain this repo");
            answer(&mut app);
            let said = lessons(&app);
            assert!(
                !said.iter().any(|line| line.starts_with("Codewhale ")),
                "{said:?}"
            );

            for expected in [1, 0] {
                let uses = app.footer_hint_uses.clone();
                app = first_request_app(true);
                app.footer_hint_uses = uses;
                app.launch.saved_sessions = 1;
                send(&mut app, "make the change");
                answer(&mut app);
                assert_eq!(lessons(&app).len(), expected);
            }
        }
    }

    #[test]
    fn a_lesson_waits_until_nothing_is_open() {
        let mut app = app();
        app.note_files_changed(MANY_FILES);
        app.view_stack.push(crate::tui::views::HelpView::new());
        app.show_pending_lesson();
        assert!(lessons(&app).is_empty());
        app.view_stack.pop();
        app.show_pending_lesson();
        assert_eq!(lessons(&app).len(), 1);
    }

    #[test]
    fn two_showings_or_one_use_retire_a_lesson() {
        let mut app = app();
        for shown in [1, 2, 2] {
            app.guidance = Guidance::new(true);
            app.note_files_changed(MANY_FILES);
            app.show_pending_lesson();
            assert_eq!(lessons(&app).len(), shown);
        }

        let mut app = self::app();
        app.note_taught_command_used("/undo");
        app.note_files_changed(MANY_FILES);
        app.show_pending_lesson();
        assert!(lessons(&app).is_empty());
        assert_eq!(
            app.footer_hint_uses.get(Lesson::Undo.key()),
            Some(&crate::tui::footer_hints::USES_TO_RETIRE)
        );
    }

    #[test]
    fn a_long_turn_with_one_agent_names_fleet_and_its_cost() {
        let mut app = app();
        app.is_loading = true;
        app.turn_started_at = std::time::Instant::now().checked_sub(LONG_TURN);
        assert!(app.turn_started_at.is_some());
        app.show_pending_lesson();
        assert!(lessons(&app).is_empty(), "the turn is still writing");
        assert!(
            app.status_toasts
                .iter()
                .any(|toast| toast.text.contains("/fleet"))
        );
        app.is_loading = false;
        app.show_pending_lesson();
        app.show_pending_lesson();
        assert_eq!(
            lessons(&app),
            ["For big jobs, /fleet puts a team of agents on one task. It uses more tokens."]
        );
    }

    fn changed(path: &str) -> HistoryCell {
        use crate::tui::history::{
            FileMutationFile, FileMutationOutcome, FileMutationReceipt, PatchSummaryCell,
            ToolStatus,
        };
        HistoryCell::Tool(ToolCell::PatchSummary(PatchSummaryCell {
            path: path.to_string(),
            summary: String::new(),
            status: ToolStatus::Success,
            error: None,
            receipt: Some(FileMutationReceipt {
                exact_diff: String::new(),
                display_diff: String::new(),
                files: vec![FileMutationFile {
                    path: path.to_string(),
                    previous_path: None,
                    outcome: FileMutationOutcome::Updated,
                }],
                external_display: None,
                added: 1,
                deleted: 0,
            }),
        }))
    }

    #[test]
    fn only_distinct_files_from_this_turn_count() {
        let mut app = app();
        app.add_message(changed("old.rs"));
        app.ocean_turn_history_start = app.history.len();
        assert_eq!(app.files_changed_this_turn(), 0);
        for path in ["a.rs", "a.rs", "b.rs"] {
            app.add_message(changed(path));
        }
        assert_eq!(app.files_changed_this_turn(), 2);
        app.note_turn_completed(true, true);
        assert_eq!(app.prediction.offered(), None, "model suggestions are on");
        app.note_turn_completed(true, false);
        assert!(app.prediction.offered().is_some());
    }

    #[test]
    fn the_undo_lesson_needs_snapshots_and_dies_with_the_next_turn() {
        let mut app = app();
        for index in 0..MANY_FILES {
            app.add_message(changed(&format!("{index}.rs")));
        }
        app.note_turn_completed(false, true);
        assert_eq!(app.guidance.pending, None);
        app.note_turn_completed(true, true);
        assert_eq!(app.guidance.pending, Some(Lesson::Undo));
        app.guidance.begin_turn();
        assert_eq!(app.guidance.pending, None);
    }

    #[test]
    fn a_waiting_lesson_stays_with_its_conversation() {
        let mut app = app();
        app.guidance.pending = Some(Lesson::Permissions);
        app.guidance.unwritten = Some("a line".into());
        app.prediction.offer("/fleet Review these changes");
        let _ = crate::commands::execute("/clear", &mut app);
        assert_eq!(app.guidance.unwritten, None);
        assert_eq!(app.prediction.offered(), None);
        app.show_pending_lesson();
        assert!(lessons(&app).is_empty());
    }

    #[test]
    fn time_behind_a_prompt_is_not_a_long_turn() {
        let mut app = app();
        app.is_loading = true;
        app.turn_started_at = Instant::now().checked_sub(LONG_TURN);
        app.view_stack.push(crate::tui::views::HelpView::new());
        app.show_pending_lesson();
        assert_eq!(app.guidance.pending, None, "the prompt is still open");
        app.view_stack.pop();
        app.guidance.waited = Duration::from_secs(60);
        app.show_pending_lesson();
        assert!(app.guidance.available());
        app.guidance.waited = Duration::ZERO;
        app.guidance.had_agents = true;
        app.show_pending_lesson();
        assert!(app.guidance.available(), "this turn already used agents");
    }

    #[test]
    fn a_running_goal_does_not_use_up_the_example() {
        let mut app = app();
        app.goal.objective = Some("Ship it".into());
        app.goal.status = codewhale_engine::tools::goal::GoalStatus::Active;
        app.offer_next_step();
        assert_eq!(app.prediction.offered(), None);
        assert!(app.guidance.available());
    }

    #[test]
    fn turning_guidance_off_silences_all_of_it() {
        let mut app = app();
        app.note_files_changed(MANY_FILES);
        app.set_contextual_tips_enabled(false);
        app.show_pending_lesson();
        app.offer_next_step();
        assert!(lessons(&app).is_empty());
        assert_eq!(app.prediction.offered(), None);
    }

    #[test]
    fn the_next_step_yields_to_a_suggestion_and_states_its_cost() {
        let mut app = app();
        app.prediction.offer("Run the linter");
        app.offer_next_step();
        assert_eq!(app.prediction.offered(), Some("Run the linter"));

        app.prediction.clear();
        app.offer_next_step();
        let suggestion = app
            .prediction
            .offered()
            .map(str::to_string)
            .expect("an example");
        assert_eq!(suggestion, "/fleet Review these changes and run the tests");
        assert!(
            app.suggestion_line(&suggestion)
                .ends_with("uses more tokens")
        );
        assert!(!app.guidance.available(), "it spends the session allowance");
    }
}
