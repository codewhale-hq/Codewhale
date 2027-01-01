//! Coherent shell grammar for the underwater TUI.
//!
//! This module owns phase, responsive density, the empty-state composition,
//! and the compact header/footer fact budget. Product data still belongs to
//! [`App`]; this is only its terminal projection. Keeping these decisions in
//! one place prevents the default UI from drifting back into a header +
//! sidebar + dashboard + footer composition with four owners for one fact.

mod lockup;

use std::borrow::Cow;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthStr;

use crate::tui::{
    app::{App, OnboardingState},
    ocean::COMPLETION_BREATH_MS,
    views::ModalKind,
};
use codewhale_config::AppMode;
use codewhale_execpolicy::ApprovalMode;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette::ChromeInk;
use codewhale_tui_kit::ui_text::{semantic_truncate, text_display_width};

/// Responsive density tier. It changes how much truth is shown, never the
/// underlying state grammar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellTier {
    Compact,
    Normal,
    Wide,
}

/// What one launch key produces. The composer holds focus and takes every
/// ordinary key, so the only launch-owned input is F1 help; the card's
/// rows are driven by Up/Down + Enter (and the mouse) through
/// [`run_launch_card_row`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchAction {
    None,
    ConnectModel,
    /// Reopen the unanswered `request_user_input` card at the top of the
    /// stack, keeping any questions already answered in this request.
    AnswerQuestion,
    /// The prominent new-session entry: begin a fresh session in the
    /// current workspace.
    NewSession,
    ReturnToSession,
    /// Resume one recent-work row by session id.
    ResumeSession(String),
    /// The see-all overflow: open the full session picker.
    BrowseSessions,
    ShowRecent,
    /// Inspect and manage the servers counted by the MCP summary.
    McpManager,
    ChangeFolder,
    /// Put one worked example in the composer without sending it.
    Example(crate::tui::discovery::Example),
    Help,
}

/// Translate a launch key into one product action. Reached only through
/// [`LaunchComposerKey::MenuChord`]; every other key belongs to the
/// composer authority.
pub fn handle_launch_key(
    _launch: &mut crate::tui::app::LaunchState,
    key: KeyEvent,
    _locale: Locale,
) -> LaunchAction {
    match key.code {
        KeyCode::F(1) => LaunchAction::Help,
        _ => LaunchAction::None,
    }
}

/// One interactive row on the startup card: the prominent new-session
/// entry, one recent-work row, or the see-all overflow. Labels are
/// localized; `detail` is right-aligned metadata (a recent row's age).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchCardRow {
    pub id: crate::tui::app::LaunchRowId,
    pub label: String,
    pub detail: String,
    /// The card's leading action paints prominent when it is neither
    /// keyboard-selected nor hovered.
    pub prominent: bool,
    warning: bool,
}

/// A recent session projected for the card: the display title plus its
/// right-aligned detail line. Preformatted by the caller so the renderer
/// stays deterministic for golden buffers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRecentEntry {
    pub id: String,
    pub title: String,
    pub detail: String,
}

/// The session rows in paint/click/keyboard order: the prominent
/// new-session entry first, then recent work, then the see-all overflow
/// when more sessions sit behind the inline list. The card leaves the
/// new-session entry out while there is no session to be new beside.
#[must_use]
pub fn launch_card_rows(
    locale: Locale,
    recent: &[LaunchRecentEntry],
    has_more: bool,
) -> Vec<LaunchCardRow> {
    let mut rows = Vec::with_capacity(recent.len() + 2);
    rows.push(LaunchCardRow {
        id: crate::tui::app::LaunchRowId::NewSession,
        label: tr(locale, MessageId::LaunchNewSession).into_owned(),
        detail: String::new(),
        prominent: true,
        warning: false,
    });
    rows.extend(recent.iter().map(|entry| LaunchCardRow {
        id: crate::tui::app::LaunchRowId::Recent(entry.id.clone()),
        label: entry.title.clone(),
        detail: entry.detail.clone(),
        prominent: false,
        warning: false,
    }));
    if has_more {
        rows.push(LaunchCardRow {
            id: crate::tui::app::LaunchRowId::SeeAll,
            label: tr(locale, MessageId::LaunchSeeAllSessions).into_owned(),
            detail: String::new(),
            prominent: false,
            warning: false,
        });
    }
    rows
}

/// Project the launch state's loaded recent-work list into card entries:
/// display titles with right-aligned relative ages, like the resume
/// picker. Pure projection of loaded state — no disk reads.
fn launch_recent_entries(app: &App) -> (Vec<LaunchRecentEntry>, bool) {
    let recent = app
        .launch
        .recent
        .iter()
        .map(|session| {
            let raw = codewhale_engine::session_manager::extract_title(&session.title);
            let title = if raw == "Session" || raw.trim().is_empty() {
                codewhale_engine::session_manager::truncate_id(&session.id).to_string()
            } else {
                raw.to_string()
            };
            let age = crate::tui::session_picker::format_relative_time(
                &session.updated_at,
                app.ui_locale,
            );
            LaunchRecentEntry {
                id: session.id.clone(),
                title,
                detail: if session.interrupted {
                    format!(
                        "{} · {age}",
                        tr(app.ui_locale, MessageId::AgentStatusInterrupted)
                    )
                } else {
                    age
                },
            }
        })
        .collect::<Vec<_>>();
    // More sessions than the inline cap, a background read still in flight,
    // or sessions the card's filter dropped that `/resume` still lists (empty
    // auto-created shells): either way the see-all row is how the truth stays
    // reachable.
    let has_more = app.launch.recent_loading
        || app.launch.total_workspace_sessions > recent.len()
        || (recent.is_empty() && app.launch.has_scoped_sessions);
    (recent, has_more)
}

/// Both painting and input use the same primary action on revisited home.
fn home_card_rows(
    app: &App,
    recent: &[LaunchRecentEntry],
    has_more: bool,
    show_connect_model: bool,
) -> Vec<LaunchCardRow> {
    let mut rows = launch_card_rows(app.ui_locale, recent, has_more);
    if !app.launch.recent_expanded
        && let Some(row) = rows
            .iter_mut()
            .find(|row| matches!(row.id, crate::tui::app::LaunchRowId::Recent(_)))
    {
        row.label = tr(app.ui_locale, MessageId::CloudContinue).into_owned();
    }
    if !app.launch.recent_expanded
        && has_more
        && !app.launch.recent.is_empty()
        && let Some(row) = rows
            .iter_mut()
            .find(|r| r.id == crate::tui::app::LaunchRowId::SeeAll)
    {
        row.id = crate::tui::app::LaunchRowId::ShowRecent;
        row.label = tr(app.ui_locale, MessageId::LaunchRecentHeading).into_owned();
        row.detail = if crate::tui::color_compat::ascii_safe_enabled() {
            "Up"
        } else {
            "↑"
        }
        .into();
    }
    if app.launch.return_to_session {
        if let Some(row) = rows
            .iter_mut()
            .find(|r| r.id == crate::tui::app::LaunchRowId::NewSession)
        {
            row.id = crate::tui::app::LaunchRowId::ReturnToSession;
            row.label = tr(app.ui_locale, MessageId::HomeBackToConversation).into_owned();
            row.detail = "Esc".into();
        }
    } else if show_connect_model {
        if let Some(row) = rows
            .iter_mut()
            .find(|r| r.id == crate::tui::app::LaunchRowId::NewSession)
        {
            row.prominent = false;
        }
        rows.insert(
            0,
            LaunchCardRow {
                id: crate::tui::app::LaunchRowId::ConnectModel,
                label: tr(app.ui_locale, MessageId::ConnectionSetupTitle).into_owned(),
                detail: "/connect".to_string(),
                prominent: true,
                warning: false,
            },
        );
    }
    // An unanswered question outranks every other row: the engine is parked
    // on this answer, so a person who wandered back to Home needs the way
    // back to it before anything else on the card.
    if let Some((_, request)) = app.pending_user_input_prompt.as_ref() {
        // Every row that would replace the conversation is inert while the
        // engine is parked here: switching sessions drops the pending request
        // with the session that owns it. Only the way back to the question,
        // the way back to the conversation, and surfaces that do not swap the
        // session stay.
        rows.retain(|row| {
            !matches!(
                row.id,
                crate::tui::app::LaunchRowId::NewSession
                    | crate::tui::app::LaunchRowId::Recent(_)
                    | crate::tui::app::LaunchRowId::SeeAll
                    | crate::tui::app::LaunchRowId::ShowRecent
            )
        });
        rows.insert(
            0,
            LaunchCardRow {
                id: crate::tui::app::LaunchRowId::AnswerQuestion,
                label: tr(app.ui_locale, MessageId::UserInputActionRequired).into_owned(),
                detail: request
                    .questions
                    .first()
                    .map(|question| question.header.clone())
                    .unwrap_or_default(),
                prominent: false,
                warning: true,
            },
        );
    }
    rows
}

fn launch_extension_rows(app: &App) -> Vec<LaunchCardRow> {
    use crate::tui::app::LaunchRowId;
    let mut rows = Vec::new();
    let servers = app
        .mcp_snapshot
        .as_ref()
        .map(|snapshot| snapshot.servers.as_slice());
    let configured = servers.map_or(app.mcp_configured_count, |rows| rows.len());
    if configured > 0 {
        let required_problems = servers
            .unwrap_or_default()
            .iter()
            .filter(|s| {
                s.enabled && s.required && !s.connected && (s.error.is_some() || s.auth_required)
            })
            .count();
        let connectors = tr(app.ui_locale, MessageId::ExtensionsTabConnectors);
        let label = if required_problems > 0 {
            format!(
                "{connectors} · {} ({required_problems})",
                tr(app.ui_locale, MessageId::ExtensionsStateError)
            )
        } else {
            format!("{connectors}  {configured}")
        };
        rows.push(LaunchCardRow {
            id: LaunchRowId::McpManager,
            label,
            detail: "/mcp".into(),
            prominent: false,
            warning: required_problems > 0,
        });
    }
    rows
}

fn launch_folder_row(locale: Locale) -> LaunchCardRow {
    LaunchCardRow {
        id: crate::tui::app::LaunchRowId::ChangeFolder,
        label: tr(locale, MessageId::WorkspacePickerTitle).into_owned(),
        detail: "/cd".into(),
        prominent: false,
        warning: false,
    }
}

/// The way into the list of what Codewhale can do.
fn launch_guide_row(locale: Locale) -> LaunchCardRow {
    LaunchCardRow {
        id: crate::tui::app::LaunchRowId::Capabilities,
        label: tr(locale, MessageId::HelpGroupCapabilities).into_owned(),
        detail: "F1".into(),
        prominent: false,
        warning: false,
    }
}

fn launch_example_rows(
    examples: &[crate::tui::discovery::Example],
    locale: Locale,
    lane: usize,
) -> Vec<LaunchCardRow> {
    examples
        .iter()
        .map(|example| LaunchCardRow {
            id: crate::tui::app::LaunchRowId::Example(*example),
            label: example.label_within(locale, lane).into_owned(),
            detail: example.detail(locale),
            prominent: false,
            warning: false,
        })
        .collect()
}

/// The card's rows for live `App` state, for keyboard navigation and Enter.
///
/// The painted rows are the authority. Paint sheds the tail of the recent
/// list to fit a short pane and turns the overflow row on when it does, so a
/// list built here from scratch would let Up/Down land on — and Enter resume
/// — a session the screen is not showing. `row_hitboxes` is what the last
/// frame actually drew, in paint order, and `mouse_ui` indexes that same
/// list: one ordering for paint, mouse, and keyboard, with no second state.
#[must_use]
pub fn launch_rows_for_app(app: &App) -> Vec<LaunchCardRow> {
    let (recent, _) = launch_recent_entries(app);
    // An empty pane has no navigable rows, including before its first paint.
    // A preserved multiline draft can legitimately leave no room for home.
    let recent = if app.launch.recent_expanded {
        recent.as_slice()
    } else {
        &recent[..recent.len().min(1)]
    };
    let mut superset = home_card_rows(
        app,
        recent,
        true,
        app.onboarding_needs_api_key && !app.launch.return_to_session,
    );
    superset.extend(launch_extension_rows(app));
    superset.push(launch_folder_row(app.ui_locale));
    superset.push(launch_guide_row(app.ui_locale));
    superset.extend(launch_example_rows(
        crate::tui::discovery::launch_examples(app),
        app.ui_locale,
        usize::MAX,
    ));
    app.launch
        .row_hitboxes
        .iter()
        .filter_map(|(id, _)| superset.iter().find(|row| &row.id == id).cloned())
        .collect()
}

/// Re-anchor the card's clickable rows on what `area` just painted.
///
/// The frame renderer calls this instead of rebuilding hitboxes inline, so
/// the row list keyboard and mouse read back cannot describe a row the
/// transcript did not draw.
pub fn refresh_launch_row_hitboxes(app: &mut App, area: Rect) {
    let state = launch_empty_state(app, area);
    let previous = std::mem::take(&mut app.launch.row_hitboxes);
    app.launch.row_hitboxes = state
        .rows
        .into_iter()
        .filter_map(|(id, row)| {
            let y = area.y.checked_add(u16::try_from(row).ok()?)?;
            (y < area.y.saturating_add(area.height)).then_some((
                id,
                Rect::new(area.x + state.text_column.x, y, state.text_column.width, 1),
            ))
        })
        .collect();
    // A pane that shrank can leave the highlight past the last painted row.
    // Clear it rather than clamping: clamping would silently move the
    // selection onto a different session.
    let changed = |index: usize| {
        app.launch
            .row_hitboxes
            .get(index)
            .is_none_or(|(id, _)| previous.get(index).is_some_and(|(old, _)| id != old))
    };
    if app.launch.menu_selected.is_some_and(changed) {
        app.launch.menu_selected = None;
    }
    if app.launch.hovered_row.is_some_and(changed) {
        app.launch.hovered_row = None;
    }
}

/// The click twin of [`run_launch_card_row`]: one card row id runs the
/// same action the keyboard's Enter runs, so mouse and keyboard share one
/// contract.
#[must_use]
pub fn launch_row_click_action(id: &crate::tui::app::LaunchRowId) -> LaunchAction {
    match id {
        crate::tui::app::LaunchRowId::ConnectModel => LaunchAction::ConnectModel,
        crate::tui::app::LaunchRowId::AnswerQuestion => LaunchAction::AnswerQuestion,
        crate::tui::app::LaunchRowId::NewSession => LaunchAction::NewSession,
        crate::tui::app::LaunchRowId::ReturnToSession => LaunchAction::ReturnToSession,
        crate::tui::app::LaunchRowId::Recent(session_id) => {
            LaunchAction::ResumeSession(session_id.clone())
        }
        crate::tui::app::LaunchRowId::SeeAll => LaunchAction::BrowseSessions,
        crate::tui::app::LaunchRowId::ShowRecent => LaunchAction::ShowRecent,
        crate::tui::app::LaunchRowId::McpManager => LaunchAction::McpManager,
        crate::tui::app::LaunchRowId::ChangeFolder => LaunchAction::ChangeFolder,
        crate::tui::app::LaunchRowId::Capabilities => LaunchAction::Help,
        crate::tui::app::LaunchRowId::Example(example) => LaunchAction::Example(*example),
    }
}

/// Ask before resuming: open the confirmation popup for `session_id`.
///
/// Both the card's Enter and a click on a recent row route here. Resuming
/// replaces the whole session context, and the popup is where that is said —
/// an arming line over the composer read as chrome rather than as a question.
pub fn open_launch_resume_confirm(app: &mut App, session_id: &str) {
    if app.view_stack.top_kind() == Some(crate::tui::views::ModalKind::LaunchResumeConfirm) {
        return;
    }
    let entry = app
        .launch
        .recent
        .iter()
        .find(|entry| entry.id == session_id);
    let title = entry
        .map(|entry| entry.title.clone())
        .unwrap_or_else(|| session_id.to_string());
    let detail = entry
        .map(|entry| {
            let when =
                crate::tui::session_picker::format_relative_time(&entry.updated_at, app.ui_locale);
            format!(
                "{when} · {}",
                crate::tui::session_picker::format_message_count(
                    entry.message_count,
                    app.ui_locale
                )
            )
        })
        .unwrap_or_default();
    app.view_stack.push(
        crate::tui::launch_resume_confirm::LaunchResumeConfirmView::new(
            session_id.to_string(),
            title,
            detail,
            app.ui_locale,
        ),
    );
    app.needs_redraw = true;
}

