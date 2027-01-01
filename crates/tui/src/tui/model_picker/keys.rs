use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use codewhale_engine::models_dev_live::{self, ModelsDevFreshness};
use codewhale_localization::{MessageId, tr};

use super::{ModelListView, ModelPickerPurpose, ModelPickerView, provider_filter_label};
use crate::tui::views::ViewAction;
use crate::tui::views::setup_window::{KeyMenuRow, KeyMenuStep, key_menu_step};

pub(crate) fn stale_list_words(freshness: ModelsDevFreshness) -> Option<MessageId> {
    match freshness {
        ModelsDevFreshness::Stale => Some(MessageId::ModelPickerListStale),
        ModelsDevFreshness::Failed => Some(MessageId::ModelPickerListRefreshFailed),
        ModelsDevFreshness::Bundled | ModelsDevFreshness::Live => None,
    }
}

impl ModelPickerView {
    pub(super) fn key_rows(&self) -> Vec<KeyMenuRow> {
        let words = |id| tr(self.locale, id).into_owned();
        let searching = self.searching();
        let session = self.purpose == ModelPickerPurpose::Session;
        let mut rows = Vec::new();
        let mut push = |modifiers, code, chord, words: String, status: String| {
            rows.push(KeyMenuRow::new(modifiers, code, chord, words).status(status));
        };
        let (shift, ctrl, alt) = (
            KeyModifiers::SHIFT,
            KeyModifiers::CONTROL,
            KeyModifiers::ALT,
        );
        let route = self.highlighted_route();
        let is_agent = self
            .visible_model_rows()
            .get(self.selected_model_idx)
            .is_some_and(|row| row.external_agent.is_some());
        if let Some((provider, provider_id, model)) = &route {
            let key = provider_id.as_deref().unwrap_or(provider.as_str());
            let pinned = self
                .personal_pins
                .iter()
                .any(|pin| pin.provider == key && pin.model == *model);
            let what = words(if pinned {
                MessageId::ModelPickerKeysUnpin
            } else {
                MessageId::ModelPickerKeysPin
            });
            if searching {
                push(ctrl, KeyCode::Char('p'), "Ctrl+P", what, String::new());
            } else {
                push(shift, KeyCode::Char('P'), "Shift+P", what, String::new());
                if pinned && self.personal_pins.len() > 1 {
                    let up = words(MessageId::ModelPickerKeysPinUp);
                    let down = words(MessageId::ModelPickerKeysPinDown);
                    push(alt, KeyCode::Up, "Alt+↑", up, String::new());
                    push(alt, KeyCode::Down, "Alt+↓", down, String::new());
                }
            }
        }
        if session && self.model_row_count() > 0 && !is_agent {
            let what = words(MessageId::ModelPickerKeysStartup);
            if searching {
                push(alt, KeyCode::Char('d'), "Alt+D", what, String::new());
            } else {
                push(shift, KeyCode::Char('D'), "Shift+D", what, String::new());
            }
        }
        if session && route.is_some() {
            let what = words(MessageId::ModelPickerKeysFleet);
            if searching {
                push(ctrl, KeyCode::Char('f'), "Ctrl+F", what, String::new());
            } else {
                push(shift, KeyCode::Char('F'), "Shift+F", what, String::new());
            }
        }
        if self.can_edit_context() {
            let what = words(MessageId::ModelPickerKeysContext);
            let now = self.context_choice_words();
            if searching {
                push(alt, KeyCode::Char('w'), "Alt+W", what, now);
            } else {
                push(shift, KeyCode::Char('W'), "Shift+W", what, now);
            }
        }
        if !searching {
            let what = words(MessageId::ModelPickerKeysProvider);
            let now = self
                .provider_filter
                .as_deref()
                .map(provider_filter_label)
                .unwrap_or_default();
            push(shift, KeyCode::Char('T'), "Shift+T", what, now);
        }
        if self.focus == super::Pane::Model {
            for (code, chord, link) in [
                (KeyCode::Left, "←", super::RowLink::Provider),
                (KeyCode::Right, "→", super::RowLink::Maker),
            ] {
                if let Some(label) = self.row_link_label(link) {
                    push(
                        KeyModifiers::NONE,
                        code,
                        chord,
                        label,
                        format!("Enter · {}", words(MessageId::LaunchHintOpen)),
                    );
                }
            }
        }
        let what = words(MessageId::ModelPickerKeysSort);
        push(ctrl, KeyCode::Char('s'), "Ctrl+S", what, String::new());
        if !searching {
            let what = words(MessageId::ModelPickerKeysView)
                .replace("{name}", &self.view_words(self.next_view()));
            push(shift, KeyCode::Char('A'), "Shift+A", what, String::new());
        }
        let what = words(MessageId::ModelPickerKeysRefresh);
        let status = if self.checking_list {
            Some(MessageId::ModelListChecking)
        } else {
            stale_list_words(models_dev_live::status().freshness)
        }
        .map(words)
        .unwrap_or_default();
        push(ctrl, KeyCode::Char('r'), "Ctrl+R", what, status);
        rows
    }

    pub(super) fn view_words(&self, view: ModelListView) -> String {
        tr(
            self.locale,
            match view {
                ModelListView::Configured => MessageId::ModelPickerYourModels,
                ModelListView::Catalog => MessageId::ModelPickerAllModels,
                ModelListView::New => MessageId::ModelPickerViewNew,
                ModelListView::Coding => MessageId::ModelPickerViewCoding,
                ModelListView::Cheap => MessageId::ModelPickerViewCheap,
                ModelListView::LongContext => MessageId::ModelPickerViewLongContext,
            },
        )
        .into_owned()
    }

    pub(super) fn open_keys(&mut self) {
        self.keys_selected = Some(0);
        self.hovered_key = None;
    }

    pub(super) fn run_key_row(&mut self, index: usize) -> ViewAction {
        let key = self.key_rows().get(index).map(|row| row.key);
        self.keys_selected = None;
        key.map_or(ViewAction::None, |key| {
            <Self as crate::tui::views::ModalView>::handle_key(self, key)
        })
    }

    pub(super) fn keys_view_key(&mut self, selected: usize, key: KeyEvent) -> ViewAction {
        match key_menu_step(&self.key_rows(), selected, &key) {
            KeyMenuStep::Stay(row) => self.keys_selected = Some(row),
            KeyMenuStep::Close => self.keys_selected = None,
            KeyMenuStep::Press(key) => {
                self.keys_selected = None;
                return <Self as crate::tui::views::ModalView>::handle_key(self, key);
            }
        }
        ViewAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_old_or_failed_model_list_is_called_out() {
        assert_eq!(
            stale_list_words(ModelsDevFreshness::Stale),
            Some(MessageId::ModelPickerListStale)
        );
        assert_eq!(
            stale_list_words(ModelsDevFreshness::Failed),
            Some(MessageId::ModelPickerListRefreshFailed)
        );
        assert_eq!(stale_list_words(ModelsDevFreshness::Live), None);
        assert_eq!(stale_list_words(ModelsDevFreshness::Bundled), None);
    }
}
