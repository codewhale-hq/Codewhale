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
    cleared_scope: Option<Box<EditScope>>,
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

    pub(in crate::tui::app) fn forget_draft_undo(&mut self) {
        self.edit_undo.forget();
        self.set_cleared_draft(None);
    }

    pub(super) fn set_cleared_draft(&mut self, draft: Option<String>) {
        self.edit_undo.cleared_scope = draft.as_ref().map(|_| Box::new(self.edit_scope()));
        self.clear_undo_buffer = draft;
    }

    pub(super) fn take_cleared_draft(&mut self) -> Option<String> {
        let draft = self.clear_undo_buffer.take()?;
        let owner = self.edit_undo.cleared_scope.take()?;
        (!draft.is_empty() && *owner == self.edit_scope()).then_some(draft)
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
            self.set_cleared_draft(None);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::test_support::test_tui_options;
    use codewhale_runtime::config::Config;

    fn draft(text: &str) -> App {
        let mut app = App::new(test_tui_options("."), &Config::default());
        app.insert_str(text);
        app
    }

    #[test]
    fn successive_word_deletions_restore_each_cursor_in_order() {
        let mut app = draft("one two three");
        app.delete_word_backward();
        let last = (app.input.clone(), app.cursor_position);
        assert_eq!(last.0, "one two ");
        app.delete_word_backward();
        assert_eq!(app.input, "one ");
        assert!(app.undo_composer_edit());
        assert_eq!((&app.input, app.cursor_position), (&last.0, last.1));
        assert!(app.undo_composer_edit());
        assert_eq!(app.input, "one two three");
        assert_eq!(app.cursor_position, 13);
        assert!(!app.undo_composer_edit());
    }

    #[test]
    fn selection_paste_undo_handles_shared_utf8_bytes_as_one_edit() {
        let mut app = draft("a🐋e\u{301}雪z");
        app.selection_anchor = Some(1);
        app.cursor_position = 5;
        app.insert_str("🐬é雨");
        assert_eq!(app.input, "a🐬é雨z");
        assert!(app.undo_composer_edit());
        assert_eq!(app.input, "a🐋e\u{301}雪z");
        assert_eq!(app.cursor_position, 5);
        assert_eq!(app.selection_anchor, None);
        assert!(!app.undo_composer_edit());
    }

    #[test]
    fn undo_requires_the_same_owner_and_the_exact_draft() {
        let mut app = draft("first");
        app.delete_word_backward();
        app.current_session_id = Some("second".into());
        assert!(!app.undo_composer_edit());
        app.current_session_id = None;
        assert!(!app.undo_composer_edit());
        app.insert_str("second");
        app.delete_char();
        app.input.push('!');
        assert!(!app.undo_composer_edit());
        assert_eq!(app.input, "secon!");
        app.delete_word_backward();
        app.clear_input();
        assert!(!app.undo_composer_edit());
        app.insert_str("third");
        app.delete_char();
        app.insert_char('d');
        assert!(!app.undo_composer_edit());
    }

    #[test]
    fn explicit_clear_wins_over_a_newer_delete_only_for_the_same_owner() {
        let mut app = draft("keep this draft");
        app.clear_input_recoverable();
        app.insert_char('x');
        app.delete_char();
        assert!(app.restore_last_cleared_input_if_empty());
        assert_eq!(app.input, "keep this draft");
        assert!(!app.undo_composer_edit());
        app.clear_input_recoverable();
        app.set_current_session_id(Some("new session".into()));
        assert!(app.clear_undo_buffer.is_none());
        assert!(!app.restore_last_cleared_input_if_empty());
        assert!(app.input.is_empty());
    }

    #[test]
    fn a_composer_carried_across_a_fresh_session_cannot_recover_the_previous_draft() {
        let mut app = draft("other session");
        app.clear_input_recoverable();
        let held = std::mem::take(&mut app.composer);
        app.set_current_session_id(Some("new session".into()));
        app.composer = held;
        app.insert_str("this session");
        app.delete_to_start_of_line();
        assert!(app.input.is_empty());
        assert!(!app.restore_last_cleared_input_if_empty());
        assert!(app.undo_composer_edit());
        assert_eq!(app.input, "this session");
    }

    #[test]
    fn a_deleted_selection_stays_in_its_workspace_and_agent() {
        use crate::tui::agent_focus::AgentFocus;

        let changes: [fn(&mut App); 2] = [
            |app| app.workspace.push("other"),
            |app| app.agent_focus = Some(AgentFocus::new("agent".into(), "worker".into())),
        ];
        for change in changes {
            let mut app = draft("other owner");
            app.selection_anchor = Some(0);
            assert!(app.delete_selection());
            assert_eq!(app.clear_undo_buffer.as_deref(), Some("other owner"));
            change(&mut app);
            assert!(!app.restore_last_cleared_input_if_empty());
            assert!(!app.undo_composer_edit());
            assert!(app.input.is_empty());
        }
    }

    #[test]
    fn oversized_changes_and_older_steps_are_forgotten() {
        let mut app = draft(&"a".repeat(MAX_UNDO_STEPS + 3));
        for _ in 0..=MAX_UNDO_STEPS {
            app.delete_char();
        }
        for _ in 0..MAX_UNDO_STEPS {
            assert!(app.undo_composer_edit());
        }
        assert!(!app.undo_composer_edit());
        assert_eq!(app.input.len(), MAX_UNDO_STEPS + 2);
        app.input = "a".repeat(MAX_UNDO_BYTES + 1);
        app.cursor_position = app.input.len();
        app.delete_char();
        assert_eq!(app.input.len(), MAX_UNDO_BYTES);
        assert!(!app.undo_composer_edit());
    }
}
