use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::tui::app::{App, ComposerSubmitChord, VimMode};

const COMPOSER_ARROW_SCROLL_LINES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EscapeAction {
    CloseSlashMenu,
    CancelRequest,
    PauseCommand,
    DiscardQueuedDraft,
    DismissPluginCta,
    LeaveHistory,
    DismissGhost,
    ClearInput,
    Noop,
}

pub(crate) fn next_escape_action(app: &App, slash_menu_open: bool) -> EscapeAction {
    if slash_menu_open {
        EscapeAction::CloseSlashMenu
    } else if crate::tui::thread_session::can_stop(app) {
        EscapeAction::CancelRequest
    } else if app.queued_draft.is_some() {
        EscapeAction::DiscardQueuedDraft
    } else if app.paused || app.paused_goal_objective.is_some() {
        EscapeAction::CancelRequest
    } else if app.pausable
        && !app.paused
        && !app.is_compacting
        && !app.manual_compaction_queued
        && !app.is_purging
        && (app.is_loading || matches!(app.runtime_turn_status.as_deref(), Some("in_progress")))
    {
        EscapeAction::PauseCommand
    } else if app.is_loading
        || app.is_compacting
        || app.manual_compaction_queued
        || app.is_purging
        || app.goal_continuation_waiting
        || matches!(app.runtime_turn_status.as_deref(), Some("in_progress"))
    {
        EscapeAction::CancelRequest
    } else if app.history_index.is_some() {
        EscapeAction::LeaveHistory
    } else if app.ghost().is_some() {
        EscapeAction::DismissGhost
    } else if !app.input.is_empty() {
        // A draft is the person's work: Esc clears it (recoverably) before it
        // dismisses a plugin offer (0.10.1 plugin offering policy, rule 9).
        EscapeAction::ClearInput
    } else if app.plugin_cta.phase.is_visible() {
        EscapeAction::DismissPluginCta
    } else {
        EscapeAction::Noop
    }
}

pub(crate) fn esc_interrupts(app: &App) -> bool {
    let slash_menu_open = !crate::tui::slash_menu::visible_slash_menu_entries(app, 1).is_empty();
    let mention_menu_open = !app.mention_menu_hidden
        && crate::tui::file_mention::partial_file_mention_at_cursor(
            &app.input,
            app.cursor_position,
        )
        .is_some();
    app.view_stack.is_empty()
        && !app.work_surface.focused
        && !(app.file_tree_visible && app.file_tree.is_some())
        && !(app.agent_focus.is_some() && app.input.is_empty())
        && !app.is_history_search_active()
        && !(app.composer.vim_enabled && app.composer.vim_mode != VimMode::Normal)
        && app.selected_attachment_index.is_none()
        && !mention_menu_open
        && app.sidebar_hover_tooltip.is_none()
        && next_escape_action(app, slash_menu_open) == EscapeAction::CancelRequest
}

/// Rows one PageUp/PageDown travels in the slash menu. Pages clamp at the
/// ends per the shared vocabulary instead of wrapping (#6290).
const SLASH_MENU_PAGE: usize = 10;

/// Move the slash-menu selection by one shared-vocabulary motion (#6290).
/// Steps wrap; pages travel [`SLASH_MENU_PAGE`] rows and clamp. The menu is
/// single-column, so the region axis is a no-op.
pub(crate) fn move_slash_menu_selection(
    app: &mut App,
    entry_count: usize,
    motion: codewhale_tui_kit::list_nav::Motion,
) {
    if entry_count == 0 {
        return;
    }
    let selected = app.slash_menu_selected.min(entry_count.saturating_sub(1));
    if let Some(next) =
        codewhale_tui_kit::list_nav::apply(selected, entry_count, SLASH_MENU_PAGE, motion)
    {
        app.slash_menu_selected = next;
    }
}

pub(crate) fn select_previous_slash_menu_entry(app: &mut App, entry_count: usize) {
    move_slash_menu_selection(app, entry_count, codewhale_tui_kit::list_nav::Motion::Prev);
}

pub(crate) fn select_next_slash_menu_entry(app: &mut App, entry_count: usize) {
    move_slash_menu_selection(app, entry_count, codewhale_tui_kit::list_nav::Motion::Next);
}

