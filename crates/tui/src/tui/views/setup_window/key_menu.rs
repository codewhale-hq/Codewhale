use std::borrow::Cow;

use codewhale_localization::{Locale, MessageId, tr};
use codewhale_tui_kit::list_nav;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_width::UnicodeWidthStr;

use super::{SetupRow, SetupWindow, Tone, sentence_case};
use crate::tui::shell_key_routing::display_chord;
use crate::tui::views::ActionHint;

#[derive(Debug, Clone)]
pub(crate) struct KeyMenuRow {
    pub(crate) key: KeyEvent,
    chord: Cow<'static, str>,
    pub(crate) words: String,
    status: String,
}

impl KeyMenuRow {
    pub(crate) fn new(
        modifiers: KeyModifiers,
        code: KeyCode,
        chord: &'static str,
        words: impl Into<String>,
    ) -> Self {
        Self {
            key: KeyEvent::new(code, modifiers),
            chord: display_chord(chord),
            words: words.into(),
            status: String::new(),
        }
    }

    pub(crate) fn status(mut self, status: impl Into<String>) -> Self {
        self.status = status.into();
        self
    }

    fn answers(&self, key: &KeyEvent) -> bool {
        match (self.key.code, key.code) {
            (KeyCode::Char(wanted), KeyCode::Char(typed)) => {
                let shifted = KeyModifiers::SHIFT;
                wanted.eq_ignore_ascii_case(&typed)
                    && (self.key.modifiers == key.modifiers
                        || self.key.modifiers.is_empty() && key.modifiers == shifted
                        || self.key.modifiers == KeyModifiers::ALT
                            && key.modifiers == KeyModifiers::ALT | shifted)
            }
            (wanted, typed) => wanted == typed && self.key.modifiers == key.modifiers,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyMenuStep {
    Stay(usize),
    Close,
    Press(KeyEvent),
}

pub(crate) fn key_menu_step(rows: &[KeyMenuRow], selected: usize, key: &KeyEvent) -> KeyMenuStep {
    match key.code {
        KeyCode::Esc | KeyCode::Char('?' | '？') => return KeyMenuStep::Close,
        KeyCode::Enter => {
            return rows
                .get(selected)
                .map_or(KeyMenuStep::Close, |row| KeyMenuStep::Press(row.key));
        }
        _ => {}
    }
    if let Some(row) = rows.iter().find(|row| row.answers(key)) {
        return KeyMenuStep::Press(row.key);
    }
    KeyMenuStep::Stay(
        list_nav::motion_while_typing(key)
            .and_then(|motion| list_nav::apply(selected, rows.len(), rows.len(), motion))
            .unwrap_or(selected),
    )
}

pub(crate) fn key_menu_window(
    locale: Locale,
    aside: impl Into<String>,
    rows: &[KeyMenuRow],
    selected: usize,
    hovered: Option<usize>,
) -> (SetupWindow, Vec<KeyEvent>) {
    let mut window = SetupWindow::browse(tr(locale, MessageId::PickerKeysTitle)).aside(aside);
    let chord = rows.iter().map(|row| row.chord.width()).max().unwrap_or(0);
    window.list(
        rows.iter()
            .enumerate()
            .map(|(index, row)| {
                let pad = " ".repeat(chord - row.chord.width());
                SetupRow::choice(index, row.words.as_str(), index == selected)
                    .lead(format!("{}{pad}", row.chord))
                    .status(Tone::Muted, sentence_case(&row.status))
                    .hovered(hovered == Some(index))
            })
            .collect(),
    );
    window.actions(vec![
        ActionHint::new("Enter", tr(locale, MessageId::ProviderExternalActionChoose)),
        ActionHint::new("↑↓", tr(locale, MessageId::PickerActionMove)),
        ActionHint::new("Esc", tr(locale, MessageId::SetupActionBack)),
    ]);
    let keys = [KeyCode::Enter, KeyCode::Down, KeyCode::Esc];
    (
        window,
        keys.into_iter()
            .map(|code| KeyEvent::new(code, KeyModifiers::NONE))
            .collect(),
    )
}
