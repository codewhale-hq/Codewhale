use super::*;

impl ModelPickerView {
    pub(crate) fn browse_provider(
        &mut self,
        identity: &codewhale_runtime::config::ProviderIdentity,
        preferred: Option<&str>,
    ) {
        self.history.clear();
        self.view = ModelListView::Catalog;
        self.search_origin = None;
        self.slash_search = false;
        self.query.clear();
        self.set_provider_filter(Some(identity.key.to_string()));
        let preferred = preferred.or_else(|| {
            (self.initial_identity.as_ref() == Some(identity))
                .then_some(self.initial_model.as_str())
        });
        let index = {
            let rows = self.visible_model_rows();
            rows.iter()
                .position(|row| row.selectable && Some(row.id.as_str()) == preferred)
                .or_else(|| rows.iter().position(|row| row.selectable))
        };
        self.selected_model_idx = index.unwrap_or(0);
        self.select_effort_for_current_model();
    }

    pub(super) fn cycle_provider_filter(&mut self) {
        if self.agents_only {
            return;
        }
        let choices = self.provider_filter_choices();
        let next = match self.provider_filter.as_deref() {
            None => choices.first().cloned(),
            Some(current) => choices
                .iter()
                .position(|key| key == current)
                .and_then(|index| choices.get(index + 1).cloned()),
        };
        self.history.clear();
        self.set_provider_filter(next);
    }

    fn provider_filter_choices(&self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .model_rows
            .iter()
            .filter(|row| model_row_visible_in_view(row, self.effective_view()))
            .filter_map(row_provider_filter_key)
            .collect();
        keys.sort();
        keys.dedup();
        keys.sort_by_cached_key(|key| (provider_filter_label(key).to_lowercase(), key.clone()));
        keys
    }
}

pub(super) struct ModelPage {
    provider: Option<String>,
    maker: Option<&'static str>,
    view: ModelListView,
    sort: Option<ModelSort>,
    query: String,
    search_origin: Option<usize>,
    slash_search: bool,
    anchor: (Option<String>, String),
}

pub(super) fn row_maker(row: &ModelPickerRow) -> Option<ModelMaker> {
    row.provider?;
    row.metadata.maker
}

impl ModelPickerView {
    pub(super) fn in_page(&self) -> bool {
        self.provider_filter.is_some() || self.maker_filter.is_some()
    }

    pub(super) fn page_group(&self, row: &ModelPickerRow, route: &str) -> String {
        if self.maker_filter.is_some() {
            route.to_owned()
        } else {
            row_maker(row).map_or_else(
                || tr(self.locale, MessageId::OneSeaOthers).into_owned(),
                |maker| maker.name.to_owned(),
            )
        }
    }

    pub(super) fn sort_page(&self, indices: &mut [usize]) {
        use std::cmp::Reverse;
        let group = |index: usize| {
            let row = &self.model_rows[index];
            if self.maker_filter.is_some() {
                row_provider_identity(row)
            } else {
                row_maker(row).map(|maker| maker.id)
            }
        };
        let date = |index: usize| self.model_rows[index].metadata.release_date.as_deref();
        let mut latest = BTreeMap::new();
        for &index in indices.iter() {
            let newest = latest.entry(group(index)).or_insert(None);
            *newest = (*newest).max(date(index));
        }
        indices.sort_by_cached_key(|&index| {
            let key = group(index);
            let row = &self.model_rows[index];
            (
                key.is_none(),
                Reverse(latest[&key]),
                key,
                Reverse(date(index)),
                Reverse(model_version_key(&row.id)),
                row.id.as_str(),
            )
        });
    }

    pub(super) fn invalidate_rows(&mut self) {
        *self.hits.get_mut() = PickerHits::default();
        self.row_hitboxes.get_mut().clear();
        self.last_mouse_selected = None;
        self.hovered_row = None;
        self.hovered_key = None;
        self.keys_selected = None;
    }

