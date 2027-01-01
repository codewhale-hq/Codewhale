mod doors;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
};

use codewhale_localization::{MessageId, tr};

use super::{
    ModelListView, ModelPickerPurpose, ModelPickerView, ModelSortColumn, Pane, RowNeed,
    provider_filter_label,
};
use crate::tui::app::StatusToastLevel;
use crate::tui::views::setup_window::{
    SetupChoices, SetupHits, SetupOption, SetupSearch, SetupTable, SetupText, SetupWindow, Tone,
    key_menu_window,
};
use crate::tui::views::{ActionHint, ViewAction};

const LEAST_SEARCH_LINES: u16 = 12;
const HEADERS: [(ModelSortColumn, MessageId); 4] = [
    (ModelSortColumn::Model, MessageId::ModelPickerColumnModel),
    (
        ModelSortColumn::Provider,
        MessageId::ModelPickerColumnProvider,
    ),
    (ModelSortColumn::Maker, MessageId::OneSeaMadeBy),
    (ModelSortColumn::Context, MessageId::CtxInspContext),
];

#[derive(Default)]
pub(super) struct PickerHits {
    doors: doors::Doors,
    pub(super) panes: Vec<(Rect, Pane)>,
    pub(super) headers: Vec<(Rect, ModelSortColumn)>,
    pub(super) tabs: Vec<(Rect, ModelListView)>,
    pub(super) actions: Vec<(Rect, KeyEvent)>,
    pub(super) keys: Vec<(Rect, usize)>,
}

impl PickerHits {
    pub(super) fn forget_actions(&mut self) {
        self.actions.clear();
        self.keys.clear();
    }
}

fn at<T: Copy>(hits: &[(Rect, T)], position: Position) -> Option<T> {
    hits.iter()
        .find_map(|(rect, target)| rect.contains(position).then_some(*target))
}

fn plain_key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

impl ModelPickerView {
    pub(super) fn has_thinking_levels(&self) -> bool {
        self.can_edit_effort()
            && self.selected_model_is_selectable()
            && self.current_efforts().len() > 1
    }

    pub(super) fn resolved_name(&self) -> String {
        if self.model_row_count() == 0 {
            String::new()
        } else {
            self.resolved_model()
        }
    }

    fn window_title(&self) -> String {
        if self.agents_only {
            return tr(self.locale, MessageId::ConnectionSetupAgents).into_owned();
        }
        if self.in_page() {
            return self.crumbs().join(" > ");
        }
        match &self.assignment_context {
            Some((name, _)) => {
                tr(self.locale, MessageId::ModelPickerTitleFor).replace("{name}", name)
            }
            None => tr(self.locale, MessageId::ModelPickerTitle).into_owned(),
        }
    }

    fn view_tabs(&self) -> Vec<SetupOption> {
        if self.agents_only {
            return Vec::new();
        }
        let shown = self.effective_view();
        ModelListView::ALL
            .into_iter()
            .enumerate()
            .filter(|(_, view)| {
                matches!(view, ModelListView::Configured | ModelListView::Catalog) || *view == shown
            })
            .map(|(id, view)| SetupOption {
                id,
                name: self.view_words(view),
                chosen: !self.in_page() && view == shown,
            })
            .collect()
    }

    fn search_bar(&self) -> SetupSearch {
        let resting = tr(self.locale, MessageId::ModelPickerSearch).into_owned();
        let searching = self.searching();
        SetupSearch {
            typed: self.query.clone(),
            resting: if searching {
                resting
            } else {
                format!("/  {resting}")
            },
            found: if searching {
                tr(self.locale, MessageId::PickerMatches)
                    .replace("{count}", &self.model_row_count().to_string())
            } else {
                String::new()
            },
            listening: self.focus == Pane::Model,
            tabs: if searching {
                Vec::new()
            } else {
                self.view_tabs()
            },
        }
    }

    fn column_headers(&self) -> Vec<(String, usize)> {
        HEADERS
            .into_iter()
            .enumerate()
            .map(|(id, (column, words))| {
                let mut label = tr(self.locale, words).into_owned();
                if let Some(sort) = self.sort.filter(|sort| sort.column == column) {
                    label.push_str(
                        match (crate::tui::ocean::modal_theme().ascii(), sort.descending) {
                            (false, true) => " ↓",
                            (false, false) => " ↑",
                            (true, true) => " v",
                            (true, false) => " ^",
                        },
                    );
                }
                (label, id)
            })
            .collect()
    }