pub(crate) fn handle_composer_history_arrow(
    app: &mut App,
    key: KeyEvent,
    slash_menu_open: bool,
    mention_menu_open: bool,
) -> bool {
    if slash_menu_open || mention_menu_open {
        return false;
    }
    if key.modifiers.contains(KeyModifiers::ALT) || key.modifiers.contains(KeyModifiers::SUPER) {
        return false;
    }

    // Vertical keys belong to the draft first: they step between visual rows,
    // hard or soft wrapped. Past the first or last row a one-line draft recalls
    // history (or scrolls when `composer_arrows_scroll` is on), while a draft
    // with several lines scrolls the transcript and is never replaced. Terminals
    // that turn the wheel into arrow keys rely on that hand-off (#5223).
    let several_lines = app.input.contains('\n');
    let browsing_history = app.history_index.is_some();
    let scrolls = if several_lines {
        !browsing_history
    } else {
        app.composer_arrows_scroll
    };

    let up = match key.code {
        KeyCode::Up => true,
        KeyCode::Down => false,
        _ => return false,
    };
    app.clear_selection();
    if step_visual_row(app, up) {
        return true;
    }
    match (scrolls, up) {
        (true, true) => app.scroll_up(COMPOSER_ARROW_SCROLL_LINES),
        (true, false) => app.scroll_down(COMPOSER_ARROW_SCROLL_LINES),
        (false, true) => app.history_up(),
        (false, false) => app.history_down(),
    }
    app.needs_redraw = true;
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreferredColumn {
    cursor: usize,
    chars: usize,
    width: usize,
    column: usize,
}

fn step_visual_row(app: &mut App, up: bool) -> bool {
    use codewhale_ratatui::{
        native_composer_grapheme_width, native_composer_source_cursor, native_composer_source_rows,
    };
    use unicode_segmentation::UnicodeSegmentation;

    let width = app
        .viewport
        .last_composer_content
        .map_or(usize::MAX, |plane| {
            crate::tui::widgets::composer_content_geometry(plane, app.is_history_search_active())
                .text_width()
                .max(1)
        });
    let chars = app.input.chars().count();
    let cursor = app.cursor_position.min(chars);
    let rows = native_composer_source_rows(&app.input, width);
    let (row, cells) = native_composer_source_cursor(&rows, cursor);
    let target = if up {
        row.checked_sub(1)
    } else {
        Some(row + 1)
    };
    let Some((target, (start, text))) =
        target.and_then(|target| rows.get(target).map(|found| (target, found)))
    else {
        return false;
    };
    let column = app
        .preferred_column
        .filter(|kept| (kept.cursor, kept.chars, kept.width) == (cursor, chars, width))
        .map_or(cells, |kept| kept.column);
    let wraps_on = rows
        .get(target + 1)
        .is_some_and(|(next, _)| *next == start + text.chars().count());
    let (mut offset, mut used) = (0, 0);
    let mut graphemes = text.graphemes(true).peekable();
    while let Some(grapheme) = graphemes.next() {
        let cells = native_composer_grapheme_width(grapheme);
        if used + cells > column || (wraps_on && graphemes.peek().is_none()) {
            break;
        }
        used += cells;
        offset += grapheme.chars().count();
    }
    app.cursor_position = start + offset;
    app.preferred_column = Some(PreferredColumn {
        cursor: app.cursor_position,
        chars,
        width,
        column,
    });
    app.needs_redraw = true;
    true
}

pub(crate) fn move_to_line_then_draft_edge(app: &mut App, end: bool) {
    app.clear_selection();
    let before = app.cursor_position;
    if end {
        app.move_cursor_line_end();
        if app.cursor_position == before {
            app.move_cursor_end();
        }
    } else {
        app.move_cursor_line_start();
        if app.cursor_position == before {
            app.move_cursor_start();
        }
    }
}

/// What pressing Tab did — see [`dispatch_tab_key`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TabDispatch {
    /// One of the composer's own completions consumed the key.
    Completion,
    /// Nobody owns Tab in this focus state.
    Ignored,
}

/// Tab dispatch, lifted out of the event loop body so a test can press Tab.
///
/// The composer's completions get the key first: a mention menu, a slash
/// menu, an in-progress command or file mention, then the ghost text. Tab
/// never changes the mode: the permission dial on Shift+Tab owns that. A Tab
/// inside a raw paste is pasted payload and accepts nothing.
pub(crate) fn dispatch_tab_key(
    app: &mut App,
    mention_menu_entries: &[String],
    slash_menu_entries: &[crate::tui::widgets::SlashMenuEntry],
) -> TabDispatch {
    let completed = (!mention_menu_entries.is_empty()
        && crate::tui::file_mention::apply_mention_menu_selection(app, mention_menu_entries))
        || (!slash_menu_entries.is_empty()
            && crate::tui::slash_menu::apply_slash_menu_selection(app, slash_menu_entries, true))
        || crate::tui::slash_menu::try_autocomplete_slash_command(app)
        || crate::tui::file_mention::try_autocomplete_file_mention(app)
        || app.accept_ghost(std::time::Instant::now());
    if completed {
        TabDispatch::Completion
    } else {
        TabDispatch::Ignored
    }
}

pub(crate) fn is_word_cursor_modifier(modifiers: KeyModifiers) -> bool {
    modifiers.contains(KeyModifiers::CONTROL) || modifiers.contains(KeyModifiers::ALT)
}

