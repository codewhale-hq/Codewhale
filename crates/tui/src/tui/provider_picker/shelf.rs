use super::*;
use crate::tui::graphics::{logo_show, provider_logo};
use crate::tui::ocean::modal_theme;
use crate::tui::views::setup_window::{SetupChoices, SetupOption, SetupWindow, sentence_case};
use codewhale_ratatui::{Paint, Role, Shelf, ShelfCard, ShelfGroup, ShelfOutcome, ShelfState};

pub(super) struct ProviderShelf {
    groups: Vec<ShelfGroup<'static>>,
    indices: Vec<usize>,
    width: u16,
}

pub(super) struct DrawnShelf {
    cards: ProviderShelf,
    area: Rect,
    state: ShelfState,
}

impl ProviderShelf {
    fn widget(&self) -> Shelf<'_> {
        let shelf = Shelf::new(&self.groups).show(logo_show());
        // A lone match can use the whole row to explain its connection options.
        if self.groups.iter().all(|group| group.cards.len() == 1) {
            shelf.card_width(self.width)
        } else {
            shelf
        }
    }

    pub(super) fn height(&self) -> u16 {
        self.widget().height(self.width, &modal_theme())
    }
}

impl ProviderPickerView {
    fn shelf_section(&self, row: &ProviderDashboardRow) -> (u8, MessageId) {
        if self.search_mode || !self.query.trim().is_empty() {
            return (0, MessageId::ProviderSectionAvailable);
        }
        if self.view == ProviderListView::Local {
            return (0, MessageId::OneSeaOnComputer);
        }
        if row.is_configured {
            return (0, MessageId::ProviderTabConfigured);
        }
        if self.catalog_collapsed() {
            return (1, MessageId::ProviderSectionSuggested);
        }
        let acquisition = row.provider.provider().credential_help().acquisition;
        if row.is_custom_placeholder() {
            (4, MessageId::ProviderSectionMore)
        } else if acquisition == CredentialAcquisition::LocalOptional
            || base_url_uses_local_host(&row.base_url)
        {
            (3, MessageId::OneSeaOnComputer)
        } else if acquisition == CredentialAcquisition::OAuth
            || row.readiness == ResolvedProviderReadiness::MissingLogin
        {
            (1, MessageId::OneSeaSignInProvider)
        } else {
            (2, MessageId::OneSeaWithKey)
        }
    }

    fn shelf_indices(&self) -> Vec<usize> {
        let mut indices = self.visible_indices();
        if !self.search_mode
            && self.query.trim().is_empty()
            && self.view == ProviderListView::Catalog
            && !self.catalog_collapsed()
        {
            indices.sort_by_key(|idx| self.shelf_section(&self.rows[*idx]).0);
        }
        indices
    }

    pub(super) fn navigation_indices(&self) -> Vec<usize> {
        if self.list_screen.shelf.borrow().is_some() {
            self.shelf_indices()
        } else {
            self.visible_indices()
        }
    }

    pub(super) fn provider_shelf(&self, area: Rect) -> Option<ProviderShelf> {
        if self.stage != Stage::List
            || self.view == ProviderListView::Configured
            || self.list_screen.keys_selected.is_some()
            || area.width < 52
            || area.height < 18
        {
            return None;
        }
        let indices = self.shelf_indices();
        if indices.is_empty() {
            return None;
        }
        let mut heading = None;
        let mut groups = Vec::new();
        for &idx in &indices {
            let row = &self.rows[idx];
            let (_, next) = self.shelf_section(row);
            if heading.replace(next) != Some(next) {
                groups.push(ShelfGroup {
                    label: self.tr(next),
                    cards: Vec::new(),
                });
            }
            let mut note = self.model_count_words(row);
            if note.is_empty() && !row.is_custom_placeholder() {
                note = row.default_route.logical_model.clone();
            }
            if row.is_active {
                let active = sentence_case(&self.tr(MessageId::ModelPickerRowInUse));
                note = if note.is_empty() {
                    active
                } else {
                    format!("{active} · {note}")
                };
            }
            let action = row.list_row_hint(self.locale, ProviderListView::Catalog);
            groups.last_mut()?.cards.push(ShelfCard {
                logo: provider_logo(&row.provider_id, &row.display_name, 6, 3),
                name: row.display_name.clone().into(),
                note: note.into(),
                action: sentence_case(&action).into(),
            });
        }
        let width = SetupWindow::browse("").table_width(area) as u16 + 2;
        Some(ProviderShelf {
            groups,
            indices,
            width,
        })
    }

