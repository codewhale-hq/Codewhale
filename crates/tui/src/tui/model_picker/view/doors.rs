use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

use codewhale_ratatui::{
    Crumbs, Logo, Paint, Role, Table, TableCell, TableColumn, TableHitbox, TableItem, TableOrder,
    TableOutcome, TableRow, TableState, TableTarget,
};

use super::super::{row_maker, row_provider_identity, row_provider_label, sentence_case};
use super::*;
use crate::tui::graphics::{logo_show, maker_logo, provider_logo};

#[derive(Default)]
pub(super) struct Doors {
    pub(super) state: TableState,
    area: Rect,
    targets: Vec<TableHitbox>,
    root: Option<Rect>,
}

impl Doors {
    fn at(&self, position: Position) -> Option<TableTarget> {
        self.targets
            .iter()
            .find_map(|h| h.area.contains(position).then_some(h.target))
    }

    pub(super) fn hover(&mut self, position: Position) {
        self.state.hover(self.at(position));
    }
}

struct Sheet {
    name: String,
    columns: Vec<TableColumn<'static>>,
    rows: Vec<TableRow<'static>>,
    by: Option<usize>,
    provider: Option<usize>,
    maker: Option<usize>,
    context: usize,
}

impl Sheet {
    fn table(&self) -> Table<'_> {
        let table = Table::new(self.name.as_str(), &self.columns, &self.rows).show(logo_show());
        match self.by {
            Some(column) => table.by(column),
            None => table,
        }
    }
}

impl ModelPickerView {
    pub(super) fn page_maker(&self) -> Option<super::super::ModelMaker> {
        let id = self.maker_filter?;
        self.model_rows
            .iter()
            .filter_map(row_maker)
            .find(|maker| maker.id == id)
    }

    pub(super) fn crumbs(&self) -> [Cow<'static, str>; 2] {
        let root = sentence_case(&tr(self.locale, MessageId::PickerActionModels));
        let page = if let Some(maker) = self.page_maker() {
            tr(self.locale, MessageId::OneSeaMadeByName).replace("{maker}", maker.name)
        } else {
            self.provider_filter
                .as_deref()
                .map(provider_filter_label)
                .unwrap_or_default()
        };
        [root.into(), page.into()]
    }

