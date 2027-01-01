use codewhale_config::ProviderKind;
use codewhale_config::catalog::CatalogSource;
use codewhale_engine::provider_readiness::ResolvedProviderReadiness;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_util::utils::format_context_window;

use super::{
    DefaultSection, ExternalAgentRowInfo, ModelListView, ModelPickerPurpose, ModelPickerRow,
    ModelPickerView, ModelSortColumn, PickerPricing, SupportState, external_agent_order,
};
use crate::tui::views::setup_window::{Table, TableRow, Tone, sentence_case};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowNeed {
    Key,
    SignIn,
    Check,
    OtherSignIn,
    Settings,
    NotListed,
    StalePin,
}

impl RowNeed {
    pub(super) fn of(
        readiness: &ResolvedProviderReadiness,
        provider: Option<ProviderKind>,
    ) -> Option<Self> {
        if readiness.can_attempt() {
            return None;
        }
        Some(match readiness {
            ResolvedProviderReadiness::MissingKey => Self::Key,
            ResolvedProviderReadiness::ExternalConsentPendingSelection
                if provider.is_some_and(|provider| provider != ProviderKind::OpenaiCodex) =>
            {
                Self::OtherSignIn
            }
            ResolvedProviderReadiness::MissingLogin
            | ResolvedProviderReadiness::ExternalConsentPendingSelection => Self::SignIn,
            ResolvedProviderReadiness::ConnectionCheckedModelUnchecked => Self::Check,
            _ => Self::Settings,
        })
    }