/// Bring the unanswered `request_user_input` card back to the front.
///
/// A question is answerable only when its card holds the top of the stack.
/// The card can be buried under another view (a picker opened from the
/// composer), and a failed or cancelled submit can leave the request pending
/// with no card at all. Both cases need one way back, so this raises the
/// existing card when there is one and otherwise rebuilds it from the
/// request retained on [`App`].
///
/// Returns whether a question was actually waiting to be answered.
pub fn reopen_pending_question(app: &mut App) -> bool {
    let Some((tool_id, request)) = app.pending_user_input_prompt.clone() else {
        return false;
    };
    let raised = app
        .view_stack
        .raise_matching(|view| view.user_input_request_id() == Some(tool_id.as_str()));
    if !raised {
        app.view_stack
            .push(crate::tui::user_input::UserInputView::new(
                tool_id,
                request,
                app.ui_locale,
            ));
    }
    // The card was only a way station. Leaving Home visible would paint it
    // back over the conversation as soon as the sheet closes, so the answer
    // would land behind the card that sent the person to it.
    app.launch.dismiss();
    app.needs_redraw = true;
    true
}

#[must_use]
pub(crate) fn effective_launch_selection(
    app: &App,
    first_row: Option<&crate::tui::app::LaunchRowId>,
) -> Option<usize> {
    let connect_is_default = first_row == Some(&crate::tui::app::LaunchRowId::ConnectModel)
        && app.launch.dissolve_started_ms.is_none()
        && !app.launch.return_to_session
        && app.input.trim().is_empty();
    app.launch
        .menu_selected
        .or_else(|| connect_is_default.then_some(0))
}

/// Run the card's highlighted row. Enter on the card is the list's runner.
pub fn run_launch_card_row(rows: &[LaunchCardRow], menu_selected: Option<usize>) -> LaunchAction {
    let Some(selected) = menu_selected else {
        return LaunchAction::None;
    };
    match rows.get(selected) {
        None => LaunchAction::None,
        Some(row) => launch_row_click_action(&row.id),
    }
}

/// What the pre-session composer layer decided about one key.
///
/// This is only an admission guard, never an input implementation: the
/// startup composer is the session's own [`crate::tui::app::ComposerState`],
/// and every editing key is answered by the conversation composer match in
/// the event loop — the single composer input authority — exactly as it
/// would be in a live session. Word motion, selection, completion menus,
/// attachments, history, paste bursts, and vim behaviour therefore cannot
/// drift from the shell. Only three things are launch-specific here: an
/// empty Enter, F1 help, and submitting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchComposerKey {
    /// The key is fully consumed and does nothing more (Enter on an empty
    /// composer with no menu entry highlighted: there is no row to run and
    /// nothing to send; Esc clearing the menu highlight or bringing the
    /// card back).
    Consumed,
    /// Submit the composed message through the normal dispatch path.
    Submit,
    /// The launch chord (F1 help): the same key is then handed to
    /// [`handle_launch_key`]. It deliberately wins over its composer
    /// meaning while the launch screen is up.
    MenuChord,
    /// Not launch-specific: the conversation composer match below owns the
    /// key. The event loop must not run [`handle_launch_key`] for it.
    ComposerAuthority,
    /// Move the launch card's row selection (Up/Down while the card is up).
    MenuNavigate(i32),
    /// Run the card's highlighted row. Revisited home retains its draft;
    /// on startup, only an empty composer yields Enter to the card.
    MenuRun,
}

pub(crate) fn leave_card_for_draft(app: &mut App) {
    if !app.launch.visible || app.input.is_empty() {
        return;
    }
    app.launch.menu_selected = None;
    if app.launch.return_to_session {
        app.launch.dismiss();
    } else {
        app.launch.dissolve_card(app.ambient_clock_ms);
    }
}

/// Admit one key for the pre-session composer.
///
/// Editing keys are never handled here — they fall through to the
/// conversation composer match so there is exactly one composer input
/// system. Only F1 help stays launch-owned via
/// [`LaunchComposerKey::MenuChord`].
pub fn handle_launch_composer_key(app: &mut App, key: KeyEvent) -> LaunchComposerKey {
    if app.launch.return_to_session && key.code == KeyCode::Esc {
        app.launch.dismiss();
        return LaunchComposerKey::Consumed;
    }
    let multiline = app.composer_multiline_mode;
    let card_up = app.launch.dissolve_started_ms.is_none();
    let arrows_move_rows = card_up && (app.launch.return_to_session || app.input.is_empty());
    match key.code {
        KeyCode::Enter
            if app.use_paste_burst_detection
                && !app.bracketed_paste_seen
                && !(app.bracketed_paste_trusted && app.use_bracketed_paste)
                && key.modifiers == KeyModifiers::NONE
                && app
                    .paste_burst
                    .newline_should_insert_instead_of_submit(std::time::Instant::now()) =>
        {
            if app.launch.return_to_session {
                app.launch.dismiss();
            } else {
                app.launch.dissolve_card(app.ambient_clock_ms);
            }
            LaunchComposerKey::ComposerAuthority
        }
        KeyCode::Enter
            if crate::tui::composer_ui::composer_submit_chord(key, multiline).is_some() =>
        {
            if key.modifiers != KeyModifiers::NONE
                && let Some(pending) = app.flush_paste_burst_before_modified_input_if_enabled()
            {
                app.insert_str(&pending);
            }
            let row_selected = card_up
                && effective_launch_selection(
                    app,
                    app.launch.row_hitboxes.first().map(|(id, _)| id),
                )
                .is_some_and(|index| index < app.launch.row_hitboxes.len());
            if row_selected && (app.launch.return_to_session || app.input.trim().is_empty()) {
                LaunchComposerKey::MenuRun
            } else if app.composer_shows_send() {
                LaunchComposerKey::Submit
            } else {
                LaunchComposerKey::Consumed
            }
        }
        KeyCode::Up if arrows_move_rows => LaunchComposerKey::MenuNavigate(-1),
        KeyCode::Down if arrows_move_rows => LaunchComposerKey::MenuNavigate(1),
        // Esc walks back one step: a highlighted row is unhighlighted;
        // an empty composer with the card gone brings the card back. A draft
        // in the composer keeps Esc's composer meaning.
        KeyCode::Esc if card_up && app.launch.menu_selected.is_some() => {
            app.launch.menu_selected = None;
            LaunchComposerKey::Consumed
        }
        KeyCode::Esc if card_up && app.launch.recent_expanded => {
            app.launch.recent_expanded = false;
            app.launch.hovered_row = None;
            LaunchComposerKey::Consumed
        }
        KeyCode::Esc if !card_up && app.input.is_empty() => {
            app.launch.restore_card();
            LaunchComposerKey::Consumed
        }
        KeyCode::F(1) => LaunchComposerKey::MenuChord,
        // Every other key — text, caret motion, word motion, selection,
        // newline chords, Home/End, kill/chord editing, vim motions, Esc,
        // Tab, history — is answered by the conversation composer authority.
        _ => {
            // Typing goes straight to the composer, and the first keystroke
            // dissolves the card (founder decision, 2026-09-02).
            if card_up
                && matches!(key.code, KeyCode::Char(_))
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
            {
                if app.launch.return_to_session {
                    app.launch.dismiss();
                } else {
                    app.launch.dissolve_card(app.ambient_clock_ms);
                }
            }
            LaunchComposerKey::ComposerAuthority
        }
    }
}

impl ShellTier {
    // `for_area` (the two-dimensional variant) went with the empty state's
    // tier branch: the idle caption sheds detail continuously now, so nothing
    // was left that wanted a coarse three-way answer about a whole Rect. The
    // row and column floors it encoded still exist, spelled out as
    // `AMBIENT_MIN_CHAT_HEIGHT` / `AMBIENT_MIN_CHAT_WIDTH` where the layout
    // can honour them.
    #[must_use]
    pub fn for_chrome_width(width: u16) -> Self {
        if width < 60 {
            Self::Compact
        } else if width < 110 {
            Self::Normal
        } else {
            Self::Wide
        }
    }
}

/// Perceptual session phase. Every treatment reads from this same enum so a
/// footer cannot say `idle` while the transcript is asking for approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellPhase {
    Idle,
    Typing,
    Working,
    /// A live verification pass (tests/checks/lints). Same clock family as
    /// `Working` but rendered as the metered braille tick — checking, not
    /// searching (ocean state model).
    Verifying,
    Waiting,
    Approval,
    Done,
    Failed,
}

/// The one truthful verb shown while a turn is live. This deliberately stays
/// smaller than the tool taxonomy: the phase strip only needs to distinguish
/// hidden reasoning, read-shaped exploration, other tool use, verification,
/// and generic model work. It never exposes reasoning text or tool arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LiveActivityKind {
    Working,
    Compacting,
    AutoCompacting,
    Reasoning,
    Reading,
    UsingTool,
    UsingSubagents,
    Verifying,
}

/// Bounded projection of live turn activity. Completed entries are ignored,
/// so an `ActiveCell` retained until `TurnComplete` cannot keep the shell in a
/// false working state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LiveActivity {
    kind: LiveActivityKind,
    running_tools: usize,
}

