//! What Codewhale can do, in the user's words.
//!
//! The launch screen, Help and the lines shown during work all read these
//! tables, so a capability has one name and one way in wherever it appears.

use std::borrow::Cow;

use codewhale_config::AppMode;
use codewhale_execpolicy::ApprovalMode;
use codewhale_localization::{Locale, MessageId, tr};
use unicode_width::UnicodeWidthStr;

use crate::tui::app::App;
use crate::tui::shell_key_routing::{ShellBindingId, binding};

/// Saved sessions after which the launch screen stops offering examples.
pub(crate) const EXAMPLE_SESSIONS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    /// Shown as written; `fill` is what Enter puts in the composer.
    Command {
        shown: &'static str,
        fill: &'static str,
    },
    /// The key works as soon as Help closes.
    PermissionKey,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Capability {
    pub label: MessageId,
    pub entry: Entry,
    pub note: Option<MessageId>,
}

const fn command(label: MessageId, shown: &'static str, fill: &'static str) -> Capability {
    Capability {
        label,
        entry: Entry::Command { shown, fill },
        note: None,
    }
}

pub(crate) const CAPABILITIES: [Capability; 12] = [
    command(MessageId::CapabilityPlan, "/mode plan", "/mode plan"),
    Capability {
        label: MessageId::CapabilityPermissions,
        entry: Entry::PermissionKey,
        note: None,
    },
    command(MessageId::CmdUndoDescription, "/undo", "/undo"),
    command(MessageId::CapabilityResume, "/resume", "/resume"),
    command(MessageId::CmdProviderDescription, "/provider", "/provider"),
    command(MessageId::CapabilityReview, "/review", "/review "),
    Capability {
        label: MessageId::CmdFleetDescription,
        entry: Entry::Command {
            shown: "/fleet <task>",
            fill: "/fleet ",
        },
        note: Some(MessageId::CapabilityTeamNote),
    },
    command(MessageId::CmdViewDescription, "/view", "/view"),
    command(MessageId::CapabilityGoal, "/goal", "/goal "),
    command(MessageId::CapabilityPlugins, "/plugin", "/plugin"),
    command(MessageId::CmdRoleDescription, "/role", "/role "),
    command(MessageId::CmdRemoteControlDescription, "/rc", "/rc"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Example {
    Explain,
    FixBug,
    RunTests,
    Plan,
    Team,
    Review,
    Goal,
}

impl Example {
    pub(crate) const ALL: [Self; 7] = [
        Self::Explain,
        Self::FixBug,
        Self::RunTests,
        Self::Plan,
        Self::Team,
        Self::Review,
        Self::Goal,
    ];
    /// The launch screen's set: ordinary requests that need no command.
    pub(crate) const LAUNCH: [Self; 3] = [Self::Explain, Self::FixBug, Self::RunTests];

    pub(crate) fn label(self, locale: Locale) -> Cow<'static, str> {
        tr(
            locale,
            match self {
                Self::Explain => MessageId::ExampleExplain,
                Self::FixBug => MessageId::ExampleFixBug,
                Self::RunTests => MessageId::ExampleRunTests,
                Self::Plan => MessageId::ExamplePlan,
                Self::Team => MessageId::ExampleTeam,
                Self::Review => MessageId::ExampleReview,
                Self::Goal => MessageId::ExampleGoal,
            },
        )
    }

    /// The label for a lane `width` cells wide. The team example swaps to its
    /// short name rather than lose the note that it costs more.
    pub(crate) fn label_within(self, locale: Locale, width: usize) -> Cow<'static, str> {
        let label = self.label(locale);
        if self == Self::Team && label.width() + self.detail(locale).width() + 2 > width {
            return tr(locale, MessageId::ExampleTeamShort);
        }
        label
    }

    pub(crate) fn detail(self, locale: Locale) -> String {
        match self {
            Self::Explain | Self::FixBug | Self::RunTests | Self::Review => String::new(),
            Self::Plan => "/mode plan".into(),
            Self::Team => format!("/fleet · {}", tr(locale, MessageId::UsesMoreTokens)),
            Self::Goal => "/goal".into(),
        }
    }

    pub(crate) fn fill(self, locale: Locale) -> String {
        match self {
            Self::Explain | Self::Review => self.label(locale).into_owned(),
            Self::FixBug => tr(locale, MessageId::ExampleTeamPrompt).into_owned(),
            Self::RunTests => tr(locale, MessageId::ExampleRunTestsPrompt).into_owned(),
            Self::Plan => "/mode plan".into(),
            Self::Team => format!("/fleet {}", tr(locale, MessageId::ExampleTeamPrompt)),
            Self::Goal => format!("/goal {}", tr(locale, MessageId::ExampleGoalPrompt)),
        }
    }
}

