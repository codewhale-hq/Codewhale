use super::*;
use crate::tui::provider_picker::list_view::KeyPlace;

impl ProviderDashboardRow {
    /// One short state per row. The details view already
    /// carries the credential, endpoint, protocol, capabilities, reasoning and
    /// model facts, so repeating them on every row of a forty-provider list
    /// was pure noise — founder live-test: "the missing key etc etc stuff is
    /// soooooo busy and it doesn't need to be at all".
    pub(super) fn list_row_hint(
        &self,
        locale: Locale,
        view: ProviderListView,
    ) -> Cow<'static, str> {
        if self.is_custom_placeholder() {
            return tr(locale, MessageId::ProviderRowAddEndpoint);
        }
        if view == ProviderListView::Local {
            return Cow::Owned(format!(
                "{} · {}",
                tr(locale, MessageId::ProviderCategoryLocal),
                self.default_route.logical_model
            ));
        }
        if matches!(self.readiness, ResolvedProviderReadiness::SavedUnchecked)
            && let KeyPlace::SignedIn(Some(account)) = &self.key_place
            && !account.trim().is_empty()
        {
            return Cow::Owned(format!(
                "{} · {}",
                tr(locale, MessageId::ProviderRowSignedIn),
                account.trim()
            ));
        }
        let id = match self.readiness {
            ResolvedProviderReadiness::MissingKey if self.provider == ProviderKind::Mistral => {
                return Cow::Owned(format!(
                    "Mistral Vibe / {}",
                    tr(locale, MessageId::ProviderRowAddKey)
                ));
            }
            ResolvedProviderReadiness::MissingKey => MessageId::ProviderRowAddKey,
            ResolvedProviderReadiness::MissingLogin => MessageId::ProviderRowSignIn,
            ResolvedProviderReadiness::ExternalConsentPendingSelection
                if self.provider == ProviderKind::OpenaiCodex =>
            {
                MessageId::ProviderRowSignIn
            }
            ResolvedProviderReadiness::ExternalConsentPendingSelection => {
                MessageId::ProviderRowOtherSignIn
            }
            ResolvedProviderReadiness::SavedUnchecked
                if matches!(self.key_place, list_view::KeyPlace::SignedIn(_)) =>
            {
                MessageId::ProviderRowSignedIn
            }
            ResolvedProviderReadiness::SavedUnchecked => MessageId::ProviderRowKeySaved,
            ResolvedProviderReadiness::ImportedTokenUnchecked => MessageId::ProviderRowSignedIn,
            ResolvedProviderReadiness::NoAuthUnchecked
            | ResolvedProviderReadiness::LocalUnchecked => MessageId::ProviderRowNoKeyNeeded,
            ResolvedProviderReadiness::Ready
            | ResolvedProviderReadiness::ConnectionCheckedModelUnchecked => {
                MessageId::ExtensionsStateConnected
            }
            ResolvedProviderReadiness::SavedLastCheckFailed { .. } => {
                MessageId::ProviderRowCheckFailed
            }
            ResolvedProviderReadiness::InvalidRoute => MessageId::ProviderRowCheckSettings,
            ResolvedProviderReadiness::Legacy => return self.readiness.label(),
        };
        tr(locale, id)
    }

    pub(super) fn needs_attention(&self) -> bool {
        matches!(
            self.readiness,
            ResolvedProviderReadiness::SavedLastCheckFailed { .. }
                | ResolvedProviderReadiness::InvalidRoute
        )
    }

    pub(super) fn earlier_hint_words(&self) -> &'static str {
        match self.readiness {
            _ if self.is_custom_placeholder() => "needs endpoint",
            ResolvedProviderReadiness::MissingKey => "needs key",
            ResolvedProviderReadiness::MissingLogin => "needs sign-in",
            ResolvedProviderReadiness::LocalUnchecked => "local",
            _ => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    fn render(picker: &ProviderPickerView, width: u16, height: u16) -> Buffer {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        buf
    }

    fn row_text(buf: &Buffer, row: Rect) -> String {
        row.positions()
            .map(|position| buf[position].symbol())
            .collect()
    }

    fn row_uses(buf: &Buffer, row: Rect, color: Color) -> bool {
        row.positions().any(|position| buf[position].fg == color)
    }

    fn state_ink(buf: &Buffer, row: Rect, state: &str) -> (Color, Modifier) {
        for y in row.top()..row.bottom() {
            let line = row_text(
                buf,
                Rect {
                    y,
                    height: 1,
                    ..row
                },
            );
            if let Some(start) = line.find(state) {
                let column = u16::try_from(line[..start].chars().count()).unwrap();
                let cell = &buf[(row.left() + column, y)];
                return (cell.fg, cell.modifier);
            }
        }
        panic!("{state}: {}", row_text(buf, row));
    }

    fn deepseek_row(picker: &mut ProviderPickerView) -> &mut ProviderDashboardRow {
        picker
            .rows
            .iter_mut()
            .find(|row| row.provider == ProviderKind::Deepseek)
            .expect("DeepSeek row")
    }

    fn failed() -> ResolvedProviderReadiness {
        ResolvedProviderReadiness::SavedLastCheckFailed {
            category: codewhale_error_taxonomy::ErrorCategory::Authentication,
            message: "credential rejected".to_string(),
        }
    }

    #[test]
    fn providers_that_are_not_set_up_never_look_like_errors() {
        let config = Config::default();
        let setup =
            ProviderPickerView::new_for_onboarding(ProviderKind::Deepseek, None, &config, None);
        let mut everyday = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        everyday.view = ProviderListView::Catalog;
        everyday.show_all_providers = true;
        for picker in [setup, everyday] {
            let buf = render(&picker, 120, 60);
            let rows = picker.list_row_hitboxes.borrow().clone();
            assert!(!rows.is_empty());
            for (rect, idx) in rows {
                let row = &picker.rows[idx];
                if row.needs_attention() {
                    continue;
                }
                let text = row_text(&buf, rect);
                assert!(!row_uses(&buf, rect, palette::STATUS_ERROR), "{text}");
                assert!(!row_uses(&buf, rect, palette::STATUS_WARNING), "{text}");
                for old in ["not checked", "default-only", "needs key", "needs sign-in"] {
                    assert!(!text.contains(old), "{text}");
                }
            }
        }
    }

    #[test]
    fn a_failed_check_stays_visible_in_words_and_colour() {
        let config = Config::default();
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &config);
        picker.view = ProviderListView::Catalog;
        let row = deepseek_row(&mut picker);
        row.is_configured = true;
        row.is_active = false;
        row.readiness = failed();
        let buf = render(&picker, 120, 40);
        let (rect, _) = *picker
            .list_row_hitboxes
            .borrow()
            .iter()
            .find(|(_, idx)| picker.rows[*idx].provider == ProviderKind::Deepseek)
            .expect("visible DeepSeek row");
        let text = row_text(&buf, rect);
        assert!(text.contains("Last check failed"), "{text}");
        let failed_ink = state_ink(&buf, rect, "Last check failed");
        deepseek_row(&mut picker).readiness = ResolvedProviderReadiness::SavedUnchecked;
        let buf = render(&picker, 120, 40);
        assert_ne!(failed_ink, state_ink(&buf, rect, "Key saved"), "{text}");
    }

    #[test]
    fn a_row_with_a_wrong_setting_never_claims_a_check_ran() {
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        let row = deepseek_row(&mut picker);
        row.is_active = false;
        for (readiness, words) in [
            (
                ResolvedProviderReadiness::InvalidRoute,
                "check its settings",
            ),
            (failed(), "last check failed"),
        ] {
            row.readiness = readiness;
            assert!(row.needs_attention());
            assert_eq!(
                row.list_row_hint(Locale::En, ProviderListView::Catalog),
                words
            );
        }
    }

    #[test]
    fn row_state_reads_in_plain_words() {
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        let row = deepseek_row(&mut picker);
        for (readiness, expected) in [
            (ResolvedProviderReadiness::MissingKey, "add a key"),
            (ResolvedProviderReadiness::MissingLogin, "sign in"),
            (
                ResolvedProviderReadiness::ExternalConsentPendingSelection,
                "another app's sign-in",
            ),
            (ResolvedProviderReadiness::SavedUnchecked, "key saved"),
            (
                ResolvedProviderReadiness::ImportedTokenUnchecked,
                "signed in",
            ),
            (ResolvedProviderReadiness::NoAuthUnchecked, "no key needed"),
            (ResolvedProviderReadiness::LocalUnchecked, "no key needed"),
            (ResolvedProviderReadiness::Ready, "connected"),
            (failed(), "last check failed"),
            (
                ResolvedProviderReadiness::InvalidRoute,
                "check its settings",
            ),
        ] {
            row.readiness = readiness;
            for view in [ProviderListView::Configured, ProviderListView::Catalog] {
                assert_eq!(row.list_row_hint(Locale::En, view), expected);
            }
        }
    }

    #[test]
    fn an_account_sign_in_is_never_called_a_saved_key() {
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        let row = deepseek_row(&mut picker);
        row.readiness = ResolvedProviderReadiness::SavedUnchecked;
        row.key_place = list_view::KeyPlace::SignedIn(None);
        assert_eq!(
            row.list_row_hint(Locale::En, ProviderListView::Catalog),
            "signed in"
        );
    }

    #[test]
    fn earlier_words_still_find_rows() {
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default());
        let row = deepseek_row(&mut picker);
        let view = ProviderListView::Catalog;
        row.readiness = ResolvedProviderReadiness::MissingKey;
        assert!(row.matches_query("needs key", Locale::En, view));
        assert!(row.matches_query("add a key", Locale::En, view));
        assert!(row.matches_query("needs key", Locale::De, view));
        row.readiness = ResolvedProviderReadiness::MissingLogin;
        assert!(row.matches_query("needs sign-in", Locale::En, view));
        row.readiness = ResolvedProviderReadiness::Ready;
        assert!(!row.matches_query("needs key", Locale::En, view));
    }

    #[test]
    fn row_state_is_translated() {
        let mut picker = ProviderPickerView::new(ProviderKind::Deepseek, &Config::default())
            .with_locale(Locale::De);
        picker.view = ProviderListView::Catalog;
        picker.show_all_providers = true;
        deepseek_row(&mut picker).readiness = ResolvedProviderReadiness::MissingKey;
        picker.selected_idx = picker
            .rows
            .iter()
            .position(|row| row.provider == ProviderKind::Deepseek)
            .expect("DeepSeek row");
        let buf = render(&picker, 120, 60);
        let (rect, _) = *picker
            .list_row_hitboxes
            .borrow()
            .iter()
            .find(|(_, idx)| *idx == picker.selected_idx)
            .expect("visible DeepSeek row");
        let text = row_text(&buf, rect);
        assert!(text.contains("Schlüssel hinzufügen"), "{text}");
        assert!(!text.contains("add a key"), "{text}");
    }
}
