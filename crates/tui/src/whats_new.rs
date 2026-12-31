use codewhale_commands::debug::change::{
    count_changelog_entries, extract_changelog_section_by_version,
};
use codewhale_localization::{Locale, MessageId, tr};

pub(crate) const BUNDLED_CHANGELOG: &str = include_str!("../CHANGELOG.md");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatsNewNotice {
    pub version: String,
    pub updated: String,
    pub counts: Option<String>,
    /// The summary paragraph of every release from the one this copy last
    /// ran (exclusive) up to this one, newest first.
    pub summary: Option<String>,
    pub notes: String,
    pub url: String,
    headline_template: String,
    locale: Locale,
    previous: Option<String>,
}

impl WhatsNewNotice {
    #[must_use]
    pub fn for_version(locale: Locale, version: &str) -> Self {
        Self::for_change(locale, None, version)
    }

    /// The notice for moving from `previous` to `version`, rolling up the
    /// summaries of any releases skipped in between.
    #[must_use]
    pub fn for_change(locale: Locale, previous: Option<&str>, version: &str) -> Self {
        let summary = rolled_up_summary(locale, BUNDLED_CHANGELOG, previous, version);
        let section = extract_changelog_section_by_version(BUNDLED_CHANGELOG, version);
        let counts = section
            .as_deref()
            .and_then(|section| change_counts(locale, section));
        let url = release_notes_url(locale, section.is_some().then_some(version));
        Self {
            version: version.to_string(),
            locale,
            previous: previous.map(str::to_owned),
            updated: tr(locale, MessageId::UpdateWhatsNewUpdated).replace("{version}", version),
            counts,
            summary,
            notes: tr(locale, MessageId::UpdateWhatsNewNotes).replace("{url}", &url),
            url,
            headline_template: tr(locale, MessageId::UpdateWhatsNewHeadline).into_owned(),
        }
    }

    pub(crate) fn localized(&self, locale: Locale) -> std::borrow::Cow<'_, Self> {
        if locale == self.locale {
            std::borrow::Cow::Borrowed(self)
        } else {
            std::borrow::Cow::Owned(Self::for_change(
                locale,
                self.previous.as_deref(),
                &self.version,
            ))
        }
    }

    #[must_use]
    pub fn headline(&self) -> String {
        if let Some(summary) = &self.summary {
            return self
                .headline_template
                .replace("{updated}", &self.updated)
                .replace("{counts}", summary);
        }
        match &self.counts {
            Some(counts) => self
                .headline_template
                .replace("{updated}", &self.updated)
                .replace("{counts}", counts),
            None => self.updated.clone(),
        }
    }

    #[must_use]
    pub fn notes_with_command(&self) -> String {
        format!("{} · /change {}", self.notes, self.version)
    }

    #[must_use]
    pub fn plain_text(&self) -> String {
        format!("{}\n{}", self.headline(), self.notes)
    }
}

fn version_key(version: &str) -> Option<(u64, u64, u64)> {
    let core = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    Some((
        parts.next()??,
        parts.next()??,
        parts.next().flatten().unwrap_or(0),
    ))
}