    fn nothing_found(&self) -> Vec<SetupText> {
        let query = self.query.trim();
        let words = if self.agents_only && self.checking_list && self.model_rows.is_empty() {
            format!("{}…", tr(self.locale, MessageId::AgentActivityChecking))
        } else if self.agents_only {
            tr(self.locale, MessageId::AgentViewNoMatch).into_owned()
        } else if query.is_empty() {
            tr(self.locale, MessageId::RouteNoModels).into_owned()
        } else if self.broaden_search()
            && let Some(label) = self
                .provider_filter
                .as_deref()
                .map(provider_filter_label)
                .or_else(|| {
                    self.maker_filter
                        .map(|id| self.page_maker().map_or(id, |maker| maker.name).to_owned())
                })
        {
            tr(self.locale, MessageId::ModelPickerNoMatchHere)
                .replace("{provider}", &label)
                .replace("{query}", query)
                .replace("{key}", "Esc")
        } else {
            tr(self.locale, MessageId::RouteNoModelMatch)
                .replace("{query}", query)
                .replace("{key}", "Esc")
        };
        vec![SetupText::new(Tone::Muted, words)]
    }

    fn opens_provider_list(&self) -> bool {
        let rows = self.visible_model_rows();
        let custom = self.blocked_custom_row();
        rows.get(self.selected_model_idx)
            .or(custom.as_ref())
            .is_some_and(|row| row.need == Some(RowNeed::OtherSignIn) && self.opens_setup(row))
    }

    fn footer_actions(&self, selectable: bool, levels: bool) -> Vec<(ActionHint, KeyEvent)> {
        let words = |id| tr(self.locale, id);
        let mut actions = Vec::new();
        if self.model_row_count() > 0 {
            let label = if selectable {
                self.apply_action_id()
            } else if self.opens_provider_list() {
                MessageId::ModelPickerActionOpenProvider
            } else if self.purpose == ModelPickerPurpose::Session
                && self
                    .visible_model_rows()
                    .get(self.selected_model_idx)
                    .is_none_or(|row| row.external_agent.is_none())
            {
                MessageId::ModelPickerActionSetUp
            } else {
                MessageId::ModelPickerActionWhy
            };
            actions.push((
                ActionHint::new("Enter", self.door_label().unwrap_or_else(|| words(label))),
                plain_key(KeyCode::Enter),
            ));
        }
        if self.can_compare() {
            actions.push((
                ActionHint::new("Ctrl+G", words(MessageId::AskSeveral)),
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
            ));
        }
        if self.focus == Pane::Effort {
            actions.push((
                ActionHint::new("←→", words(MessageId::ModelPickerActionLevel)),
                plain_key(KeyCode::Right),
            ));
            actions.push((
                ActionHint::new("Tab", words(MessageId::PickerActionModels)),
                plain_key(KeyCode::Tab),
            ));
        } else if levels {
            actions.push((
                ActionHint::new("Tab", words(MessageId::ModelPickerActionThinking)),
                plain_key(KeyCode::Tab),
            ));
        }
        actions.push((
            ActionHint::new("?", words(MessageId::PickerActionMoreKeys)),
            plain_key(KeyCode::Char('?')),
        ));
        let leave = if self.broaden_search() {
            MessageId::RouteActionSearchAnyModel
        } else if self.searching() {
            MessageId::PickerActionClearSearch
        } else if self.in_page() && self.history.is_empty() {
            MessageId::PickerActionBrowseAll
        } else {
            MessageId::SetupActionBack
        };
        actions.push((
            ActionHint::new("Esc", words(leave)),
            plain_key(KeyCode::Esc),
        ));
        actions
    }