/// On macOS, map `SUPER` (Cmd ⌘) to `CONTROL` when `CONTROL` is not already
/// set, so that terminal emulators that don't pass Ctrl faithfully still work.
/// On all other platforms this is a no-op.
#[cfg(target_os = "macos")]
pub(crate) fn normalize_macos_modifiers(modifiers: KeyModifiers) -> KeyModifiers {
    // Strip SUPER and add CONTROL so that exact modifier equality checks
    // (e.g. `modifiers == KeyModifiers::CONTROL` in Ctrl+G/Ctrl+S stashing) work
    // correctly after normalization.
    if modifiers.contains(KeyModifiers::SUPER) {
        (modifiers - KeyModifiers::SUPER) | KeyModifiers::CONTROL
    } else {
        modifiers
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn normalize_macos_modifiers(modifiers: KeyModifiers) -> KeyModifiers {
    modifiers
}

pub(crate) fn handle_composer_alt_word_motion_key(app: &mut App, key: KeyEvent) -> bool {
    if !key.modifiers.contains(KeyModifiers::ALT) || key.modifiers.contains(KeyModifiers::CONTROL) {
        return false;
    }

    match key.code {
        KeyCode::Char('f') | KeyCode::Char('F') => {
            app.clear_selection();
            app.move_cursor_word_forward();
            true
        }
        KeyCode::Char('b') | KeyCode::Char('B') => {
            app.clear_selection();
            app.move_cursor_word_backward();
            true
        }
        _ => false,
    }
}

/// Whether this terminal can deliver `Shift+Enter` as distinct from `Enter`.
///
/// Only the kitty keyboard protocol disambiguates them; a legacy terminal
/// sends the same byte for both, so the app never sees the modifier no matter
/// what the code does with it. macOS Terminal.app is the common case here.
/// Probed once — the answer cannot change for the life of the process.
pub(crate) fn terminal_can_report_shift_enter() -> bool {
    KEYBOARD_ENHANCEMENT_SUPPORTED
        .get()
        .copied()
        .unwrap_or(false)
}

static KEYBOARD_ENHANCEMENT_SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub(crate) fn probe_terminal_keyboard_enhancement() {
    let _ = KEYBOARD_ENHANCEMENT_SUPPORTED.get_or_init(|| {
        !cfg!(test) && crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false)
    });
}

pub(crate) fn is_composer_newline_key(key: KeyEvent, multiline_mode: bool) -> bool {
    match key.code {
        KeyCode::Char('j') => key.modifiers.contains(KeyModifiers::CONTROL),
        KeyCode::Enter => {
            (key.modifiers.contains(KeyModifiers::ALT)
                && (!multiline_mode || key.modifiers != KeyModifiers::ALT))
                || (key.modifiers.contains(KeyModifiers::SHIFT)
                    && !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !multiline_mode)
                || (key.modifiers == KeyModifiers::NONE && multiline_mode)
        }
        _ => false,
    }
}

pub(crate) fn is_forced_submit_key(key: KeyEvent) -> bool {
    matches!(
        composer_submit_chord(key, false),
        Some(ComposerSubmitChord::CtrlEnter)
    )
}

pub(crate) fn composer_submit_chord(
    key: KeyEvent,
    multiline_mode: bool,
) -> Option<ComposerSubmitChord> {
    if !matches!(key.code, KeyCode::Enter) {
        return None;
    }
    if key.modifiers.contains(KeyModifiers::ALT) {
        return (multiline_mode && key.modifiers == KeyModifiers::ALT)
            .then_some(ComposerSubmitChord::Enter);
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        Some(ComposerSubmitChord::CtrlEnter)
    } else if (key.modifiers == KeyModifiers::NONE && !multiline_mode)
        || (key.modifiers == KeyModifiers::SHIFT && multiline_mode)
    {
        Some(ComposerSubmitChord::Enter)
    } else {
        None
    }
}

pub(crate) fn handle_history_search_key(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Enter => {
            let _ = app.accept_history_search();
        }
        KeyCode::Esc => {
            app.cancel_history_search();
        }
        KeyCode::Char('c') | KeyCode::Char('C')
            if key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            app.cancel_history_search();
        }
        KeyCode::Backspace => {
            app.history_search_backspace();
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            while app
                .history_search_query()
                .is_some_and(|query| !query.is_empty())
            {
                app.history_search_backspace();
            }
        }
        KeyCode::Up => {
            app.history_search_select_previous();
        }
        KeyCode::Down => {
            app.history_search_select_next();
        }
        KeyCode::Char(ch)
            if key.modifiers.is_empty()
                || key.modifiers == KeyModifiers::SHIFT
                || key.modifiers == KeyModifiers::NONE =>
        {
            app.history_search_insert_char(ch);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests;
