use super::browser_sign_in::KeySource;
use super::*;
use crate::tui::views::setup_window::{
    SetupField, SetupNotice, SetupRow, SetupSearch, SetupText, SetupWindow, Tone,
};

const SHOW_EVERY_ROW: usize = usize::MAX;

#[derive(Default)]
pub(super) struct SetupScreen {
    notice: Option<SetupNotice>,
    shown_in_window: Option<String>,
    pub(super) more_help: bool,
}

impl SetupScreen {
    pub(super) fn note_shown(&mut self, reason: &str) {
        self.shown_in_window = Some(reason.to_string());
    }
}

impl ProviderPickerView {
    pub(crate) fn show_setup_notice(&mut self, notice: Option<SetupNotice>) {
        self.setup_screen.notice = notice.filter(|notice| {
            !self
                .setup_screen
                .shown_in_window
                .as_ref()
                .is_some_and(|shown| shown.starts_with(&notice.text))
        });
    }

    pub(crate) fn uses_setup_window(&self) -> bool {
        match self.stage {
            Stage::List => self.onboarding_mode,
            Stage::SubscriptionAuthChoice
            | Stage::ChatgptAuthChoice
            | Stage::ChatgptSignOutConfirm
            | Stage::KeySourceChoice
            | Stage::BrowserSignIn
            | Stage::KeyEntry
            | Stage::ModelPick
            | Stage::PlanTier
            | Stage::StepfunBillingRoute => true,
            Stage::ExternalConsentChoice
            | Stage::ExternalConsentConfirm
            | Stage::ExternalConsentRevokeConfirm
            | Stage::CustomForm => false,
        }
    }

    pub(super) fn setup_window(&self, shelf: Option<&shelf::ProviderShelf>) -> Option<SetupWindow> {
        if !self.uses_setup_window() {
            return None;
        }
        let window = match self.stage {
            Stage::List => return Some(self.provider_list_window(shelf)),
            Stage::SubscriptionAuthChoice => self.subscription_window(),
            Stage::ChatgptAuthChoice => self.chatgpt_window(),
            Stage::ChatgptSignOutConfirm => self.chatgpt_sign_out_window(),
            Stage::KeySourceChoice => self.key_source_window(),
            Stage::BrowserSignIn => self.browser_sign_in_window()?,
            Stage::KeyEntry => self.key_entry_window(),
            Stage::ModelPick => self.model_pick_window(),
            Stage::PlanTier => self.plan_tier_window(),
            Stage::StepfunBillingRoute => self.stepfun_window(),
            Stage::ExternalConsentChoice
            | Stage::ExternalConsentConfirm
            | Stage::ExternalConsentRevokeConfirm
            | Stage::CustomForm => return None,
        };
        let row = self.rows.get(self.selected_idx)?;
        let logo = crate::tui::graphics::provider_logo(&row.provider_id, &row.display_name, 8, 4);
        Some(window.logo(logo.show(crate::tui::graphics::logo_show())))
    }

    pub(super) fn render_setup_window(
        &self,
        window: &SetupWindow,
        area: Rect,
        buf: &mut Buffer,
        shelf: Option<shelf::ProviderShelf>,
    ) {
        let hits = window.render(area, buf);
        if let (Some(cards), Some(slot)) = (shelf, hits.shelf) {
            self.paint_shelf(
                cards,
                slot,
                hits.options.first().map(|(rect, _)| *rect),
                buf,
            );
            return;
        }
        *self.key_page_hitbox.borrow_mut() = hits.link;
        match self.stage {
            Stage::List => {
                let (toggle, rows): (Vec<_>, Vec<_>) = hits
                    .rows
                    .into_iter()
                    .partition(|(_, id)| *id == SHOW_EVERY_ROW);
                *self.toggle_row_hitbox.borrow_mut() = toggle.first().map(|(rect, _)| *rect);
                *self.list_row_hitboxes.borrow_mut() = rows;
            }
            Stage::ModelPick => *self.model_row_hitboxes.borrow_mut() = hits.rows,
            Stage::KeyEntry | Stage::BrowserSignIn => {}
            _ => {
                *self.choice_row_hitboxes.borrow_mut() = hits
                    .rows
                    .into_iter()
                    .map(|(rect, id)| {
                        (
                            rect,
                            char::from_digit(u32::try_from(id + 1).unwrap_or(1), 10).unwrap_or('1'),
                        )
                    })
                    .collect();
            }
        }
    }