impl LiveActivity {
    #[must_use]
    pub(crate) fn from_app(app: &App) -> Self {
        let tools = running_tool_facts(app);
        let kind = if app
            .active_compaction
            .as_ref()
            .is_some_and(|compaction| compaction.auto)
        {
            LiveActivityKind::AutoCompacting
        } else if app.active_compaction.is_some() {
            LiveActivityKind::Compacting
        } else if tools.verifying {
            LiveActivityKind::Verifying
        } else if super::subagent_routing::running_agent_count(app) > 0 {
            LiveActivityKind::UsingSubagents
        } else if tools.count > 0 && tools.all_reading {
            LiveActivityKind::Reading
        } else if tools.count > 0 {
            LiveActivityKind::UsingTool
        } else if app.streaming_thinking_active_entry.is_some() {
            LiveActivityKind::Reasoning
        } else {
            LiveActivityKind::Working
        };
        Self {
            kind,
            running_tools: tools.count,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LiveActivityKind {
        self.kind
    }

    #[must_use]
    fn is_explicit(self) -> bool {
        !matches!(self.kind, LiveActivityKind::Working)
    }

    #[must_use]
    fn label(self, locale: Locale) -> Cow<'static, str> {
        match self.kind {
            LiveActivityKind::Working => tr(locale, MessageId::PhaseWorking),
            LiveActivityKind::Compacting => tr(locale, MessageId::ContextManualCompacting),
            LiveActivityKind::AutoCompacting => tr(locale, MessageId::ContextAutoCompacting),
            LiveActivityKind::Reasoning => tr(locale, MessageId::PhaseReasoning),
            LiveActivityKind::Reading => tr(locale, MessageId::PhaseReading),
            LiveActivityKind::UsingTool => tr(locale, MessageId::PhaseUsingTool),
            LiveActivityKind::UsingSubagents => tr(locale, MessageId::PhaseSubagents),
            LiveActivityKind::Verifying => tr(locale, MessageId::PhaseVerifying),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RunningToolFacts {
    count: usize,
    all_reading: bool,
    verifying: bool,
}

impl Default for RunningToolFacts {
    fn default() -> Self {
        Self {
            count: 0,
            all_reading: true,
            verifying: false,
        }
    }
}

impl RunningToolFacts {
    fn observe(&mut self, reading: bool, verifying: bool) {
        self.count = self.count.saturating_add(1);
        self.all_reading &= reading;
        self.verifying |= verifying;
    }
}

const WORKING_BUBBLE_FRAMES: [&str; 8] = ["⠀", "⢀", "⣀", "⣄", "⣤", "⣦", "⣶", "⣿"];
const COMPLETION_RELEASE_MS: u128 = 560;
// The idle whale portrait rows (IDLE_WHALE_ROWS / UWU_IDLE_WHALE_ROWS) and
// their caustic shimmer were deleted per the 2026-08-29 founder directive:
// hand-drawn whale art is out; the only sanctioned terminal mark is the one
// generated from the brand master path. The ambient empty-state surface
// (wordmark, context caption, prompt) below is not whale art and stays.

impl ShellPhase {
    #[must_use]
    pub fn from_app(app: &App) -> Self {
        Self::from_app_with_activity(app, LiveActivity::from_app(app))
    }

    #[must_use]
    pub(crate) fn from_app_with_activity(app: &App, activity: LiveActivity) -> Self {
        if matches!(
            app.view_stack.top_kind(),
            Some(ModalKind::Approval | ModalKind::Elevation | ModalKind::UserInput)
        ) {
            return Self::Approval;
        }
        if matches!(
            activity.kind(),
            LiveActivityKind::Compacting | LiveActivityKind::AutoCompacting
        ) {
            // A typed CompactionStarted event is newer and more specific than
            // a prior turn's failed projection. Keep the recovery operation
            // visible until its matching terminal event arrives.
            return Self::Working;
        }
        if app.turn_error_posted
            || matches!(app.runtime_turn_status.as_deref(), Some("failed" | "error"))
        {
            return Self::Failed;
        }
        // A child agent's unanswered approval or question is the person's
        // move, even while other agents keep working: the footer says
        // "waiting on you", not "agents underway" (#6565).
        if app.pending_user_input_prompt.is_some()
            || !app.pending_child_requests.is_empty()
            || app
                .task_panel
                .iter()
                .any(|task| matches!(task.status.as_str(), "waiting" | "needs_user"))
        {
            return Self::Waiting;
        }
        if app.is_loading
            || matches!(app.runtime_turn_status.as_deref(), Some("in_progress"))
            || activity.is_explicit()
        {
            if activity.kind() == LiveActivityKind::Verifying {
                return Self::Verifying;
            }
            return Self::Working;
        }
        if !app.input.is_empty() {
            return Self::Typing;
        }
        if matches!(app.runtime_turn_status.as_deref(), Some("completed")) {
            return Self::Done;
        }
        Self::Idle
    }

    #[must_use]
    pub fn label(self, locale: Locale) -> Cow<'static, str> {
        match self {
            Self::Idle => tr(locale, MessageId::PhaseIdle),
            Self::Typing => tr(locale, MessageId::PhaseDraft),
            Self::Working => tr(locale, MessageId::PhaseWorking),
            Self::Verifying => tr(locale, MessageId::PhaseVerifying),
            Self::Waiting | Self::Approval => tr(locale, MessageId::PhaseWaitingOnYou),
            Self::Done => tr(locale, MessageId::PhaseDone),
            Self::Failed => tr(locale, MessageId::PhaseFailed),
        }
    }
}

/// Exhaustive on purpose: a new [`AppMode`] must be handed a Policy ink
/// deliberately rather than inheriting act's by falling through a wildcard.
pub(crate) fn header_mode_ink(mode: AppMode) -> ChromeInk {
    match mode {
        AppMode::Plan => ChromeInk::PolicyPlan,
        AppMode::Agent => ChromeInk::PolicyAct,
    }
}

pub(crate) fn header_permission_ink(mode: ApprovalMode) -> ChromeInk {
    match mode {
        ApprovalMode::Suggest | ApprovalMode::AcceptEdits | ApprovalMode::Never => {
            ChromeInk::PermissionAsk
        }
        ApprovalMode::Auto => ChromeInk::PermissionAutoReview,
        ApprovalMode::Bypass => ChromeInk::PermissionFullAccess,
    }
}

/// One posture word with its ink — the unit the classic header's lockup was
/// made of, now carried as merged-footer chips.
pub(crate) type PostureChip = (Cow<'static, str>, ChromeInk);

/// The permission dial stop as the Tideline footer's one posture chip: the
/// Plan word in [`header_mode_ink`] while planning, otherwise the posture
/// phrase in [`header_permission_ink`]. The filesystem scope notice, when it
/// deviates, folds into the chip's text.
pub(crate) fn dial_chip(app: &App) -> PostureChip {
    let mut chip = if app.mode == AppMode::Plan {
        dial_chip_for(app.ui_locale, app.mode, app.approval_mode)
    } else {
        (
            permission_label(app),
            header_permission_ink(app.approval_mode),
        )
    };
    if let Some(scope) = filesystem_scope_notice(app) {
        chip.0 = format!("{} · {scope}", chip.0).into();
    }
    if let Some(label) = app.conversation_mode_label() {
        chip.0 = format!("{label} · {}", chip.0).into();
    }
    chip
}

pub(crate) fn dial_chip_for(locale: Locale, mode: AppMode, approval: ApprovalMode) -> PostureChip {
    if mode == AppMode::Plan {
        return (mode_label(locale, mode), header_mode_ink(mode));
    }
    (
        codewhale_engine::core::authority::permission_label_for(locale, mode, approval),
        header_permission_ink(approval),
    )
}

/// Summarize only tools whose lifecycle is actually `Running`. A read label
/// is earned only when every running entry is read/exploration-shaped; mixed
/// work stays the neutral `using tool`. Verification wins because it is the
/// existing stronger promise made by the phase strip.
fn running_tool_facts(app: &App) -> RunningToolFacts {
    use crate::tui::history::{HistoryCell, ToolCell, ToolStatus};
    use crate::tui::widgets::tool_card::{ToolFamily, tool_family_for_name};

    let mut facts = RunningToolFacts::default();
    let Some(active) = app.active_cell.as_ref() else {
        return facts;
    };
    for cell in active.entries() {
        let HistoryCell::Tool(tool) = cell else {
            continue;
        };
        match tool {
            ToolCell::Exec(exec) if exec.status.is_active() => {
                facts.observe(false, exec_is_verification(&exec.command));
            }
            ToolCell::Generic(generic) if generic.status.is_active() => {
                let family = tool_family_for_name(&generic.name);
                facts.observe(
                    matches!(family, ToolFamily::Read | ToolFamily::Find),
                    family == ToolFamily::Verify || generic.name == "read_lints",
                );
            }
            ToolCell::Exploring(exploring) => {
                for entry in &exploring.entries {
                    if entry.status.is_active() {
                        facts.observe(true, false);
                    }
                }
            }
            ToolCell::WebSearch(search) if search.status.is_active() => {
                facts.observe(true, false);
            }
            other if other.status().is_some_and(ToolStatus::is_active) => {
                facts.observe(false, false);
            }
            _ => {}
        }
    }
    facts
}

pub(crate) fn exec_is_verification(command: &str) -> bool {
    let trimmed = command.trim_start();
    let mut tokens = trimmed.split_whitespace();
    let first = tokens.next().unwrap_or("");
    let second = tokens.next().unwrap_or("");
    match first {
        "cargo" => matches!(second, "test" | "check" | "clippy" | "nextest"),
        "go" => matches!(second, "test" | "vet"),
        "npm" | "pnpm" | "yarn" | "bun" => matches!(second, "test" | "lint" | "check"),
        "make" => matches!(second, "test" | "check" | "lint"),
        "python" | "python3" => trimmed.contains("-m pytest") || trimmed.contains("-m unittest"),
        "pytest" | "jest" | "vitest" | "tsc" | "eslint" | "ruff" | "mypy" | "clippy-driver"
        | "golangci-lint" | "shellcheck" => true,
        _ => false,
    }
}

fn completion_elapsed_ms(app: &App) -> Option<u128> {
    if !app.motion_policy().allows_decorative() {
        return None;
    }
    app.ocean_completion_started_at
        .map(|started| started.elapsed().as_millis())
        .filter(|elapsed| *elapsed < COMPLETION_BREATH_MS)
}

/// Truthful window-title activity verb for the OSC-0 whale animation.
///
/// Uses short English fragments (with fixed-width ellipsis) so alt-tabbed
/// sessions stay legible without depending on the full localized phase strip.
#[must_use]
pub(crate) fn title_activity_verb(app: &App) -> &'static str {
    let activity = LiveActivity::from_app(app);
    let phase = ShellPhase::from_app_with_activity(app, activity);
    match phase {
        ShellPhase::Waiting | ShellPhase::Approval => "waiting on you…",
        ShellPhase::Verifying => "verifying…",
        ShellPhase::Done => "done",
        ShellPhase::Failed => "failed",
        ShellPhase::Typing => "drafting…",
        ShellPhase::Idle => "idle",
        ShellPhase::Working => match activity.kind() {
            LiveActivityKind::Compacting | LiveActivityKind::AutoCompacting => {
                "compacting context…"
            }
            LiveActivityKind::Reasoning => "thinking…",
            LiveActivityKind::Reading => "reading…",
            LiveActivityKind::UsingTool => "using tool…",
            LiveActivityKind::UsingSubagents => "fleet underway…",
            LiveActivityKind::Verifying => "verifying…",
            LiveActivityKind::Working => "working…",
        },
    }
}

/// Push the current shell phase into the terminal title whale animation.
pub(crate) fn sync_title_activity(app: &App) {
    crate::tui::notifications::set_title_motion_enabled(
        app.motion_policy().allows_decorative() && app.status_indicator != "off",
    );
    // Keep the `[title] …` window-title prefix in step with the session and
    // config defaults; change detection inside makes this free when nothing
    // moved.
    crate::tui::notifications::set_title_prefix(app.window_title_prefix());
    crate::tui::notifications::set_title_needs_you(crate::tui::agent_view::needs_you_count(app));
    if app.is_loading
        || matches!(
            ShellPhase::from_app(app),
            ShellPhase::Working
                | ShellPhase::Verifying
                | ShellPhase::Waiting
                | ShellPhase::Approval
                | ShellPhase::Typing
        )
    {
        crate::tui::notifications::set_title_activity_verb(title_activity_verb(app));
    }
}

pub(crate) fn phase_marker_with_activity(
    app: &App,
    phase: ShellPhase,
    activity: LiveActivity,
) -> (&'static str, Cow<'static, str>) {
    let locale = app.ui_locale;
    match phase {
        ShellPhase::Idle => ("·", phase.label(locale)),
        ShellPhase::Typing => ("›", phase.label(locale)),
        ShellPhase::Working => {
            // The footer and the live tool card share one wall-clock cadence,
            // so the two primary liveness marks never look like unrelated
            // spinners. The shared helper also preserves the 400ms
            // "motion is earned" delay and reduced/still fallback.
            let policy = app.motion_policy();
            let animated =
                codewhale_tui_kit::spinner::braille_spinner_frame(app.turn_started_at, false);
            let earned = app.turn_started_at.is_none_or(|started| {
                started.elapsed().as_millis()
                    >= u128::from(codewhale_tui_kit::spinner::LIVE_MARKER_DELAY_MS)
            });
            let frame = policy.spinner_glyph(animated, earned);
            (frame, activity.label(locale))
        }
        ShellPhase::Verifying => {
            // Metered braille tick on the shared live clock — checking, not
            // searching. Reduced motion holds the legible mid frame.
            let policy = app.motion_policy();
            let animated =
                codewhale_tui_kit::spinner::verification_tick_frame(app.turn_started_at, false);
            let earned = app.turn_started_at.is_none_or(|started| {
                started.elapsed().as_millis()
                    >= u128::from(codewhale_tui_kit::spinner::LIVE_MARKER_DELAY_MS)
            });
            let frame = policy.spinner_glyph(animated, earned);
            (frame, phase.label(locale))
        }
        ShellPhase::Waiting | ShellPhase::Approval => ("◆", phase.label(locale)),
        ShellPhase::Done => match completion_elapsed_ms(app) {
            Some(elapsed) if elapsed < COMPLETION_RELEASE_MS => {
                let index = ((elapsed / 140) as usize + 4).min(WORKING_BUBBLE_FRAMES.len() - 1);
                (WORKING_BUBBLE_FRAMES[index], phase.label(locale))
            }
            _ => (codewhale_tui_kit::glyphs::DONE, phase.label(locale)),
        },
        ShellPhase::Failed => (codewhale_tui_kit::glyphs::FAILED, phase.label(locale)),
    }
}

pub(crate) fn mode_label(locale: Locale, mode: AppMode) -> Cow<'static, str> {
    match mode {
        AppMode::Agent => tr(locale, MessageId::ChipModeAct),
        AppMode::Plan => tr(locale, MessageId::ChipModePlan),
    }
}

/// Permission chip words. This maps from the typed [`ApprovalMode`] state —
/// never from the English `permission_chip_label()` strings — so localizing
/// (or rewording) the upstream chip labels can never silently break the chip.
///
/// Tool-approval posture only. Filesystem scope is a separate fact and only
/// earns header columns when it is worth reading — see
/// [`filesystem_scope_notice`].
pub(crate) fn permission_label(app: &App) -> Cow<'static, str> {
    if crate::tui::discovery::accept_edits_asks_here(app) {
        return tr(app.ui_locale, MessageId::ChipPermissionAskBeforeEdits);
    }
    codewhale_engine::core::authority::permission_label_for(
        app.ui_locale,
        app.mode,
        app.approval_mode,
    )
}

/// The effective filesystem scope — but only when it says something the
/// permission word beside it does not already say.
///
/// This chip exists because "Full Access" (tool approval) was being read as
/// unrestricted disk writes (user report, 2026-07-23), and because a policy
/// with no enforcement backend used to name a boundary nobody applied
/// (2026-08-04 audit). Both of those are deviations. The default — an
/// enforced workspace-write boundary — is what every ordinary session already
/// has, and printing `files: workspace` on every frame of every session spent
/// seventeen columns of the primary chrome saying so. A notice that is always
/// on cannot signal anything; folding the expected case away is what lets
/// `files: workspace (unenforced)` and the Full-Access-but-confined case land
/// as warnings when they do appear.
///
/// `read-only` under Plan is dropped for the same reason from the other side:
/// the permission word there is already the literal phrase "read only".
#[must_use]
fn filesystem_scope_notice(app: &App) -> Option<Cow<'static, str>> {
    // Spelled out because the old `fs:` prefix read as an unexplained
    // acronym (user report, 2026-07-23): this chip states which files the
    // session may write.
    let policy = codewhale_engine::core::authority::sandbox_policy_for_turn(
        app.mode,
        app.approval_mode,
        app.configured_sandbox_mode.as_deref(),
        &app.workspace,
        codewhale_engine::core::authority::SandboxNetworkAccess::from_config(
            app.configured_sandbox_network,
        ),
    );
    // A policy is an intent; enforcement needs a backend. Say
    // "unenforced" rather than name a boundary that is not applied.
    // `DangerFullAccess` is already honest, and `ExternalSandbox` is enforced
    // by the external runner, not by us.
    let unenforced = app.sandbox_backend.is_none()
        && !matches!(
            policy,
            codewhale_sandbox::SandboxPolicy::DangerFullAccess
                | codewhale_sandbox::SandboxPolicy::ExternalSandbox { .. }
        );
    match policy {
        codewhale_sandbox::SandboxPolicy::ReadOnly { .. } if unenforced => {
            Some(tr(app.ui_locale, MessageId::ChipFilesReadOnlyUnenforced))
        }
        codewhale_sandbox::SandboxPolicy::ReadOnly { .. } => {
            (app.mode != AppMode::Plan).then(|| tr(app.ui_locale, MessageId::ChipFilesReadOnly))
        }
        // `DangerFullAccess` only ever arises from the Bypass posture
        // (`sandbox_policy_for_turn`), whose permission chip already reads
        // "Full Access" two words to the left. The name is the disclosure;
        // restating it as `files: full disk` spent columns saying it twice.
        // The scope chip speaks in this posture only when the scope is
        // *narrower* than the name implies (the WorkspaceWrite arm below).
        codewhale_sandbox::SandboxPolicy::DangerFullAccess => None,
        codewhale_sandbox::SandboxPolicy::ExternalSandbox { .. } => {
            Some(tr(app.ui_locale, MessageId::ChipFilesExternalSandbox))
        }
        codewhale_sandbox::SandboxPolicy::WorkspaceWrite { .. } if unenforced => {
            Some(tr(app.ui_locale, MessageId::ChipFilesWorkspaceUnenforced))
        }
        // The unremarkable case: writes are confined to the workspace and the
        // OS is actually enforcing it. Saying so on every frame of every
        // session spends the header on a fact nobody is asking about — with
        // one exception. When the permission chip reads "Full Access", the
        // scope chip is the only thing on screen that says the writes are
        // still confined. Suppressing it there recreates precisely the
        // misreading the chip was added for (tool-approval "Full Access" taken
        // to mean unrestricted disk writes), and that pairing is reachable:
        // Bypass with a configured `workspace-write` is clamped to this policy
        // by `sandbox_policy_for_turn`.
        codewhale_sandbox::SandboxPolicy::WorkspaceWrite { .. } => (app.approval_mode
            == ApprovalMode::Bypass)
            .then(|| tr(app.ui_locale, MessageId::ChipFilesWorkspace)),
    }
}

fn truncate_to_width(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    if width <= 3 {
        return ".".repeat(width);
    }
    let mut result = String::new();
    let mut used = 0;
    for grapheme in unicode_segmentation::UnicodeSegmentation::graphemes(text, true) {
        let grapheme_width = codewhale_tui_kit::ui_text::grapheme_display_width(grapheme);
        if used + grapheme_width + 1 > width {
            break;
        }
        result.push_str(grapheme);
        used += grapheme_width;
    }
    result.push('…');
    result
}

/// The transcript rows the idle brand mark needs before it will draw at all.
///
/// Named so the *layout* can honour it before the frame is split. Anything that reserves rows above
/// the transcript must subtract against this constant rather than guess, or
/// the reservation and the render gate drift and the mark is evicted by
/// chrome that was sized without knowing the mark existed.
pub(crate) const AMBIENT_MIN_CHAT_HEIGHT: u16 = 16;
/// Companion column floor, same reasoning as [`AMBIENT_MIN_CHAT_HEIGHT`].
pub(crate) const AMBIENT_MIN_CHAT_WIDTH: u16 = 60;

/// Build the post-launch idle composition: brand, workspace context, and one
/// direct invitation. Commands stay in the command surface instead of reading
/// like onboarding homework.
///
/// Expressed in terms of the ambient floor constants so the layout rule that
/// reserves the rows and the gate that spends them cannot disagree. (The old
/// spelling also tested `height >= 14 && width >= 28`, which was dead: the
/// tier check already demands 16 rows and 60 columns.)
#[must_use]
pub(crate) fn empty_state_mark_visible(area: Rect) -> bool {
    area.height >= AMBIENT_MIN_CHAT_HEIGHT && area.width >= AMBIENT_MIN_CHAT_WIDTH
}

#[must_use]
pub(crate) fn decorative_shell_motion_enabled(app: &App) -> bool {
    app.motion_policy().allows_decorative()
        && !app.attention_hold_active()
        && app.onboarding == OnboardingState::None
        && !app.launch.visible
        && app.view_stack.is_empty()
}

#[must_use]
pub(crate) fn ambient_life_motion_enabled(app: &App) -> bool {
    app.theme_id == codewhale_palette::ThemeId::Underwater
        && app.motion_policy().allows_decorative()
        && !app.attention_hold_active()
        && app.onboarding == OnboardingState::None
        && app.view_stack.is_empty()
        && app.viewport.transcript_scroll.is_at_tail()
        && app.viewport.ocean_caps.is_none_or(|caps| {
            matches!(
                caps.depth,
                codewhale_ratatui::color::ColorDepth::TrueColor
                    | codewhale_ratatui::color::ColorDepth::Ansi256
            )
        })
}

#[must_use]
pub(crate) fn ambient_motion_terminal_supported(app: &App) -> bool {
    app.synchronized_output_enabled && !crate::tui::display_refresh::terminal_is_apple_terminal()
}

/// Shorten a workspace path to its trailing components, marked with a leading
/// ellipsis so it reads as "somewhere above here" rather than as a real path.
fn shorten_workspace(workspace: &str, keep: usize) -> String {
    let sep = if workspace.contains('/') { '/' } else { '\\' };
    let parts: Vec<&str> = workspace.split(sep).filter(|p| !p.is_empty()).collect();
    if parts.len() <= keep {
        return workspace.to_string();
    }
    let tail = parts[parts.len() - keep..].join(&sep.to_string());
    let shortened = format!("…{sep}{tail}");
    // Only elide when it actually buys width. `~/code/app` -> `…/code/app` is
    // the same length and throws away the `~`, which carries more meaning than
    // the ellipsis does.
    if shortened.width() >= workspace.width() {
        return workspace.to_string();
    }
    shortened
}