    fn list_window(&self, area: Rect) -> (SetupWindow, Vec<KeyEvent>) {
        self.ensure_projection();
        let selectable = self.selected_model_is_selectable();
        let levels = self.has_thinking_levels();
        let mut window = SetupWindow::browse(self.window_title()).with_max_width(126);
        if let Some(logo) = self.page_logo() {
            window = window.logo(logo);
        } else if let Some((_, scope)) = &self.assignment_context {
            window = window.aside(scope.as_str());
        } else if area.width >= 96 && selectable && self.highlighted_route().is_some() {
            let chord = if self.searching() { "Alt+D" } else { "Shift+D" };
            let what = tr(self.locale, MessageId::ModelPickerKeysStartup);
            window = window.aside(match self.saved_preference_words() {
                now if now.is_empty() || self.purpose != ModelPickerPurpose::Session => {
                    format!("{chord} {what}")
                }
                now => format!("{chord} {what}: {now}"),
            });
        }
        window.search(self.search_bar());
        window.space();
        let table = self.projection.borrow().as_ref().unwrap().table.clone();
        let hold = if self.query.is_empty() {
            self.resting_lines
                .set(u16::try_from(table.lines(true)).unwrap_or(u16::MAX));
            None
        } else {
            Some(self.resting_lines.get().max(LEAST_SEARCH_LINES))
        };
        window.table(SetupTable {
            table: table.clone(),
            selected: self.selected_model_idx,
            hovered: self
                .hovered_row
                .filter(|(pane, _)| *pane == Pane::Model)
                .map(|(_, index)| index),
            resting: self.focus == Pane::Effort,
            headers: self.column_headers(),
            hold,
            empty: self.nothing_found(),
        });
        if self.model_row_count() != 0 {
            self.resize_doors(window.custom_table(area));
        }
        window.space();
        let is_auto = self.resolved_model() == "auto";
        let most = if self.notice.is_some() || self.checking_list || !selectable || is_auto {
            4
        } else {
            2
        };
        let words = match &self.notice {
            Some((text, level)) => SetupText::new(notice_tone(*level), text.as_str()),
            None if self.checking_list && !self.agents_only => {
                SetupText::new(Tone::Normal, tr(self.locale, MessageId::ModelListChecking))
            }
            None => {
                let words = self.highlighted_words(selectable).unwrap_or_default();
                let words = SetupText::new(Tone::Muted, words);
                if selectable && !is_auto {
                    words.until_tightest()
                } else {
                    words
                }
            }
        };
        window.text(words.between(2, most));
        if levels {
            window.choices(self.thinking_choices());
        }
        let (actions, keys) = self
            .footer_actions(selectable, levels)
            .into_iter()
            .unzip::<_, _, Vec<_>, Vec<_>>();
        window.actions(actions);
        (window, keys)
    }

    fn thinking_choices(&self) -> SetupChoices {
        let provider = self.resolved_provider().unwrap_or(self.initial_provider);
        let efforts = self.current_efforts();
        let chosen = self
            .selected_effort_idx
            .min(efforts.len().saturating_sub(1));
        SetupChoices {
            label: tr(self.locale, MessageId::ModelPickerThinking).into_owned(),
            focused: self.focus == Pane::Effort,
            options: efforts
                .iter()
                .enumerate()
                .map(|(id, effort)| SetupOption {
                    id,
                    name: effort.display_label_for_provider(provider).to_string(),
                    chosen: id == chosen,
                })
                .collect(),
        }
    }

    fn shown_window(&self, area: Rect) -> (SetupWindow, Vec<KeyEvent>) {
        if let Some(window) = self.preference_window(area) {
            window
        } else if let Some(selected) = self.keys_selected {
            key_menu_window(
                self.locale,
                self.resolved_name(),
                &self.key_rows(),
                selected,
                self.hovered_key,
            )
        } else if self.focus == Pane::Context {
            self.context_window()
        } else {
            self.list_window(area)
        }
    }

    pub(super) fn window_region(&self, area: Rect) -> Rect {
        self.shown_window(area).0.region(area)
    }

    pub(super) fn paint(&self, area: Rect, buf: &mut Buffer) {
        let (window, keys) = self.shown_window(area);
        let mut hits = window.render(area, buf);
        let doors = self.paint_table(&mut hits, buf);
        self.keep_hits(hits, &keys);
        self.hits.borrow_mut().doors = doors;
    }

    fn keep_hits(&self, hits: SetupHits, keys: &[KeyEvent]) {
        let mut rows = self.row_hitboxes.borrow_mut();
        let mut kept = self.hits.borrow_mut();
        rows.clear();
        *kept = PickerHits::default();
        kept.actions = hits
            .actions
            .into_iter()
            .filter_map(|(rect, index)| keys.get(index).map(|key| (rect, *key)))
            .collect();
        if self.keys_selected.is_some() || self.preference_dialog.is_some() {
            kept.keys = hits.rows;
            return;
        }
        let pane = if self.focus == Pane::Context {
            Pane::Context
        } else {
            Pane::Model
        };
        let list = hits.list.or_else(|| {
            hits.rows
                .iter()
                .map(|(rect, _)| *rect)
                .reduce(|all, rect| all.union(rect))
        });
        kept.panes.extend(list.map(|rect| (rect, pane)));
        kept.panes
            .extend(hits.choices.map(|rect| (rect, Pane::Effort)));
        rows.extend(
            hits.rows
                .into_iter()
                .map(|(rect, index)| (rect, pane, index)),
        );
        rows.extend(
            hits.options
                .into_iter()
                .map(|(rect, index)| (rect, Pane::Effort, index)),
        );
        kept.headers = hits
            .headers
            .into_iter()
            .filter_map(|(rect, id)| HEADERS.get(id).map(|(column, _)| (rect, *column)))
            .collect();
        kept.tabs = hits
            .tabs
            .into_iter()
            .filter_map(|(rect, index)| ModelListView::ALL.get(index).map(|view| (rect, *view)))
            .collect();
    }

