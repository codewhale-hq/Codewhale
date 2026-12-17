use codewhale_runtime::config::{
    PersistedSearchChoice, SEARCH_PROVIDER_ANY, SearchProvider, SearchThirdParty,
    SearchThirdPartyResolution, SearchThirdPartySource, read_persisted_search_choice,
    search_provider_options,
};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

use super::approval::ApprovalResult;
use super::{Engine, Event};
use crate::approval_log::ApprovalDecider;
use crate::core::authority::RunOrigin;
use crate::tools::ToolContext;
use crate::tools::spec::{ToolError, ToolResult};
use crate::tools::web::consent::{self, ChosenSearch, ThirdPartySearch, ThirdPartySearchPermit};

pub(super) const CONSENT_NEEDS_PERSON: &str = "Third-party web search needs the person's own answer on its card; a remembered grant or an automatic posture cannot give it. The search did not run.";

pub(super) struct SearchConsentCard {
    pub(super) id: String,
    pub(super) input: Value,
    pub(super) description: String,
    pub(super) approval_key: String,
}

pub(super) enum SearchConsentStep {
    Enabled,
    Answered(Result<ToolResult, ToolError>),
    Steered,
}

impl super::EngineConfig {
    pub(super) fn pin_search_provider(&mut self, provider: SearchProvider) {
        if self.search_provider != provider {
            self.search_api_key = None;
            self.search_provider = provider;
        }
        self.search_native.get_or_insert(false);
    }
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
        let persisted = self.persisted_search_choice();
        if let Some(value) = self.search_third_party_unsaved
            && persisted.is_none_or(|choice| {
                matches!(choice.third_party, None | Some(SearchThirdParty::Ask))
            })
        {
            return SearchThirdPartyResolution {
                value,
                source: SearchThirdPartySource::Config,
            };
        }
        SearchThirdPartyResolution::with_persisted(
            persisted,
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

    fn parent_third_party_search(&self) -> Option<ThirdPartySearch> {
        self.child_host
            .as_ref()
            .map(|child| child.authority.runtime.context.third_party_search.get())
    }

    fn third_party_search_now(&self) -> ThirdPartySearch {
        match self.search_third_party_resolution().value {
            SearchThirdParty::On => ThirdPartySearch::Allowed,
            SearchThirdParty::Off => ThirdPartySearch::Declined,
            SearchThirdParty::Ask if self.search_consent_can_prompt() => {
                self.search_consent_held.store(true, Ordering::SeqCst);
                ThirdPartySearch::Withheld
            }
            SearchThirdParty::Ask => self.parent_third_party_search().unwrap_or(
                if self.search_consent_held.load(Ordering::SeqCst) {
                    ThirdPartySearch::Withheld
                } else {
                    ThirdPartySearch::Allowed
                },
            ),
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
        let provider = if consent::searches_only_images(input) {
            SearchProvider::DuckDuckGo
        } else {
            self.config.search_provider
        };
        let id = consent::consent_approval_id(tool_id);
        SearchConsentCard {
            input: consent::input_with_consent_marker(
                input,
                consent::consent_marker(&options, selected),
            ),
            description: consent::consent_description(provider),
            approval_key: id.clone(),
            id,
        }
    }

    pub(super) async fn ask_search_consent(
        &mut self,
        tool_id: &str,
        tool_name: &str,
        input: &Value,
        description_prefix: &str,
        withdraw: Option<&tokio_util::sync::CancellationToken>,
    ) -> SearchConsentStep {
        let card = self.search_consent_card(tool_id, input);
        super::tool_execution::emit_tool_audit(json!({
            "event": "tool.approval_required",
            "tool_id": card.id.clone(),
            "tool_name": tool_name,
            "search_consent": true,
        }))
        .await;
        let event = Event::ApprovalRequired {
            publication: None,
            id: card.id.clone(),
            tool_name: tool_name.to_string(),
            input: card.input,
            description: format!("{description_prefix}{}", card.description),
            approval_key: card.approval_key.clone(),
            approval_grouping_key: card.approval_key,
            intent_summary: None,
            approval_force_prompt: true,
        };
        let answer = self
            .request_tool_approval_until(&card.id, tool_name, event, withdraw)
            .await;
        let (decision, step) = match answer {
            Ok(ApprovalResult::Approved(ApprovalDecider::User)) => {
                self.record_search_consent(SearchThirdParty::On).await;
                ("approved", SearchConsentStep::Enabled)
            }
            Ok(ApprovalResult::Denied(ApprovalDecider::User)) => {
                self.record_search_consent(SearchThirdParty::Off).await;
                (
                    "denied",
                    SearchConsentStep::Answered(Ok(ToolResult::success(consent::DECLINED_MESSAGE))),
                )
            }
            Ok(
                ApprovalResult::Approved(_)
                | ApprovalResult::Denied(_)
                | ApprovalResult::RetryWithPolicy(_),
            ) => (
                "refused",
                SearchConsentStep::Answered(Err(ToolError::permission_denied(
                    CONSENT_NEEDS_PERSON,
                ))),
            ),
            Ok(ApprovalResult::TimedOut) => (
                "timeout",
                SearchConsentStep::Answered(Err(super::turn_loop::approval_timed_out_error(
                    tool_name,
                ))),
            ),
            Ok(ApprovalResult::Steered) => ("cancelled", SearchConsentStep::Steered),
            Err(error) => ("cancelled", SearchConsentStep::Answered(Err(error))),
        };
        super::tool_execution::emit_tool_audit(json!({
            "event": "tool.approval_decision",
            "tool_id": consent::consent_approval_id(tool_id),
            "tool_name": tool_name,
            "decision": decision,
            "search_consent": true,
        }))
        .await;
        step
    }

    pub(super) async fn record_search_consent(&mut self, value: SearchThirdParty) {
        self.config.search_third_party = Some(value);
        #[cfg(any(test, feature = "test-support"))]
        let ticket = crate::test_support::env_scope_ticket();
        let permit = self.third_party_search.clone();
        let native_off = self.config.search_native != Some(true);
        let persisted = match self.api_config.loaded_config_path.clone() {
            Some(path) => tokio::task::spawn_blocking(move || {
                #[cfg(any(test, feature = "test-support"))]
                let _membership = crate::test_support::join_env_scope(ticket);
                let choice = read_persisted_search_choice(&path).ok();
                if value == SearchThirdParty::On
                    && let Some(provider) = choice.and_then(|choice| choice.provider)
                {
                    permit.choose(Some(ChosenSearch {
                        provider,
                        native_off,
                    }));
                }
                let written = codewhale_runtime::config_persistence::persist_table_string_key(
                    Some(&path),
                    "search",
                    "third_party",
                    value.as_str(),
                )
                .map(|_| ());
                (written, choice)
            })
            .await
            .ok(),
            None => None,
        };
        let (saved, pinned) = match persisted {
            Some((written, choice)) => (written, choice.and_then(|choice| choice.provider)),
            None if self.api_config.loaded_config_path.is_some() => {
                (Err(anyhow::anyhow!("the save task did not finish")), None)
            }
            None => (Ok(()), None),
        };
        self.search_third_party_unsaved = None;
        if let Err(error) = saved {
            tracing::warn!(target: "search", %error, "could not save [search] third_party");
            self.search_third_party_unsaved = Some(value);
            let _ = self
                .send_event(Event::status(format!(
                    "Web search choice applies to this session only; saving it to config.toml failed: {error}"
                )))
                .await;
        }
        if value == SearchThirdParty::On
            && let Some(provider) = pinned
        {
            self.config.pin_search_provider(provider);
        }
        self.third_party_search.set(match value {
            SearchThirdParty::On => ThirdPartySearch::Allowed,
            SearchThirdParty::Off => ThirdPartySearch::Declined,
            SearchThirdParty::Ask => self.third_party_search_now(),
        });
    }

    pub(super) fn apply_search_choice(&self, mut context: ToolContext) -> ToolContext {
        consent::select_search_provider(&mut context, self.config.search_provider);
        if self.config.search_native == Some(false) {
            context.provider_native_search = None;
        }
        context.third_party_search = self.third_party_search.clone();
        context
    }
}