/// Compose the empty-state caption so the caller's centering can survive.
///
/// This line sits between the wordmark and "What do you want to accomplish?",
/// and every other element of that block is centered. It used to be built at
/// full length and then handed to `truncate_to_width(.., width)`, which made it
/// exactly `width` wide — so the caller's `(width - context.width()) / 2` inset
/// evaluated to zero and the caption rendered flush-left, full-bleed, cutting
/// the composition in half. The clipping also destroyed the information: an
/// absolute path truncated mid-directory ("…/34267917-11f4-4d15-911a-…") tells
/// the reader nothing about where they are.
///
/// So the caption sheds detail rather than getting cut. In order of what goes
/// first: the MCP count, then the branch, then the leading path components. The
/// folder you are in is the last thing to go, because it is the only part a
/// person actually reads here.
///
/// One rule was added after watching it at 120 columns: the margin is
/// proportional, not a flat four. A flat four let a 114-column path "fit" a
/// 119-column lane, which put the centring inset back at two and reproduced
/// the full-bleed banner this function exists to prevent — the same failure,
/// arrived at from the other direction. A sixth of the lane, split either
/// side, means the caption is always visibly a caption.
fn empty_state_caption(
    workspace: &str,
    branch: &str,
    mcp_label: &str,
    mcp_count: usize,
    width: usize,
) -> String {
    // Leave a margin so the line is visibly inset rather than merely fitting,
    // and scale it, because "four columns" is only a margin at 60 columns.
    let budget = width.saturating_sub((width / 6).max(4)).max(8);
    let with_connectors =
        (mcp_count > 0).then(|| format!("{workspace} · {branch} · {mcp_label} {mcp_count}"));
    let candidates = with_connectors.into_iter().chain([
        format!("{workspace} · {branch}"),
        workspace.to_string(),
        format!("{} · {branch}", shorten_workspace(workspace, 2)),
        shorten_workspace(workspace, 2),
        shorten_workspace(workspace, 1),
    ]);
    for candidate in candidates {
        if candidate.width() <= budget {
            return candidate;
        }
    }
    // Nothing fit: the last resort is the folder name alone, and the caller
    // still clamps. Better a bare name than a path clipped mid-component.
    shorten_workspace(workspace, 1)
}

/// The launch card as the idle transcript's own content, plus where its
/// clickable rows landed.
///
/// The opening screen used to be a second surface: its own layout, its own
/// composer widget, its own input authority. Founder ruling: "we don't have
/// to have a different look for the opening screen ... we can make it an
/// asset that exists there instead". So it is drawn as the empty state of the
/// ordinary transcript — the ocean, the water and the chrome underneath it are
/// the ones every other screen already uses, and the composer below it is the
/// real one.
pub struct LaunchEmptyState {
    pub lines: Vec<Line<'static>>,
    mark: std::ops::Range<usize>,
    /// Text lane relative to the paint area. Outer whitespace is not a
    /// control; selection and pointer targets share this lane.
    text_column: Rect,
    /// Clickable rows as `(id, row index within `lines`)`. The caller turns
    /// these into rects against the painted area, so hitboxes and glyphs
    /// cannot drift apart.
    pub rows: Vec<(crate::tui::app::LaunchRowId, usize)>,
}

/// Minimum left indent. Wider terminals balance the bounded reading lane
/// inside the transcript rather than leaving it stranded against one edge.
const LAUNCH_BLOCK_INDENT: usize = 2;
/// The card's reading measure: a row is a title with its detail set against
/// it, and without a ceiling the detail right-aligns against the terminal's
/// far edge. The title is primary; the relative age is secondary.
const LAUNCH_CARD_MEASURE: usize = 72;
/// Gap between a row's title and its right-aligned detail.
const LAUNCH_ROW_GAP: usize = 3;
/// Labels align with their heading; the action cue has its own gutter.
/// Blank rows the card spends on rhythm when the pane is tall enough.
const LAUNCH_SEPARATORS: usize = 3;
/// Blank rows per separator when the pane can afford them.
const LAUNCH_GAP_ROOMY: usize = 2;
/// Below this width the examples lose their heading.
const LAUNCH_EXAMPLES_FULL_WIDTH: usize = 80;
/// Below this width the block gives up its left indent.
const LAUNCH_INDENT_MIN_WIDTH: usize = 12;

pub fn empty_state_lines(app: &App, area: Rect) -> Vec<Line<'static>> {
    if area.width == 0 || area.height == 0 {
        return Vec::new();
    }
    // The opening screen is this screen: the launch card is the idle
    // transcript's own content, not a second surface painted over it.
    let motion_allowed = app.motion_policy().allows_decorative();
    if app.launch.visible
        || app
            .launch
            .session_handoff_active(app.ambient_clock_ms, motion_allowed)
    {
        // The first keystroke starts the dissolve clock; the card sinks by
        // ink, not by position — every span eases toward the water behind it
        // over `LAUNCH_CARD_DISSOLVE_MS`. The whale and its name stay lit.
        // Reduced motion takes the endpoint at once.
        let dissolve = app
            .launch
            .card_dissolve_progress(app.ambient_clock_ms, motion_allowed);
        let mut state = launch_empty_state(app, area);
        if dissolve < 1.0 || !state.mark.is_empty() {
            for (row, line) in state.lines.iter_mut().enumerate() {
                if state.mark.contains(&row) {
                    continue;
                }
                if dissolve >= 1.0 {
                    *line = Line::from("");
                } else if dissolve > 0.0 {
                    fade_lines(
                        std::slice::from_mut(line),
                        dissolve,
                        app.ui_theme.surface_bg,
                    );
                }
            }
            return state.lines;
        }
    }
    let width = usize::from(area.width);
    let mut lines = vec![Line::from(""); usize::from(area.height / 4)];
    // The idle whale portrait that used to open this block was deleted per
    // the 2026-08-29 founder directive; the ambient empty-state surface
    // (wordmark, context caption, prompt) is not whale art and stays.

    let identity = crate::tui::workspace_context::identity_from_context(
        &app.workspace,
        app.workspace_context.as_deref(),
    );
    let workspace = codewhale_util::utils::display_path(&app.workspace);
    let branch = identity.branch.as_deref().map_or_else(
        || tr(app.ui_locale, MessageId::EmptyStateNoGit),
        |branch| Cow::Owned(branch.to_string()),
    );
    // Compact used to bypass the caption entirely and print the bare branch,
    // which in a plain folder rendered as the single centred word "no git" —
    // a whole row of the hero spent naming something that is not there. The
    // shedding ladder already degrades gracefully at any width, so every tier
    // now goes through it.
    let context = empty_state_caption(
        &workspace,
        &branch,
        tr(app.ui_locale, MessageId::EmptyStateMcpLabel).as_ref(),
        app.mcp_configured_count,
        width,
    );
    let brand = "codewhale";
    let brand_inset = " ".repeat(width.saturating_sub(brand.width()) / 2);
    lines.push(Line::from(Span::styled(
        format!("{brand_inset}{brand}"),
        Style::default()
            .fg(app.ui_theme.text_body)
            .add_modifier(Modifier::BOLD),
    )));
    let context = truncate_to_width(&context, width);
    let inset = " ".repeat(width.saturating_sub(context.width()) / 2);
    lines.push(Line::from(Span::styled(
        format!("{inset}{context}"),
        Style::default().fg(app.ui_theme.text_soft),
    )));
    if area.height >= 4 {
        lines.push(Line::from(""));
        let prompt = tr(app.ui_locale, MessageId::EmptyStatePrompt);
        let prompt = truncate_to_width(prompt.as_ref(), width);
        let inset = " ".repeat(width.saturating_sub(prompt.width()) / 2);
        lines.push(Line::from(Span::styled(
            format!("{inset}{prompt}"),
            Style::default().fg(app.ui_theme.text_body),
        )));
    }
    lines
}

fn fade_lines(lines: &mut [Line<'static>], dissolve: f32, water: Color) {
    for line in lines.iter_mut() {
        for span in line.spans.iter_mut() {
            for ink in [&mut span.style.fg, &mut span.style.bg]
                .into_iter()
                .flatten()
            {
                *ink = codewhale_tui_kit::mark::lerp_color(*ink, water, dissolve);
            }
        }
    }
}

/// How much of the card fits the pane. `New session` is never shed, though a
/// first run leaves it out while its starter tasks are on screen, and the row
/// that lists what Codewhale can do goes only when almost nothing fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LaunchFit {
    brand: bool,
    context: bool,
    help: bool,
    notice: bool,
    whats_new: usize,
    /// The "no model connected · run /provider" line (UX-3).
    setup: bool,
    /// The unanswered-question row. Shed only after every other optional
    /// line: the engine is parked on it.
    question: bool,
    new_session: bool,
    heading: bool,
    blanks: usize,
    shown: usize,
    see_all: bool,
    extensions: usize,
    folder: bool,
    guide: bool,
    examples: usize,
    /// The blank row and heading above the examples.
    examples_heading: bool,
    /// Blank rows per separator. A pane with height to spare spends it on
    /// breathing room before it spends it on more content: one blank line
    /// between blocks packs the card into the top-left corner of a tall
    /// terminal and reads as clutter even when every row is earning its place.
    /// This is the first thing shed, so a short pane is unaffected.
    gap: usize,
}

impl LaunchFit {
    const fn rows(self) -> usize {
        (self.brand as usize)
            + (self.context as usize)
            + (self.help as usize)
            + (self.notice as usize)
            + self.whats_new
            + (self.setup as usize)
            + (self.question as usize)
            + self.blanks * self.gap
            + (self.new_session as usize)
            + (self.heading as usize)
            + self.shown
            + (self.see_all as usize)
            + self.extensions
            + (self.folder as usize)
            + (self.guide as usize)
            + self.examples
            + 2 * (self.examples_heading as usize)
    }
}

/// Shed the card down to `height`, in a fixed order: rhythm, the examples,
/// the migration notice, release notes, identity/help chrome, then the tail of
/// the recent list. A first run keeps its examples until every blank row, the
/// migration notice and the release notes have gone. The overflow row keeps any
/// hidden sessions reachable.
/// The "no model connected" line goes last of all: on a keyless first run
/// it is the only thing on the card that explains why nothing will answer.
///
/// The MCP block gives up its rows before the recent list does (recent work
/// is what the screen is *for*) but keeps its summary line until almost
/// everything else has gone, because "2 failed" in one row still tells the
/// truth that the footer chip could not.
fn launch_fit(
    height: usize,
    recent: Option<usize>,
    has_more: bool,
    notice: bool,
    whats_new: usize,
    extensions: usize,
    setup: bool,
    question: bool,
    examples: usize,
    examples_heading: bool,
    first_run: bool,
) -> LaunchFit {
    let expanded = recent.is_some();
    let recent = recent.unwrap_or_default();
    let mut fit = LaunchFit {
        brand: true,
        context: true,
        help: expanded,
        notice,
        whats_new,
        setup,
        question,
        new_session: !first_run || examples == 0,
        heading: expanded && (recent > 0 || has_more),
        blanks: if expanded { LAUNCH_SEPARATORS } else { 1 },
        shown: recent,
        see_all: has_more,
        extensions,
        folder: true,
        guide: true,
        examples,
        examples_heading: examples_heading && examples > 0,
        gap: LAUNCH_GAP_ROOMY,
    };
    let mut step = 0u8;
    while fit.rows() > height {
        match step {
            // Breathing room is the first luxury to go, before any content.
            0 => fit.gap = 1,
            1 => fit.examples_heading = false,
            2 if first_run => {}
            2 | 7 => {
                fit.examples = 0;
                fit.new_session = true;
            }
            3 => fit.blanks = 1,
            4 => fit.blanks = 0,
            5 => {
                fit.extensions = fit.extensions.min(1);
                if first_run && fit.examples > 0 && fit.rows() > height {
                    fit.brand = false;
                }
                if fit.rows() > height {
                    fit.notice = false;
                }
            }
            6 => {
                while fit.whats_new > 0 && fit.rows() > height {
                    fit.whats_new -= 1;
                }
            }
            8 => fit.help = false,
            9 => fit.context = false,
            10 => fit.heading = false,
            11 => fit.brand = false,
            // F1 still opens the guide. Keep the actual recent session and
            // connector controls clickable for as long as they fit.
            12 => {
                fit.guide = false;
                fit.folder = fit.rows() <= height;
            }
            13 => {
                while fit.shown > 0 && fit.rows() > height {
                    fit.shown -= 1;
                    fit.see_all = true;
                }
            }
            14 => fit.extensions = 0,
            15 => fit.see_all = false,
            16 => fit.setup = false,
            17 => fit.question = false,
            _ => break,
        }
        step += 1;
    }
    fit
}

fn whats_new_launch_lines(app: &App, text_width: usize) -> Vec<(String, bool)> {
    let Some(notice) = app.launch.whats_new.as_ref() else {
        return Vec::new();
    };
    if app.launch.return_to_session {
        return Vec::new();
    }
    let notice = notice.localized(app.ui_locale);
    let headline = notice.headline();
    let mut lines: Vec<(String, bool)> = if text_display_width(&headline) <= text_width {
        vec![(headline, false)]
    } else {
        let mut rows = crate::tui::onboarding::wrap_words(&notice.updated, text_width);
        if let Some(summary) = &notice.summary {
            for paragraph in summary.lines() {
                rows.extend(crate::tui::onboarding::wrap_words(paragraph, text_width));
            }
        } else if let Some(counts) = &notice.counts {
            rows.extend(crate::tui::onboarding::wrap_words(counts, text_width));
        }
        rows.into_iter().map(|row| (row, false)).collect()
    };
    let notes = [notice.notes_with_command(), notice.notes.clone()]
        .into_iter()
        .find(|line| text_display_width(line) <= text_width)
        .unwrap_or_else(|| notice.url.clone());
    lines.push((notes, true));
    lines
}

pub fn launch_empty_state(app: &App, area: Rect) -> LaunchEmptyState {
    build_launch_card(app, area, env!("CODEWHALE_DEVELOPER_BUILD") == "true")
}