    pub(super) fn show_view(&mut self, view: ModelListView) {
        if self.agents_only {
            return;
        }
        self.sort = self.sort.filter(|sort| {
            !matches!(
                sort.column,
                ModelSortColumn::Provider | ModelSortColumn::Maker
            )
        });
        self.search_origin = None;
        self.slash_search = false;
        self.clear_pages();
        self.view = view;
        self.focus = Pane::Model;
        self.selected_model_idx = 0;
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    pub(super) fn picker_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        let position = Position::new(mouse.column, mouse.row);
        let row = self
            .row_hitboxes
            .borrow()
            .iter()
            .find_map(|(rect, pane, index)| rect.contains(position).then_some((*pane, *index)));
        let key_row = at(&self.hits.borrow().keys, position);
        match mouse.kind {
            MouseEventKind::Moved => {
                self.hits.get_mut().doors.hover(position);
                self.hovered_row = row;
                self.hovered_key = key_row;
                ViewAction::None
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = mouse.kind == MouseEventKind::ScrollUp;
                self.last_mouse_selected = None;
                self.hovered_row = None;
                self.hovered_key = None;
                if self.preference_dialog.is_some() {
                    let code = if up { KeyCode::Up } else { KeyCode::Down };
                    return self.preference_key(plain_key(code));
                }
                if let Some(selected) = self.keys_selected {
                    let code = if up { KeyCode::Up } else { KeyCode::Down };
                    return self.keys_view_key(selected, plain_key(code));
                }
                let Some(pane) = at(&self.hits.borrow().panes, position) else {
                    return ViewAction::None;
                };
                self.focus = pane;
                if up {
                    self.move_up();
                } else {
                    self.move_down();
                }
                ViewAction::None
            }
            MouseEventKind::Down(MouseButton::Left) => self.click(position, row, key_row),
            _ => ViewAction::None,
        }
    }

    fn click(
        &mut self,
        position: Position,
        row: Option<(Pane, usize)>,
        key_row: Option<usize>,
    ) -> ViewAction {
        if self.preference_dialog.is_none() && self.door_click(position) {
            return ViewAction::None;
        }
        let hits = self.hits.get_mut();
        hits.keys.clear();
        let actions = std::mem::take(&mut hits.actions);
        let tab = at(&hits.tabs, position);
        let header = at(&hits.headers, position);
        if let Some(index) = key_row {
            if self.preference_dialog.is_some() {
                return self.preference_click(index);
            }
            return self.run_key_row(index);
        }
        if let Some(key) = at(&actions, position) {
            return <Self as crate::tui::views::ModalView>::handle_key(self, key);
        }
        if self.preference_dialog.is_some() {
            return ViewAction::None;
        }
        hits.doors.state.column = None;
        if let Some(view) = tab {
            self.last_mouse_selected = None;
            self.show_view(view);
            return ViewAction::None;
        }
        if let Some(column) = header {
            self.focus = Pane::Model;
            self.sort_column(column);
            return ViewAction::None;
        }
        row.map_or(ViewAction::None, |(pane, index)| {
            self.click_row(pane, index)
        })
    }

    fn click_row(&mut self, pane: Pane, index: usize) -> ViewAction {
        let again = self.last_mouse_selected == Some((pane, index))
            && self.focus == pane
            && match pane {
                Pane::Model => self.selected_model_idx == index,
                Pane::Effort => self.selected_effort_idx == index,
                Pane::Context => self.selected_context_idx == index,
            };
        self.focus = pane;
        self.notice = None;
        match pane {
            Pane::Model => {
                self.selected_model_idx = index.min(self.model_row_count().saturating_sub(1));
                self.select_effort_for_current_model();
            }
            Pane::Effort => {
                self.selected_effort_idx =
                    index.min(self.current_efforts().len().saturating_sub(1));
                self.selected_effort_request = self.resolved_effort();
            }
            Pane::Context => self.choose_context(index),
        }
        self.last_mouse_selected = Some((pane, index));
        if !again {
            ViewAction::None
        } else if self.selected_model_is_selectable() {
            self.apply_selection()
        } else {
            self.explain_unselectable_selection()
        }
    }
}

fn notice_tone(level: StatusToastLevel) -> Tone {
    match level {
        StatusToastLevel::Info => Tone::Accent,
        StatusToastLevel::Success => Tone::Success,
        StatusToastLevel::Warning => Tone::Warning,
        StatusToastLevel::Error => Tone::Error,
    }
}
