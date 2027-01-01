use super::*;

impl ConfigView {
    pub(super) fn toggle_selected_boolean(&self) -> Option<ViewAction> {
        let row = self.rows.get(self.selected_row_index()?)?;
        if row.key == goal_preference::KEY
            || SettingsRegistry::new(self).meta(row).kind != SettingKind::Boolean
        {
            return None;
        }
        let value = if canonical_config_choice(&row.key, row.edit_value()) == "true" {
            "false"
        } else {
            "true"
        };
        Some(ViewAction::Emit(ViewEvent::ConfigUpdated {
            key: row.key.clone(),
            value: value.to_string(),
            persist: row.scope.persist(),
        }))
    }

    pub(super) fn move_choice(&mut self, delta: isize) {
        let Some(edit) = self.editing.as_mut() else {
            return;
        };
        let Some(choices) = edit.choices.as_ref() else {
            return;
        };
        let max = choices.len().saturating_sub(1);
        edit.selected_choice = if delta.is_negative() {
            edit.selected_choice.saturating_sub(delta.unsigned_abs())
        } else {
            (edit.selected_choice + delta as usize).min(max)
        };
        self.hovered_choice = None;
    }

    /// Live-preview the edited choice when the edited key is the theme:
    /// highlighting a theme row applies it session-only (`persist:false`)
    /// so the surface behind the editor repaints immediately, while only
    /// Enter/Apply persists. Other keys preview nothing.
    pub(super) fn preview_edited_choice(&self) -> ViewAction {
        let Some(edit) = self.editing.as_ref() else {
            return ViewAction::None;
        };
        if edit.key != "theme" {
            return ViewAction::None;
        }
        let Some(value) = edit
            .choices
            .as_ref()
            .and_then(|choices| choices.get(edit.selected_choice).cloned())
        else {
            return ViewAction::None;
        };
        ViewAction::Emit(ViewEvent::ConfigUpdated {
            key: edit.key.clone(),
            value,
            persist: false,
        })
    }

    /// Hover-follow for the editor's choice rows (the global hover rule):
    /// the pointer highlights the hovered row, painted with the shared
    /// selected-row style. On the theme editor it also live-previews,
    /// exactly like ↑/↓.
    pub(super) fn hover_edited_choice(&mut self, mouse: MouseEvent) -> ViewAction {
        let position = Position::new(mouse.column, mouse.row);
        let hovered = self
            .last_choice_hitboxes
            .borrow()
            .iter()
            .find_map(|(rect, choice)| rect.contains(position).then_some(*choice));
        let Some(hovered) = hovered else {
            return ViewAction::None;
        };
        let changed = match self.editing.as_mut() {
            Some(edit) if edit.selected_choice != hovered => {
                edit.selected_choice = hovered;
                true
            }
            _ => false,
        };
        if changed {
            self.preview_edited_choice()
        } else {
            ViewAction::None
        }
    }

    pub(super) fn handle_choice_key(&mut self, key: KeyEvent) -> ViewAction {
        if matches!(key.code, KeyCode::Char(_))
            && self
                .editing
                .as_ref()
                .is_some_and(|edit| edit.key == goal_preference::KEY)
        {
            return ViewAction::None;
        }
        match key.code {
            KeyCode::Esc => self.cancel_edit(),
            KeyCode::Enter => self.commit_edit(),
            KeyCode::Up | KeyCode::Left | KeyCode::Char('k') => {
                self.move_choice(-1);
                self.preview_edited_choice()
            }
            KeyCode::Down | KeyCode::Right | KeyCode::Char('j') => {
                self.move_choice(1);
                self.preview_edited_choice()
            }
            KeyCode::PageUp => {
                self.move_choice(-5);
                self.preview_edited_choice()
            }
            KeyCode::PageDown => {
                self.move_choice(5);
                self.preview_edited_choice()
            }
            KeyCode::Home => {
                if let Some(edit) = self.editing.as_mut() {
                    edit.selected_choice = 0;
                }
                self.preview_edited_choice()
            }
            KeyCode::End => {
                if let Some(edit) = self.editing.as_mut()
                    && let Some(choices) = edit.choices.as_ref()
                {
                    edit.selected_choice = choices.len().saturating_sub(1);
                }
                self.preview_edited_choice()
            }
            KeyCode::Char(digit @ '1'..='9') => {
                if let Some(edit) = self.editing.as_mut()
                    && let Some(choices) = edit.choices.as_ref()
                {
                    let index = digit as usize - '1' as usize;
                    if index < choices.len() {
                        edit.selected_choice = index;
                    }
                }
                self.preview_edited_choice()
            }
            KeyCode::Char(' ') => {
                self.move_choice(1);
                self.preview_edited_choice()
            }
            _ => ViewAction::None,
        }
    }
}
