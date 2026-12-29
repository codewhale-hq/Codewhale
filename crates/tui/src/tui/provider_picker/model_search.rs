use super::*;

#[derive(Default)]
pub(super) struct ModelSearch {
    pub(super) query: String,
    original: Option<usize>,
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl ProviderPickerView {
    pub(super) fn reset_model_search(&mut self) {
        self.model_search = ModelSearch::default();
        self.forget_model_hits();
    }

    fn forget_model_hits(&mut self) {
        self.hovered_model_idx = None;
        self.last_model_mouse_selected = None;
        self.model_row_hitboxes.borrow_mut().clear();
    }

    pub(super) fn matching_model_indices(&self) -> Vec<usize> {
        let query = self.model_search.query.trim().to_lowercase();
        if query.is_empty() {
            return (0..self.model_options.len()).collect();
        }
        let terms: Vec<_> = query
            .split_whitespace()
            .map(|term| (term, normalized(term)))
            .collect();
        let mut matched = Vec::new();
        for (index, model) in self.model_options.iter().enumerate() {
            let name = model.to_lowercase();
            let compact = normalized(&name);
            if terms.iter().all(|(term, short)| {
                name.contains(*term) || (!short.is_empty() && compact.contains(short.as_str()))
            }) {
                let rank = if name == query {
                    0
                } else if name.starts_with(&query) {
                    1
                } else {
                    2
                };
                matched.push((rank, index));
            }
        }
        matched.sort_unstable();
        matched.into_iter().map(|(_, idx)| idx).collect()
    }

    fn select_model_at(&mut self, index: usize) {
        self.model_selected_idx = index;
        self.selected_model = self.model_options.get(index).cloned();
        self.last_model_mouse_selected = None;
    }

    fn refresh_model_search(&mut self) {
        self.forget_model_hits();
        if self.model_search.query.is_empty() {
            if let Some(index) = self.model_search.original.take() {
                self.select_model_at(index);
            }
        } else {
            self.model_search
                .original
                .get_or_insert(self.model_selected_idx);
            if let Some(&idx) = self.matching_model_indices().first() {
                self.select_model_at(idx);
            } else {
                self.selected_model = None;
            }
        }
    }

    pub(super) fn paste_model_query(&mut self, text: &str) {
        if self.model_options.is_empty() {
            return;
        }
        self.model_search.query.extend(
            text.trim()
                .chars()
                .map(|ch| if ch.is_control() { ' ' } else { ch }),
        );
        self.refresh_model_search();
    }

    pub(super) fn move_model_selection(&mut self, delta: isize) {
        let visible = self.matching_model_indices();
        if visible.is_empty() {
            return;
        }
        let current = visible
            .iter()
            .position(|&idx| idx == self.model_selected_idx)
            .unwrap_or(0);
        let next = (current as isize + delta).rem_euclid(visible.len() as isize) as usize;
        self.select_model_at(visible[next]);
    }

    pub(super) fn model_pick_key(&mut self, key: KeyEvent) -> ViewAction {
        match key.code {
            KeyCode::Esc if !self.model_search.query.is_empty() => {
                self.model_search.query.clear();
                self.refresh_model_search();
            }
            KeyCode::Esc => {
                self.stage = Stage::KeyEntry;
                if let Some(pending) = self.pending_api_key.clone() {
                    self.api_key_input = pending;
                }
                self.key_entry_error = None;
            }
            KeyCode::Enter => return self.advance_from_model_pick(),
            KeyCode::Up => self.move_model_selection(-1),
            KeyCode::Down => self.move_model_selection(1),
            KeyCode::Home | KeyCode::End | KeyCode::PageDown | KeyCode::PageUp => {
                let visible = self.matching_model_indices();
                if let Some(current) = visible
                    .iter()
                    .position(|&idx| idx == self.model_selected_idx)
                {
                    let last = visible.len() - 1;
                    let next = match key.code {
                        KeyCode::Home => 0,
                        KeyCode::End => last,
                        KeyCode::PageUp => current.saturating_sub(PROVIDER_PAGE),
                        _ => (current + PROVIDER_PAGE).min(last),
                    };
                    self.select_model_at(visible[next]);
                }
            }
            KeyCode::Backspace => {
                self.model_search.query.pop();
                self.refresh_model_search();
            }
            KeyCode::Char(ch)
                if !ch.is_control()
                    && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
                    && !self.model_options.is_empty() =>
            {
                self.model_search.query.push(ch);
                self.refresh_model_search();
            }
            _ => {}
        }
        ViewAction::None
    }
}