fn rolled_up_summary(
    locale: Locale,
    changelog: &str,
    previous: Option<&str>,
    current: &str,
) -> Option<String> {
    let current_key = version_key(current)?;
    let floor = previous.and_then(version_key);
    if floor.is_some_and(|from| from >= current_key) {
        return None;
    }
    let skipped = changelog
        .lines()
        .filter_map(|line| line.strip_prefix("## [")?.split(']').next())
        .filter(|version| {
            version_key(version)
                .is_some_and(|key| key < current_key && floor.is_some_and(|from| key > from))
        });
    let summary = |version: &str| -> Option<String> {
        match version_key(version)? {
            (0, 10, 7) => return Some(tr(locale, MessageId::UpdateSummary0107).into_owned()),
            (0, 10, 6) => return Some(tr(locale, MessageId::UpdateSummary0106).into_owned()),
            _ if locale != Locale::En => return None,
            _ => {}
        }
        let section = extract_changelog_section_by_version(changelog, version)?;
        let paragraph = section
            .lines()
            .skip_while(|line| line.starts_with("## ") || line.trim().is_empty())
            .take_while(|line| !line.starts_with("### ") && !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        (!paragraph.trim().is_empty()).then(|| paragraph.trim().to_string())
    };
    let counts_for = |version: &str| {
        let section = extract_changelog_section_by_version(changelog, version)?;
        change_counts(locale, &section)
    };
    let mut earlier = skipped
        .filter_map(|version| {
            if let Some(text) = summary(version) {
                return Some(text);
            }
            counts_for(version).map(|counts| format!("{version} · {counts}"))
        })
        .peekable();
    let latest = summary(current).or_else(|| {
        earlier.peek()?;
        counts_for(current)
    })?;
    Some(
        std::iter::once(latest)
            .chain(earlier)
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn change_counts(locale: Locale, section: &str) -> Option<String> {
    Some(count_changelog_entries(section))
        .filter(|counts| counts.features + counts.fixes + counts.other > 0)
        .map(|counts| {
            tr(locale, MessageId::UpdateWhatsNewCounts)
                .replace(
                    "{features}",
                    &count_phrase(
                        locale,
                        counts.features,
                        MessageId::UpdateWhatsNewFeatureSingular,
                        MessageId::UpdateWhatsNewFeaturesPlural,
                    ),
                )
                .replace(
                    "{fixes}",
                    &count_phrase(
                        locale,
                        counts.fixes,
                        MessageId::UpdateWhatsNewFixSingular,
                        MessageId::UpdateWhatsNewFixesPlural,
                    ),
                )
                .replace(
                    "{other}",
                    &count_phrase(
                        locale,
                        counts.other,
                        MessageId::UpdateWhatsNewOtherSingular,
                        MessageId::UpdateWhatsNewOtherPlural,
                    ),
                )
        })
}

fn count_phrase(locale: Locale, count: usize, one: MessageId, many: MessageId) -> String {
    if count == 1 {
        tr(locale, one).into_owned()
    } else {
        tr(locale, many).replace("{count}", &count.to_string())
    }
}

#[must_use]
pub fn release_notes_url(locale: Locale, version: Option<&str>) -> String {
    let site_locale =
        codewhale_command_contract::navigation::public_site_locale_segment(locale.tag());
    codewhale_release::autoupdate::changelog_url_for_locale(site_locale, version)
}

pub(crate) fn take_after_update(locale: Locale, show: bool) -> Option<WhatsNewNotice> {
    let home = codewhale_config::codewhale_home().ok()?;
    let outcome = codewhale_release::record_launch(&home, env!("CARGO_PKG_VERSION"));
    if let Some(record_error) = outcome.record_error {
        tracing::debug!(error = %record_error, "could not persist the last-launch record");
    }
    let change = outcome.change.filter(|_| show)?;
    Some(WhatsNewNotice::for_change(
        locale,
        Some(&change.previous),
        &change.current,
    ))
}

#[must_use]
pub fn plain_cli_notice(update_table: Option<&toml::Value>) -> Option<String> {
    let show = update_table
        .cloned()
        .and_then(|table| {
            table
                .try_into::<codewhale_runtime::config::UpdateConfig>()
                .ok()
        })
        .unwrap_or_default()
        .show_whats_new;
    let settings = codewhale_runtime::settings::Settings::load_read_only().unwrap_or_default();
    let locale = codewhale_localization::resolve_locale(&settings.locale);
    take_after_update(locale, show).map(|notice| notice.plain_text())
}

#[cfg(test)]
mod tests {
    use super::{Locale, rolled_up_summary};

    const CHANGELOG: &str = "## [Unreleased]\n\n## [0.10.5] - 2026-12-01\n\nFive is here.\n\n### Fixed\n\n- A.\n\n## [0.10.4] - 2026-11-20\n\nFour is here.\n\n### Fixed\n\n- B.\n\n## [0.10.3] - 2026-11-01\n\nThree is here.\n";

    #[test]
    fn whats_new_untranslated_releases_use_local_counts_without_english_prose() {
        assert_eq!(
            rolled_up_summary(Locale::Ja, CHANGELOG, None, "0.10.5"),
            None
        );
        let notice = super::WhatsNewNotice::for_version(Locale::Fr, "0.10.5");
        assert!(notice.summary.is_none());
        assert!(
            notice
                .headline()
                .contains(notice.counts.as_deref().unwrap())
        );
        let notice = super::WhatsNewNotice::for_change(Locale::ZhHans, Some("0.10.6"), "v0.10.7");
        assert_eq!(notice.summary.unwrap().lines().count(), 1);
        assert!(rolled_up_summary(Locale::Fr, CHANGELOG, Some("0.10.5"), "0.10.8").is_none());
    }

    #[test]
    fn whats_new_keeps_localized_counts_for_skipped_untranslated_versions() {
        let notice = super::WhatsNewNotice::for_change(Locale::Fr, Some("0.10.4"), "0.10.7");
        let older = super::WhatsNewNotice::for_version(Locale::Fr, "0.10.5");
        let summary = notice.summary.unwrap();
        assert_eq!(summary.lines().count(), 3);
        assert!(summary.ends_with(&format!("0.10.5 · {}", older.counts.unwrap())));
    }

    #[test]
    fn whats_new_rolls_up_skipped_release_summaries() {
        assert_eq!(
            rolled_up_summary(Locale::En, CHANGELOG, Some("0.10.3"), "0.10.5").as_deref(),
            Some("Five is here.\nFour is here.")
        );
        assert_eq!(
            rolled_up_summary(Locale::En, CHANGELOG, None, "0.10.4").as_deref(),
            Some("Four is here.")
        );
    }
}