    pub(super) fn row_words(self) -> MessageId {
        match self {
            Self::Key => MessageId::ProviderRowAddKey,
            Self::SignIn => MessageId::ProviderRowSignIn,
            Self::OtherSignIn => MessageId::ProviderRowOtherSignIn,
            Self::Check => MessageId::ModelPickerRowUnchecked,
            Self::Settings => MessageId::ProviderRowCheckSettings,
            Self::NotListed | Self::StalePin => MessageId::ModelPickerRowNotListed,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct PaneRow {
    pub(super) primary: String,
    pub(super) route: String,
    pub(super) maker: String,
    pub(super) agent: bool,
    pub(super) context: String,
    pub(super) price: String,
    pub(super) wide: String,
    pub(super) note: String,
    pub(super) keep_note: bool,
    pub(super) updated: Option<String>,
    pub(super) group: Option<String>,
    pub(super) active: bool,
    pub(super) locked: bool,
    pub(super) dim: bool,
}

pub(super) fn group_header_before(rows: &[PaneRow], index: usize) -> bool {
    rows[index].group.as_deref().is_some_and(|group| {
        !group.trim().is_empty()
            && rows
                .get(index.wrapping_sub(1))
                .is_none_or(|previous| previous.group.as_deref() != Some(group))
    })
}

pub(super) fn table_of(rows: &[PaneRow]) -> Table {
    Table::new(
        rows.iter()
            .enumerate()
            .map(|(index, row)| TableRow {
                heading: group_header_before(rows, index)
                    .then(|| row.group.clone())
                    .flatten(),
                name_tone: if row.locked || row.dim {
                    Tone::Muted
                } else {
                    Tone::Normal
                },
                cells: vec![
                    row.route.clone(),
                    row.maker.clone(),
                    row.context.clone(),
                    row.price.clone(),
                ],
                cell_is_name: !row.agent,
                wide: row.wide.clone(),
                note: row.note.clone(),
                keep_note: row.keep_note,
                ..TableRow::new(row.primary.as_str())
            })
            .collect(),
    )
}

fn format_price_cell(label: &str) -> Option<(String, String)> {
    let (rates, currency) = label.split_once(" per Mtok")?;
    let (input, output) = rates.split_once(" / ")?;
    Some((input.to_string(), format!("{output}{currency}")))
}

pub(super) fn agent_is_missing(agent: &ExternalAgentRowInfo) -> bool {
    external_agent_order(agent).0 == 2
}

pub(super) fn agent_state_words(locale: Locale, agent: &ExternalAgentRowInfo) -> String {
    let id = if agent.runnable {
        MessageId::SetupReportReady
    } else if agent.needs_update {
        MessageId::ModelPickerAgentNeedsUpdate
    } else if agent_is_missing(agent) {
        MessageId::ExtensionsStateNotInstalled
    } else {
        MessageId::ModelPickerExternalAgentNotReady
    };
    sentence_case(&tr(locale, id))
}

pub(super) fn context_cell(locale: Locale, row: &ModelPickerRow) -> String {
    let Some(size) = row
        .metadata
        .context_window
        .map(|tokens| format_context_window(u64::from(tokens)))
    else {
        return String::new();
    };
    if row.metadata.context_window_override {
        tr(locale, MessageId::ModelPickerContextOverride).replace("{size}", &size)
    } else if row.metadata.context_window_unverified
        || row.metadata.source == Some(CatalogSource::ConfigOverride)
    {
        format!("~{size}")
    } else {
        size
    }
}

pub(super) fn price_cell(locale: Locale, row: &ModelPickerRow) -> String {
    match &row.metadata.pricing {
        PickerPricing::Known(price) => format_price_cell(price)
            .map(|(input, output)| format!("{input} / {output}"))
            .unwrap_or_default(),
        _ if matches!(
            row.provider,
            Some(ProviderKind::Ollama | ProviderKind::Sglang | ProviderKind::Vllm)
        ) =>
        {
            sentence_case(&tr(locale, MessageId::ModelPriceLocal))
        }
        _ => String::new(),
    }
}

fn not_listed_words(locale: Locale, row: &ModelPickerRow) -> Option<String> {
    let not_listed = row.not_listed.as_ref()?;
    Some(format!(
        "{}.",
        sentence_case(
            &tr(locale, MessageId::ModelPickerNotListed)
                .replace("{provider}", &not_listed.provider)
                .replace("{date}", &not_listed.checked)
        )
    ))
}

pub(super) fn model_facts(
    locale: Locale,
    row: &ModelPickerRow,
    updated: Option<&str>,
) -> Vec<String> {
    let words = |id| tr(locale, id).into_owned();
    let metadata = &row.metadata;
    let mut facts = Vec::new();
    if metadata.source == Some(CatalogSource::ConfigOverride) {
        facts.push(words(MessageId::ModelPickerUserDeclared));
    }
    facts.extend(not_listed_words(locale, row));
    if metadata.context_window_override {
        let size = format_context_window(u64::from(metadata.context_window.unwrap_or(0)));
        facts.push(words(MessageId::ModelPickerContextSet).replace("{size}", &size));
    } else if metadata.context_window_unverified {
        facts.push(words(MessageId::ModelPickerContextGuess));
    }
    match &metadata.pricing {
        PickerPricing::Known(price) => {
            if let Some((input, output)) = format_price_cell(price) {
                facts.push(
                    words(MessageId::ModelPickerPriceWords)
                        .replace("{input}", &input)
                        .replace("{output}", &output),
                );
            }
        }
        PickerPricing::Status(_) => {
            facts.push(format!(
                "{}.",
                sentence_case(&words(MessageId::ModelPriceUnknown))
            ));
        }
        PickerPricing::Unavailable | PickerPricing::Unknown => {}
    }
    if metadata.tool_calls == Some(false) {
        facts.push(words(MessageId::ModelPickerNoTools));
    }
    match metadata.vision {
        SupportState::Supported => facts.push(words(MessageId::ModelPickerReadsImages)),
        SupportState::Unsupported => facts.push(words(MessageId::ModelPickerTextOnly)),
        SupportState::Unknown => {}
    }
    if let Some(output) = metadata
        .max_output
        .filter(|_| !metadata.max_output_unverified)
    {
        facts.push(
            words(MessageId::ModelPickerMaxOutput)
                .replace("{size}", &format_context_window(u64::from(output))),
        );
    }
    if let Some(updated) = updated {
        facts.push(format!("{updated}."));
    }
    facts
}

impl ModelPickerView {
    pub(super) fn row_group(
        &self,
        row: &ModelPickerRow,
        pinned: bool,
        route: &str,
        sections: bool,
        agents_first: bool,
    ) -> Option<String> {
        let words = |id| Some(tr(self.locale, id).into_owned());
        if let Some(sort) = self.sort {
            return match sort.column {
                ModelSortColumn::Provider => Some(route.to_string()),
                ModelSortColumn::Maker => row
                    .metadata
                    .maker
                    .as_ref()
                    .map(|maker| maker.name.to_owned()),
                _ => None,
            };
        }
        if !self.query.trim().is_empty() {
            return match &row.external_agent {
                Some(_) => words(MessageId::ModelPickerSectionExternalAgents),
                None if agents_first => words(MessageId::ModelPickerSectionMore),
                None => None,
            };
        }
        match self.view {
            ModelListView::Configured if sections => match row.default_rank?.0 {
                DefaultSection::Current if self.is_startup_row(row) => {
                    words(MessageId::ModelPickerSectionInUseStartup)
                }
                DefaultSection::Current => words(MessageId::ModelPickerSectionInUse),
                DefaultSection::Pinned
                | DefaultSection::Recent
                | DefaultSection::ProviderDefault => words(MessageId::ModelPickerYourModels),
                DefaultSection::ExternalAgent => words(MessageId::ModelPickerSectionExternalAgents),
                DefaultSection::Roster => words(MessageId::ModelPickerSectionMore),
            },
            ModelListView::Catalog => match &row.external_agent {
                Some(agent) if agent_is_missing(agent) => {
                    words(MessageId::ModelPickerSectionMissingAgents)
                }
                Some(_) => words(MessageId::ModelPickerSectionExternalAgents),
                None if pinned || row.provider.is_none() => words(MessageId::ModelPickerYourModels),
                None => Some(route.to_string()),
            },
            _ => None,
        }
    }

    pub(super) fn is_startup_row(&self, row: &ModelPickerRow) -> bool {
        self.purpose == ModelPickerPurpose::Session
            && row.external_agent.is_none()
            && self
                .startup_route
                .as_ref()
                .is_some_and(|(provider, model)| {
                    row.id == *model
                        && match super::row_provider_identity(row) {
                            Some(identity) => identity == provider,
                            None => model == "auto",
                        }
                })
    }

    pub(super) fn row_note(
        &self,
        row: &ModelPickerRow,
        active: bool,
        pin_label: Option<String>,
        under_in_use_heading: bool,
    ) -> (String, bool) {
        let words = |id| tr(self.locale, id).into_owned();
        if row.external_agent.is_none()
            && let Some(need) = row.need
        {
            return (sentence_case(&words(need.row_words())), true);
        }
        let in_use = active && !under_in_use_heading;
        let startup = !active && self.is_startup_row(row);
        let notes: Vec<String> = [
            in_use.then(|| words(MessageId::ModelPickerRowInUse)),
            pin_label,
            startup.then(|| words(MessageId::ModelPickerRowStartup)),
        ]
        .into_iter()
        .flatten()
        .take(2)
        .collect();
        (sentence_case(&notes.join(" · ")), in_use || startup)
    }

    pub(super) fn agent_block_reason(&self, agent: &ExternalAgentRowInfo) -> String {
        let trimmed = |text: &Option<String>| {
            text.as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        let mut detail = trimmed(&agent.reason).unwrap_or_else(|| {
            tr(self.locale, MessageId::ModelPickerExternalAgentNotReady).into_owned()
        });
        if agent.needs_update
            && let Some(upgrade) = trimmed(&agent.upgrade)
            && !detail.contains(&upgrade)
        {
            detail.push_str(&format!(" · {upgrade}"));
        } else if agent.state == "not_installed"
            && !agent.website.trim().is_empty()
            && !detail.contains(agent.website.trim())
        {
            detail.push_str(&format!(" · {}", agent.website.trim()));
        } else if agent.state == "installed"
            && !agent.needs_update
            && agent.reason_code.as_deref() != Some("adapter_missing")
            && let Some(login) = trimmed(&agent.login)
            && !detail.contains(&login)
        {
            let sign_in = tr(self.locale, MessageId::ModelPickerExternalAgentSignInHint)
                .replace("{command}", &login);
            detail.push_str(&format!(" · {sign_in}"));
        }
        if detail.starts_with(agent.agent_name.as_str()) {
            return detail;
        }
        tr(
            self.locale,
            MessageId::ModelPickerExternalAgentBlockedNotice,
        )
        .replace("{agent}", &agent.agent_name)
        .replace("{reason}", &detail)
    }

    pub(super) fn blocked_custom_row(&self) -> Option<ModelPickerRow> {
        let (model, identity) = self.custom_model_row()?;
        self.blocked_custom(model, identity)
    }

    pub(super) fn blocked_custom(
        &self,
        model: String,
        identity: codewhale_runtime::config::ProviderIdentity,
    ) -> Option<ModelPickerRow> {
        let readiness = codewhale_engine::provider_readiness::resolve_for_model(
            &self.route_config,
            &identity,
            &model,
            &self.provider_health,
        );
        let need = RowNeed::of(&readiness, Some(identity.provider))?;
        Some(ModelPickerRow {
            id: model,
            provider: Some(identity.provider),
            provider_identity: Some(identity.key.to_string()),
            admitted_identity: Some(identity),
            route_selection: None,
            hint: String::new(),
            metadata: super::EffectivePickerMetadata::default(),
            selectable: false,
            blocked_reason: Some(readiness.label().into_owned()),
            need: Some(need),
            default_rank: None,
            credentialed: false,
            not_listed: None,
            external_agent: None,
        })
    }

    pub(super) fn block_reason(&self, row: &ModelPickerRow) -> String {
        let words = |id| tr(self.locale, id).into_owned();
        let provider = row
            .provider
            .map(|_| super::row_provider_label(row).to_string())
            .or_else(|| {
                row.admitted_identity.as_ref().map(|identity| {
                    identity
                        .compatibility()
                        .map_or(identity.key.to_string(), |known| known.label.to_string())
                })
            })
            .unwrap_or_else(|| row.id.clone());
        match row.need.unwrap_or(RowNeed::Settings) {
            RowNeed::Key => words(MessageId::ModelPickerNeedsKey).replace("{provider}", &provider),
            RowNeed::SignIn => {
                words(MessageId::ModelPickerNeedsSignIn).replace("{provider}", &provider)
            }
            RowNeed::OtherSignIn => {
                words(MessageId::ModelPickerOtherSignIn).replace("{provider}", &provider)
            }
            RowNeed::Check => words(MessageId::ProviderWordsAnswered),
            RowNeed::StalePin => words(MessageId::ModelPickerStalePin).replace(
                "{key}",
                if self.query.is_empty() {
                    "Shift+P"
                } else {
                    "Ctrl+P"
                },
            ),
            RowNeed::NotListed | RowNeed::Settings => not_listed_words(self.locale, row)
                .unwrap_or_else(|| {
                    let reason = row
                        .blocked_reason
                        .clone()
                        .unwrap_or_else(|| words(MessageId::ProviderRowCheckSettings));
                    let mut why = words(MessageId::ModelPickerExternalAgentBlockedNotice)
                        .replace("{agent}", &provider)
                        .replace("{reason}", reason.trim_end_matches('.'));
                    why.push('.');
                    why
                }),
        }
    }

    pub(super) fn setup_command_words(&self, row: &ModelPickerRow) -> String {
        let route = super::row_provider_identity(row).unwrap_or("");
        tr(self.locale, MessageId::ModelPickerFixElsewhere)
            .replace("{command}", format!("/connect {route}").trim_end())
    }

    fn blocked_words(&self, row: &ModelPickerRow) -> String {
        let why = self.block_reason(row);
        let press = |id, key| tr(self.locale, id).replace("{key}", key);
        let fix = match row.need {
            Some(RowNeed::StalePin | RowNeed::OtherSignIn) => return why,
            Some(RowNeed::NotListed) => press(MessageId::ModelPickerFixRefresh, "Ctrl+R"),
            _ if self.opens_setup(row) => press(MessageId::ModelPickerFixHere, "Enter"),
            _ => self.setup_command_words(row),
        };
        format!("{why} {fix}")
    }

    pub(super) fn opens_setup(&self, row: &ModelPickerRow) -> bool {
        self.purpose == ModelPickerPurpose::Session
            && row.admitted_identity.as_ref().is_some_and(|identity| {
                self.route_config.verify_provider_identity(identity).is_ok()
            })
    }

    pub(super) fn highlighted_words(&self, selectable: bool) -> Option<String> {
        let words = |id| tr(self.locale, id).into_owned();
        let rows = self.visible_model_rows();
        let Some(row) = rows.get(self.selected_model_idx) else {
            return match self.blocked_custom_row() {
                Some(row) => Some(self.blocked_words(&row)),
                None => self
                    .custom_model_row()
                    .map(|_| words(MessageId::ModelPickerCustomRow)),
            };
        };
        let pin = super::pin_for_row(&self.pinned_models, row).map(|pin| {
            let label = pin
                .label
                .clone()
                .unwrap_or_else(|| words(MessageId::ModelPickerPinnedChip));
            format!("{}.", sentence_case(&label))
        });
        if let Some(agent) = &row.external_agent {
            if !agent.runnable {
                return Some(self.agent_block_reason(agent));
            }
            let mut about =
                words(MessageId::ModelPickerAgentWords).replace("{agent}", &agent.agent_name);
            if let Some(count) = agent.cached_model_count.filter(|count| *count > 1) {
                about.push_str(&format!(
                    " {}.",
                    words(MessageId::ProviderModelCount).replace("{count}", &count.to_string())
                ));
            }
            if !agent.thinking_levels.is_empty() {
                about.push_str(&format!(
                    " {}: {}.",
                    tr(self.locale, MessageId::ModelPickerThinking),
                    agent.thinking_levels.join(", ")
                ));
            }
            return Some(about);
        }
        if !selectable {
            let mut why = self.blocked_words(row);
            if let Some(pin) = pin.filter(|_| row.need != Some(RowNeed::StalePin)) {
                why.push(' ');
                why.push_str(&pin);
            }
            return Some(why);
        }
        let mut facts = Vec::from_iter(pin);
        if row.provider.is_none() {
            facts.extend((self.purpose == ModelPickerPurpose::Session).then(|| row.hint.clone()));
        } else {
            let updated = self.projection.borrow().as_ref().and_then(|projection| {
                projection
                    .rows
                    .get(self.selected_model_idx)
                    .and_then(|row| row.updated.clone())
            });
            facts.extend(model_facts(self.locale, row, updated.as_deref()));
        }
        if self.is_startup_row(row) {
            facts.push(words(MessageId::ModelPickerStartupWords));
        }
        (!facts.is_empty()).then(|| facts.join(" "))
    }
}