fn build_launch_card(app: &App, area: Rect, developer_build: bool) -> LaunchEmptyState {
    if area.width == 0 || area.height == 0 {
        return LaunchEmptyState {
            lines: Vec::new(),
            mark: 0..0,
            rows: Vec::new(),
            text_column: Rect::default(),
        };
    }
    let width = usize::from(area.width);
    let height = usize::from(area.height);
    let theme = &app.ui_theme;
    let locale = app.ui_locale;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut rows: Vec<(crate::tui::app::LaunchRowId, usize)> = Vec::new();

    // One reading lane: identity never steals width from session titles.
    // Reserve a two-cell action gutter where the terminal can afford it.
    let measure = if app.launch.recent_expanded
        || app.launch.claude_code_detected
        || app.launch.whats_new.is_some()
    {
        LAUNCH_CARD_MEASURE
    } else {
        60
    };
    let block_indent = if width >= LAUNCH_INDENT_MIN_WIDTH {
        LAUNCH_BLOCK_INDENT.max(width.saturating_sub(measure + 2) / 2)
    } else {
        0
    };
    let action_gutter = if width >= LAUNCH_INDENT_MIN_WIDTH {
        2
    } else {
        0
    };
    let text_indent = block_indent + action_gutter;
    let text_width = width
        .saturating_sub(text_indent + block_indent)
        .min(measure);
    if text_width == 0 {
        return LaunchEmptyState {
            lines: Vec::new(),
            mark: 0..0,
            rows: Vec::new(),
            text_column: Rect::default(),
        };
    }

    let (entries, has_more) = if app.launch.recent_expanded {
        launch_recent_entries(app)
    } else {
        (
            Vec::new(),
            app.launch.recent_loading
                || app.launch.has_scoped_sessions
                || !app.launch.recent.is_empty(),
        )
    };
    // Nothing will answer a message until a model is connected; the card
    // says so instead of letting the first Enter fail silently (UX-3).
    let no_model_connected = app.onboarding_needs_api_key && !app.launch.return_to_session;
    let extensions = launch_extension_rows(app);
    let whats_new_lines = whats_new_launch_lines(app, text_width);
    let narrow = width < LAUNCH_EXAMPLES_FULL_WIDTH;
    let examples = crate::tui::discovery::launch_examples(app);
    let first_run = crate::tui::discovery::launch_is_first_run(app);
    let fit = launch_fit(
        height,
        app.launch.recent_expanded.then_some(entries.len()),
        has_more,
        app.launch.claude_code_detected,
        whats_new_lines.len(),
        extensions.len(),
        no_model_connected,
        app.pending_user_input_prompt.is_some(),
        examples.len(),
        !narrow && !first_run,
        first_run,
    );
    let ascii = crate::tui::color_compat::ascii_safe_enabled();
    let header_width = text_width;
    let spacious = fit.blanks == LAUNCH_SEPARATORS;
    let visible: Vec<LaunchRecentEntry> = if !app.launch.recent_expanded
        && fit.rows() < height
        && fit.see_all
        && !app.launch.recent_loading
        && !app.launch.return_to_session
        && app.launch.workspace == app.workspace
        && app.cloud_thread.is_none()
        && app.external_agent.is_none()
        && app.pending_user_input_prompt.is_none()
        && app.launch.recent.first().is_some_and(|entry| {
            entry.message_count > 0 && app.current_session_id.as_deref() != Some(&entry.id)
        }) {
        launch_recent_entries(app).0.into_iter().take(1).collect()
    } else {
        entries.into_iter().take(fit.shown).collect()
    };
    let mut card_rows = home_card_rows(app, &visible, fit.see_all, fit.setup);
    if !fit.question {
        card_rows.retain(|row| row.id != crate::tui::app::LaunchRowId::AnswerQuestion);
    }
    if !fit.new_session {
        card_rows.retain(|row| row.id != crate::tui::app::LaunchRowId::NewSession);
    }
    let lane = text_width.saturating_sub(usize::from(text_width >= LAUNCH_INDENT_MIN_WIDTH));
    let mut example_rows = launch_example_rows(&examples[..fit.examples], locale, lane);
    if first_run {
        let see_all = card_rows
            .iter()
            .position(|row| row.id == crate::tui::app::LaunchRowId::SeeAll)
            .map(|index| card_rows.remove(index));
        if card_rows.is_empty()
            && let Some(row) = example_rows.first_mut()
        {
            row.prominent = true;
        }
        card_rows.append(&mut example_rows);
        card_rows.extend(see_all);
    }
    card_rows.extend(extensions.into_iter().take(fit.extensions));
    if fit.folder {
        card_rows.push(launch_folder_row(locale));
    }
    if fit.guide {
        card_rows.push(launch_guide_row(locale));
    }
    card_rows.append(&mut example_rows);

    // The text column, in order. `None` is a blank row.
    let mut text: Vec<Option<Line<'static>>> = Vec::new();
    if fit.brand {
        let brand = if crate::tui::work_surface::bar_shows_wordmark(app) {
            ""
        } else {
            "codewhale"
        };
        let mut spans = vec![Span::styled(
            semantic_truncate(brand, header_width),
            Style::default().fg(theme.text_body).bold(),
        )];
        let room = width.saturating_sub(text_indent + brand.len() + 2);
        let version = env!("CARGO_PKG_VERSION");
        if let Some(version) = [
            developer_build.then(|| format!("{version} (dev)")),
            Some(version.to_string()),
        ]
        .into_iter()
        .flatten()
        .find(|v| v.len() < room)
        {
            spans.push(Span::styled(
                if brand.is_empty() {
                    format!("v{version}")
                } else {
                    format!("  v{version}")
                },
                Style::default().fg(theme.text_soft),
            ));
        }
        text.push(Some(Line::from(spans)));
    }
    if fit.context {
        let identity = crate::tui::workspace_context::identity_from_context(
            &app.workspace,
            app.workspace_context.as_deref(),
        );
        let mut spans = Vec::new();
        let branch_width = identity
            .branch
            .as_ref()
            .filter(|_| header_width >= 8)
            .map_or(0, |b| text_display_width(b).min(header_width / 2));
        let name_budget = if branch_width > 0 {
            header_width.saturating_sub(branch_width + 3)
        } else {
            header_width
        };
        let path = codewhale_util::utils::display_path(&app.workspace);
        let name =
            crate::tui::workspace_context::truncate_left(&shorten_workspace(&path, 2), name_budget);
        spans.push(Span::styled(name, Style::default().fg(theme.text_body)));
        if branch_width > 0
            && let Some(branch) = identity.branch
        {
            spans.push(Span::styled(
                if ascii { " / " } else { " · " },
                Style::default().fg(theme.text_soft),
            ));
            spans.push(Span::styled(
                crate::tui::workspace_context::truncate_left(&branch, branch_width),
                Style::default().fg(theme.accent_secondary),
            ));
        }
        text.push(Some(Line::from(spans)));
    }
    let mut mark_rows = 0;
    if fit.brand && fit.context {
        let identity: Vec<_> = text.iter().flatten().rev().cloned().collect();
        let room = height.saturating_sub(fit.rows()) + 2;
        if let Some(rows) = lockup::rows(app, area, room, &identity) {
            mark_rows = rows.len();
            text = rows.into_iter().map(Some).collect();
        }
    }
    for (line, muted) in whats_new_lines.iter().take(fit.whats_new) {
        let ink = if *muted {
            theme.text_soft
        } else {
            theme.text_body
        };
        text.push(Some(Line::from(Span::styled(
            semantic_truncate(line, text_width),
            Style::default().fg(ink),
        ))));
    }
    // The migration notice, while there is still a question to answer. It
    // retires for good once `/import-claude` has been run.
    if fit.notice {
        text.push(Some(Line::from(Span::styled(
            semantic_truncate(&tr(locale, MessageId::LaunchNoticeClaude), text_width),
            Style::default().fg(theme.text_soft),
        ))));
    }
    if fit.blanks >= 1 {
        for _ in 0..fit.gap {
            text.push(None);
        }
    }

    let enter_row = effective_launch_selection(app, card_rows.first().map(|row| &row.id));
    for (index, row) in card_rows.iter().enumerate() {
        let style = if row.warning {
            Style::default().fg(theme.warning)
        } else if row.prominent {
            Style::default().fg(theme.text_body).bold()
        } else {
            Style::default().fg(theme.text_body)
        };
        if matches!(row.id, crate::tui::app::LaunchRowId::SeeAll) && spacious {
            for _ in 0..fit.gap {
                text.push(None);
            }
        }
        if fit.examples_heading
            && matches!(row.id, crate::tui::app::LaunchRowId::Example(example) if example == examples[0])
        {
            text.push(None);
            text.push(Some(Line::from(Span::styled(
                semantic_truncate(&tr(locale, MessageId::LaunchTryOne), text_width),
                Style::default().fg(theme.text_soft).bold(),
            ))));
        }
        let min_title = row.label.width();
        let cue = if enter_row == Some(index) {
            Some(("Enter", tr(locale, MessageId::LaunchHintOpen)))
        } else if index == 0 && enter_row.is_none() {
            let arrows = if ascii { "Up/Down" } else { "↑↓" };
            Some((arrows, tr(locale, MessageId::LaunchHintMove)))
        } else {
            None
        };
        let mut detail = row.detail.clone();
        if let Some((keys, verb)) = cue {
            let full = format!("{keys} {verb}");
            for (hint, title_gap, separator) in [
                (full.as_str(), LAUNCH_ROW_GAP, "  "),
                (full.as_str(), 1, " "),
                (keys, 1, " "),
            ] {
                let separator = if detail.is_empty() { "" } else { separator };
                if min_title + title_gap + detail.width() + separator.len() + hint.width() <= lane {
                    detail.push_str(separator);
                    detail.push_str(hint);
                    break;
                }
            }
        }
        let detail_width = text_display_width(&detail);
        let gap = lane
            .saturating_sub(min_title + detail_width)
            .min(LAUNCH_ROW_GAP);
        let label_budget = if detail.is_empty() || gap == 0 {
            detail.clear();
            lane
        } else {
            lane - gap - detail_width
        };
        let label = semantic_truncate(&row.label, label_budget);
        let label_width = text_display_width(&label);
        let mut spans = Vec::with_capacity(4);
        spans.push(Span::styled(label, style));
        if !detail.is_empty() {
            let pad = lane
                .saturating_sub(label_width)
                .saturating_sub(detail_width);
            spans.push(Span::raw(" ".repeat(pad)));
            spans.push(Span::styled(detail, Style::default().fg(theme.text_muted)));
        }
        rows.push((row.id.clone(), text.len()));
        text.push(Some(Line::from(spans)));
        if matches!(
            row.id,
            crate::tui::app::LaunchRowId::NewSession
                | crate::tui::app::LaunchRowId::ReturnToSession
        ) && fit.heading
        {
            // An empty workspace needs only the invitation and composer.
            // Real history, including filtered sessions reachable via See all,
            // still gets a heading; zero counts are not content.
            if spacious {
                for _ in 0..fit.gap {
                    text.push(None);
                }
            }
            let label = semantic_truncate(&tr(locale, MessageId::LaunchRecentHeading), text_width);
            let mut remaining = text_width.saturating_sub(text_display_width(&label) + 2);
            let mut spans = vec![Span::styled(
                label,
                Style::default().fg(theme.text_soft).bold(),
            )];
            let resume = tr(locale, MessageId::LaunchRecentResumeHint);
            if card_rows
                .iter()
                .any(|row| matches!(row.id, crate::tui::app::LaunchRowId::Recent(_)))
                && remaining >= text_display_width(&resume) + 6
            {
                remaining = remaining.saturating_sub(text_display_width(&resume) + 2);
                spans.push(Span::styled(
                    format!("  {resume}"),
                    Style::default().fg(theme.text_hint),
                ));
            }
            if remaining >= 4 {
                let rule = if crate::tui::color_compat::ascii_safe_enabled() {
                    "-"
                } else {
                    "─"
                };
                spans.push(Span::styled(
                    format!("  {}", rule.repeat(remaining)),
                    Style::default().fg(theme.border),
                ));
            }
            text.push(Some(Line::from(spans)));
        }
    }

    // Keep the invitation and recent work ahead of command instructions.
    if fit.help {
        if text.len() + 1 < height {
            text.push(None);
        }
        text.push(Some(Line::from(Span::styled(
            semantic_truncate(
                &tr(locale, MessageId::LaunchHelpLine).replace(
                    "{dock}",
                    crate::tui::shell_key_routing::binding(
                        crate::tui::shell_key_routing::ShellBindingId::ViewCycle,
                    )
                    .footer_chord,
                ),
                text_width,
            ),
            Style::default().fg(theme.text_hint),
        ))));
    }

    let top = if mark_rows > 0 {
        if let Some(view) = app.shore.view {
            let deck = view.deck().intersection(area);
            let offset = usize::from(deck.y.saturating_sub(area.y));
            let pad = offset
                .min(height.saturating_sub(text.len() - mark_rows))
                .saturating_sub(mark_rows);
            text.splice(mark_rows..mark_rows, std::iter::repeat_n(None, pad));
            for (_, y) in &mut rows {
                *y += pad;
            }
        }
        0
    } else {
        height.saturating_sub(text.len()) / 2
    };
    lines.resize_with(top, || Line::from(""));
    let block_rows = text.len().min(height.saturating_sub(lines.len()));
    let mut row_offsets = Vec::with_capacity(block_rows);
    for (row, line) in text.iter().take(block_rows).enumerate() {
        if row < mark_rows {
            row_offsets.push(lines.len());
            lines.push(line.clone().unwrap_or_default());
            continue;
        }
        let action = rows.iter().position(|(_, y)| *y == row);
        let selected = action.is_some_and(|i| enter_row == Some(i));
        let hovered = action.is_some_and(|i| app.launch.hovered_row == Some(i));
        let style = if selected {
            codewhale_tui_kit::menu_style::theme_selected_row_style(theme)
        } else if hovered {
            codewhale_tui_kit::menu_style::hovered_row_style().bg(theme.elevated_bg)
        } else {
            Style::default()
        };
        let mut spans = vec![Span::raw(" ".repeat(block_indent))];
        if action_gutter > 0 {
            let (marker, ink) = if selected {
                (if ascii { "> " } else { "▸ " }, theme.accent_primary)
            } else if hovered {
                (if ascii { "> " } else { "› " }, theme.accent_primary)
            } else {
                match action.map(|i| &rows[i].0) {
                    Some(crate::tui::app::LaunchRowId::NewSession) => ("+ ", theme.accent_primary),
                    Some(_) => (if ascii { "> " } else { "› " }, theme.text_muted),
                    None => ("  ", theme.text_muted),
                }
            };
            spans.push(Span::styled(marker, style.fg(ink)));
        }
        if let Some(line) = line {
            spans.extend(line.spans.iter().cloned().enumerate().map(|(i, mut span)| {
                span.style = span.style.patch(style);
                if hovered && i == 0 {
                    span.style = span.style.add_modifier(Modifier::UNDERLINED);
                }
                span
            }));
            if action.is_some() {
                spans.push(Span::styled(
                    " ".repeat(text_width.saturating_sub(line.width())),
                    style,
                ));
            }
        }
        row_offsets.push(lines.len());
        lines.push(Line::from(spans));
    }

    // Re-point the hitboxes at the composed rows. A row the block could not
    // fit has no offset, so it has no hitbox either.
    let rows = rows
        .into_iter()
        .filter_map(|(id, text_row)| row_offsets.get(text_row).map(|y| (id, *y)))
        .collect();

    LaunchEmptyState {
        lines,
        mark: top..top + mark_rows,
        rows,
        text_column: Rect::new(
            block_indent as u16,
            0,
            (text_width + action_gutter) as u16,
            area.height,
        ),
    }
}

#[cfg(test)]
mod launch_card_tests {
    use super::{
        LAUNCH_CARD_MEASURE, LaunchAction, LaunchComposerKey, effective_launch_selection,
        handle_launch_composer_key, launch_empty_state, launch_fit, launch_recent_entries,
        launch_rows_for_app, refresh_launch_row_hitboxes, reopen_pending_question,
        run_launch_card_row, text_display_width,
    };
    use crate::tui::app::{App, LaunchRecentSession, LaunchRowId};
    use codewhale_localization::{Locale, MessageId, tr};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::layout::Rect;
    use ratatui::text::Line;
    use unicode_segmentation::UnicodeSegmentation;

