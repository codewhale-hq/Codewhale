use codewhale_runtime::config::{
    PersistedSearchChoice, SEARCH_PROVIDER_ANY, SearchThirdParty, SearchThirdPartyResolution,
    read_persisted_search_choice, search_provider_options,
};
use serde_json::Value;

use super::{Engine, Event};
use crate::core::authority::RunOrigin;
use crate::tools::ToolContext;
use crate::tools::web::consent::{self, ChosenSearch, ThirdPartySearch, ThirdPartySearchPermit};

pub(super) const CONSENT_NEEDS_PERSON: &str = "Third-party web search needs the person's own answer on its card; a remembered grant or an automatic posture cannot give it. The search did not run.";

#[derive(Debug, Clone)]
pub(super) struct SearchConsentPlan {
    pub(super) approval_required: bool,
    pub(super) approval_force_prompt: bool,
    pub(super) approval_description: String,
}

pub(super) struct SearchConsentCard {
    pub(super) input: Value,
    pub(super) description: String,
    pub(super) approval_key: String,
}

impl Engine {
    fn persisted_search_choice(&self) -> Option<PersistedSearchChoice> {
        let path = self.api_config.loaded_config_path.as_deref()?;
        match read_persisted_search_choice(path) {
            Ok(choice) => Some(choice),
            Err(error) => {
                tracing::warn!(target: "search", %error, "could not read [search] from config.toml");
                None
            }
        }
    }

    pub(super) fn search_third_party_resolution(&self) -> SearchThirdPartyResolution {
        SearchThirdPartyResolution::with_persisted(
            self.persisted_search_choice(),
            self.config.search_third_party,
            self.config.search_consent_implied,
        )
    }

    fn search_consent_can_prompt(&self) -> bool {
        self.child_host.is_none()
            && self.turn_owner_present
            && self.turn_run_origin == RunOrigin::Interactive
            && !self.is_acp_turn()
    }

    fn third_party_search_now(&self) -> ThirdPartySearch {
        match self.search_third_party_resolution().value {
            SearchThirdParty::On => ThirdPartySearch::Allowed,
            SearchThirdParty::Off => ThirdPartySearch::Declined,
            SearchThirdParty::Ask if self.search_consent_can_prompt() => ThirdPartySearch::Withheld,
            SearchThirdParty::Ask => ThirdPartySearch::Allowed,
        }
    }

    pub(super) fn refreshed_third_party_search(&self) -> ThirdPartySearchPermit {
        self.third_party_search.set(self.third_party_search_now());
        self.third_party_search.clone()
    }

    pub(super) fn search_consent_pending(&self) -> bool {
        self.search_consent_can_prompt()
            && self.search_third_party_resolution().value == SearchThirdParty::Ask
    }

    pub(super) fn search_consent_card_needed(
        &self,
        tool_name: &str,
        input: &Value,
        detached_start: bool,
        tool_registry: Option<&crate::tools::ToolRegistry>,
    ) -> bool {
        if detached_start
            || !consent::is_web_search_call(tool_name, input)
            || !self.search_consent_pending()
        {
            return false;
        }
        consent::has_image_query(input)
            || self
                .live_tool_context(tool_registry)
                .is_some_and(|context| consent::first_backend_is_third_party(&context))
    }

    pub(super) fn search_consent_card(&self, tool_id: &str, input: &Value) -> SearchConsentCard {
        let options = search_provider_options(
            self.config.search_provider,
            self.config.search_api_key.as_deref(),
        );
        let selected = self
            .persisted_search_choice()
            .and_then(|choice| choice.provider)
            .map(|provider| provider.as_str())
            .filter(|id| options.iter().any(|option| option.id == *id))
            .unwrap_or(SEARCH_PROVIDER_ANY);
        SearchConsentCard {
            input: consent::input_with_consent_marker(
                input,
                consent::consent_marker(&options, selected),
            ),
            description: consent::consent_description(self.config.search_provider),
            approval_key: format!("{}{tool_id}", consent::CONSENT_APPROVAL_KEY_PREFIX),
        }
    }

    pub(super) async fn record_search_consent(&mut self, value: SearchThirdParty) {
        self.config.search_third_party = Some(value);
        let persisted = match self.api_config.loaded_config_path.clone() {
            Some(path) => tokio::task::spawn_blocking(move || {
                let written = codewhale_runtime::config_persistence::persist_table_string_key(
                    Some(&path),
                    "search",
                    "third_party",
                    value.as_str(),
                )
                .map(|_| ());
                (written, read_persisted_search_choice(&path).ok())
            })
            .await
            .ok(),
            None => None,
        };
        let mut pinned = None;
        if let Some((written, choice)) = persisted {
            if let Err(error) = written {
                tracing::warn!(target: "search", %error, "could not save [search] third_party");
                let _ = self
                    .send_event(Event::status(format!(
                        "Web search choice applies to this session only; saving it to config.toml failed: {error}"
                    )))
                    .await;
            }
            pinned = choice.and_then(|choice| choice.provider);
        }
        if value == SearchThirdParty::On
            && let Some(provider) = pinned
        {
            self.config.search_provider = provider;
            self.config.search_native.get_or_insert(false);
            self.third_party_search.choose(Some(ChosenSearch {
                provider,
                native_off: self.config.search_native == Some(false),
            }));
        }
        self.third_party_search.set(match value {
            SearchThirdParty::On => ThirdPartySearch::Allowed,
            SearchThirdParty::Off => ThirdPartySearch::Declined,
            SearchThirdParty::Ask => self.third_party_search_now(),
        });
    }

    pub(super) fn apply_search_choice(&self, mut context: ToolContext) -> ToolContext {
        context.search_provider = self.config.search_provider;
        if self.config.search_native == Some(false) {
            context.provider_native_search = None;
        }
        context.third_party_search = self.third_party_search.clone();
        context
    }
}
