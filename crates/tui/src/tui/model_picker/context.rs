use codewhale_localization::{MessageId, tr};
use codewhale_util::utils::format_context_window;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{ModelPickerPurpose, ModelPickerView, Pane};
use crate::tui::views::setup_window::{SetupRow, SetupText, SetupWindow, Tone, sentence_case};
use crate::tui::views::{ActionHint, ViewAction};
use codewhale_tui_kit::list_nav;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ContextChoice {
    Auto,
    Tokens(u32),
    Custom,
}

pub(super) const CONTEXT_CHOICES: &[ContextChoice] = &[
    ContextChoice::Auto,
    ContextChoice::Tokens(128_000),
    ContextChoice::Tokens(200_000),
    ContextChoice::Tokens(256_000),
    ContextChoice::Tokens(500_000),
    ContextChoice::Tokens(1_000_000),
    ContextChoice::Tokens(2_000_000),
    ContextChoice::Custom,
];

impl ModelPickerView {
    pub(super) fn select_context_for_current_model(&mut self) {
        let model = self.resolved_model();
        let per_model = self.resolved_admitted_identity().and_then(|identity| {
            self.route_config
                .model_context_windows_for(&identity)
                .and_then(|windows| windows.get(model.trim()).copied())
        });
        self.initial_context_override = per_model;
        self.custom_context_error = None;
        match per_model {
            None => {
                self.selected_context_idx = 0;
                self.custom_context_input.clear();
            }
            Some(tokens) => {
                if let Some(pos) = CONTEXT_CHOICES
                    .iter()
                    .position(|choice| *choice == ContextChoice::Tokens(tokens))
                {
                    self.selected_context_idx = pos;
                    self.custom_context_input.clear();
                } else {
                    self.selected_context_idx = CONTEXT_CHOICES.len() - 1;
                    self.custom_context_input = tokens.to_string();
                }
            }
        }
    }

    pub(super) fn can_edit_context(&self) -> bool {
        if self.purpose != ModelPickerPurpose::Session
            || self.model_row_count() == 0
            || !self.selected_model_is_selectable()
        {
            return false;
        }
        if self
            .visible_model_rows()
            .get(self.selected_model_idx)
            .is_some_and(|row| row.external_agent.is_some())
        {
            return false;
        }
        let model = self.resolved_model();
        !model.trim().is_empty() && !model.trim().eq_ignore_ascii_case("auto")
    }

    pub(super) fn editing_custom_context(&self) -> bool {
        self.focus == Pane::Context
            && CONTEXT_CHOICES.get(self.selected_context_idx) == Some(&ContextChoice::Custom)
    }

    pub(super) fn selected_context_override(&self) -> Result<Option<u32>, String> {
        match CONTEXT_CHOICES
            .get(self.selected_context_idx)
            .copied()
            .unwrap_or(ContextChoice::Auto)
        {
            ContextChoice::Auto => Ok(None),
            ContextChoice::Tokens(tokens) => Ok(Some(tokens)),
            ContextChoice::Custom
                if self.initial_context_override.is_some_and(|tokens| {
                    self.custom_context_input.trim() == tokens.to_string()
                }) =>
            {
                Ok(self.initial_context_override)
            }
            ContextChoice::Custom => {
                codewhale_command_contract::outcome::parse_context_window_limit(
                    &self.custom_context_input,
                )
                .map(Some)
            }
        }
    }

    pub(super) fn resolved_context_override_change(&mut self) -> Result<Option<Option<u32>>, ()> {
        if !self.can_edit_context() {
            return Ok(None);
        }
        let choice = CONTEXT_CHOICES
            .get(self.selected_context_idx)
            .copied()
            .unwrap_or(ContextChoice::Auto);
        if choice == ContextChoice::Custom && self.custom_context_input.trim().is_empty() {
            self.custom_context_error =
                Some(tr(self.locale, MessageId::ModelPickerContextNeedsSize).into_owned());
            return Err(());
        }
        match self.selected_context_override() {
            Ok(next) => {
                self.custom_context_error = None;
                Ok((next != self.initial_context_override).then_some(next))
            }
            Err(err) => {
                self.custom_context_error = Some(err);
                Err(())
            }
        }
    }

    pub(super) fn choose_context(&mut self, index: usize) {
        self.selected_context_idx = index.min(CONTEXT_CHOICES.len() - 1);
        self.custom_context_error = None;
    }

