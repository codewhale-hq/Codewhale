use std::collections::VecDeque;

use super::App;

const MAX_UNDO_STEPS: usize = 32;
const MAX_UNDO_BYTES: usize = 64 * 1024;

#[derive(Default, PartialEq, Eq)]
struct EditScope {
    session_id: Option<String>,
    focused_agent_id: Option<String>,
    external_thread_id: Option<String>,
    cloud_thread_id: Option<String>,
    workspace: std::path::PathBuf,
}

struct EditStep {
    start: usize,
    inserted: usize,
    removed: String,
    cursor: usize,
    began_with_slash: bool,
}

#[derive(Default)]
pub(crate) struct EditUndo {
    steps: VecDeque<EditStep>,
    result: String,
    scope: EditScope,
    recording: bool,
}

impl EditUndo {
    pub(in crate::tui::app) fn forget(&mut self) {
        if !self.steps.is_empty() || self.result.capacity() > 0 {
            self.steps = VecDeque::new();
            self.result = String::new();
        }
        self.scope = EditScope::default();
    }

    fn push(&mut self, before: &str, after: &str, scope: EditScope, step: EditStep) {
        if self.result != before || self.scope != scope {
            self.steps.clear();
        }
        self.steps.push_back(step);
        self.result = after.to_string();
        self.scope = scope;
        while self.steps.len() > MAX_UNDO_STEPS
            || self.steps.iter().map(|s| s.removed.len()).sum::<usize>() > MAX_UNDO_BYTES
        {
            self.steps.pop_front();
        }
    }
}

fn changed_span<'a>(before: &'a str, after: &str) -> (usize, &'a str, usize) {
    let mut start = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(start) || !after.is_char_boundary(start) {
        start -= 1;
    }
    let mut tail = before[start..]
        .bytes()
        .rev()
        .zip(after[start..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len() - tail)
        || !after.is_char_boundary(after.len() - tail)
    {
        tail -= 1;
    }
    (
        start,
        &before[start..before.len() - tail],
        after.len() - tail - start,
    )
}

impl App {
    fn edit_scope(&self) -> EditScope {
        EditScope {
            session_id: self.current_session_id.clone(),
            focused_agent_id: self.agent_focus.as_ref().map(|f| f.agent_id.clone()),
            external_thread_id: self.external_agent.as_ref().map(|s| s.thread_id.clone()),
            cloud_thread_id: self
                .cloud_thread
                .as_ref()
                .map(|thread| thread.draft_owner().to_owned()),
            workspace: self.workspace.clone(),
        }
    }

    pub(super) fn record_edit<R>(&mut self, edit: impl FnOnce(&mut Self) -> R) -> R {
        if self.edit_undo.recording {
            return edit(self);
        }
        self.auto_expand_oversized_paste();
        let before = (self.input.len() <= MAX_UNDO_BYTES).then(|| self.input.clone());
        let cursor = self.cursor_position;
        let began_with_slash = self.line_began_with_slash;
        self.edit_undo.recording = true;
        let outcome = edit(self);
        self.edit_undo.recording = false;

        let Some(before) = before.filter(|_| self.input.len() <= MAX_UNDO_BYTES) else {
            self.edit_undo.forget();
            return outcome;
        };
        if self.input != before {
            let scope = self.edit_scope();
            let composer = &mut self.composer;
            let (start, removed, inserted) = changed_span(&before, &composer.input);
            let step = EditStep {
                start,
                inserted,
                removed: removed.to_string(),
                cursor,
                began_with_slash,
            };
            composer
                .edit_undo
                .push(&before, &composer.input, scope, step);
        }
        outcome
    }

    pub(super) fn record_replacement<R>(&mut self, edit: impl FnOnce(&mut Self) -> R) -> R {
        if self.edit_undo.recording || self.selection_range().is_some() {
            return self.record_edit(edit);
        }
        self.edit_undo.forget();
        self.edit_undo.recording = true;
        let outcome = edit(self);
        self.edit_undo.recording = false;
        outcome
    }

    pub(crate) fn undo_composer_edit(&mut self) -> bool {
        if self.is_history_search_active() || self.history_index.is_some() {
            return false;
        }
        if self.oversized_paste_full_text.is_some()
            || self.edit_undo.result != self.input
            || self.edit_undo.scope != self.edit_scope()
        {
            self.edit_undo.forget();
            return false;
        }
        let Some(step) = self.edit_undo.steps.pop_back() else {
            return false;
        };
        self.input
            .replace_range(step.start..step.start + step.inserted, &step.removed);
        if self.edit_undo.steps.is_empty() {
            self.edit_undo.forget();
        } else {
            self.edit_undo.result = self.input.clone();
        }
        if self.clear_undo_buffer.as_ref() == Some(&self.input) {
            self.clear_undo_buffer = None;
        }
        self.cursor_position = step.cursor.min(super::char_count(&self.input));
        self.line_began_with_slash = step.began_with_slash;
        self.resync_command_line_claim();
        self.selection_anchor = None;
        self.selected_attachment_index = None;
        if self.vim_is_normal_mode() {
            self.vim_step_off_line_end();
        }
        self.slash_menu_selected = 0;
        self.slash_menu_hidden = false;
        self.mention_menu_selected = 0;
        self.mention_menu_hidden = false;
        self.paste_burst.clear_after_explicit_paste();
        self.needs_redraw = true;
        true
    }
}