    fn reset_page_selection(&mut self) {
        self.invalidate_rows();
        self.search_origin = None;
        self.slash_search &= !self.query.is_empty();
        self.focus = Pane::Model;
        self.selected_model_idx = 0;
        self.clamp_model_selection();
        self.select_effort_for_current_model();
    }

    pub(super) fn set_provider_filter(&mut self, next: Option<String>) {
        self.provider_filter = next;
        self.maker_filter = None;
        self.reset_page_selection();
    }

    pub(super) fn set_maker_filter(&mut self, next: Option<&'static str>) {
        self.maker_filter = next;
        self.provider_filter = None;
        self.reset_page_selection();
    }

    pub(super) fn clear_pages(&mut self) {
        self.history.clear();
        self.set_provider_filter(None);
    }

    fn remember_page(&mut self, provider: Option<String>, id: String) {
        if self.history.len() >= 64 {
            self.history.remove(1);
        }
        self.history.push(ModelPage {
            provider: self.provider_filter.clone(),
            maker: self.maker_filter,
            view: self.view,
            sort: self.sort.take(),
            query: std::mem::take(&mut self.query),
            search_origin: self.search_origin.take(),
            slash_search: std::mem::take(&mut self.slash_search),
            anchor: (provider, id),
        });
        self.view = ModelListView::Catalog;
    }

    pub(super) fn follow_provider(&mut self, index: usize) {
        let (key, id) = {
            let rows = self.visible_model_rows();
            if let Some(row) = rows.get(index) {
                let Some(key) = row_provider_filter_key(row) else {
                    return;
                };
                (key, row.id.clone())
            } else if index == rows.len()
                && let Some((model, provider)) = self.custom_model_row()
            {
                (provider.key.to_string(), model)
            } else {
                return;
            }
        };
        if self.provider_filter.as_ref() != Some(&key) {
            self.remember_page(Some(key.clone()), id);
            self.set_provider_filter(Some(key));
        }
    }

    pub(super) fn follow_maker(&mut self, index: usize) {
        let Some(row) = self.visible_model_rows().get(index) else {
            return;
        };
        let Some(maker) = row_maker(row) else {
            return;
        };
        if self.maker_filter != Some(maker.id) {
            self.remember_page(row_provider_filter_key(row), row.id.clone());
            self.set_maker_filter(Some(maker.id));
        }
    }

    fn restore_page(&mut self, page: ModelPage) {
        self.view = page.view;
        self.sort = page.sort;
        self.query = page.query;
        if page.maker.is_some() {
            self.set_maker_filter(page.maker);
        } else {
            self.set_provider_filter(page.provider);
        }
        self.search_origin = page.search_origin;
        self.slash_search = page.slash_search;
        let (key, id) = page.anchor;
        let selected = {
            let rows = self.visible_model_rows();
            rows.iter()
                .position(|row| row.id == id && row_provider_identity(row) == key.as_deref())
                .or_else(|| {
                    self.custom_model_row()
                        .filter(|(model, route)| {
                            model == &id && Some(route.key.as_str()) == key.as_deref()
                        })
                        .map(|_| rows.len())
                })
        };
        if let Some(index) = selected {
            self.selected_model_idx = index;
            self.select_effort_for_current_model();
        }
    }

    pub(super) fn back_page(&mut self) {
        if let Some(page) = self.history.pop() {
            self.restore_page(page);
        } else if self.in_page() {
            self.clear_pages();
        }
    }

    pub(super) fn models_root(&mut self) {
        if let Some(page) = std::mem::take(&mut self.history).into_iter().next()
            && page.provider.is_none()
            && page.maker.is_none()
        {
            self.restore_page(page);
        } else {
            // A picker opened directly on a provider has no saved Models page.
            // Its local search and sort belong to that page, not the catalog.
            self.query.clear();
            self.sort = None;
            self.clear_pages();
        }
    }
}
