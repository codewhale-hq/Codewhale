use codewhale_runtime::config::{
    PersistedSearchChoice, SEARCH_PROVIDER_ANY, SearchProvider, SearchThirdParty,
    SearchThirdPartyResolution, read_persisted_search_choice, search_provider_options,
};
use serde_json::{Value, json};

use super::approval::ApprovalResult;
use super::{Engine, Event};
use crate::approval_log::ApprovalDecider;
use crate::core::authority::RunOrigin;
use crate::tools::ToolContext;
use crate::tools::spec::{ToolError, ToolResult};
use crate::tools::web::consent::{
    self, ChosenSearch, SearchGrant, SessionSearch, ThirdPartySearch, ThirdPartySearchPermit,
};

pub(super) const CONSENT_NEEDS_PERSON: &str = "Third-party web search needs the person's own answer on its card; a remembered grant or an automatic posture cannot give it. The search did not run.";

pub(super) struct SearchConsentCard {
    pub(super) id: String,
    pub(super) input: Value,
    active: SearchProvider,
    automatic: SearchProvider,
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
        let path = codewhale_runtime::config_persistence::config_toml_path(
            self.api_config.loaded_config_path.as_deref(),
        )
        .ok()?;
        if self.api_config.loaded_config_path.is_none() && !path.exists() {
            return None;
        }
        match read_persisted_search_choice(&path) {
            Ok(choice) => Some(choice),
            Err(error) => {
                tracing::warn!(target: "search", %error, "could not read [search] from config.toml");
                None
            }
        }
    }

    fn applicable_search_choice(&self) -> Option<PersistedSearchChoice> {
        self.persisted_search_choice()
            .map(|choice| self.api_config.applicable_search_choice(choice))
    }

    fn session_search(&self) -> SessionSearch {
        if self.child_host.is_none() {
            let can_ask = self.search_consent_can_prompt();
            self.third_party_search.update_session(|session| {
                session.loaded = self.config.search_third_party;
                session.implied = self.config.search_consent_implied;
                session.can_ask = can_ask;
            });
        }
        self.third_party_search.session()
    }

    fn search_third_party_choice(
        &self,
        session: &SessionSearch,
        saved: Option<PersistedSearchChoice>,
    ) -> SearchThirdParty {
        if self.api_config.third_party_search_is_locked_off() {
            return SearchThirdParty::Off;
        }
        if let Some(value) = session.unsaved
            && saved.is_none_or(|choice| {
                matches!(choice.third_party, None | Some(SearchThirdParty::Ask))
            })
        {
            return value;
        }
        SearchThirdPartyResolution::with_persisted(
            saved,
            session.loaded.or(self.config.search_third_party),
            session.implied || self.config.search_consent_implied,
        )
        .value
    }

    pub(super) fn search_consent_can_prompt(&self) -> bool {
        self.child_host.is_none()
            && self.turn_owner_present
            && self.turn_run_origin == RunOrigin::Interactive
            && !self.is_acp_turn()
    }

    fn search_grant_now(&self) -> SearchGrant {
        let session = self.session_search();
        let saved = self.applicable_search_choice();
        let value = match self.search_third_party_choice(&session, saved) {
            SearchThirdParty::On => ThirdPartySearch::Allowed,
            SearchThirdParty::Off => ThirdPartySearch::Declined,
            SearchThirdParty::Ask => {
                if self.search_consent_can_prompt() {
                    self.third_party_search
                        .update_session(|session| session.held = true);
                }
                session.unanswered()
            }
        };
        SearchGrant {
            value,
            saved: saved.and_then(|choice| {
                if self.api_config.saved_search_provider_is_outranked() {
                    return None;
                }
                if let Some(provider) = choice.provider {
                    return Some(self.chosen_search(provider));
                }
                if self
                    .api_config
                    .search
                    .as_ref()
                    .is_some_and(|s| s.provider.is_some())
                {
                    let mut current = self.api_config.clone();
                    let provider = current.select_search_provider(None);
                    return Some(ChosenSearch {
                        provider,
                        native_off: current.search_native() == Some(false),
                    });
                }
                None
            }),
        }
    }

    fn chosen_search(&self, provider: SearchProvider) -> ChosenSearch {
        ChosenSearch {
            provider,
            native_off: self.config.search_native != Some(true),
        }
    }

    pub(super) fn refreshed_third_party_search(&self) -> ThirdPartySearchPermit {
        self.third_party_search.grant(self.search_grant_now());
        self.third_party_search.clone()
    }

    pub(super) fn select_search_provider(
        &mut self,
        provider: Option<SearchProvider>,
        session_only: bool,
    ) {
        if self.api_config.saved_search_provider_is_outranked() {
            return;
        }
        let mut current = self.api_config.clone();
        let effective = current.select_search_provider(provider);
        self.config.search_provider = effective;
        self.config.search_native = current.search_native();
        self.config.search_api_key = current.active_search_key().map(str::to_owned);
        self.config.search_consent_implied = false;
        self.config.search_third_party = current.search.as_ref().and_then(|s| s.third_party);
        self.third_party_search
            .update_session(|session| session.pinned = None);
        if session_only {
            self.third_party_search.pin(
                ChosenSearch {
                    provider: effective,
                    native_off: current.search_native() == Some(false),
                },
                true,
            );
        } else {
            self.api_config.search = current.search;
        }
        self.session_search();
    }

    pub(super) fn set_search_provider(&mut self, provider: SearchProvider) {
        self.config.pin_search_provider(provider);
        self.config.search_consent_implied = false;
        let saved = self
            .applicable_search_choice()
            .and_then(|choice| choice.provider);
        self.third_party_search
            .pin(self.chosen_search(provider), saved != Some(provider));
        self.session_search();
    }

    pub(super) fn search_consent_pending(&self) -> bool {
        self.search_consent_can_prompt()
            && self
                .search_third_party_choice(&self.session_search(), self.applicable_search_choice())
                == SearchThirdParty::Ask
    }

    pub(super) fn consent_due_for(&self, input: &Value) -> bool {
        let ask = self.search_consent_pending();
        if ask && !consent::searches_only_images(input) {
            return true;
        }
        if !consent::has_image_query(input) || !self.search_consent_can_prompt() {
            return false;
        }
        let session = self.session_search();
        let recipient = match self.api_config.live_image_search_provider().as_deref() {
            Some("deepseek_search") => SearchProvider::DeepSeek,
            _ => SearchProvider::DuckDuckGo,
        };
        (ask || self.search_third_party_choice(&session, self.applicable_search_choice())
            == SearchThirdParty::On)
            && session.approved_images != Some(recipient)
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
            || !self.consent_due_for(input)
        {
            return false;
        }
        consent::has_image_query(input)
            || self
                .live_tool_context(tool_registry)
                .is_some_and(|context| {
                    let chosen = consent::with_chosen_search(&context);
                    consent::first_backend_is_third_party(chosen.as_ref().unwrap_or(&context))
                })
    }

    fn search_provider_is_fixed(&self) -> bool {
        self.api_config.saved_search_provider_is_outranked()
            || self
                .third_party_search
                .session()
                .pinned
                .is_some_and(|pin| pin.session_only)
    }

    pub(super) fn search_consent_card(&self, tool_id: &str, input: &Value) -> SearchConsentCard {
        let active = self
            .refreshed_third_party_search()
            .chosen()
            .map_or(self.config.search_provider, |chosen| chosen.provider);
        let mut options = search_provider_options(
            active,
            self.config
                .search_api_key
                .as_deref()
                .filter(|_| active == self.config.search_provider),
        );
        if self.config.search_base_url.is_some() {
            options = self.api_config.search_provider_options();
        }
        let automatic = if self.search_provider_is_fixed() {
            active
        } else {
            self.api_config.clone().select_search_provider(None)
        };
        let keyless = options
            .iter()
            .find(|row| row.id == automatic.as_str())
            .map_or_else(|| automatic.is_keyless(), |row| row.keyless);
        if self.search_provider_is_fixed() {
            options.retain(|option| option.id == SEARCH_PROVIDER_ANY);
        }
        if let Some(any) = options.iter_mut().find(|row| row.id == SEARCH_PROVIDER_ANY) {
            any.label = automatic.display_name().to_owned();
            any.keyless = keyless;
        }
        let selected = self
            .applicable_search_choice()
            .and_then(|choice| choice.provider)
            .map(|provider| provider.as_str())
            .filter(|id| options.iter().any(|option| option.id == *id))
            .unwrap_or(SEARCH_PROVIDER_ANY);
        let mut marker = consent::consent_marker(&options, selected);
        let mut description = consent::consent_description(active);
        if consent::has_image_query(input) {
            let provider = self
                .api_config
                .live_image_search_provider()
                .unwrap_or_else(|| "duckduckgo_images".to_owned());
            let paid = provider == "deepseek_search";
            let label = if paid {
                "DeepSeek Search (paid images)"
            } else {
                "DuckDuckGo Images"
            };
            if consent::searches_only_images(input) {
                marker = consent::consent_marker(
                    &[codewhale_runtime::config::SearchProviderOption {
                        id: SEARCH_PROVIDER_ANY.to_owned(),
                        label: label.to_owned(),
                        keyless: !paid,
                    }],
                    SEARCH_PROVIDER_ANY,
                );
                description = format!(
                    "Send image queries to {label} in this conversation? This does not enable text search."
                );
            } else {
                description.push_str(&format!(" Image queries go to {label}."));
            }
            marker["images_only"] = json!(consent::searches_only_images(input));
            marker["image_provider"] = json!(provider);
        }
        let id = consent::consent_approval_id(tool_id);
        SearchConsentCard {
            active,
            automatic,
            input: consent::input_with_consent_marker(input, marker),
            description,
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
        let mut cleaned;
        let input = if tool_name != "web.run" && consent::has_image_query(input) {
            cleaned = input.clone();
            if let Some(object) = cleaned.as_object_mut() {
                object.remove("image_query");
            }
            &cleaned
        } else {
            input
        };
        let card = self.search_consent_card(tool_id, input);
        let image_route = card
            .input
            .pointer("/third_party_search/image_provider")
            .and_then(Value::as_str)
            .map(str::to_owned);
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
        let mut binding = None;
        let answer = self
            .request_bound_approval(
                &card.id,
                tool_name,
                event,
                withdraw,
                Some(&mut binding),
                false,
            )
            .await;
        let expected = binding
            .and_then(|source| source.search_choice())
            .map_or(card.active, |choice| choice.unwrap_or(card.automatic));
        let (decision, step) = match answer {
            Ok(ApprovalResult::Approved(ApprovalDecider::User))
                if image_route.as_deref().is_some_and(|route| {
                    route
                        != self
                            .api_config
                            .live_image_search_provider()
                            .as_deref()
                            .unwrap_or("duckduckgo_images")
                }) =>
            {
                (
                    "route_changed",
                    SearchConsentStep::Answered(Err(ToolError::permission_denied(
                        "The image provider changed while awaiting permission. Request approval again.",
                    ))),
                )
            }
            Ok(ApprovalResult::Approved(ApprovalDecider::User)) => {
                let current = self
                    .refreshed_third_party_search()
                    .chosen()
                    .map_or(self.config.search_provider, |route| route.provider);
                if self.third_party_search.get() == ThirdPartySearch::Declined
                    || (!consent::searches_only_images(input) && current != expected)
                {
                    (
                        "route_changed",
                        SearchConsentStep::Answered(Err(ToolError::permission_denied(
                            "The search provider changed while awaiting permission. Request approval again.",
                        ))),
                    )
                } else {
                    if !consent::searches_only_images(input) {
                        self.record_search_consent(SearchThirdParty::On).await;
                    }
                    if self.third_party_search.get() == ThirdPartySearch::Declined
                        || !consent::searches_only_images(input)
                            && self
                                .third_party_search
                                .chosen()
                                .map_or(self.config.search_provider, |route| route.provider)
                                != expected
                    {
                        (
                            "route_changed",
                            SearchConsentStep::Answered(Err(ToolError::permission_denied(
                                "Search provider changed during approval. Request approval again.",
                            ))),
                        )
                    } else {
                        if let Some(route) = image_route {
                            self.third_party_search.update_session(|session| {
                                session.approved_images = Some(if route == "deepseek_search" {
                                    SearchProvider::DeepSeek
                                } else {
                                    SearchProvider::DuckDuckGo
                                });
                            });
                        }
                        ("approved", SearchConsentStep::Enabled)
                    }
                }
            }
            Ok(ApprovalResult::Denied(ApprovalDecider::User)) => {
                let message = if consent::searches_only_images(input) {
                    "Image search declined. Continue without images."
                } else {
                    self.record_search_consent(SearchThirdParty::Off).await;
                    consent::DECLINED_MESSAGE
                };
                (
                    "denied",
                    SearchConsentStep::Answered(Ok(ToolResult::success(message))),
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
        let fixed = self.search_provider_is_fixed();
        let persisted = match self.api_config.loaded_config_path.clone() {
            Some(path) => tokio::task::spawn_blocking(move || {
                #[cfg(any(test, feature = "test-support"))]
                let _membership = crate::test_support::join_env_scope(ticket);
                let choice = if fixed {
                    None
                } else {
                    read_persisted_search_choice(&path).ok()
                };
                if value == SearchThirdParty::On
                    && let Some(provider) = choice.and_then(|choice| choice.provider)
                {
                    permit.pin(
                        ChosenSearch {
                            provider,
                            native_off,
                        },
                        false,
                    );
                }
                let mut refused = false;
                let written =
                    codewhale_runtime::config_persistence::mutate_config_document(&path, |doc| {
                        if value == SearchThirdParty::On
                            && doc
                                .get("search")
                                .and_then(|s| s.get("third_party"))
                                .and_then(|v| v.as_str())
                                .is_some_and(|s| s.eq_ignore_ascii_case("off"))
                        {
                            refused = true;
                            return Ok(());
                        }
                        codewhale_runtime::config_persistence::set_document_value(
                            doc,
                            &["search", "third_party"],
                            value.as_str(),
                        )
                    });
                (written, choice, refused)
            })
            .await
            .ok(),
            None => None,
        };
        let (saved, pinned) = match persisted {
            Some((_, _, true)) => {
                self.config.search_third_party = Some(SearchThirdParty::Off);
                self.third_party_search.set(ThirdPartySearch::Declined);
                return;
            }
            Some((written, choice, false)) => (written, choice.and_then(|choice| choice.provider)),
            None if self.api_config.loaded_config_path.is_some() => {
                (Err(anyhow::anyhow!("the save task did not finish")), None)
            }
            None => (Ok(()), None),
        };
        let unsaved = saved.is_err().then_some(value);
        self.third_party_search
            .update_session(|session| session.unsaved = unsaved);
        if let Err(error) = saved {
            tracing::warn!(target: "search", %error, "could not save [search] third_party");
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
        let now = self.search_grant_now();
        self.third_party_search.grant(SearchGrant {
            value: match value {
                SearchThirdParty::On => ThirdPartySearch::Allowed,
                SearchThirdParty::Off => ThirdPartySearch::Declined,
                SearchThirdParty::Ask => now.value,
            },
            ..now
        });
    }

    pub(super) fn reset_conversation_search(&mut self) {
        let temporary = self
            .third_party_search
            .session()
            .pinned
            .is_some_and(|pin| pin.session_only);
        self.third_party_search = ThirdPartySearchPermit::default();
        if temporary {
            let provider = self.applicable_search_choice().map_or_else(
                || self.api_config.search.as_ref().and_then(|s| s.provider),
                |choice| choice.provider,
            );
            self.select_search_provider(provider, false);
        }
        self.refreshed_third_party_search();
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