    fn app_with_recent(titles: &[&str], total: usize) -> App {
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(std::env::temp_dir()),
        );
        app.launch.visible = true;
        app.launch.recent_expanded = true;
        app.launch.claude_code_detected = false;
        app.cached_skills.clear();
        app.launch.recent = titles
            .iter()
            .enumerate()
            .map(|(index, title)| LaunchRecentSession {
                id: format!("{index}0abcdef-session"),
                title: (*title).to_string(),
                updated_at: chrono::Utc::now()
                    - chrono::Duration::hours(i64::try_from(index).unwrap_or(0) + 1),
                message_count: 40 + index,
                interrupted: false,
            })
            .collect();
        app.launch.total_workspace_sessions = total;
        app
    }

    #[test]
    fn launch_primary_action_has_readable_ink_in_every_theme() {
        for theme in codewhale_palette::SELECTABLE_THEMES {
            let mut app = app_with_recent(&["Recent proof"], 1);
            app.ui_theme = theme.ui_theme();
            app.theme_id = *theme;
            let card = launch_empty_state(&app, Rect::new(0, 0, 100, 24));
            let span = card
                .lines
                .iter()
                .flat_map(|line| &line.spans)
                .find(|span| span.content.contains("New session"))
                .unwrap();
            assert_eq!(
                span.style.fg,
                Some(app.ui_theme.text_body),
                "{}",
                theme.name()
            );
            if let Some(ratio) =
                codewhale_palette::contrast_ratio(span.style.fg.unwrap(), app.ui_theme.panel_bg)
            {
                assert!(
                    ratio >= 4.5,
                    "{} New session contrast {ratio}",
                    theme.name()
                );
            }
        }
    }

    #[test]
    fn completion_settle_keeps_done_label_stable() {
        let mut app = app_with_recent(&[], 0);
        app.low_motion = false;
        app.fancy_animations = true;
        let activity = super::LiveActivity::from_app(&app);
        for elapsed in [0, 280, 700] {
            app.ocean_completion_started_at =
                Some(std::time::Instant::now() - std::time::Duration::from_millis(elapsed));
            let (_, label) =
                super::phase_marker_with_activity(&app, super::ShellPhase::Done, activity);
            assert_eq!(label, super::ShellPhase::Done.label(app.ui_locale));
        }
    }

    #[test]
    fn launch_reveal_stops_scheduling_after_its_endpoint() {
        let mut app = app_with_recent(&[], 0);
        app.onboarding = crate::tui::app::OnboardingState::None;
        app.theme_id = codewhale_palette::ThemeId::Shoreline;
        app.low_motion = false;
        app.fancy_animations = true;
        app.launch.mark_reveal_started_at = Some(std::time::Instant::now());
        assert!(super::launch_motion_active(&app, false, true));
        assert!(!super::launch_motion_active(&app, true, true));
        app.low_motion = true;
        assert!(!super::launch_motion_active(&app, false, true));
        app.low_motion = false;
        app.launch.mark_reveal_started_at =
            Some(std::time::Instant::now() - codewhale_ratatui::whale_motion::arrival::DURATION);
        assert!(!super::launch_motion_active(&app, false, true));
    }

    /// The founder's own shape: many servers, a couple genuinely broken, a
    /// pile sitting unauthenticated, the rest fine.
    fn with_mcp(mut app: App) -> App {
        use codewhale_engine::mcp::{
            McpManagerSnapshot, McpServerCapabilityMetadata, McpServerSnapshot,
        };
        let mut servers = Vec::new();
        let mut push = |name: &str, connected: bool, error: Option<&str>, auth: bool| {
            servers.push(McpServerSnapshot {
                name: name.to_string(),
                enabled: true,
                required: false,
                transport: "stdio".to_string(),
                command_or_url: format!("cmd-{name}"),
                connect_timeout: 5,
                execute_timeout: 5,
                read_timeout: 5,
                connected,
                error: error.map(str::to_string),
                auth_required: auth,
                capability_metadata: McpServerCapabilityMetadata::NotObserved,
                tools: Vec::new(),
                resources: Vec::new(),
                prompts: Vec::new(),
            });
        };
        for name in ["github", "linear", "supabase", "posthog", "vercel"] {
            push(name, true, None, false);
        }
        push(
            "alibaba-cloud-ops",
            false,
            Some("Invalid request parameters"),
            false,
        );
        push("aws-mcp", false, Some("Stdio transport closed"), false);
        for name in ["slack", "notion", "stripe", "figma", "excalidraw"] {
            push(name, false, Some("401 Unauthorized"), true);
        }
        app.mcp_configured_count = servers.len();
        app.mcp_snapshot = Some(McpManagerSnapshot {
            config_path: std::path::PathBuf::from("mcp.json"),
            config_exists: true,
            reload_required: false,
            servers,
        });
        app.set_mcp_boot_initializing(false);
        app.mcp_connecting = Vec::new();
        app
    }

    fn flatten(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.to_string())
            .collect::<String>()
    }

    fn painted(app: &App, width: u16, height: u16) -> Vec<String> {
        launch_empty_state(app, Rect::new(0, 0, width, height))
            .lines
            .iter()
            .map(|line| flatten(line).trim_end().to_string())
            .collect()
    }

    fn row_ids(app: &App) -> Vec<LaunchRowId> {
        app.launch
            .row_hitboxes
            .iter()
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// The recent row's own text, with the block indent stripped. Only used at
    /// widths narrow enough that the detail has shed, so what remains is the
    /// title alone.
    fn recent_row_title(app: &App, width: u16, height: u16) -> String {
        let state = launch_empty_state(app, Rect::new(0, 0, width, height));
        let (_, row) = state
            .rows
            .iter()
            .find(|(id, _)| matches!(id, LaunchRowId::Recent(_)))
            .expect("a recent row painted");
        flatten(&state.lines[*row])
            .trim()
            .trim_start_matches("› ")
            .trim_start_matches("> ")
            .to_string()
    }

    fn is_grapheme_prefix(candidate: &str, full: &str) -> bool {
        let mut source = full.graphemes(true);
        candidate.graphemes(true).all(|g| source.next() == Some(g))
    }

    // --- one ordering for paint, mouse, and keyboard -------------------

    #[test]
    fn keyboard_rows_are_exactly_the_rows_the_pane_painted() {
        let mut app = app_with_recent(&["one", "two", "three", "four", "five"], 9);

        refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, 120, 30));
        let tall = launch_rows_for_app(&app);
        assert_eq!(
            tall.iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
            row_ids(&app),
            "keyboard list must be the painted list",
        );
        assert!(tall.len() >= 7, "{:?}", row_ids(&app));

        // Highlight the last row, then shrink the pane under it.
        app.launch.menu_selected = Some(tall.len() - 1);
        refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, 120, 4));
        let short = launch_rows_for_app(&app);
        assert_eq!(
            short.iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
            row_ids(&app),
        );
        assert!(short.len() < tall.len(), "the short pane shed nothing");

        // The stale highlight is gone, so Enter cannot resume a row that is
        // no longer on screen.
        assert_eq!(app.launch.menu_selected, None);
        assert_eq!(
            run_launch_card_row(&short, app.launch.menu_selected),
            LaunchAction::None,
        );
    }

    #[test]
    fn no_keyboard_row_names_a_session_the_pane_is_not_showing() {
        let mut app = app_with_recent(&["one", "two", "three", "four", "five"], 5);
        for height in 0u16..=14 {
            refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, 120, height));
            let painted: Vec<LaunchRowId> = row_ids(&app);
            for row in launch_rows_for_app(&app) {
                assert!(
                    painted.contains(&row.id),
                    "height {height}: {:?} is runnable but was not painted",
                    row.id,
                );
            }
            // Every arrow position runs a painted row or nothing at all.
            for index in 0..painted.len() + 3 {
                let rows = launch_rows_for_app(&app);
                match run_launch_card_row(&rows, Some(index)) {
                    LaunchAction::None => {}
                    LaunchAction::ResumeSession(id) => assert!(
                        painted.contains(&LaunchRowId::Recent(id.clone())),
                        "height {height}: Enter at {index} would resume unpainted {id}",
                    ),
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn shed_sessions_stay_reachable_through_the_overflow_row() {
        let mut app = app_with_recent(&["one", "two", "three", "four", "five"], 5);
        // Five sessions, none behind the inline list: a tall pane needs no
        // overflow row, a short one sheds and therefore must offer it.
        refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, 120, 30));
        assert!(!row_ids(&app).contains(&LaunchRowId::SeeAll));
        refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, 120, 4));
        let ids = row_ids(&app);
        assert!(ids.contains(&LaunchRowId::SeeAll), "{ids:?}");
        assert!(
            launch_rows_for_app(&app)
                .iter()
                .any(|row| row.id == LaunchRowId::SeeAll)
        );
    }

    // --- the card fits the pane it is drawn into -----------------------

    #[test]
    fn the_card_fits_every_pane_it_is_drawn_into() {
        // Both shapes: no MCP servers at all, and the twelve-server workspace
        // whose status block is the widest thing the card paints.
        for app in [
            app_with_recent(&["one", "two", "three", "four", "five"], 9),
            with_mcp(app_with_recent(&["one", "two", "three", "four", "five"], 9)),
        ] {
            for width in [0u16, 1, 2, 3, 8, 12, 20, 31, 32, 40, 44, 64, 80, 120, 200] {
                for height in 0u16..=30 {
                    let state = launch_empty_state(&app, Rect::new(0, 0, width, height));
                    assert!(
                        state.lines.len() <= usize::from(height),
                        "{width}x{height}: {} lines",
                        state.lines.len(),
                    );
                    for line in &state.lines {
                        let painted = text_display_width(&flatten(line));
                        assert!(
                            painted <= usize::from(width),
                            "{width}x{height}: row of {painted} cells",
                        );
                    }
                    for (id, row) in &state.rows {
                        assert!(
                            *row < state.lines.len(),
                            "{width}x{height}: hitbox {id:?} has no row",
                        );
                    }
                    if width > 0 && height > 0 {
                        assert!(
                            state
                                .rows
                                .iter()
                                .any(|(id, _)| matches!(id, LaunchRowId::NewSession)),
                            "{width}x{height}: nothing actionable painted",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn continue_uses_only_the_newest_workspace_row_and_never_replaces_a_link() {
        let mut app = app_with_recent(&["Newest private", "Older private"], 2);
        app.launch.recent_expanded = false;
        app.launch.saved_sessions = crate::tui::discovery::EXAMPLE_SESSIONS;
        app.onboarding_needs_api_key = false;
        let id = app.launch.recent[0].id.clone();
        let recent = LaunchRowId::Recent(id.clone());
        let area = Rect::new(0, 0, 80, 24);
        refresh_launch_row_hitboxes(&mut app, area);
        let rows = launch_rows_for_app(&app);
        let ix = rows
            .iter()
            .position(|row| row.id == recent)
            .expect("continue");
        assert_eq!(rows[ix].label, "Continue");
        assert_eq!(
            run_launch_card_row(&rows, Some(ix)),
            LaunchAction::ResumeSession(id)
        );
        assert!(
            !painted(&app, 80, 24)
                .join(
                    "
"
                )
                .contains("private")
        );
        app.launch.menu_selected = Some(ix);
        app.launch.recent_loading = true;
        refresh_launch_row_hitboxes(&mut app, area);
        assert_eq!(app.launch.menu_selected, None);
        assert!(!row_ids(&app).contains(&recent));
        app.launch.recent_loading = false;
        app.launch.return_to_session = true;
        refresh_launch_row_hitboxes(&mut app, area);
        assert!(row_ids(&app).contains(&LaunchRowId::ReturnToSession));
        assert!(!row_ids(&app).contains(&recent));
        app.launch.return_to_session = false;
        app.launch.expand_recent();
        refresh_launch_row_hitboxes(&mut app, area);
        assert_eq!(
            row_ids(&app).iter().filter(|row| **row == recent).count(),
            1
        );
        app.launch.recent_expanded = false;
        app.launch.workspace = app.workspace.join("other-workspace");
        refresh_launch_row_hitboxes(&mut app, area);
        assert!(!row_ids(&app).contains(&recent));
    }

    #[test]
    fn startup_keeps_session_and_connector_details_behind_their_controls() {
        let mut app = with_mcp(app_with_recent(&["Private draft title"], 1));
        app.onboarding_needs_api_key = false;
        app.launch.recent_expanded = false;
        app.launch.saved_sessions = crate::tui::discovery::EXAMPLE_SESSIONS;
        for (width, height) in [(40, 8), (80, 24), (140, 36)] {
            let area = Rect::new(0, 0, width, height);
            refresh_launch_row_hitboxes(&mut app, area);
            let ids = row_ids(&app);
            let mut expected = vec![
                LaunchRowId::NewSession,
                LaunchRowId::ShowRecent,
                LaunchRowId::McpManager,
                LaunchRowId::ChangeFolder,
                LaunchRowId::Capabilities,
            ];
            if height >= 24 {
                expected.insert(1, LaunchRowId::Recent(app.launch.recent[0].id.clone()));
            }
            assert_eq!(ids, expected);
            assert_eq!(app.launch.menu_selected, None);
            let text = painted(&app, width, height).join("\n");
            assert!(text.contains("Recent") && text.contains("/mcp"), "{text}");
            assert!(
                text.contains("What Codewhale can do") && text.contains("F1"),
                "{text}"
            );
            assert_eq!(
                run_launch_card_row(&launch_rows_for_app(&app), Some(ids.len() - 2)),
                LaunchAction::ChangeFolder
            );
            assert_eq!(
                run_launch_card_row(&launch_rows_for_app(&app), Some(ids.len() - 1)),
                LaunchAction::Help
            );
            for hidden in [
                "Private draft title",
                "alibaba-cloud-ops",
                "authorization required",
                "/mcp login",
            ] {
                assert!(!text.contains(hidden), "{text}");
            }
        }
        let empty_inventory = painted(&app, 80, 24);
        app.cached_skills
            .push(("fixture-skill".into(), "Callable skill".into()));
        assert_eq!(painted(&app, 80, 24), empty_inventory);
        let server = app
            .mcp_snapshot
            .as_mut()
            .unwrap()
            .servers
            .iter_mut()
            .find(|server| server.name == "alibaba-cloud-ops")
            .unwrap();
        server.required = true;
        let text = painted(&app, 80, 24).join("\n");
        assert!(text.contains("Connectors · error (1)"), "{text}");
        assert!(!text.contains("alibaba-cloud-ops"), "{text}");
    }

    #[test]
    fn the_version_sits_beside_the_whale_without_a_commit() {
        let mut app = with_mcp(app_with_recent(&["one"], 1));
        app.onboarding_needs_api_key = false;
        app.launch.recent_expanded = false;
        let release = env!("CARGO_PKG_VERSION");
        let developer = format!("{release} (dev)");
        for (width, height, developer_build, version) in [
            (110, 36, false, release),
            (48, 8, false, release),
            (110, 36, true, developer.as_str()),
            (48, 8, true, developer.as_str()),
            (26, 8, true, release),
        ] {
            let state =
                super::build_launch_card(&app, Rect::new(0, 0, width, height), developer_build);
            let identity = state
                .lines
                .iter()
                .map(flatten)
                .find(|line| line.contains(&format!("v{release}")))
                .expect("versioned identity");
            assert!(identity.ends_with(&format!("v{version}")), "{identity}");
            assert!(
                text_display_width(&identity) <= usize::from(width),
                "{identity}"
            );
            if width == 110 && !crate::tui::color_compat::ascii_safe_enabled() {
                assert!(
                    state.lines[state.mark.clone()]
                        .iter()
                        .any(|line| flatten(line).contains(release))
                );
            }
        }
    }

    #[test]
    fn the_fit_ladder_never_sheds_the_one_actionable_row() {
        for height in 1usize..=16 {
            for recent in 0usize..=5 {
                for has_more in [false, true] {
                    for (notice, whats_new) in [(false, 0), (true, 0), (false, 3), (true, 2)] {
                        for mcp in 0usize..=4 {
                            for setup in [false, true] {
                                for question in [false, true] {
                                    let fit = launch_fit(
                                        height,
                                        Some(recent),
                                        has_more,
                                        notice,
                                        whats_new,
                                        mcp,
                                        setup,
                                        question,
                                        3,
                                        true,
                                        false,
                                    );
                                    assert!(fit.new_session, "{fit:?}");
                                    if fit.examples > 0 {
                                        assert!(fit.guide && fit.shown == recent, "{fit:?}");
                                    }
                                    assert!(
                                        fit.rows() <= height.max(1),
                                        "{height} {recent}: {fit:?}"
                                    );
                                    assert!(fit.shown <= recent);
                                    assert!(fit.extensions <= mcp);
                                    if fit.shown < recent {
                                        assert!(
                                            fit.see_all || fit.rows() >= height,
                                            "shed rows became unreachable: {fit:?}",
                                        );
                                    }
                                    if setup && !fit.setup {
                                        assert_eq!(
                                            (fit.shown, fit.extensions, fit.see_all),
                                            (0, 0, false),
                                            "the no-model line outlived other rows: {fit:?}",
                                        );
                                    }
                                    if question && !fit.question {
                                        // The question row is the last optional
                                        // line shed, so it goes only when the
                                        // card has nothing left to give.
                                        assert!(
                                            !fit.setup && !fit.see_all && fit.whats_new == 0,
                                            "the question row outlived a fuller card: {fit:?}"
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_keyless_launch_says_no_model_is_connected_and_how_to_fix_it() {
        let mut app = app_with_recent(&["Fix the parser"], 1);
        app.onboarding_needs_api_key = true;
        refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, 100, 30));
        let ids = row_ids(&app);
        assert_eq!(ids.first(), Some(&LaunchRowId::ConnectModel), "{ids:?}");
        let lines = painted(&app, 100, 30).join("\n");
        assert!(lines.contains("Connect a model"), "{lines}");
        assert!(lines.contains("/connect"), "{lines}");
        let short = painted(&app, 100, 3).join("\n");
        assert!(short.contains("Connect a model"), "{short}");

        app.onboarding_needs_api_key = false;
        refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, 100, 30));
        assert!(!row_ids(&app).contains(&LaunchRowId::ConnectModel));
        let lines = painted(&app, 100, 30).join("\n");
        assert!(!lines.contains("Connect a model"), "{lines}");
    }

    #[test]
    fn enter_on_an_untouched_card_connects_a_model_and_a_draft_keeps_enter() {
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let area = Rect::new(0, 0, 100, 30);
        let mut app = app_with_recent(&["Fix the parser"], 1);
        app.onboarding_needs_api_key = true;
        refresh_launch_row_hitboxes(&mut app, area);
        let connect_line = |app: &App| {
            painted(app, 100, 30)
                .into_iter()
                .find(|line| line.contains("Connect a model"))
                .expect("connect row")
        };
        assert_eq!(app.launch.menu_selected, None);
        assert!(connect_line(&app).contains("Enter"));
        assert_eq!(
            handle_launch_composer_key(&mut app, enter),
            LaunchComposerKey::MenuRun
        );
        let rows = launch_rows_for_app(&app);
        let selected = effective_launch_selection(&app, rows.first().map(|row| &row.id));
        assert_eq!(
            run_launch_card_row(&rows, selected),
            LaunchAction::ConnectModel
        );

        app.input = "explain this folder".to_string();
        assert!(!connect_line(&app).contains("Enter"));
        assert_eq!(
            handle_launch_composer_key(&mut app, enter),
            LaunchComposerKey::Submit
        );

        app.input.clear();
        app.onboarding_needs_api_key = false;
        refresh_launch_row_hitboxes(&mut app, area);
        assert_eq!(
            handle_launch_composer_key(&mut app, enter),
            LaunchComposerKey::Consumed
        );
    }

    #[test]
    fn empty_workspace_omits_recent_section_but_hidden_history_stays_reachable() {
        let app = app_with_recent(&[], 0);
        let text = painted(&app, 100, 24).join("\n");
        assert!(text.contains("New session"));
        assert!(!text.contains("Recent"));
        assert!(!text.contains("No recent sessions"));
        let fit = |has_more| {
            launch_fit(
                24,
                Some(0),
                has_more,
                false,
                0,
                0,
                false,
                false,
                0,
                false,
                false,
            )
        };
        assert!(!fit(false).heading);
        assert!(fit(true).heading && fit(true).see_all);
    }

    fn first_run_app() -> App {
        let mut app = app_with_recent(&[], 0);
        app.launch.recent_expanded = false;
        app.launch.has_scoped_sessions = false;
        app.launch.saved_sessions = 0;
        app.onboarding_needs_api_key = false;
        app.mcp_snapshot = None;
        app.mcp_configured_count = 0;
        app.set_contextual_tips_enabled(true);
        app
    }

    #[test]
    fn a_first_run_leads_with_starter_tasks_before_and_after_a_model() {
        use crate::tui::discovery::Example;
        let tasks = Example::LAUNCH.map(LaunchRowId::Example);
        let mut app = first_run_app();
        for (width, height) in [(60, 16), (80, 24), (140, 40)] {
            for keyless in [false, true] {
                app.onboarding_needs_api_key = keyless;
                refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, width, height));
                let mut expected = tasks.to_vec();
                if keyless {
                    expected.insert(0, LaunchRowId::ConnectModel);
                }
                expected.extend([LaunchRowId::ChangeFolder, LaunchRowId::Capabilities]);
                assert_eq!(row_ids(&app), expected, "{width}x{height}");

                let state = launch_empty_state(&app, Rect::new(0, 0, width, height));
                for (index, (_, row)) in state.rows.iter().enumerate() {
                    let ground = state.lines[*row].spans.last().unwrap().style.bg;
                    let selected =
                        codewhale_tui_kit::menu_style::theme_selected_row_style(&app.ui_theme).bg;
                    let chosen = keyless && index == 0;
                    let expected = if chosen { selected } else { None };
                    assert_eq!(ground, expected, "{width}x{height} row {index}");
                }
                let text = painted(&app, width, height).join("\n");
                for absent in ["New session", "Skills", "/fleet", "/mode"] {
                    assert!(!text.contains(absent), "{text}");
                }
            }
        }
    }

    #[test]
    fn every_first_run_row_runs_what_it_says() {
        let mut app = first_run_app();
        app.onboarding_needs_api_key = true;
        app.mcp_configured_count = 2;
        let area = Rect::new(0, 0, 100, 30);
        refresh_launch_row_hitboxes(&mut app, area);
        let rows = launch_rows_for_app(&app);
        assert_eq!(rows.len(), 7);
        let lines = painted(&app, 100, 30);
        for (index, row) in rows.iter().enumerate() {
            let (id, hit) = &app.launch.row_hitboxes[index];
            assert_eq!(id, &row.id);
            assert!(lines[usize::from(hit.y)].contains(&row.label), "{row:?}");
            let action = run_launch_card_row(&rows, Some(index));
            match id {
                LaunchRowId::Example(example) => {
                    assert_eq!(action, LaunchAction::Example(*example));
                }
                LaunchRowId::ChangeFolder => assert_eq!(action, LaunchAction::ChangeFolder),
                _ => assert_ne!(action, LaunchAction::None),
            }
        }
    }

    #[test]
    fn new_session_returns_with_the_first_saved_session_or_without_starter_tasks() {
        let area = Rect::new(0, 0, 100, 30);
        let mut app = first_run_app();
        app.launch.saved_sessions = 1;
        refresh_launch_row_hitboxes(&mut app, area);
        let ids = row_ids(&app);
        assert_eq!(ids.first(), Some(&LaunchRowId::NewSession), "{ids:?}");
        assert!(
            ids.iter().any(|id| matches!(id, LaunchRowId::Example(_))),
            "{ids:?}"
        );

        let mut app = first_run_app();
        app.set_contextual_tips_enabled(false);
        refresh_launch_row_hitboxes(&mut app, area);
        assert_eq!(
            row_ids(&app),
            [
                LaunchRowId::NewSession,
                LaunchRowId::ChangeFolder,
                LaunchRowId::Capabilities
            ]
        );
    }

    #[test]
    fn a_first_run_fits_any_pane_and_always_leaves_something_to_press() {
        for keyless in [false, true] {
            let mut app = first_run_app();
            app.onboarding_needs_api_key = keyless;
            for width in [12u16, 32, 40, 80, 120] {
                for height in 1u16..=24 {
                    let state = launch_empty_state(&app, Rect::new(0, 0, width, height));
                    assert!(state.lines.len() <= usize::from(height), "{width}x{height}");
                    assert!(!state.rows.is_empty(), "{width}x{height}");
                    let has_task = state
                        .rows
                        .iter()
                        .any(|(id, _)| matches!(id, LaunchRowId::Example(_)));
                    let has_new = state
                        .rows
                        .iter()
                        .any(|(id, _)| *id == LaunchRowId::NewSession);
                    assert_ne!(has_task, has_new, "{width}x{height}: {:?}", state.rows);
                }
            }
        }
    }

    #[test]
    fn a_first_run_sheds_blank_rows_and_notices_before_its_starter_tasks() {
        for height in 1usize..=24 {
            let fit = launch_fit(height, None, false, true, 2, 0, true, false, 3, false, true);
            assert_eq!(fit.examples > 0, height >= 7, "{height}: {fit:?}");
            assert_eq!(fit.new_session, fit.examples == 0, "{height}: {fit:?}");
            if height == 7 {
                assert!(fit.folder && !fit.brand, "{fit:?}");
            }
            if fit.examples == 0 {
                assert_eq!(
                    (fit.blanks, fit.notice, fit.whats_new),
                    (0, false, 0),
                    "{height}: {fit:?}"
                );
            }
        }

        let mut app = first_run_app();
        app.onboarding_needs_api_key = true;
        app.launch.claude_code_detected = true;
        for width in [60u16, 80] {
            for (height, tasks, notice) in [
                (10u16, true, true),
                (9, true, true),
                (8, true, true),
                (7, true, false),
                (6, false, false),
            ] {
                refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, width, height));
                let ids = row_ids(&app);
                for example in crate::tui::discovery::Example::LAUNCH {
                    assert_eq!(
                        ids.contains(&LaunchRowId::Example(example)),
                        tasks,
                        "{width}x{height}: {ids:?}"
                    );
                }
                assert_eq!(ids.contains(&LaunchRowId::NewSession), !tasks);
                let text = painted(&app, width, height).join("\n");
                assert_eq!(
                    text.contains("Claude Code found"),
                    notice,
                    "{width}x{height}:\n{text}"
                );
            }
        }
    }

    #[test]
    fn empty_sessions_do_not_end_a_first_run_and_stay_reachable() {
        let mut app = first_run_app();
        app.onboarding_needs_api_key = true;
        app.launch.has_scoped_sessions = true;
        let mut expected = vec![LaunchRowId::ConnectModel];
        expected.extend(crate::tui::discovery::Example::LAUNCH.map(LaunchRowId::Example));
        expected.extend([
            LaunchRowId::SeeAll,
            LaunchRowId::ChangeFolder,
            LaunchRowId::Capabilities,
        ]);
        refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, 100, 30));
        assert_eq!(row_ids(&app), expected);
        let rows = launch_rows_for_app(&app);
        assert_eq!(
            run_launch_card_row(&rows, Some(4)),
            LaunchAction::BrowseSessions
        );
    }

    #[test]
    fn the_name_version_and_folder_never_use_the_muted_ink() {
        let mut app = first_run_app();
        app.workspace_context = Some("main | clean".to_string());
        app.launch.claude_code_detected = true;
        app.launch.whats_new = Some(crate::whats_new::WhatsNewNotice::for_version(
            Locale::En,
            env!("CARGO_PKG_VERSION"),
        ));
        app.theme_id = codewhale_palette::ThemeId::Underwater;
        app.ui_theme = codewhale_palette::UNDERWATER_UI_THEME;
        let state = launch_empty_state(&app, Rect::new(0, 0, 130, 36));
        let first = state.rows[0].1;
        for span in state.lines[..first].iter().flat_map(|line| &line.spans) {
            assert!(
                span.content.trim().is_empty() || span.style.fg != Some(app.ui_theme.text_muted),
                "{:?}",
                span.content
            );
        }
    }

    #[test]
    fn a_pending_question_gets_its_own_row_and_reopens_its_card() {
        let mut app = app_with_recent(&["Ship the launch card"], 1);
        app.onboarding_needs_api_key = false;
        refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, 100, 30));
        assert!(!row_ids(&app).contains(&LaunchRowId::AnswerQuestion));

        app.pending_user_input_prompt = Some((
            "tool-call-1".to_string(),
            codewhale_engine::tools::user_input::UserInputRequest {
                require_typed_answers: false,
                questions: vec![codewhale_engine::tools::user_input::UserInputQuestion {
                    id: "pick".into(),
                    header: "Which provider".into(),
                    question: "Pick one".into(),
                    detail: None,
                    intent: None,
                    options: Vec::new(),
                    multi_select: false,
                    allow_free_text: true,
                }],
            },
        ));
        refresh_launch_row_hitboxes(&mut app, Rect::new(0, 0, 100, 30));
        let ids = row_ids(&app);
        assert_eq!(ids.first(), Some(&LaunchRowId::AnswerQuestion), "{ids:?}");
        assert!(
            painted(&app, 100, 30)
                .join("\n")
                .contains("Action required")
        );

        // The row runs the same action the engine's question needs: the card
        // is rebuilt from the retained request when the stack holds none.
        assert_eq!(
            run_launch_card_row(&launch_rows_for_app(&app), Some(0)),
            LaunchAction::AnswerQuestion
        );
        assert!(reopen_pending_question(&mut app));
        assert_eq!(
            app.view_stack.top_kind(),
            Some(crate::tui::views::ModalKind::UserInput)
        );
    }

    #[test]
    fn a_buried_question_is_raised_rather_than_rebuilt() {
        let mut app = app_with_recent(&[], 0);
        app.onboarding_needs_api_key = false;
        app.pending_user_input_prompt = Some((
            "tool-call-2".to_string(),
            codewhale_engine::tools::user_input::UserInputRequest {
                require_typed_answers: false,
                questions: vec![codewhale_engine::tools::user_input::UserInputQuestion {
                    id: "pick".into(),
                    header: "Which provider".into(),
                    question: "Pick one".into(),
                    detail: None,
                    intent: None,
                    options: Vec::new(),
                    multi_select: false,
                    allow_free_text: true,
                }],
            },
        ));
        assert!(reopen_pending_question(&mut app));
        // A second surface sits above the question, as a picker opened from
        // the composer would.
        app.view_stack.push(
            crate::tui::launch_resume_confirm::LaunchResumeConfirmView::new(
                "sess-1".to_string(),
                "title".to_string(),
                String::new(),
                app.ui_locale,
            ),
        );
        assert_eq!(
            app.view_stack.top_kind(),
            Some(crate::tui::views::ModalKind::LaunchResumeConfirm)
        );

        assert!(reopen_pending_question(&mut app));
        assert_eq!(
            app.view_stack.top_kind(),
            Some(crate::tui::views::ModalKind::UserInput)
        );
        // Raising must move the one card: the surface that covered it comes
        // back below, and no second question card is stacked underneath.
        assert!(
            app.view_stack
                .contains_kind(crate::tui::views::ModalKind::LaunchResumeConfirm)
        );
    }

    // --- the row reads as one object -----------------------------------

    #[test]
    fn a_row_keeps_its_detail_beside_its_title() {
        let app = app_with_recent(&["Ship the launch card"], 1);
        let lines = painted(&app, 200, 24);
        let row = lines
            .iter()
            .find(|line| line.contains("Ship the launch card"))
            .expect("recent row painted");
        assert!(
            text_display_width(row.trim_start()) <= LAUNCH_CARD_MEASURE + 2,
            "row runs to the terminal edge: {row:?}",
        );
        let (entries, _) = launch_recent_entries(&app);
        assert!(
            row.contains(&entries[0].detail),
            "row lost its age: {row:?}"
        );
        assert!(
            !row.contains("msgs"),
            "message counts belong in session details: {row:?}"
        );
    }

    #[test]
    fn narrow_recent_rows_keep_the_age_only_when_it_leaves_a_readable_title() {
        let short = "Ship the launch card";
        let long = "Ship the launch card with its full title through narrow terminals";
        let app = app_with_recent(&[short], 1);
        let row = recent_row_title(&app, 40, 24);
        let (entries, _) = launch_recent_entries(&app);
        assert!(row.starts_with(short), "{row:?}");
        assert!(row.ends_with(&entries[0].detail), "{row:?}");

        let app = app_with_recent(&[long], 1);
        let row = recent_row_title(&app, 40, 24);
        let (entries, _) = launch_recent_entries(&app);
        assert!(!row.contains(&entries[0].detail), "{row:?}");
        let prefix = row.strip_suffix('…').expect("long title is truncated");
        assert!(
            prefix.starts_with(short) && long.starts_with(prefix),
            "{row:?}"
        );
    }

    // --- scripts --------------------------------------------------------

    #[test]
    fn titles_truncate_on_grapheme_boundaries_in_several_scripts() {
        // Not a claim about every script: these are the four shapes that break
        // char-indexed truncation — wide cells, RTL runs, ZWJ/skin-tone emoji,
        // and combining marks.
        let samples = [
            (
                "latin",
                "Ship the launch card and verify truncation behaviour",
            ),
            ("cjk", "部署新的会话启动卡片并验证宽字符截断行为"),
            ("arabic", "تهيئة بطاقة إطلاق الجلسة والتحقق من سلوك الاقتطاع"),
            ("hebrew", "הגדרת כרטיס פתיחת הפעלה ואימות התנהגות הקיצוץ"),
            ("emoji", "👩🏽‍🚀 crew 👨‍👩‍👧‍👦 families and flags 🇯🇵 shipping today"),
            (
                "combining",
                "cafe\u{301} de\u{301}ja\u{300} vu\u{308} with combining marks throughout",
            ),
        ];
        for (name, title) in samples {
            let app = app_with_recent(&[title], 1);
            for width in [8u16, 12, 20, 32, 40, 60, 80, 120, 200] {
                for line in painted(&app, width, 24) {
                    assert!(
                        text_display_width(&line) <= usize::from(width),
                        "{name} at {width}: {line:?} overruns the pane",
                    );
                }
            }
            // At these widths the detail has shed, so the row is the title
            // alone: what is painted must be whole graphemes off its front.
            for width in [12u16, 20, 32, 40] {
                let row = recent_row_title(&app, width, 24);
                let body = row.strip_suffix('…').unwrap_or(&row);
                assert!(
                    is_grapheme_prefix(body, title),
                    "{name} at {width}: {body:?} splits a grapheme of {title:?}",
                );
            }
        }
    }

    // --- rhythm ---------------------------------------------------------

    #[test]
    fn a_tall_pane_breathes_and_a_short_one_gives_the_rhythm_up_first() {
        // Measure the gap between the new-session entry and the heading.
        let app = app_with_recent(&["one", "two", "three", "four", "five"], 9);

        let tall = painted(&app, 120, 30);
        let entry = tall
            .iter()
            .position(|line| line.contains("New session"))
            .expect("new-session row painted");
        assert!(
            !tall[entry + 1].contains("Recent"),
            "a tall pane should breathe: {tall:#?}",
        );

        let tight = painted(&app, 120, 12);
        let entry = tight
            .iter()
            .position(|line| line.contains("New session"))
            .expect("new-session row painted");
        assert!(
            tight[entry + 1].contains("Recent"),
            "a tight pane kept rhythm it cannot afford: {tight:#?}",
        );
    }

    /// Print the card as the renderer actually paints it, for the evidence
    /// fixture. Ignored by default; run with
    /// `cargo test -p codewhale-tui --lib render_launch_card_fixture -- --ignored --nocapture`.
    #[test]
    #[ignore = "fixture generator, not an assertion"]
    #[allow(clippy::print_stdout)] // the fixture's whole job is its stdout
    fn render_launch_card_fixture() {
        let app = with_mcp(app_with_recent(
            &[
                "Fix the diagnostic display",
                "Hunter has explicitly authorized setting up Codewhale",
                "部署新的会话启动卡片并验证宽字符截断行为",
                "👩🏽\u{200d}🚀 crew 👨\u{200d}👩\u{200d}👧\u{200d}👦 families and flags 🇯🇵",
                "תהיה כרטיס פתיחת הפעלה",
            ],
            9,
        ));
        for (width, height) in [(170u16, 24u16), (120, 24), (80, 24), (40, 12), (20, 8)] {
            println!("\n{width}x{height}");
            println!("+{}+", "-".repeat(usize::from(width)));
            for line in painted(&app, width, height) {
                let pad = usize::from(width).saturating_sub(text_display_width(&line));
                println!("|{line}{}|", " ".repeat(pad));
            }
            println!("+{}+", "-".repeat(usize::from(width)));
        }
    }

    #[test]
    fn launch_healthy_mcp_and_recent_rows_have_visible_focus_in_their_click_lane() {
        let mut app = with_mcp(app_with_recent(&["Recent proof"], 1));
        app.mcp_snapshot
            .as_mut()
            .unwrap()
            .servers
            .retain(|s| s.connected);
        app.mcp_configured_count = 5;
        for (width, height) in [(40, 12), (60, 16), (80, 24), (100, 32), (140, 40)] {
            let area = Rect::new(3, 2, width, height);
            refresh_launch_row_hitboxes(&mut app, area);
            let rows = launch_rows_for_app(&app);
            let mcp = rows
                .iter()
                .position(|r| r.id == LaunchRowId::McpManager)
                .unwrap();
            assert_eq!(
                run_launch_card_row(&rows, Some(mcp)),
                LaunchAction::McpManager
            );

            app.launch.menu_selected = None;
            app.launch.hovered_row = None;
            let rest = launch_empty_state(&app, area);
            let (_, first) = rest.rows[0];
            let line = rest.lines[first].to_string();
            assert!(line.contains(&rows[0].label), "{width}: {line}");
            assert!(line.contains("/connect"), "{width}: {line}");
            let hint = if width == 40 { "Enter" } else { "Enter open" };
            assert!(line.contains(hint), "{width}: {line}");
            let new_session = rows
                .iter()
                .position(|r| r.id == LaunchRowId::NewSession)
                .unwrap();
            let recent = rows
                .iter()
                .position(|r| matches!(r.id, LaunchRowId::Recent(_)))
                .unwrap();
            for index in [new_session, recent, mcp] {
                app.launch.menu_selected = None;
                app.launch.hovered_row = Some(index);
                let hovered = launch_empty_state(&app, area);
                let (_, y) = hovered.rows[index];
                let hit = app.launch.row_hitboxes[index].1;
                assert_eq!(hit.x, area.x + hovered.text_column.x);
                assert_eq!(hit.y, area.y + y as u16);
                assert!(hit.right() <= area.right());
                let text = hovered.lines[y].spans.last().unwrap();
                assert_eq!(text.style.bg, Some(app.ui_theme.elevated_bg));
                assert!(hovered.lines[y].spans.iter().any(|s| {
                    s.style
                        .add_modifier
                        .contains(ratatui::style::Modifier::UNDERLINED)
                        && s.content.contains(rows[index].label.as_str())
                }));
                assert_eq!(app.launch.menu_selected, None);

                app.launch.menu_selected = Some(index);
                let selected = launch_empty_state(&app, area);
                if width >= 80 {
                    assert!(selected.lines[y].to_string().contains("Enter open"));
                }
                assert_eq!(
                    selected.lines[y].spans.last().unwrap().style,
                    codewhale_tui_kit::menu_style::theme_selected_row_style(&app.ui_theme)
                );
                // Neither the whale nor the leading whitespace changes color.
                assert_eq!(selected.lines[y].spans[0].style.bg, None);
            }
        }
    }

    #[test]
    fn narrow_return_keeps_its_shortcut_and_fits_localized_focus_cues() {
        let mut app = app_with_recent(&["Recent proof"], 1);
        app.launch.return_to_session = true;
        for locale in [Locale::En, Locale::Ja] {
            app.ui_locale = locale;
            let title = tr(locale, MessageId::HomeBackToConversation);
            for width in [34, 40, 60] {
                app.launch.menu_selected = Some(0);
                let state = launch_empty_state(&app, Rect::new(0, 0, width, 12));
                let (id, first) = &state.rows[0];
                assert_eq!(*id, LaunchRowId::ReturnToSession);
                let line = state.lines[*first].to_string();
                assert!(line.contains(title.as_ref()), "{width}: {line}");
                assert!(line.contains("Esc"), "{width}: {line}");
                if width >= 40 {
                    assert!(line.contains("Enter"), "{width}: {line}");
                }
                if width >= 60 || locale == Locale::Ja {
                    let open = tr(locale, MessageId::LaunchHintOpen);
                    assert!(line.contains(&format!("Enter {open}")), "{width}: {line}");
                }
            }
        }
    }

    /// The migration notice ends with the reassurance that nothing applies
    /// unapproved; a truncated notice drops exactly that half. The English
    /// line must fit the card measure whole at a wide terminal.
    #[test]
    fn claude_notice_is_never_truncated_on_a_wide_terminal() {
        let notice = codewhale_localization::tr(
            codewhale_localization::Locale::En,
            codewhale_localization::MessageId::LaunchNoticeClaude,
        );
        assert!(
            text_display_width(&notice) <= LAUNCH_CARD_MEASURE,
            "notice is {} cells; the card lane is {LAUNCH_CARD_MEASURE}: {notice:?}",
            text_display_width(&notice),
        );
        let mut app = app_with_recent(&["one"], 1);
        app.launch.claude_code_detected = true;
        let state = launch_empty_state(&app, Rect::new(0, 0, 160, 40));
        assert!(
            state
                .lines
                .iter()
                .any(|line| flatten(line).contains(notice.as_ref())),
            "the full notice must paint at 160 columns",
        );
    }

    #[test]
    fn every_hitbox_points_at_the_row_that_painted() {
        let app = app_with_recent(&["one", "two", "three"], 9);
        for height in 1u16..=24 {
            let state = launch_empty_state(&app, Rect::new(0, 0, 120, height));
            for (id, row) in &state.rows {
                let text = flatten(&state.lines[*row]);
                assert!(
                    !text.trim().is_empty(),
                    "height {height}: hitbox for {id:?} points at a blank row",
                );
            }
        }
    }

    #[test]
    fn whats_new_launch_and_plain_output_follow_every_shipped_locale() {
        use crate::whats_new::WhatsNewNotice;
        use codewhale_localization::{Locale, MessageId, tr};
        let mut app = app_with_recent(&["one"], 1);
        let compact = |s: &str| s.split_whitespace().collect::<String>();
        for &locale in Locale::shipped() {
            app.ui_locale = locale;
            let notice = WhatsNewNotice::for_change(locale, Some("0.10.5"), "0.10.7");
            let latest = tr(locale, MessageId::UpdateSummary0107);
            let previous = tr(locale, MessageId::UpdateSummary0106);
            if locale != Locale::En {
                assert_ne!(latest, tr(Locale::En, MessageId::UpdateSummary0107));
                assert_ne!(previous, tr(Locale::En, MessageId::UpdateSummary0106));
            }
            let summaries = format!("{latest}\n{previous}");
            assert!(notice.plain_text().contains(&summaries));
            let segment = match locale {
                Locale::ZhHans | Locale::ZhHant => "zh",
                Locale::Es419 => "es",
                _ => locale.tag(),
            };
            let link = format!("https://codewhale.net/{segment}/changelog");
            assert!(notice.plain_text().contains(&link), "{locale:?}");
            assert_eq!(
                crate::whats_new::release_notes_url(locale, Some("0.10.6")),
                format!("{link}/0.10.6"),
            );
            let expected = compact(&notice.headline());
            app.launch.whats_new = Some(WhatsNewNotice::for_change(
                Locale::En,
                Some("0.10.5"),
                "0.10.7",
            ));
            for width in [40, 80, 120] {
                let mut rendered = String::new();
                for (line, muted) in super::whats_new_launch_lines(&app, width) {
                    if !muted {
                        assert!(text_display_width(&line) <= width, "{locale:?} {line}");
                        rendered.push_str(&compact(&line));
                    }
                }
                assert_eq!(rendered, expected, "{locale:?} at {width}");
            }
        }
    }

    #[test]
    fn whats_new_launch_lines_preserves_and_wraps_summary_at_narrow_width() {
        let mut app = app_with_recent(&["one"], 1);
        let mut notice = crate::whats_new::WhatsNewNotice::for_version(
            codewhale_localization::Locale::En,
            "0.10.5",
        );
        notice.summary = Some(
            "Faster startup, cleaner permission warnings, and reliable compaction cache reuse."
                .to_string(),
        );
        notice.counts = Some("2 features, 4 fixes".to_string());
        app.launch.whats_new = Some(notice);

        let lines = super::whats_new_launch_lines(&app, 42);
        let joined = lines
            .iter()
            .map(|(line, _)| line.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            joined.contains("Faster startup") && joined.contains("compaction cache reuse"),
            "narrow launch notice dropped release summary: {lines:?}"
        );
        assert!(
            !joined.contains("2 features, 4 fixes"),
            "narrow launch notice should wrap summary instead of falling back to counts: {lines:?}"
        );
        for (line, muted) in &lines {
            if !muted {
                assert!(
                    text_display_width(line) <= 42,
                    "wrapped summary line exceeds 42 cells: {line:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod empty_state_caption_tests {
    use super::{empty_state_caption, shorten_workspace};
    use unicode_width::UnicodeWidthStr;

    const DEEP: &str = "/private/tmp/claude-501/-Volumes-WorkSSD-project-codewhale/34267917-11f4-4d15-911a-2a8acd5c49e1/scratchpad/surface/ws2";

    #[test]
    fn caption_stays_narrow_enough_to_actually_centre() {
        // The caller centres this line with `(width - caption.width()) / 2`.
        // Building it at full length and truncating to `width` made that inset
        // zero, so the caption rendered flush-left and full-bleed straight
        // through the centred whale/wordmark/prompt composition.
        for width in [60usize, 80, 100, 120] {
            let caption = empty_state_caption(DEEP, "no git", "MCP", 0, width);
            assert!(
                caption.width() <= width,
                "width {width}: caption {caption:?} overflows the lane",
            );
            assert!(
                width.saturating_sub(caption.width()) / 2 > 0,
                "width {width}: caption {caption:?} would render flush-left",
            );
        }
    }

    #[test]
    fn caption_keeps_the_folder_you_are_standing_in() {
        let long = "/a/very/deeply/nested/checkout/somewhere/far/away/myproject";
        for width in [40usize, 60, 80, 120] {
            let caption = empty_state_caption(long, "main", "MCP", 2, width);
            assert!(
                caption.contains("myproject"),
                "width {width}: {caption:?} dropped the current folder",
            );
        }
    }

    #[test]
    fn caption_sheds_the_least_important_detail_first() {
        let ws = "~/code/app";
        let wide = empty_state_caption(ws, "main", "MCP", 3, 120);
        assert!(wide.contains("MCP 3") && wide.contains("main") && wide.contains(ws));

        let mid = empty_state_caption(ws, "main", "MCP", 3, 24);
        assert!(
            !mid.contains("MCP"),
            "{mid:?} should shed the MCP count first"
        );
        assert!(mid.contains("main"), "{mid:?} should still name the branch");

        let tight = empty_state_caption(ws, "main", "MCP", 3, 16);
        assert!(
            tight.contains("app"),
            "{tight:?} should still name the folder"
        );
    }

    #[test]
    fn caption_counts_connectors_only_when_there_are_some() {
        assert_eq!(
            empty_state_caption("~/code/app", "main", "MCP", 0, 120),
            "~/code/app · main"
        );
        assert_eq!(
            empty_state_caption("~/code/app", "main", "MCP", 2, 120),
            "~/code/app · main · MCP 2"
        );
    }

    #[test]
    fn elision_lands_on_a_separator_not_mid_component() {
        // The old line ended in an ellipsis mid-directory
        // ("…/34267917-11f4-4d15-911a-"), which told the reader nothing.
        let caption = empty_state_caption(DEEP, "no git", "MCP", 0, 60);
        assert!(
            !caption.contains("2a8acd5c49e1"),
            "{caption:?} clipped mid-component"
        );
        if caption.starts_with('…') {
            assert!(
                caption.starts_with("…/"),
                "elision must land on a separator: {caption:?}",
            );
        }
    }

    #[test]
    fn caption_margin_scales_so_it_is_always_visibly_a_caption() {
        // The flat four-column margin only looked like a margin at 60 columns.
        // At 119 it let a 114-column path through with an inset of two — a
        // full-bleed banner cutting the centred composition in half, which is
        // the exact failure the shedding ladder exists to prevent.
        for width in [40usize, 60, 80, 100, 119, 120, 200] {
            for workspace in [DEEP, "/a/b/c/d/e/f/g/h/i/j/k/l/m/n/o/p/q/r/s/project"] {
                let caption = empty_state_caption(workspace, "main", "MCP", 2, width);
                let inset = width.saturating_sub(caption.width()) / 2;
                assert!(
                    inset * 12 >= width,
                    "width {width}: caption {caption:?} insets by only {inset}",
                );
            }
        }
    }

    #[test]
    fn shorten_workspace_is_a_no_op_when_it_already_fits() {
        assert_eq!(shorten_workspace("~/code/app", 2), "~/code/app".to_string());
        assert_eq!(shorten_workspace("app", 2), "app".to_string());
    }
}

// ---------------------------------------------------------------------------
// Launch motion scheduling: the bounded mark reveal, a real dissolve, or
// an active water field requests frames through the existing scheduler.
// ---------------------------------------------------------------------------

/// Whether the launch screen has a visible transition or ambient scene.
#[must_use]
pub fn launch_motion_active(app: &App, obscured: bool, ambient_settled: bool) -> bool {
    if obscured
        || app.onboarding != OnboardingState::None
        || !app.view_stack.is_empty()
        || !app.motion_policy().allows_decorative()
    {
        return false;
    }
    let now = app.ambient_clock_ms;
    if !app.launch.visible {
        return app.launch.session_handoff_active(now, true)
            && crate::tui::widgets::should_render_empty_state(app);
    }
    let dissolving = app.launch.dissolve_started_ms.is_some()
        && app.launch.card_dissolve_progress(now, true) < 1.0;
    let water_alive = app.theme_id == codewhale_palette::ThemeId::Underwater && !ambient_settled;
    let revealing = !app.launch.return_to_session
        && !crate::tui::color_compat::ascii_safe_enabled()
        && app.launch.mark_reveal_started_at.is_some_and(|started| {
            started.elapsed() < codewhale_ratatui::whale_motion::arrival::DURATION
        });
    revealing || dissolving || water_alive
}

pub(crate) fn launch_light_drifts(
    app: &App,
    obscured: bool,
    quiet_for: std::time::Duration,
) -> bool {
    app.launch.visible
        && quiet_for < std::time::Duration::from_millis(App::AMBIENT_IDLE_SETTLE_MS)
        && !obscured
        && app.onboarding == OnboardingState::None
        && app.view_stack.is_empty()
        && app.motion_policy().should_request_animation_frames()
        && crate::tui::ocean::frame_look(crate::tui::ocean::frame_theme(app))
            .sea
            .is_some()
}

#[cfg(test)]
mod truncate_to_width_tests {
    use super::truncate_to_width;

    #[test]
    fn truncate_to_width_keeps_graphemes_whole() {
        assert_eq!(truncate_to_width("日本語のテキスト", 8), "日本語…");
        assert_eq!(
            truncate_to_width("e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}", 4),
            "e\u{301}e\u{301}e\u{301}…"
        );
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
        assert_eq!(
            truncate_to_width(&family.repeat(3), 4),
            format!("{family}…")
        );
    }
}