/// Put `text` in the composer for the user to finish or send. Whatever was
/// there stays recoverable with undo.
pub(crate) fn fill_composer(app: &mut App, text: String) {
    app.clear_input_recoverable();
    app.line_began_with_slash = text.starts_with('/');
    app.cursor_position = text.chars().count();
    app.input = text;
    app.needs_redraw = true;
}

pub(crate) fn launch_is_first_run(app: &App) -> bool {
    !app.launch.recent_loading
        && app.launch.saved_sessions == 0
        && app.launch.total_workspace_sessions == 0
        && app.launch.recent.is_empty()
        && !app.launch.recent_expanded
        && !app.launch.return_to_session
        && app.pending_user_input_prompt.is_none()
}

/// The examples the launch screen should offer right now.
pub(crate) fn launch_examples(app: &App) -> &'static [Example] {
    if !app.guidance.enabled()
        || app.launch.recent_loading
        || (app.onboarding_needs_api_key && !launch_is_first_run(app))
        || app.launch.return_to_session
        || app.launch.recent_expanded
        || app.pending_user_input_prompt.is_some()
        || app.launch.saved_sessions >= EXAMPLE_SESSIONS
    {
        &[]
    } else {
        &Example::LAUNCH
    }
}

pub(super) fn accept_edits_asks_here(app: &App) -> bool {
    app.mode == AppMode::Agent
        && app.approval_mode == ApprovalMode::AcceptEdits
        && !app.launch.edits_in_place
}

/// What the current permission mode lets Codewhale do in this folder.
pub(crate) fn permission_line(app: &App) -> MessageId {
    if app.mode == AppMode::Plan {
        return MessageId::PermissionLinePlan;
    }
    match app.approval_mode {
        ApprovalMode::AcceptEdits if accept_edits_asks_here(app) => MessageId::PermissionLineAsk,
        ApprovalMode::AcceptEdits => MessageId::PermissionLineAcceptEdits,
        ApprovalMode::Suggest => MessageId::PermissionLineAsk,
        ApprovalMode::Auto => MessageId::PermissionLineAutoReview,
        ApprovalMode::Bypass => MessageId::PermissionLineFullAccess,
        ApprovalMode::Never => MessageId::PermissionLineNever,
    }
}

#[cfg(test)]
fn first_sentence(text: &str) -> Option<&str> {
    text.find(". ")
        .map(|at| at + 1)
        .or_else(|| text.find('。').map(|at| at + '。'.len_utf8()))
        .or_else(|| text.find("। ").map(|at| at + '।'.len_utf8()))
        .map(|end| &text[..end])
}