    pub(super) fn problem_notice(&self) -> Option<&SetupNotice> {
        self.setup_screen
            .notice
            .as_ref()
            .filter(|notice| notice.is_problem())
    }

    pub(super) fn busy_text(&self, words: String) -> SetupText {
        let mark = if crate::tui::color_compat::ascii_safe_enabled() {
            "* "
        } else {
            "◐ "
        };
        SetupText::new(Tone::Muted, mark).then(Tone::Normal, words)
    }

    pub(super) fn choice_actions(&self) -> Vec<ActionHint> {
        vec![
            ActionHint::new("Enter", self.tr(MessageId::SetupActionContinue)),
            ActionHint::new("↑↓/1-2", self.tr(MessageId::ProviderExternalActionChoose)),
            ActionHint::new("Esc", self.tr(MessageId::SetupActionBack)),
        ]
    }

    pub(super) fn choice_rows<const N: usize>(
        &self,
        choices: [(String, String); N],
        selected: usize,
    ) -> Vec<SetupRow> {
        let mut rows = Vec::with_capacity(N * 2);
        for (index, (name, detail)) in choices.into_iter().enumerate() {
            let key = char::from_digit(u32::try_from(index + 1).unwrap_or(1), 10).unwrap_or('1');
            if index > 0 && !detail.is_empty() {
                rows.push(SetupRow::blank());
            }
            let row = SetupRow::choice(index, name, index == selected)
                .detail(detail)
                .hovered(self.hovered_choice == Some(key));
            rows.push(if N > 1 {
                row.lead(key.to_string())
            } else {
                row
            });
        }
        rows
    }

    fn choice_window<const N: usize>(
        &self,
        title: Cow<'static, str>,
        intro: Vec<Cow<'static, str>>,
        choices: [(String, String); N],
        selected: usize,
        actions: Vec<ActionHint>,
    ) -> SetupWindow {
        let mut window = SetupWindow::new(title);
        window.notice(self.problem_notice());
        for line in intro {
            window.text(SetupText::new(Tone::Muted, line));
        }
        window.gap();
        window.list(self.choice_rows(choices, selected));
        window.actions(actions);
        window
    }

    fn subscription_window(&self) -> SetupWindow {
        if self.selected_provider() == ProviderKind::Mistral {
            return self.choice_window(
                "Mistral".into(),
                vec![],
                [
                    (
                        self.tr(MessageId::KeyEntryTitle)
                            .replace("{provider}", "Mistral"),
                        String::new(),
                    ),
                    (
                        format!("Mistral Vibe · {}", self.tr(MessageId::LaunchNewSession)),
                        self.tr(MessageId::ModelPickerExternalAgentRunnableHint)
                            .into_owned(),
                    ),
                ],
                usize::from(self.subscription_auth_choice == SubscriptionAuthChoice::Account),
                self.choice_actions(),
            );
        }
        let mut actions = self.choice_actions();
        if self.selected_provider() == ProviderKind::Xai {
            actions.insert(
                2,
                ActionHint::new("E", self.tr(MessageId::ProviderExternalActionReuseGrok)),
            );
        }
        self.choice_window(
            self.tr(MessageId::XaiAuthChoiceTitle),
            vec![self.tr(MessageId::XaiAuthChoiceIntro)],
            [
                (
                    self.tr(MessageId::XaiAuthChoiceApiKeyOption).into_owned(),
                    String::new(),
                ),
                (
                    self.tr(MessageId::XaiAuthChoiceDeviceOAuthOption)
                        .into_owned(),
                    String::new(),
                ),
            ],
            usize::from(self.subscription_auth_choice == SubscriptionAuthChoice::Account),
            actions,
        )
    }