    pub(super) fn add_shelf(&self, window: &mut SetupWindow, cards: &ProviderShelf, hold: u16) {
        window.shelf(cards.height().max(hold));
        let (label, name) = match self.last_row() {
            Some(list_view::LastRow::ShowEvery(count)) => {
                let more = self
                    .tr(MessageId::ProviderShowEveryCount)
                    .replace("{more}", &count.to_string());
                (
                    "Tab".to_owned(),
                    format!("{} · {more}", self.tr(MessageId::ProviderShowEvery)),
                )
            }
            Some(list_view::LastRow::ConnectAnother) => (
                crate::tui::shell_key_routing::display_chord("Alt+A").into_owned(),
                self.tr(MessageId::ProviderConnectAnother).into_owned(),
            ),
            None => return,
        };
        window.choices(SetupChoices {
            label,
            options: vec![SetupOption {
                id: 0,
                name,
                chosen: self.on_last_row(),
            }],
            focused: self.on_last_row(),
        });
    }

    pub(super) fn paint_shelf(
        &self,
        cards: ProviderShelf,
        area: Rect,
        toggle: Option<Rect>,
        buf: &mut Buffer,
    ) {
        let mut drawn = self.list_screen.shelf.borrow_mut();
        let theme = modal_theme();
        let widget = cards.widget();
        let mut state = ShelfState {
            selected: if self.on_last_row() {
                usize::MAX
            } else {
                cards
                    .indices
                    .iter()
                    .position(|idx| *idx == self.selected_idx)
                    .unwrap_or(0)
            },
            hovered: cards
                .indices
                .iter()
                .position(|idx| Some(*idx) == self.hovered_list_idx),
            offset: drawn
                .as_ref()
                .filter(|old| old.cards.indices == cards.indices && old.area.width == area.width)
                .map_or(0, |old| old.state.offset),
        };
        widget.render(area, buf, &mut state, &theme);
        let mut hits = self.list_row_hitboxes.borrow_mut();
        for (pos, rect) in widget.hitboxes(area, &state) {
            let idx = cards.indices[pos];
            hits.push((rect, idx));
            if self.rows[idx].needs_attention() {
                let action = Rect::new(rect.x + 7, rect.y + 2, rect.width.saturating_sub(7), 1);
                buf.set_style(action, theme.fg(Role::Danger).add_modifier(Modifier::BOLD));
            }
        }
        *self.toggle_row_hitbox.borrow_mut() = toggle;
        *drawn = Some(DrawnShelf { cards, area, state });
    }