/// The permission key and what it does, for a prompt with `room` cells free.
pub(crate) fn permission_prompt_hint(locale: Locale, room: usize) -> String {
    let key = binding(ShellBindingId::PermissionCycle).footer_chord;
    [
        MessageId::ApprovalPermissionHint,
        MessageId::ConfigSectionPermissions,
    ]
    .into_iter()
    .map(|id| format!("  {key} {}", tr(locale, id)))
    .find(|hint| hint.width() <= room)
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands;

    #[test]
    fn every_capability_and_example_names_a_real_command() {
        let fills = CAPABILITIES
            .iter()
            .filter_map(|capability| match capability.entry {
                Entry::Command { fill, .. } => Some(fill.to_string()),
                Entry::PermissionKey => None,
            })
            .chain(Example::ALL.map(|example| example.fill(Locale::En)));
        for fill in fills.filter(|fill| fill.starts_with('/')) {
            let name = fill[1..].split(' ').next().unwrap_or_default();
            assert!(commands::get_command_info(name).is_some(), "{fill}");
        }
    }

    #[test]
    fn everyday_words_find_fleet_first() {
        for typed in ["/team", "/parallel"] {
            let hints = crate::tui::widgets::slash_completion_hints(
                typed,
                8,
                &[],
                Locale::En,
                None,
                codewhale_config::ProviderKind::Deepseek,
            );
            assert_eq!(hints[0].name, "/fleet", "{typed}");
        }
    }

    #[test]
    fn an_everyday_word_never_outranks_a_command_it_starts() {
        let first = |typed: &str| {
            crate::tui::widgets::slash_completion_hints(
                typed,
                8,
                &[],
                Locale::En,
                None,
                codewhale_config::ProviderKind::Deepseek,
            )[0]
            .name
            .clone()
        };
        assert_eq!(first("/perm"), "/permissions");
        assert_eq!(first("/revert"), "/undo");
    }

    #[test]
    fn an_everyday_word_fills_the_prompt_before_it_runs() {
        use commands::traits::menu_match_needs_second_enter as held;
        assert!(held("undo", "/revert") && held("undo", "/Rollback"));
        assert!(held("clear", "/cle") && held("undo", "/"));
        assert!(!held("model", "/") && !held("fleet", "/"));
        assert!(!held("undo", "/und") && !held("model", "/mo"));
    }

    fn app_in(workspace: &std::path::Path) -> App {
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(workspace),
        );
        app.launch.workspace = workspace.to_path_buf();
        app.launch.refresh_recent();
        app
    }

    #[test]
    fn accept_edits_is_described_as_the_engine_applies_it() {
        let repo = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(repo.path().join(".git")).expect("git marker");
        let nested = repo.path().join("crates");
        std::fs::create_dir(&nested).expect("subfolder");
        for folder in [repo.path(), nested.as_path()] {
            let mut app = app_in(folder);
            app.mode = AppMode::Agent;
            app.approval_mode = ApprovalMode::AcceptEdits;
            let asks = codewhale_engine::core::authority::file_write_asks_without_git(
                app.mode,
                app.approval_mode,
                folder,
                "write_file",
                &serde_json::json!({"path": "a.rs"}),
            );
            let expected = if asks {
                MessageId::PermissionLineAsk
            } else {
                MessageId::PermissionLineAcceptEdits
            };
            assert_eq!(asks, folder == nested);
            assert_eq!(permission_line(&app), expected);
            app.sandbox_backend = None;
            app.configured_sandbox_mode = Some("workspace-write".into());
            for &locale in Locale::shipped_complete() {
                app.ui_locale = locale;
                let permission = if asks {
                    MessageId::ChipPermissionAskBeforeEdits
                } else {
                    MessageId::ChipPermissionAcceptEdits
                };
                let (chip, _) = crate::tui::underwater::dial_chip(&app);
                assert!(chip.starts_with(tr(locale, permission).as_ref()), "{chip}");
                assert!(
                    chip.ends_with(tr(locale, MessageId::ChipFilesWorkspaceUnenforced).as_ref()),
                    "{chip}"
                );
                assert_eq!(app.approval_mode, ApprovalMode::AcceptEdits);
            }
        }
    }

    #[test]
    fn pending_session_counts_do_not_paint_first_run_examples() {
        use crate::tui::app::LaunchRowId;
        use crate::tui::underwater::{launch_rows_for_app, refresh_launch_row_hitboxes};

        let folder = tempfile::tempdir().expect("tempdir");
        let mut app = app_in(folder.path());
        app.launch.visible = true;
        app.launch.saved_sessions = 0;
        app.launch.recent.clear();
        app.launch.total_workspace_sessions = 0;
        app.launch.recent_loading = true;
        app.set_contextual_tips_enabled(true);
        for keyless in [false, true] {
            app.onboarding_needs_api_key = keyless;
            assert!(!launch_is_first_run(&app));
            assert!(launch_examples(&app).is_empty());
            refresh_launch_row_hitboxes(&mut app, ratatui::layout::Rect::new(0, 0, 80, 24));
            let rows = launch_rows_for_app(&app);
            assert!(rows.iter().any(|row| row.id == LaunchRowId::NewSession));
            assert!(
                !rows
                    .iter()
                    .any(|row| matches!(row.id, LaunchRowId::Example(_)))
            );
        }
        app.launch.recent_loading = false;
        assert!(launch_is_first_run(&app));
        assert_eq!(launch_examples(&app), Example::LAUNCH);
        app.launch.saved_sessions = 500;
        assert!(!launch_is_first_run(&app));
        assert!(launch_examples(&app).is_empty());
    }

    #[test]
    fn examples_stop_after_three_sessions_and_wait_for_a_model_only_after_the_first() {
        let folder = tempfile::tempdir().expect("tempdir");
        let mut app = app_in(folder.path());
        app.onboarding_needs_api_key = false;
        app.launch.saved_sessions = EXAMPLE_SESSIONS - 1;
        assert_eq!(launch_examples(&app), Example::LAUNCH);
        app.launch.saved_sessions = EXAMPLE_SESSIONS;
        assert!(launch_examples(&app).is_empty());
        app.onboarding_needs_api_key = true;
        app.launch.saved_sessions = 0;
        assert!(launch_is_first_run(&app));
        assert_eq!(launch_examples(&app), Example::LAUNCH);
        app.launch.saved_sessions = 1;
        assert!(!launch_is_first_run(&app));
        assert!(launch_examples(&app).is_empty());
        app.launch.saved_sessions = 0;
        app.set_contextual_tips_enabled(false);
        assert!(launch_examples(&app).is_empty());
    }

    #[test]
    fn a_starter_task_is_plain_text_that_waits_in_the_message_box() {
        let folder = tempfile::tempdir().expect("tempdir");
        for locale in Locale::shipped_complete() {
            for example in Example::LAUNCH {
                let fill = example.fill(*locale);
                assert!(!fill.is_empty() && !fill.starts_with('/'), "{fill}");
                assert_eq!(example.detail(*locale), "");
                let mut app = app_in(folder.path());
                let history = app.history.len();
                fill_composer(&mut app, fill.clone());
                assert_eq!(app.input, fill);
                assert_eq!(app.history.len(), history);
                assert!(!app.is_loading && app.queued_messages.is_empty());
            }
        }
        assert_eq!(
            Example::LAUNCH.map(|example| example.label(Locale::En)),
            [
                "Explain this project",
                "Find and fix a bug",
                "Run the tests"
            ]
        );
    }

    #[test]
    fn the_team_example_always_keeps_its_cost_note() {
        for locale in Locale::shipped_complete() {
            let detail = Example::Team.detail(*locale);
            assert!(detail.contains(tr(*locale, MessageId::UsesMoreTokens).as_ref()));
            let label = Example::Team.label_within(*locale, 53);
            assert!(
                label.width() + detail.width() + 2 <= 53,
                "{locale:?}: {label} {detail}"
            );
        }
    }

    #[test]
    fn a_narrow_prompt_keeps_a_whole_sentence() {
        for locale in Locale::shipped_complete() {
            let line = tr(*locale, MessageId::PermissionLinePlan);
            let first = first_sentence(&line).expect("two sentences");
            assert!(first.width() < line.width(), "{locale:?}");
        }
    }
}
