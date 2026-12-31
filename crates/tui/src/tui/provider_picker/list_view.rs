use std::cell::Cell;
use std::rc::Rc;

use codewhale_error_taxonomy::ErrorCategory;
use codewhale_runtime::credentials::CredentialSource;

use super::*;
use crate::tui::shell_key_routing::tool_details_chord;
use crate::tui::views::setup_window::{
    KeyMenuRow, KeyMenuStep, SetupOption, SetupSearch, SetupTable, SetupText, SetupWindow, Table,
    TableRow, Tone, key_menu_step, key_menu_window, sentence_case,
};

const LEAST_SEARCH_LINES: u16 = 12;
const VIEWS: [ProviderListView; 3] = [
    ProviderListView::Configured,
    ProviderListView::Catalog,
    ProviderListView::Local,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum KeyPlace {
    ThisComputer,
    ThisSession,
    From(String),
    SignedIn(Option<String>),
    Unknown,
}

impl KeyPlace {
    pub(super) fn of(source: &CredentialSource) -> Self {
        match source {
            CredentialSource::ProviderConfigApiKey { .. }
            | CredentialSource::SecretStore { .. }
            | CredentialSource::UserGlobalConfig => Self::ThisComputer,
            CredentialSource::CliOverride | CredentialSource::SessionKey => Self::ThisSession,
            CredentialSource::ProviderConfigEnv { var } | CredentialSource::AmbientEnv { var } => {
                Self::From(var.clone())
            }
            CredentialSource::AccountSession | CredentialSource::ClaudeOrgLink => {
                Self::From(source.label().into_owned())
            }
            CredentialSource::OAuth { account, .. } => Self::SignedIn(account.clone()),
            CredentialSource::ExternalGrant { .. }
            | CredentialSource::AuthModeNone
            | CredentialSource::KeylessRoute { .. }
            | CredentialSource::Missing { .. } => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LastRow {
    ConnectAnother,
    ShowEvery(usize),
}

#[derive(Default)]
pub(super) struct ListScreen {
    tabs: RefCell<Vec<(Rect, ProviderListView)>>,
    pub(super) actions: RefCell<Vec<(Rect, KeyEvent)>>,
    keys: RefCell<Vec<(Rect, usize)>>,
    pub(super) keys_selected: Option<usize>,
    pub(super) shelf: RefCell<Option<shelf::DrawnShelf>>,
    hovered_key: Option<usize>,
    resting_lines: Cell<u16>,
}

impl ListScreen {
    pub(super) fn forget_hits(&self) {
        self.tabs.borrow_mut().clear();
        self.actions.borrow_mut().clear();
        self.keys.borrow_mut().clear();
    }

    #[cfg(test)]
    pub(super) fn hit_for_view(&self, view: ProviderListView) -> Option<Rect> {
        self.tabs
            .borrow()
            .iter()
            .find_map(|(rect, shown)| (*shown == view).then_some(*rect))
    }

    #[cfg(test)]
    pub(super) fn hit_for_key(&self, index: usize) -> Option<Rect> {
        self.keys
            .borrow()
            .iter()
            .find_map(|(rect, shown)| (*shown == index).then_some(*rect))
    }
}

fn plain_key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub(super) fn at<T: Copy>(hits: &RefCell<Vec<(Rect, T)>>, position: Position) -> Option<T> {
    hits.borrow()
        .iter()
        .find_map(|(rect, target)| rect.contains(position).then_some(*target))
}

impl ProviderPickerView {
    pub(super) fn everyday_list(&self) -> bool {
        self.stage == Stage::List && !self.onboarding_mode
    }

    fn searching(&self) -> bool {
        self.search_mode || !self.query.trim().is_empty()
    }

    pub(super) fn last_row(&self) -> Option<LastRow> {
        let hidden = self.hidden_catalog_provider_count();
        if hidden > 0 {
            Some(LastRow::ShowEvery(hidden))
        } else if self.everyday_list()
            && !self.searching()
            && self.view != ProviderListView::Catalog
        {
            Some(LastRow::ConnectAnother)
        } else {
            None
        }
    }

    pub(super) fn on_last_row(&self) -> bool {
        self.last_row().is_some()
            && (self.toggle_row_selected
                || self.everyday_list() && !self.row_visible(self.selected_idx))
    }

    pub(super) fn open_last_row(&mut self) {
        match self.last_row() {
            Some(LastRow::ConnectAnother) => self.show_provider_view(ProviderListView::Catalog),
            Some(LastRow::ShowEvery(_)) | None => self.toggle_show_all_providers(),
        }
    }

    fn show_provider_view(&mut self, view: ProviderListView) {
        match view {
            ProviderListView::Local => self.show_local_routes(),
            _ if view == self.view => {}
            ProviderListView::Catalog => self.toggle_view(),
            ProviderListView::Configured => {
                self.view = ProviderListView::Catalog;
                self.toggle_view();
            }
        }
    }

    fn list_enter_words(&self) -> Option<MessageId> {
        if self.on_last_row() {
            return Some(MessageId::ProviderActionShow);
        }
        if !self.row_visible(self.selected_idx) {
            return None;
        }
        let row = &self.rows[self.selected_idx];
        let usable = self.selected_has_key() && !self.selected_credential_rejected();
        if self.selected_plugin_provider().is_some() {
            return Some(if usable {
                MessageId::PickerActionModels
            } else {
                MessageId::ProviderRowSignIn
            });
        }
        if row.provider == ProviderKind::Custom && !row.is_configured {
            return Some(MessageId::ModelPickerActionSetUp);
        }
        if row.provider == ProviderKind::OpenaiCodex {
            return Some(if self.chatgpt_signed_in() {
                MessageId::ProviderExternalActionChoose
            } else {
                MessageId::ProviderRowSignIn
            });
        }
        if self.selected_identity().is_none() || !self.selected_route_allows_setup() {
            return None;
        }
        Some(if usable {
            MessageId::PickerActionModels
        } else if self.selected_credential_rejected() {
            MessageId::ProviderActionChangeKey
        } else if self.offers_subscription_choice() {
            MessageId::ProviderExternalActionChoose
        } else if row.readiness == ResolvedProviderReadiness::MissingLogin {
            MessageId::ProviderRowSignIn
        } else {
            MessageId::ProviderRowAddKey
        })
    }

    fn list_actions(&self) -> Vec<(ActionHint, KeyEvent)> {
        if self.connection_check.is_some() {
            return vec![(self.cancel_check_action(), plain_key(KeyCode::Esc))];
        }
        let mut actions = Vec::new();
        let mut push = |key: &'static str, words, event| {
            actions.push((
                ActionHint::new(
                    crate::tui::shell_key_routing::display_chord(key),
                    self.tr(words),
                ),
                event,
            ));
        };
        if let Some(words) = self.list_enter_words() {
            push("Enter", words, plain_key(KeyCode::Enter));
        }
        let on_provider = !self.on_last_row() && self.row_visible(self.selected_idx);
        if self.can_apply_directly() {
            push(
                "Ctrl+U",
                MessageId::PickerActionUse,
                KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
            );
        } else if on_provider
            && self.selected_identity().is_some()
            && self.list_enter_words() != Some(MessageId::PickerActionModels)
        {
            push(
                "Alt+M",
                MessageId::PickerActionModels,
                KeyEvent::new(KeyCode::Char('m'), KeyModifiers::ALT),
            );
        }
        if on_provider {
            if self.chatgpt_signed_in() {
                push(
                    "Alt+R",
                    MessageId::ProviderActionSwitchAccount,
                    KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT),
                );
            } else if self.selected_provider() != ProviderKind::OpenaiCodex
                && self.rows[self.selected_idx].credential_state == CredentialState::Saved
            {
                push(
                    "Alt+R",
                    MessageId::ProviderActionChangeKey,
                    KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT),
                );
            }
        }
        if on_provider || !self.searching() {
            push(
                "?",
                MessageId::PickerActionMoreKeys,
                plain_key(KeyCode::Char('?')),
            );
        }
        let leave = if self.searching() {
            MessageId::PickerActionClearSearch
        } else {
            MessageId::SetupActionBack
        };
        push("Esc", leave, plain_key(KeyCode::Esc));
        actions
    }

    pub(super) fn list_key_rows(&self) -> Vec<KeyMenuRow> {
        let plain = KeyModifiers::NONE;
        let words = |id| sentence_case(&self.tr(id));
        let on_provider = !self.on_last_row() && self.row_visible(self.selected_idx);
        let named = on_provider && self.selected_identity().is_some();
        let unfiltered = !self.searching();
        let mut rows = Vec::new();
        let mut letter = |shown: bool, code: char, chord, words: String| {
            if shown {
                rows.push(KeyMenuRow::new(
                    KeyModifiers::ALT,
                    KeyCode::Char(code),
                    chord,
                    words,
                ));
            }
        };
        let list_status = codewhale_engine::models_dev_live::status().freshness;
        letter(named, 'm', "Alt+M", words(MessageId::ProviderKeysModels));
        letter(
            on_provider && !self.rows[self.selected_idx].is_custom_placeholder(),
            'r',
            "Alt+R",
            words(if self.chatgpt_signed_in() {
                MessageId::ProviderActionSwitchAccount
            } else if self.selected_provider() == ProviderKind::OpenaiCodex {
                MessageId::ProviderRowSignIn
            } else {
                MessageId::ProviderKeysKey
            }),
        );
        letter(
            on_provider
                && self.selected_provider() != ProviderKind::OpenaiCodex
                && provider_supports_external_consent(self.selected_provider()),
            'e',
            "Alt+E",
            words(MessageId::ProviderExternalActionChoices),
        );
        letter(
            on_provider
                && self.rows[self.selected_idx].credential_state
                    == CredentialState::ExternalConsent,
            'x',
            "Alt+X",
            words(MessageId::ProviderExternalActionRevoke),
        );
        letter(
            true,
            'a',
            "Alt+A",
            words(if self.view == ProviderListView::Catalog {
                MessageId::ProviderKeysConnected
            } else {
                MessageId::ProviderShowEvery
            }),
        );
        letter(
            self.view != ProviderListView::Local,
            'l',
            "Alt+L",
            words(MessageId::ProviderKeysLocal),
        );
        letter(true, 'c', "Alt+C", words(MessageId::ProviderKeysCustom));
        let set_up = |name: &str| {
            self.tr(MessageId::ProviderKeysSetUp)
                .replace("{name}", name)
        };
        letter(true, 'i', "Alt+I", set_up("LM Studio"));
        letter(true, 'd', "Alt+D", set_up("DS4"));
        if unfiltered {
            rows.push(KeyMenuRow::new(
                plain,
                KeyCode::Char('/'),
                "/",
                words(MessageId::SessionsActionSearch),
            ));
        }
        if let Some(id) = crate::tui::model_picker::stale_list_words(list_status)
            && let Some(models) = rows.first_mut().filter(|_| named && unfiltered)
        {
            *models = models.clone().status(self.tr(id));
        }
        if unfiltered && self.view == ProviderListView::Catalog {
            rows.push(KeyMenuRow::new(
                plain,
                KeyCode::Tab,
                "Tab",
                words(MessageId::ProviderKeysLessCommon),
            ));
        }
        if self.can_apply_directly() {
            rows.insert(
                0,
                KeyMenuRow::new(
                    KeyModifiers::CONTROL,
                    KeyCode::Char('u'),
                    "Ctrl+U",
                    words(MessageId::PickerActionUse),
                ),
            );
        }
        if on_provider {
            rows.insert(
                0,
                KeyMenuRow::new(
                    KeyModifiers::ALT,
                    KeyCode::Char('v'),
                    "Alt+V",
                    words(MessageId::ProviderKeysDetails),
                ),
            );
        }
        if named {
            rows.insert(
                1,
                KeyMenuRow::new(
                    KeyModifiers::CONTROL,
                    KeyCode::Char('t'),
                    "Ctrl+T",
                    words(MessageId::ProviderKeysTest),
                ),
            );
        }
        rows
    }

    pub(super) fn model_count_words(&self, row: &ProviderDashboardRow) -> String {
        match (&row.catalog_status, row.available_model_count) {
            _ if row.is_custom_placeholder() => String::new(),
            (ProviderCatalogStatus::Bundled, 1) => {
                self.tr(MessageId::ProviderModelCountOne).into_owned()
            }
            (ProviderCatalogStatus::Bundled, count) if count > 0 => self
                .tr(MessageId::ProviderModelCount)
                .replace("{count}", &count.to_string()),
            _ => String::new(),
        }
    }

    fn list_table_row(&self, row: &ProviderDashboardRow, heading: Option<String>) -> TableRow {
        let hint = sentence_case(&row.list_row_hint(self.locale, ProviderListView::Catalog));
        let in_use = self.tr(MessageId::ModelPickerRowInUse);
        let works = !row.needs_attention()
            && !matches!(
                row.readiness,
                ResolvedProviderReadiness::MissingKey
                    | ResolvedProviderReadiness::MissingLogin
                    | ResolvedProviderReadiness::Legacy
            );
        let (state, note) = match (row.is_active, works) {
            (true, true) => (sentence_case(&in_use), String::new()),
            (true, false) => (hint, sentence_case(&in_use)),
            (false, _) => (hint, String::new()),
        };
        TableRow {
            heading,
            cells: vec![state, self.model_count_words(row)],
            cell_tone: if row.needs_attention() {
                Tone::Error
            } else {
                Tone::Muted
            },
            note,
            keep_note: true,
            ..TableRow::new(row.display_name.as_str())
        }
    }

    fn list_table(&self) -> (Table, Option<usize>, Option<usize>) {
        let sections = !self.searching() && self.view == ProviderListView::Catalog;
        let mut shown_heading = None;
        let mut rows = Vec::new();
        let mut selected = None;
        let mut hovered = None;
        for (idx, row) in self.filtered_rows() {
            let heading = if row.is_configured {
                MessageId::ProviderTabConnected
            } else if suggested_provider_rank(&row.provider_id).is_some() {
                MessageId::ProviderSectionSuggested
            } else {
                MessageId::ProviderSectionMore
            };
            let starts = sections && shown_heading.replace(heading) != Some(heading);
            if idx == self.selected_idx {
                selected = Some(rows.len());
            }
            if self.hovered_list_idx == Some(idx) {
                hovered = Some(rows.len());
            }
            rows.push(self.list_table_row(row, starts.then(|| self.tr(heading).into_owned())));
        }
        if self.on_last_row() {
            selected = Some(rows.len());
        }
        match self.last_row() {
            Some(LastRow::ConnectAnother) => rows.push(TableRow {
                name_tone: Tone::Accent,
                ..TableRow::new(self.tr(MessageId::ProviderConnectAnother))
            }),
            Some(LastRow::ShowEvery(more)) => rows.push(TableRow {
                name_tone: Tone::Accent,
                cells: vec![
                    self.tr(MessageId::ProviderShowEveryCount)
                        .replace("{more}", &more.to_string()),
                ],
                ..TableRow::new(self.tr(MessageId::ProviderShowEvery))
            }),
            None => {}
        }
        (Table::new(rows), selected, hovered)
    }

    fn selected_words(&self) -> SetupText {
        let words = |id| self.tr(id).into_owned();
        if self.on_last_row() {
            return SetupText::new(
                Tone::Muted,
                words(if self.rows.iter().any(|row| row.is_configured) {
                    MessageId::ProviderWordsConnect
                } else {
                    MessageId::ProviderNoConfiguredTitle
                }),
            );
        }
        if !self.row_visible(self.selected_idx) {
            return SetupText::new(Tone::Muted, String::new());
        }
        let row = &self.rows[self.selected_idx];
        if row.is_custom_placeholder() {
            return SetupText::new(Tone::Muted, words(MessageId::ProviderWordsCustom));
        }
        if let Some(status) = row
            .external_credential_status
            .as_ref()
            .filter(|status| status.ambient_path_changed)
        {
            return SetupText::new(
                Tone::Warning,
                words(MessageId::ProviderExternalPinnedPathChanged)
                    .replace("{owner}", status.owner),
            );
        }
        let named = |id| words(id).replace("{provider}", &row.display_name);
        let press = |id, key: &str| words(id).replace("{key}", key);
        let place = match &row.key_place {
            KeyPlace::ThisComputer => words(MessageId::ProviderWordsKeySaved),
            KeyPlace::ThisSession => words(MessageId::ProviderWordsKeySession),
            KeyPlace::From(source) => {
                words(MessageId::ProviderWordsKeyFrom).replace("{source}", source)
            }
            KeyPlace::SignedIn(Some(account)) => {
                words(MessageId::ProviderWordsSignedInAs).replace("{account}", account)
            }
            KeyPlace::SignedIn(None) => words(MessageId::ProviderWordsSignedIn),
            KeyPlace::Unknown => String::new(),
        };
        let unchecked = words(MessageId::ProviderWordsUnchecked);
        let (tone, said) = match &row.readiness {
            ResolvedProviderReadiness::MissingKey => (
                Tone::Muted,
                [
                    named(MessageId::ModelPickerNeedsKey),
                    press(MessageId::ModelPickerFixHere, "Enter"),
                ],
            ),
            ResolvedProviderReadiness::MissingLogin => (
                Tone::Muted,
                [
                    named(MessageId::ModelPickerNeedsSignIn),
                    press(MessageId::ModelPickerFixHere, "Enter"),
                ],
            ),
            ResolvedProviderReadiness::ExternalConsentPendingSelection
                if self.selected_provider() == ProviderKind::OpenaiCodex
                    && !self.selected_has_key() =>
            {
                (
                    Tone::Muted,
                    [
                        named(MessageId::ModelPickerNeedsSignIn),
                        press(MessageId::ModelPickerFixHere, "Enter"),
                    ],
                )
            }
            ResolvedProviderReadiness::ExternalConsentPendingSelection
            | ResolvedProviderReadiness::ImportedTokenUnchecked => (
                Tone::Muted,
                [words(MessageId::ProviderWordsImported), unchecked],
            ),
            ResolvedProviderReadiness::SavedUnchecked => (Tone::Muted, [place, unchecked]),
            ResolvedProviderReadiness::NoAuthUnchecked
            | ResolvedProviderReadiness::LocalUnchecked => (
                Tone::Muted,
                [words(MessageId::ProviderWordsNoKey), unchecked],
            ),
            ResolvedProviderReadiness::Ready => {
                (Tone::Muted, [place, words(MessageId::ProviderWordsWorked)])
            }
            ResolvedProviderReadiness::ConnectionCheckedModelUnchecked => (
                Tone::Muted,
                [place, words(MessageId::ProviderWordsAnswered)],
            ),
            ResolvedProviderReadiness::SavedLastCheckFailed {
                category: ErrorCategory::Authentication,
                ..
            } => (
                Tone::Error,
                [
                    named(MessageId::ProviderWordsRefused),
                    press(
                        MessageId::ProviderWordsChangeKey,
                        &crate::tui::shell_key_routing::display_chord("Alt+R"),
                    ),
                ],
            ),
            ResolvedProviderReadiness::SavedLastCheckFailed { message, .. } => (
                Tone::Error,
                [
                    words(MessageId::ProviderWordsCheckFailed)
                        .replace("{reason}", message.trim().trim_end_matches('.')),
                    press(MessageId::ProviderWordsDetails, &tool_details_chord()),
                ],
            ),
            ResolvedProviderReadiness::InvalidRoute | ResolvedProviderReadiness::Legacy => (
                if row.needs_attention() {
                    Tone::Error
                } else {
                    Tone::Muted
                },
                [
                    format!(
                        "{}.",
                        words(MessageId::ModelPickerExternalAgentBlockedNotice)
                            .replace("{agent}", &row.display_name)
                            .replace(
                                "{reason}",
                                row.messages
                                    .first()
                                    .map_or_else(
                                        || words(MessageId::ProviderRowCheckSettings),
                                        |reason| reason.trim().trim_end_matches('.').to_string(),
                                    )
                                    .as_str(),
                            )
                    ),
                    press(MessageId::ProviderWordsDetails, &tool_details_chord()),
                ],
            ),
        };
        let said = said
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        SetupText::new(tone, said)
    }

    fn list_search(&self) -> SetupSearch {
        let searching = self.searching();
        SetupSearch {
            typed: self.query.clone(),
            resting: if searching {
                self.tr(MessageId::ProviderSearchPrompt)
                    .replace("{count}", &self.rows.len().to_string())
            } else {
                self.tr(MessageId::ModelPickerSearch).into_owned()
            },
            found: if searching {
                self.tr(MessageId::PickerMatches)
                    .replace("{count}", &self.filtered_rows().len().to_string())
            } else {
                String::new()
            },
            listening: searching,
            tabs: if searching {
                Vec::new()
            } else {
                VIEWS
                    .into_iter()
                    .enumerate()
                    .map(|(id, view)| SetupOption {
                        id,
                        name: self
                            .tr(match view {
                                ProviderListView::Configured => MessageId::ProviderTabConnected,
                                ProviderListView::Catalog => MessageId::ProviderTabAll,
                                ProviderListView::Local => MessageId::ProviderTabLocal,
                            })
                            .into_owned(),
                        chosen: view == self.view,
                    })
                    .collect()
            },
        }
    }

    fn everyday_window(
        &self,
        shelf: Option<&shelf::ProviderShelf>,
    ) -> (SetupWindow, Vec<KeyEvent>) {
        if let Some(selected) = self.list_screen.keys_selected {
            let aside = if self.on_last_row() || !self.row_visible(self.selected_idx) {
                ""
            } else {
                self.rows[self.selected_idx].display_name.as_str()
            };
            return key_menu_window(
                self.locale,
                aside,
                &self.list_key_rows(),
                selected,
                self.list_screen.hovered_key,
            );
        }
        let title = match (self.view, shelf.is_some()) {
            (ProviderListView::Catalog, true) => MessageId::OneSeaConnectProvider,
            (ProviderListView::Local, true) => MessageId::ConnectionSetupLocalTitle,
            _ => MessageId::ProviderListTitle,
        };
        let mut window = SetupWindow::browse(self.tr(title));
        let mut search = self.list_search();
        if shelf.is_some() {
            search.found.clear();
        }
        window.search(search);
        window.space();
        let hold = self
            .searching()
            .then(|| self.list_screen.resting_lines.get().max(LEAST_SEARCH_LINES));
        if let Some(cards) = shelf {
            if hold.is_none() {
                self.list_screen.resting_lines.set(cards.height());
            }
            self.add_shelf(&mut window, cards, hold.unwrap_or(0));
        } else {
            let (table, selected, hovered) = self.list_table();
            if hold.is_none() {
                self.list_screen
                    .resting_lines
                    .set(u16::try_from(table.lines(true)).unwrap_or(u16::MAX));
            }
            window.table(SetupTable {
                table: Rc::new(table),
                selected: selected.unwrap_or(0),
                hovered,
                resting: false,
                headers: Vec::new(),
                hold,
                empty: vec![
                    SetupText::new(Tone::Normal, self.tr(MessageId::ProviderNoMatchesTitle)),
                    SetupText::new(Tone::Muted, self.tr(MessageId::ProviderNoMatchesHint)),
                ],
            });
        }
        window.space();
        let words = self
            .connection_check_words()
            .unwrap_or_else(|| self.selected_words());
        window.text(words.between(2, 4));
        let (mut actions, keys) = self
            .list_actions()
            .into_iter()
            .unzip::<_, _, Vec<_>, Vec<_>>();
        if shelf.is_some() && self.connection_check.is_none() {
            actions.push(ActionHint::new(
                "↑↓←→",
                self.tr(MessageId::PickerActionMove),
            ));
        }
        window.actions(actions);
        (window, keys)
    }

    pub(super) fn everyday_region(&self, area: Rect, shelf: Option<&shelf::ProviderShelf>) -> Rect {
        self.everyday_window(shelf).0.region(area)
    }

    pub(super) fn render_list(
        &self,
        area: Rect,
        buf: &mut Buffer,
        shelf: Option<shelf::ProviderShelf>,
    ) {
        self.list_usage.show(area);
        let (window, keys) = self.everyday_window(shelf.as_ref());
        let hits = window.render(area, buf);
        *self.list_screen.actions.borrow_mut() = hits
            .actions
            .into_iter()
            .filter_map(|(rect, index)| keys.get(index).map(|key| (rect, *key)))
            .collect();
        if self.list_screen.keys_selected.is_some() {
            *self.list_screen.keys.borrow_mut() = hits.rows;
            return;
        }
        *self.list_screen.tabs.borrow_mut() = hits
            .tabs
            .into_iter()
            .filter_map(|(rect, index)| VIEWS.get(index).map(|view| (rect, *view)))
            .collect();
        if let (Some(cards), Some(slot)) = (shelf, hits.shelf) {
            self.paint_shelf(
                cards,
                slot,
                hits.options.first().map(|(rect, _)| *rect),
                buf,
            );
            return;
        }
        let shown = self.filtered_rows();
        let mut rows = self.list_row_hitboxes.borrow_mut();
        for (rect, index) in hits.rows {
            match shown.get(index) {
                Some((idx, _)) => rows.push((rect, *idx)),
                None => *self.toggle_row_hitbox.borrow_mut() = Some(rect),
            }
        }
    }

    pub(super) fn close_key_list(&mut self) {
        self.list_screen.forget_hits();
        self.list_screen.keys_selected = None;
    }

    pub(super) fn list_overlay_key(&mut self, key: KeyEvent) -> Option<ViewAction> {
        self.list_screen.forget_hits();
        self.list_screen.hovered_key = None;
        if !self.everyday_list() {
            return None;
        }
        if let Some(selected) = self.list_screen.keys_selected {
            let step = key_menu_step(&self.list_key_rows(), selected, &key);
            self.list_screen.keys_selected = match step {
                KeyMenuStep::Stay(row) => Some(row),
                KeyMenuStep::Close | KeyMenuStep::Press(_) => None,
            };
            return Some(match step {
                KeyMenuStep::Press(key) => self.picker_key(key),
                KeyMenuStep::Stay(_) | KeyMenuStep::Close => ViewAction::None,
            });
        }
        if matches!(key.code, KeyCode::Char('?' | '？'))
            && (!self.searching() || self.row_visible(self.selected_idx))
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            self.list_screen.keys_selected = Some(0);
            return Some(ViewAction::None);
        }
        None
    }

    pub(super) fn list_overlay_mouse(&mut self, mouse: MouseEvent) -> Option<ViewAction> {
        if !self.everyday_list() {
            return None;
        }
        let position = Position::new(mouse.column, mouse.row);
        let key_row = at(&self.list_screen.keys, position);
        match mouse.kind {
            MouseEventKind::Moved => self.list_screen.hovered_key = key_row,
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(row) = key_row
                    && let Some(key) = self.list_key_rows().get(row).map(|row| row.key)
                {
                    return self.list_overlay_key(key);
                }
                if let Some(key) = at(&self.list_screen.actions, position) {
                    return Some(self.picker_key(key));
                }
                if let Some(view) = at(&self.list_screen.tabs, position) {
                    self.last_list_mouse_selected = None;
                    self.show_provider_view(view);
                    return Some(ViewAction::None);
                }
            }
            MouseEventKind::ScrollUp if self.list_screen.keys_selected.is_some() => {
                return self.list_overlay_key(plain_key(KeyCode::Up));
            }
            MouseEventKind::ScrollDown if self.list_screen.keys_selected.is_some() => {
                return self.list_overlay_key(plain_key(KeyCode::Down));
            }
            _ => {}
        }
        self.list_screen
            .keys_selected
            .is_some()
            .then_some(ViewAction::None)
    }
}