    pub(super) fn move_in_shelf(&mut self, key: KeyEvent) -> bool {
        if self.stage != Stage::List
            || !key.modifiers.is_empty()
            || !matches!(
                key.code,
                KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down
            )
        {
            return false;
        }
        let next = {
            let drawn = self.list_screen.shelf.borrow();
            let Some(drawn) = drawn.as_ref() else {
                return false;
            };
            if key.kind == crossterm::event::KeyEventKind::Release {
                return true;
            }
            if drawn.cards.indices != self.shelf_indices() {
                return false;
            }
            let mut state = drawn.state;
            state.selected = drawn
                .cards
                .indices
                .iter()
                .position(|idx| *idx == self.selected_idx)
                .unwrap_or(0);
            let forward = matches!(key.code, KeyCode::Down | KeyCode::Right);
            if self.on_last_row() {
                if forward {
                    drawn.cards.indices.first().copied()
                } else {
                    drawn.cards.indices.last().copied()
                }
            } else if state.handle_key(key, &drawn.cards.widget(), drawn.area)
                == ShelfOutcome::Moved
            {
                drawn.cards.indices.get(state.selected).copied()
            } else if self.last_row().is_some() {
                None
            } else if forward {
                drawn.cards.indices.first().copied()
            } else {
                drawn.cards.indices.last().copied()
            }
        };
        self.last_list_mouse_selected = None;
        self.hovered_list_idx = None;
        self.toggle_row_selected = next.is_none();
        if let Some(index) = next {
            self.selected_idx = index;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(picker: &ProviderPickerView, width: u16, height: u16) -> Buffer {
        let area = Rect::new(3, 2, width, height);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        buf
    }

    fn click(cell: Rect) -> MouseEvent {
        MouseEvent {
            column: cell.x + 2,
            row: cell.y + 1,
            kind: MouseEventKind::Down(MouseButton::Left),
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn expanded_catalog_groups_by_setup_method_without_changing_provider_ids() {
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        picker.view = ProviderListView::Catalog;
        picker.show_all_providers = true;
        let examples = [
            (ProviderKind::OpenaiCodex, MessageId::OneSeaSignInProvider),
            (ProviderKind::Deepseek, MessageId::OneSeaWithKey),
            (ProviderKind::Ollama, MessageId::OneSeaOnComputer),
        ];
        for (provider, _) in examples {
            picker
                .rows
                .iter_mut()
                .find(|row| row.provider == provider)
                .unwrap()
                .is_configured = false;
        }
        let shelf = picker.provider_shelf(Rect::new(0, 0, 100, 32)).unwrap();
        let mut shown = shelf.indices.clone();
        shown.sort_unstable();
        assert_eq!(shown, picker.visible_indices());
        for (provider, heading) in examples {
            let name = &picker
                .rows
                .iter()
                .find(|row| row.provider == provider)
                .unwrap()
                .display_name;
            let group = shelf
                .groups
                .iter()
                .find(|group| group.label == picker.tr(heading))
                .unwrap();
            assert!(
                group
                    .cards
                    .iter()
                    .any(|card| card.name.as_ref() == name.as_str())
            );
        }
    }

    #[test]
    fn catalog_arrows_follow_columns_and_click_keeps_the_exact_identity() {
        let config = Config::default().with_legacy_root(Some("configured".into()), None);
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.view = ProviderListView::Catalog;
        picker.show_all_providers = true;
        picker.selected_idx = picker
            .rows
            .iter()
            .position(|row| row.provider == ProviderKind::Deepseek)
            .unwrap();
        let identity = picker.selected_identity().unwrap();
        let buf = render(&picker, 96, 36);
        let hits = picker.list_row_hitboxes.borrow().clone();
        let deepseek = hits
            .iter()
            .find(|(_, idx)| *idx == picker.selected_idx)
            .unwrap()
            .0;
        let letters = Rect::new(deepseek.x, deepseek.y, 6, 3)
            .positions()
            .map(|at| buf[at].symbol())
            .collect::<String>();
        assert!(letters.contains("DS"), "{letters:?}");
        let (_, start) = hits
            .iter()
            .find(|(rect, _)| {
                hits.iter()
                    .any(|(other, _)| other.y == rect.y && other.x > rect.x)
                    && hits
                        .iter()
                        .any(|(other, _)| other.x == rect.x && other.y > rect.y)
            })
            .copied()
            .unwrap();
        picker.selected_idx = start;
        let spot = hits.iter().find(|(_, idx)| *idx == start).unwrap().0;
        let below = hits
            .iter()
            .find(|(rect, _)| rect.x == spot.x && rect.y > spot.y)
            .unwrap()
            .1;
        let right = hits
            .iter()
            .find(|(rect, _)| rect.y == spot.y && rect.x > spot.x)
            .unwrap()
            .1;
        for (code, expected) in [
            (KeyCode::Right, right),
            (KeyCode::Left, start),
            (KeyCode::Down, below),
            (KeyCode::Up, start),
        ] {
            picker.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
            assert_eq!(picker.selected_idx, expected, "{code:?}");
        }
        assert!(matches!(
            picker.handle_mouse(click(deepseek)),
            ViewAction::None
        ));
        assert_eq!(picker.selected_identity(), Some(identity.clone()));
        assert!(matches!(picker.handle_mouse(click(deepseek)),
            ViewAction::EmitAndClose(ViewEvent::ProviderPickerOpenModels {identity: chosen}) if chosen == identity));
    }

    #[test]
    fn onboarding_search_and_resize_replace_the_shelf_targets() {
        let mut picker = ProviderPickerView::new_for_onboarding(
            ProviderKind::Deepseek,
            None,
            &Config::default(),
            None,
        );
        render(&picker, 80, 24);
        assert!(picker.list_screen.shelf.borrow().is_some());
        assert!(picker.toggle_row_hitbox.borrow().is_some());
        picker.update_query("openrouter".into());
        render(&picker, 80, 24);
        let shown = picker.list_row_hitboxes.borrow().clone();
        assert!(
            shown
                .iter()
                .any(|(_, idx)| picker.rows[*idx].provider_id == "openrouter")
        );
        assert!(shown.iter().all(|(_, idx)| picker.row_visible(*idx)));
        assert!(picker.toggle_row_hitbox.borrow().is_none());
        let selected = picker.selected_identity().unwrap();
        render(&picker, 48, 12);
        assert!(picker.list_screen.shelf.borrow().is_none());
        assert_eq!(picker.selected_identity(), Some(selected));
        assert!(
            picker
                .list_row_hitboxes
                .borrow()
                .iter()
                .all(|(rect, _)| rect.height == 1)
        );
        picker.update_query("no-matches-zzz-zzz".into());
        render(&picker, 80, 24);
        assert!(picker.list_screen.shelf.borrow().is_none());
        assert!(picker.list_row_hitboxes.borrow().is_empty());
    }

    #[test]
    fn pictures_fill_provider_cards_and_setup_without_leaking_into_compact_headers() {
        use crate::tui::graphics::{Graphics, is_placeholder};
        use codewhale_ratatui::LogoShow;
        let config = Config::default().with_legacy_root(Some("configured".into()), None);
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        let _frame = Graphics::new(LogoShow::Pictures).enter();
        let count = |buffer: &Buffer| {
            buffer
                .content
                .iter()
                .filter(|cell| is_placeholder(cell))
                .count()
        };
        assert!(count(&render(&picker, 100, 32)) >= 2);
        let mut catalog = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        catalog.view = ProviderListView::Catalog;
        catalog.show_all_providers = true;
        assert!(count(&render(&catalog, 100, 32)) >= 18);
        picker.handle_key(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::NONE));
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert_eq!(count(&render(&picker, 96, 40)), 32);
        assert_eq!(count(&render(&picker, 36, 16)), 0);
    }

    #[test]
    fn setup_header_contains_an_eight_by_four_mark_only_when_it_fits() {
        let config = Config::default().with_legacy_root(Some("configured".into()), None);
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.handle_key(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::NONE));
        assert_eq!(picker.stage, Stage::KeyEntry);
        let window = picker.setup_window(None).unwrap();
        for (width, height, marked) in [(96, 40, true), (36, 16, false)] {
            let area = Rect::new(0, 0, width, height);
            let mut buf = Buffer::empty(area);
            let hits = window.render(area, &mut buf);
            let region = window.region(area);
            let left = region.x + if region.width >= 60 { 3 } else { 2 };
            let title = hits.title.expect("setup title");
            assert_eq!(title.x, left + if marked { 10 } else { 0 });
            if marked {
                let rect = Rect::new(left, region.y + 1, 8, 4);
                assert!(rect.positions().any(|at| buf[at].symbol() != " "));
                assert!(rect.right() < title.x);
            }
        }
    }
}
