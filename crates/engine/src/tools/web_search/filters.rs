use crate::tools::web::contract::{Recency, SearchQuery};

/// The recency and locale knobs an adapter forwards to its backend.
///
/// Recency is rounded *up* to the backend's nearest window (day, week, month,
/// year), so `recency = 10` days asks for the last month: results are never
/// cut tighter than requested, but may be older than asked. Locale is a BCP 47
/// style tag (`en`, `en-US`, `de_DE`); each backend takes the part it accepts.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct QueryFilters<'a> {
    pub(super) recency: Option<Recency>,
    pub(super) locale: Option<&'a str>,
    pub(super) prepared: Option<&'a PreparedFilters>,
}

impl<'a> QueryFilters<'a> {
    pub(super) fn of(query: &'a SearchQuery) -> Self {
        Self {
            prepared: None,
            recency: query.recency,
            locale: query
                .locale
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty()),
        }
    }

    /// `day` / `week` / `month` / `year`, rounded up from the request.
    pub(super) fn window(self) -> Option<&'a str> {
        if let Some(prepared) = self.prepared {
            return prepared.window.as_deref();
        }
        self.recency.map(|recency| match recency.days() {
            0..=1 => "day",
            2..=7 => "week",
            8..=31 => "month",
            _ => "year",
        })
    }

    /// Lowercase language subtag (`en` from `en-US`).
    pub(super) fn language(self) -> Option<String> {
        if let Some(prepared) = self.prepared {
            return prepared.language.clone();
        }
        let language = self.locale?.split(['-', '_']).next()?;
        (matches!(language.len(), 2 | 3) && language.chars().all(|ch| ch.is_ascii_alphabetic()))
            .then(|| language.to_ascii_lowercase())
    }

    /// Two-letter region subtag, uppercase (`US` from `en-US`).
    pub(super) fn region(self) -> Option<String> {
        if let Some(prepared) = self.prepared {
            return prepared.region.clone();
        }
        let region = self.locale?.split(['-', '_']).nth(1)?;
        (region.len() == 2 && region.chars().all(|ch| ch.is_ascii_alphabetic()))
            .then(|| region.to_ascii_uppercase())
    }
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PreparedFilters {
    pub(super) kind: String,
    pub(super) window: Option<String>,
    pub(super) language: Option<String>,
    pub(super) region: Option<String>,
}