    pub(super) fn open_context(&mut self) {
        if self.can_edit_context() {
            self.focus = Pane::Context;
        }
    }

    pub(super) fn leave_context(&mut self) {
        self.focus = Pane::Model;
        self.select_context_for_current_model();
    }

    pub(super) fn context_key(&mut self, key: KeyEvent) -> ViewAction {
        if let Some(next) = list_nav::motion_while_typing(&key).and_then(|motion| {
            list_nav::apply(
                self.selected_context_idx,
                CONTEXT_CHOICES.len(),
                CONTEXT_CHOICES.len(),
                motion,
            )
        }) {
            self.choose_context(next);
            return ViewAction::None;
        }
        match key.code {
            KeyCode::Esc => self.leave_context(),
            KeyCode::Enter if !self.selected_model_is_selectable() => {
                self.leave_context();
                return self.explain_unselectable_selection();
            }
            KeyCode::Enter => return self.apply_selection(),
            KeyCode::Char('d' | 'D')
                if key.modifiers == KeyModifiers::SHIFT || key.modifiers == KeyModifiers::ALT =>
            {
                return self.set_highlighted_startup();
            }
            KeyCode::Char(ch)
                if self.editing_custom_context()
                    && !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && (ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | ',')) =>
            {
                self.custom_context_input.push(ch);
                self.custom_context_error = None;
            }
            KeyCode::Backspace if self.editing_custom_context() => {
                self.custom_context_input.pop();
                self.custom_context_error = None;
            }
            _ => {}
        }
        ViewAction::None
    }

    pub(super) fn context_choice_words(&self) -> String {
        match self.selected_context_override() {
            Ok(Some(tokens)) => format_context_window(u64::from(tokens)),
            Ok(None) | Err(_) => tr(self.locale, MessageId::ModelPickerContextAuto).into_owned(),
        }
    }

    pub(super) fn context_window(&self) -> (SetupWindow, Vec<KeyEvent>) {
        let words = |id| tr(self.locale, id);
        let mut window = SetupWindow::browse(words(MessageId::StatusLabelContextWindow))
            .aside(self.resolved_name());
        window.list(
            CONTEXT_CHOICES
                .iter()
                .enumerate()
                .map(|(index, choice)| {
                    let (name, about) = match choice {
                        ContextChoice::Auto => (
                            sentence_case(&words(MessageId::ModelPickerContextAuto)),
                            words(MessageId::ModelPickerContextAutoWords).into_owned(),
                        ),
                        ContextChoice::Tokens(tokens) => (
                            format_context_window(u64::from(*tokens)),
                            words(MessageId::ModelPickerContextTokens)
                                .replace("{count}", &tokens.to_string()),
                        ),
                        ContextChoice::Custom => (
                            if index == self.selected_context_idx {
                                format!(
                                    "{} {}▏",
                                    sentence_case(&words(MessageId::PickerActionCustom)),
                                    self.custom_context_input
                                )
                            } else {
                                format!(
                                    "{} {}",
                                    sentence_case(&words(MessageId::PickerActionCustom)),
                                    self.custom_context_input
                                )
                                .trim_end()
                                .to_string()
                            },
                            words(MessageId::ModelPickerContextCustomWords).into_owned(),
                        ),
                    };
                    SetupRow::choice(index, name, index == self.selected_context_idx)
                        .status(Tone::Muted, about)
                        .hovered(self.hovered_row == Some((Pane::Context, index)))
                })
                .collect(),
        );
        window.gap();
        window.text(match &self.custom_context_error {
            Some(error) => SetupText::problem(error.as_str()),
            None => SetupText::new(Tone::Muted, words(MessageId::ModelPickerContextWarning)),
        });
        window.actions(vec![
            ActionHint::new("Enter", words(MessageId::ModelPickerContextApply)),
            ActionHint::new("↑↓", words(MessageId::PickerActionMove)),
            ActionHint::new("Esc", words(MessageId::SetupActionBack)),
        ]);
        let keys = [KeyCode::Enter, KeyCode::Down, KeyCode::Esc];
        (
            window,
            keys.into_iter()
                .map(|code| KeyEvent::new(code, KeyModifiers::NONE))
                .collect(),
        )
    }
}
