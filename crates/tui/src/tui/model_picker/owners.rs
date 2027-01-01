use super::*;

pub(super) struct OwnerPage {
    provider: Option<String>,
    maker: Option<String>,
    selected: usize,
    query: String,
    sort: Option<ModelSort>,
    search_origin: Option<usize>,
    slash_search: bool,
}

impl ModelPickerView {
    pub(super) fn cycle_sort(&mut self) {
        use ModelSortColumn::{Context, Maker, Model, Provider};
        let next = match self.sort {
            None => Some(ModelSort {
                column: Model,
                descending: false,
            }),
            Some(ModelSort {
                column,
                descending: false,
            }) => Some(ModelSort {
                column,
                descending: true,
            }),
            Some(ModelSort {
                column: Model,
                descending: true,
            }) => Some(ModelSort {
                column: Provider,
                descending: false,
            }),
            Some(ModelSort {
                column: Provider,
                descending: true,
            }) => Some(ModelSort {
                column: Maker,
                descending: false,
            }),
            Some(ModelSort {
                column: Maker,
                descending: true,
            }) => Some(ModelSort {
                column: Context,
                descending: false,
            }),
            Some(ModelSort {
                column: Context,
                descending: true,
            }) => None,
        };
        self.set_sort(next);
    }

    pub(super) fn open_owner_page(&mut self, page: RowLink, key: String) {
        self.row_link = None;
        if matches!(page, RowLink::Provider) && self.provider_filter.as_ref() == Some(&key)
            || matches!(page, RowLink::Maker) && self.maker_filter.as_ref() == Some(&key)
        {
            return;
        }
        self.filter_history.push(OwnerPage {
            provider: self.provider_filter.take(),
            maker: self.maker_filter.take(),
            selected: self.selected_model_idx,
            sort: self.sort.take(),
            query: std::mem::take(&mut self.query),
            search_origin: self.search_origin.take(),
            slash_search: self.slash_search,
        });
        self.last_mouse_selected = None;
        self.slash_search = false;
        match page {
            RowLink::Provider => self.provider_filter = Some(key),
            RowLink::Maker => self.maker_filter = Some(key),
        }
        self.focus = Pane::Model;
        self.selected_model_idx = 0;
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    pub(super) fn leave_owner_page(&mut self) {
        self.row_link = None;
        self.last_mouse_selected = None;
        if let Some(page) = self.filter_history.pop() {
            self.provider_filter = page.provider;
            self.maker_filter = page.maker;
            self.selected_model_idx = page.selected;
            self.sort = page.sort;
            self.query = page.query;
            self.search_origin = page.search_origin;
            self.slash_search = page.slash_search;
        } else {
            self.provider_filter = None;
            self.maker_filter = None;
        }
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    pub(super) fn owner_filter_label(&self) -> Option<String> {
        if let Some(provider) = self.provider_filter.as_deref() {
            return Some(provider_filter_label(provider));
        }
        let maker = self.maker_filter.as_deref()?;
        self.model_rows
            .iter()
            .filter_map(|row| row.metadata.maker.as_ref())
            .find(|maker_row| maker_row.id == maker)
            .map(|maker_row| {
                tr(self.locale, MessageId::ExtensionsByAuthor).replace("{author}", maker_row.name)
            })
    }

    pub(super) fn row_link_label(&self, link: RowLink) -> Option<String> {
        let rows = self.visible_model_rows();
        let row = rows.get(self.selected_model_idx)?;
        match link {
            RowLink::Provider => Some(
                route_labels_for_rows(&[row])
                    .get(row_provider_identity(row).unwrap_or_default())
                    .cloned()
                    .unwrap_or_else(|| row_provider_label(row).to_string()),
            ),
            RowLink::Maker => row.metadata.maker.map(|maker| {
                tr(self.locale, MessageId::ExtensionsByAuthor).replace("{author}", maker.name)
            }),
        }
    }

    pub(super) fn owner_cell_target(&self, index: usize, cell: usize) -> Option<(RowLink, String)> {
        let rows = self.visible_model_rows();
        let row = rows.get(index)?;
        match cell {
            0 => row_provider_filter_key(row).map(|key| (RowLink::Provider, key)),
            1 => row
                .metadata
                .maker
                .as_ref()
                .map(|maker| (RowLink::Maker, maker.id.to_owned())),
            _ => None,
        }
    }

    pub(super) fn selected_row_link_target(&self, link: RowLink) -> Option<String> {
        let cell = match link {
            RowLink::Provider => 0,
            RowLink::Maker => 1,
        };
        self.owner_cell_target(self.selected_model_idx, cell)
            .map(|(_, key)| key)
    }

    pub(super) fn open_row_link(&mut self) -> ViewAction {
        let Some(link) = self.row_link else {
            return ViewAction::None;
        };
        if let Some(key) = self.selected_row_link_target(link) {
            self.open_owner_page(link, key);
        }
        ViewAction::None
    }
}

pub(super) fn sort_model_indices(indices: &mut [usize], rows: &[ModelPickerRow], sort: ModelSort) {
    // Precompute owned text once, keeping navigation independent of catalog size.
    let keys: BTreeMap<_, _> = indices
        .iter()
        .map(|index| {
            let row = &rows[*index];
            (
                *index,
                (
                    row.id.to_ascii_lowercase(),
                    row_provider_identity(row)
                        .unwrap_or_default()
                        .to_ascii_lowercase(),
                    row.metadata
                        .maker
                        .as_ref()
                        .map(|maker| maker.name.to_ascii_lowercase())
                        .unwrap_or_default(),
                ),
            )
        })
        .collect();
    indices.sort_by(|left, right| {
        let a = &rows[*left];
        let b = &rows[*right];
        let order = match sort.column {
            ModelSortColumn::Model => keys[left].0.cmp(&keys[right].0),
            ModelSortColumn::Provider => keys[left].1.cmp(&keys[right].1),
            ModelSortColumn::Maker => keys[left].2.cmp(&keys[right].2),
            ModelSortColumn::Context => a.metadata.context_window.cmp(&b.metadata.context_window),
        };
        let order = if sort.descending {
            order.reverse()
        } else {
            order
        };
        // Auto remains reachable at the top; missing context stays last in
        // either direction rather than pretending to be a zero-sized model.
        a.provider
            .is_some()
            .cmp(&b.provider.is_some())
            .then_with(|| {
                if sort.column == ModelSortColumn::Context {
                    a.metadata
                        .context_window
                        .is_none()
                        .cmp(&b.metadata.context_window.is_none())
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then(order)
            .then_with(|| keys[left].cmp(&keys[right]))
    });
}