    fn chatgpt_status(&self) -> Cow<'static, str> {
        match &self.rows[self.selected_idx].key_place {
            list_view::KeyPlace::SignedIn(Some(account)) if !account.trim().is_empty() => {
                Cow::Owned(
                    self.tr(MessageId::ProviderWordsSignedInAs)
                        .replace("{account}", account.trim()),
                )
            }
            _ => self.tr(MessageId::ProviderWordsSignedIn),
        }
    }

    fn chatgpt_window(&self) -> SetupWindow {
        if self.chatgpt_signed_in() {
            return self.choice_window(
                self.tr(MessageId::ChatgptAuthChoiceTitle),
                vec![
                    self.chatgpt_status(),
                    self.tr(MessageId::ChatgptAuthChoiceIntro),
                ],
                [
                    (
                        self.tr(MessageId::ChatgptAuthChoiceUseOption).into_owned(),
                        String::new(),
                    ),
                    (
                        self.tr(MessageId::ChatgptAuthChoiceSwitchOption)
                            .into_owned(),
                        String::new(),
                    ),
                    (
                        self.tr(MessageId::ChatgptAuthChoiceReauthorizeOption)
                            .into_owned(),
                        String::new(),
                    ),
                    (
                        self.tr(MessageId::ChatgptAuthChoiceSignOutOption)
                            .into_owned(),
                        String::new(),
                    ),
                ],
                self.chatgpt_choice.min(3),
                vec![
                    ActionHint::new("Enter", self.tr(MessageId::SetupActionContinue)),
                    ActionHint::new("↑↓/1-4", self.tr(MessageId::ProviderExternalActionChoose)),
                    ActionHint::new("Esc", self.tr(MessageId::SetupActionBack)),
                ],
            );
        }
        self.choice_window(
            self.tr(MessageId::ChatgptAuthChoiceTitle),
            vec![self.tr(MessageId::ChatgptAuthChoiceIntro)],
            [(
                self.tr(MessageId::ChatgptAuthChoicePkceOption).into_owned(),
                String::new(),
            )],
            0,
            vec![
                ActionHint::new("Enter", self.tr(MessageId::SetupActionContinue)),
                ActionHint::new("Esc", self.tr(MessageId::SetupActionBack)),
            ],
        )
    }

    fn chatgpt_sign_out_window(&self) -> SetupWindow {
        self.choice_window(
            self.tr(MessageId::ChatgptSignOutConfirmTitle),
            vec![
                self.chatgpt_status(),
                self.tr(MessageId::ChatgptSignOutConfirmBody),
            ],
            [
                (
                    self.tr(MessageId::ChatgptSignOutKeep).into_owned(),
                    String::new(),
                ),
                (
                    self.tr(MessageId::ChatgptSignOutAction).into_owned(),
                    String::new(),
                ),
            ],
            usize::from(self.chatgpt_sign_out_selected),
            self.choice_actions(),
        )
    }

    fn plan_tier_window(&self) -> SetupWindow {
        self.choice_window(
            "Kimi Code plan tier".into(),
            vec![
                "Kimi Code plan limits determine the context window used for k3.".into(),
                "Choose the tier you actually have; the safe floor is selected by default.".into(),
            ],
            [
                ("262K context (safe default)".into(), String::new()),
                (
                    "1M context (only with an eligible plan)".into(),
                    String::new(),
                ),
            ],
            usize::from(self.kimi_code_plan_tier == KimiCodePlanTier::OneMillion),
            vec![
                ActionHint::new("Enter", self.tr(MessageId::ModelPickUse)),
                ActionHint::new("↑↓/1-2", self.tr(MessageId::ProviderExternalActionChoose)),
                ActionHint::new("Esc", self.tr(MessageId::SetupActionBack)),
            ],
        )
    }

    fn stepfun_window(&self) -> SetupWindow {
        self.choice_window(
            self.tr(MessageId::StepfunBillingRouteTitle),
            vec![self.tr(MessageId::StepfunBillingRouteIntro)],
            [
                (
                    self.tr(MessageId::StepfunBillingRoutePaygOption)
                        .into_owned(),
                    StepfunBillingRoute::PayAsYouGo.base_url().to_string(),
                ),
                (
                    self.tr(MessageId::StepfunBillingRoutePlanOption)
                        .into_owned(),
                    StepfunBillingRoute::StepPlan.base_url().to_string(),
                ),
            ],
            usize::from(self.stepfun_billing_route == StepfunBillingRoute::StepPlan),
            self.choice_actions(),
        )
    }

    fn key_source_window(&self) -> SetupWindow {
        let mut window =
            SetupWindow::new(self.for_provider(MessageId::KeyEntryTitle)).aside(self.key_step(1));
        window.notice(self.problem_notice());
        window.text(SetupText::new(
            Tone::Normal,
            self.for_provider(MessageId::KeySourceQuestion),
        ));
        if let Some(note) = self.existing_key_note() {
            window.text(SetupText::new(Tone::Muted, note));
        }
        window.gap();
        window.list(self.choice_rows(
            [
                (
                    self.tr(MessageId::KeySourcePaste).into_owned(),
                    String::new(),
                ),
                (
                    self.tr(MessageId::KeySourceBrowser).into_owned(),
                    self.for_provider(MessageId::KeySourceBrowserDetail),
                ),
            ],
            usize::from(self.key_source == KeySource::Browser),
        ));
        window.actions(self.choice_actions());
        window
    }

    fn provider_list_actions(&self, cards: bool) -> Vec<ActionHint> {
        if self.connection_check.is_some() {
            return vec![self.cancel_check_action()];
        }
        let enter = if self.toggle_row_selected {
            MessageId::PickerActionBrowseAll
        } else if self.rows[self.selected_idx].is_custom_placeholder() {
            MessageId::PickerActionCustom
        } else if self.selected_provider() == ProviderKind::OpenaiCodex && !self.chatgpt_signed_in()
        {
            MessageId::ProviderRowSignIn
        } else if !self.selected_route_allows_setup() {
            MessageId::PickerActionUnavailable
        } else if self.selected_has_key() && !self.selected_credential_rejected() {
            MessageId::PickerActionApply
        } else if self.chatgpt_signed_in() || self.offers_subscription_choice() {
            MessageId::ProviderExternalActionChoose
        } else {
            MessageId::PickerActionSetKey
        };
        let leave = if self.query.is_empty() {
            MessageId::OnboardActionBack
        } else {
            MessageId::PickerActionClear
        };
        vec![
            ActionHint::new("Enter", self.tr(enter)),
            ActionHint::new(
                if cards { "↑↓←→" } else { "↑↓" },
                self.tr(MessageId::PickerActionMove),
            ),
            ActionHint::new("Esc", self.tr(leave)),
        ]
    }

    fn provider_list_window(&self, shelf: Option<&shelf::ProviderShelf>) -> SetupWindow {
        let mut window = if shelf.is_some() {
            SetupWindow::browse(self.onboarding_title())
        } else {
            SetupWindow::new(self.onboarding_title())
        };
        window.notice(self.setup_screen.notice.as_ref());
        let filtered = self.filtered_rows();
        let searching = self.search_mode || !self.query.trim().is_empty();
        window.field(SetupField {
            mark: "/".to_string(),
            typed: self.query.clone(),
            resting: self
                .tr(MessageId::ProviderSearchPrompt)
                .replace("{count}", &self.rows.len().to_string()),
            resting_tone: Tone::Muted,
            aside: if self.query.trim().is_empty() || shelf.is_some() {
                String::new()
            } else {
                format!("{}/{}", filtered.len(), self.rows.len())
            },
            refused: false,
        });
        if let Some(words) = self.connection_check_words() {
            window.text(words);
        }
        window.gap();
        window.actions(self.provider_list_actions(shelf.is_some()));
        if let Some(cards) = shelf {
            self.add_shelf(&mut window, cards, 0);
            return window;
        }
        if filtered.is_empty() {
            let (title, hint) = if searching {
                (
                    MessageId::ProviderNoMatchesTitle,
                    MessageId::ProviderNoMatchesHint,
                )
            } else {
                (
                    MessageId::ProviderNoConfiguredTitle,
                    MessageId::ProviderNoConfiguredHint,
                )
            };
            window.text(SetupText::new(Tone::Normal, self.tr(title)));
            window.text(SetupText::new(Tone::Muted, self.tr(hint)));
            return window;
        }
        let sections = !searching && self.view == ProviderListView::Catalog;
        let mut shown_heading = None;
        let mut rows = Vec::with_capacity(filtered.len() + 6);
        for (idx, row) in filtered {
            let heading = if row.is_configured {
                MessageId::ProviderTabConfigured
            } else if suggested_provider_rank(&row.provider_id).is_some() {
                MessageId::ProviderSectionSuggested
            } else {
                MessageId::ProviderSectionAvailable
            };
            if sections && shown_heading != Some(heading) {
                if shown_heading.is_some() {
                    rows.push(SetupRow::blank());
                }
                shown_heading = Some(heading);
                rows.push(SetupRow::heading(self.tr(heading)));
            }
            let tone = if row.needs_attention() {
                Tone::Error
            } else {
                Tone::Muted
            };
            rows.push(
                SetupRow::choice(
                    idx,
                    row.display_name.as_str(),
                    !self.toggle_row_selected && idx == self.selected_idx,
                )
                .logo(crate::tui::graphics::provider_logo(
                    &row.provider_id,
                    &row.display_name,
                    2,
                    1,
                ))
                .status(tone, row.list_row_hint(self.locale, self.view))
                .hovered(self.hovered_list_idx == Some(idx)),
            );
        }
        let hidden = self.hidden_catalog_provider_count();
        if hidden > 0 {
            rows.push(SetupRow::blank());
            rows.push(
                SetupRow::choice(
                    SHOW_EVERY_ROW,
                    self.tr(MessageId::ProviderShowEvery),
                    self.toggle_row_selected,
                )
                .name_tone(Tone::Accent)
                .status(
                    Tone::Muted,
                    self.tr(MessageId::ProviderShowEveryCount)
                        .replace("{more}", &hidden.to_string()),
                ),
            );
        }
        window.list(rows);
        window
    }

    fn model_pick_intro(&self) -> SetupText {
        if self.model_pick_connection_checked {
            SetupText::new(Tone::Success, "✓ ").then(
                Tone::Muted,
                self.for_provider(MessageId::ModelPickKeyAccepted),
            )
        } else if self.pending_api_key.is_some() {
            SetupText::new(
                Tone::Muted,
                self.for_provider(MessageId::ProviderKeyNotCheckable),
            )
        } else {
            SetupText::new(
                Tone::Muted,
                self.rows[self.selected_idx].display_name.as_str(),
            )
        }
    }

    fn price_in_words(&self, label: &str) -> String {
        if let Some(price) = label.strip_suffix(" · user estimate") {
            return self
                .tr(MessageId::ModelPriceUserEstimate)
                .replace("{price}", &self.price_in_words(price));
        }
        if let Some(price) = label
            .strip_suffix(" per 1M")
            .or_else(|| label.strip_suffix(" per Mtok"))
        {
            return match price
                .strip_prefix("in ")
                .and_then(|rates| rates.split_once(" · out "))
            {
                Some((input, output)) => self
                    .tr(MessageId::ModelPriceInOut)
                    .replace("{input}", input)
                    .replace("{output}", output),
                None => self
                    .tr(MessageId::ModelPricePerMillion)
                    .replace("{price}", price),
            };
        }
        let id = match label {
            "local" => MessageId::ModelPriceLocal,
            "plan" => MessageId::ModelPricePlan,
            "credits" => MessageId::ModelPriceCredits,
            "pay-as-you-go" => MessageId::ModelPricePayAsYouGo,
            "price unknown" | "unknown" => MessageId::ModelPriceUnknown,
            _ => return label.to_string(),
        };
        self.tr(id).into_owned()
    }

    fn model_pick_window(&self) -> SetupWindow {
        let mut window =
            SetupWindow::new(self.tr(MessageId::ModelPickTitle)).aside(self.key_step(2));
        let back = ActionHint::new("Esc", self.tr(MessageId::SetupActionBack));
        if self.model_options.is_empty() {
            window.text(SetupText::new(
                Tone::Normal,
                self.tr(MessageId::ProviderNoModelsRetry),
            ));
            window.actions(vec![back]);
            return window;
        }
        window.notice(self.problem_notice());
        window.text(self.model_pick_intro());
        if self.key_has_narrower_scope {
            window.text(SetupText::new(
                Tone::Warning,
                self.for_provider(MessageId::BrowserSignInNarrowerScope),
            ));
        }
        window.gap();
        let row = &self.rows[self.selected_idx];
        let query = &self.model_search.query;
        let matches = self.matching_model_indices();
        let searching = !query.is_empty();
        window.search(SetupSearch {
            typed: query.clone(),
            resting: self.tr(MessageId::ModelPickerSearch).into_owned(),
            found: if searching {
                self.tr(MessageId::PickerMatches)
                    .replace("{count}", &matches.len().to_string())
            } else {
                String::new()
            },
            listening: true,
            tabs: Vec::new(),
        });
        let back = if searching {
            ActionHint::new("Esc", self.tr(MessageId::PickerActionClearSearch))
        } else {
            back
        };
        if matches.is_empty() {
            window.text(SetupText::new(
                Tone::Muted,
                self.tr(MessageId::RouteNoModelMatch)
                    .replace("{query}", query)
                    .replace("{key}", "Esc"),
            ));
            window.actions(vec![back]);
            return window;
        }
        window.list(
            matches
                .into_iter()
                .map(|idx| {
                    let model = &self.model_options[idx];
                    let price = self.price_in_words(&configured_model_cost_label(
                        &self.route_config,
                        row,
                        model,
                    ));
                    let status = if row.default_route.logical_model.eq_ignore_ascii_case(model) {
                        self.tr(MessageId::ModelPickDefaultPrice)
                            .replace("{price}", &price)
                    } else {
                        price
                    };
                    SetupRow::choice(idx, model.as_str(), idx == self.model_selected_idx)
                        .status(Tone::Muted, status)
                        .hovered(self.hovered_model_idx == Some(idx))
                })
                .collect(),
        );
        window.gap();
        window.text(
            SetupText::new(
                Tone::Muted,
                self.tr(MessageId::ModelPickDefaultHint)
                    .replace("{command}", "/model"),
            )
            .if_room(),
        );
        window.actions(vec![
            ActionHint::new(
                "Enter",
                self.tr(if self.selected_kimi_code_k3() {
                    MessageId::SetupActionContinue
                } else {
                    MessageId::ModelPickUse
                }),
            ),
            ActionHint::new("↑↓", self.tr(MessageId::PickerActionMove)),
            back,
        ]);
        window
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_config::ProviderKind;
    use codewhale_runtime::config::Config;

    #[test]
    fn prices_use_the_language_on_screen() {
        let mut picker = ProviderPickerView::new_for_onboarding(
            ProviderKind::Deepseek,
            None,
            &Config::default(),
            None,
        );
        for (label, english, chinese) in [
            ("local", "local", "本地"),
            ("plan", "plan", "套餐"),
            ("price unknown", "price unknown", "价格未知"),
            (
                "$0.30/$1.20 per 1M",
                "$0.30/$1.20 per 1M",
                "每百万 token $0.30/$1.20",
            ),
            (
                "in $0.30 · out $1.20 per 1M",
                "in $0.30 · out $1.20 per 1M",
                "每百万 token 输入 $0.30 · 输出 $1.20",
            ),
            (
                "$0.30 / $1.20 per Mtok · user estimate",
                "$0.30 / $1.20 per 1M · user estimate",
                "每百万 token $0.30 / $1.20 · 用户估算",
            ),
            ("MiMo token plan", "MiMo token plan", "MiMo token plan"),
        ] {
            picker.locale = Locale::En;
            assert_eq!(picker.price_in_words(label), english);
            picker.locale = Locale::ZhHans;
            assert_eq!(picker.price_in_words(label), chinese);
        }
    }
}