    pub(super) fn page_logo(&self) -> Option<Logo<'static>> {
        let logo = if let Some(id) = self.provider_filter.as_deref() {
            provider_logo(id, &provider_filter_label(id), 8, 4)
        } else {
            let maker = self.page_maker()?;
            maker_logo(maker.id, maker.name, 8, 4)
        };
        Some(logo.show(logo_show()))
    }

    pub(super) fn resize_doors(&self, width: u16) {
        let (area, mut state) = {
            let hits = self.hits.borrow();
            (hits.doors.area, hits.doors.state)
        };
        let Some(column) = state.column.filter(|_| width != area.width) else {
            return;
        };
        state.selected = self.selected_model_idx;
        let target = TableTarget::Door {
            item: state.selected,
            column,
        };
        if !self
            .sheet()
            .table()
            .hitboxes(Rect { width, ..area }, &state)
            .iter()
            .any(|hit| hit.target == target)
        {
            self.hits.borrow_mut().doors.state.column = None;
        }
    }

    pub(in crate::tui::model_picker) fn door_label(&self) -> Option<Cow<'static, str>> {
        if self.focus != Pane::Model {
            return None;
        }
        let column = self.hits.borrow().doors.state.column?;
        let rows = self.visible_model_rows();
        let row = rows.get(self.selected_model_idx);
        if column == 0 && self.provider_filter.is_none() {
            return row
                .map(|r| Cow::Owned(row_provider_label(r).to_owned()))
                .or_else(|| {
                    self.custom_model_row().map(|(_, provider)| {
                        Cow::Owned(provider_filter_label(provider.key.as_str()))
                    })
                });
        }
        row.and_then(row_maker)
            .map(|maker| Cow::Borrowed(maker.name))
    }

    fn sheet(&self) -> Sheet {
        let words = |id| tr(self.locale, id);
        let mut columns = Vec::new();
        let provider = self.provider_filter.is_none().then(|| {
            columns.push(
                TableColumn::new(words(MessageId::ModelPickerColumnProvider), 17)
                    .needs(62)
                    .sorts(TableOrder::Rising),
            );
            columns.len() - 1
        });
        let maker = self.maker_filter.is_none().then(|| {
            columns.push(
                TableColumn::new(words(MessageId::OneSeaMadeBy), 13)
                    .needs(59)
                    .sorts(TableOrder::Rising),
            );
            columns.len() - 1
        });
        let context = columns.len();
        columns.push(
            TableColumn::new(words(MessageId::CtxInspContext), 8)
                .right()
                .needs(48)
                .sorts(TableOrder::Falling),
        );
        // The table reserves a third for the model and fits other columns
        // from the right. Allow prices only when both identity links still
        // fit. At 115 cells the five columns use 77 including their gaps.
        let cost_width = if self.in_page() { 108 } else { 115 };
        columns.push(
            TableColumn::new(words(MessageId::OneSeaCost), 17)
                .right()
                .needs(cost_width),
        );
        columns.push(TableColumn::new("", 17).right().needs(96));
        let by = if self.sort.is_some() || self.searching() {
            None
        } else if self.maker_filter.is_some() {
            provider
        } else if self.provider_filter.is_some() {
            maker
        } else {
            None
        };
        let visible = self.visible_model_rows();
        let projection = self.projection.borrow();
        let projected = projection.as_ref().expect("visible model projection");
        let mut rows = Vec::with_capacity(projected.rows.len());
        let dash = if crate::tui::ocean::modal_theme().ascii() {
            "-"
        } else {
            "—"
        };
        for (index, pane) in projected.rows.iter().enumerate() {
            let row = visible.get(index);
            if !self.in_page()
                && super::super::rows::group_header_before(&projected.rows, index)
                && let Some(group) = &pane.group
                && group != &pane.route
                && group != words(MessageId::ModelPickerYourModels).as_ref()
                && row.is_none_or(|r| {
                    group != row_provider_label(r) && row_maker(r).is_none_or(|m| group != m.name)
                })
            {
                rows.push(TableRow::Group {
                    label: group.clone().into(),
                    count: None,
                });
            }
            let mut cells = Vec::with_capacity(columns.len());
            if provider.is_some() {
                let route = row
                    .filter(|r| r.provider.is_some())
                    .and_then(|r| Some((row_provider_identity(r)?, row_provider_label(r))))
                    .or_else(|| {
                        projected
                            .custom
                            .as_ref()
                            .filter(|_| row.is_none())
                            .map(|(_, p)| (p.key.as_str(), pane.route.as_str()))
                    });
                cells.push(match route {
                    Some((id, name)) => TableCell::new(name.to_owned())
                        .logo(provider_logo(id, name, 2, 1))
                        .leads(name.to_owned()),
                    None if pane.route.is_empty() => TableCell::new(dash),
                    None => TableCell::new(pane.route.clone()),
                });
            }
            if maker.is_some() {
                cells.push(match row.and_then(row_maker) {
                    Some(m) => TableCell::new(m.name)
                        .logo(maker_logo(m.id, m.name, 2, 1))
                        .leads(m.name),
                    None if self.provider_filter.is_some() => {
                        TableCell::new(words(MessageId::OneSeaOthers))
                    }
                    None => TableCell::new(dash),
                });
            }
            cells.push(TableCell::new(pane.context.clone()));
            cells.push(TableCell::new(pane.price.clone()));
            cells.push(TableCell::new(pane.note.clone()).role(if pane.locked {
                Role::Attention
            } else {
                Role::Muted
            }));
            let item = TableItem::new(pane.primary.clone(), cells);
            let item = if pane.active {
                item.mark("*", Role::Live)
            } else if pane.locked {
                item.mark("!", Role::Attention)
            } else {
                item
            };
            rows.push(TableRow::Item(item));
        }
        Sheet {
            name: self.column_headers()[0].0.clone(),
            columns,
            rows,
            by,
            provider,
            maker,
            context,
        }
    }

    pub(super) fn paint_table(&self, hits: &mut SetupHits, buf: &mut Buffer) -> Doors {
        let mut doors = Doors::default();
        if self.preference_dialog.is_some()
            || self.keys_selected.is_some()
            || self.focus == Pane::Context
        {
            return doors;
        }
        let theme = crate::tui::ocean::modal_theme();
        if let Some(title) = hits.title.filter(|_| self.in_page()) {
            let steps = self.crumbs();
            let crumbs = Crumbs::new(&steps);
            for y in title.y..title.bottom() {
                for x in title.x..title.right() {
                    buf[(x, y)].set_char(' ');
                }
            }
            crumbs.paint(title, buf, &theme);
            doors.root = crumbs
                .hitboxes(title, &theme)
                .first()
                .map(|(_, area)| *area);
        }
        let Some(area) = hits.list.filter(|_| self.model_row_count() != 0) else {
            return doors;
        };
        let sheet = self.sheet();
        let table = sheet.table();
        doors.area = area;
        doors.state = self.hits.borrow().doors.state;
        doors.state.selected = self.selected_model_idx;
        doors.state.sorted = self.sort.and_then(|sort| {
            let column = match sort.column {
                ModelSortColumn::Provider => sheet.provider?,
                ModelSortColumn::Maker => sheet.maker?,
                ModelSortColumn::Context => sheet.context,
                ModelSortColumn::Model => return None,
            };
            Some((
                column,
                if sort.descending {
                    TableOrder::Falling
                } else {
                    TableOrder::Rising
                },
            ))
        });
        table.render(area, buf, &mut doors.state, &theme);
        doors.targets = table.hitboxes(area, &doors.state);
        let mut start = area.x + 1;
        if let Some(by) = sheet.by
            && area.width >= 28
        {
            let column = &sheet.columns[by];
            start += if area.width < column.needs {
                2
            } else {
                column.width
            };
        }
        if start < area.right() && matches!(sheet.rows.first(), Some(TableRow::Item(_))) {
            hits.headers.push((
                Rect::new(
                    start,
                    area.y,
                    (area.right() - start).min(sheet.name.width() as u16),
                    1,
                ),
                0,
            ));
        }
        let items: Vec<_> = sheet
            .rows
            .iter()
            .filter_map(|r| match r {
                TableRow::Item(row) => Some(row),
                _ => None,
            })
            .collect();
        for hit in &doors.targets {
            match hit.target {
                TableTarget::Head(c) => {
                    let column = if Some(c) == sheet.provider {
                        ModelSortColumn::Provider
                    } else if Some(c) == sheet.maker {
                        ModelSortColumn::Maker
                    } else if c == sheet.context {
                        ModelSortColumn::Context
                    } else {
                        continue;
                    };
                    hits.headers.push((hit.area, column as usize));
                }
                TableTarget::Item(i) => {
                    if self.hovered_row == Some((Pane::Model, i)) && i != doors.state.selected {
                        buf.set_style(hit.area, theme.bg(Role::Hover));
                    }
                    hits.rows.push((hit.area, i));
                }
                TableTarget::Door { item, column } => {
                    if let Some(cell) = items.get(item).and_then(|row| row.cells.get(column))
                        && cell.words.width() + 3 > usize::from(hit.area.width)
                    {
                        crate::tui::hover_layer::register_rect(
                            crate::tui::hover_hit::HoverTargetKind::TruncatedText,
                            hit.area,
                            cell.words.to_string(),
                            false,
                        );
                    }
                }
            }
        }
        doors
    }

    fn take_door(&mut self, sheet: &Sheet, outcome: TableOutcome) -> bool {
        match outcome {
            TableOutcome::Followed { item, column } if sheet.provider == Some(column) => {
                self.follow_provider(item)
            }
            TableOutcome::Followed { item, column } if sheet.maker == Some(column) => {
                self.follow_maker(item)
            }
            TableOutcome::Back if self.in_page() => self.back_page(),
            TableOutcome::Moved => {}
            _ => return false,
        }
        true
    }

    pub(super) fn door_click(&mut self, position: Position) -> bool {
        let doors = &self.hits.get_mut().doors;
        if doors.root.is_some_and(|root| root.contains(position)) {
            self.models_root();
            return true;
        }
        let Some(target @ TableTarget::Door { .. }) = doors.at(position) else {
            return false;
        };
        let sheet = self.sheet();
        let outcome = self
            .hits
            .get_mut()
            .doors
            .state
            .click(target, &sheet.table());
        self.take_door(&sheet, outcome)
    }

    pub(in crate::tui::model_picker) fn door_key(&mut self, key: KeyEvent) -> Option<ViewAction> {
        let doors = &mut self.hits.get_mut().doors;
        if key.code == KeyCode::Enter
            && doors.state.column.is_some()
            && key.kind == crossterm::event::KeyEventKind::Repeat
        {
            return Some(ViewAction::None);
        }
        if !key.modifiers.is_empty()
            || !matches!(
                key.code,
                KeyCode::Left | KeyCode::Right | KeyCode::Esc | KeyCode::Enter
            )
        {
            doors.state.column = None;
            return None;
        }
        if doors.state.column.is_none() && !matches!(key.code, KeyCode::Right) {
            return None;
        }
        let area = if doors.area.is_empty() {
            Rect::new(0, 0, 80, 24)
        } else {
            doors.area
        };
        let sheet = self.sheet();
        let doors = &mut self.hits.get_mut().doors;
        doors.state.selected = self.selected_model_idx;
        let outcome = doors.state.handle_key(key, &sheet.table(), area);
        self.take_door(&sheet, outcome).then_some(ViewAction::None)
    }
}

#[cfg(test)]
impl ModelPickerView {
    pub(in crate::tui::model_picker) fn door_hitbox(
        &self,
        item: usize,
        column: usize,
    ) -> Option<Rect> {
        self.hits
            .borrow()
            .doors
            .targets
            .iter()
            .find(|hit| hit.target == TableTarget::Door { item, column })
            .map(|hit| hit.area)
    }

    pub(in crate::tui::model_picker) fn models_crumb(&self) -> Option<Rect> {
        self.hits.borrow().doors.root
    }
}
