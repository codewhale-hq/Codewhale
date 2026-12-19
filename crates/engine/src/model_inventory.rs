//! Provider/model inventory for routing policy.
//!
//! This is the high-level "what can this user actually run?" object. Auto
//! routing, fleet workers, and sub-agent policy should consume this shape
//! instead of guessing model strings from global defaults.

use serde::Serialize;

use crate::client::system_one::DecisionRouterRoute;
use crate::provider_lake::models_for_provider;
use crate::provider_lake::provider_capability;
use crate::provider_readiness::has_api_key_for;
use codewhale_config::ProviderKind;
use codewhale_runtime::config::{AutoRouterKind, Config, ProviderIdentity};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InventoryEvidence {
    Advertised,
    ConfiguredUnverified,
    MetadataOnly,
    Absent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct RouteSelection {
    pub route_id: String,
    pub binding_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExactRouteModel {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools_supported: Option<bool>,
    pub selection: RouteSelection,
    pub model: String,
    pub provider_rank: Option<usize>,
    pub evidence: InventoryEvidence,
    pub readiness: crate::provider_readiness::ResolvedProviderReadiness,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExactRouteInventory {
    #[serde(skip)]
    generation: u64,
    #[serde(skip)]
    observation_revision: u64,
    #[serde(skip)]
    pub fetched_at: Option<u64>,
    pub binding_id: String,
    pub revision: String,
    pub status: codewhale_config::catalog::CatalogStatus,
    pub discovery_supported: bool,
    pub models: Vec<ExactRouteModel>,
}

impl ExactRouteInventory {
    pub fn is_current(&self, config: &Config, identity: &ProviderIdentity) -> bool {
        crate::provider_catalog_live::inventory_scope(config, identity)
            .ok()
            .is_some_and(|(binding, generation)| {
                binding == self.binding_id && generation == self.generation
            })
            && crate::provider_catalog_live::inventory_observation_revision(
                identity,
                self.generation,
            ) == Some(self.observation_revision)
    }
}

pub fn exact_route_inventory(
    config: &Config,
    identity: &ProviderIdentity,
    health: &crate::provider_readiness::ProviderReadinessSnapshot,
    retained: &[String],
) -> Result<ExactRouteInventory, String> {
    use codewhale_config::catalog::{CatalogRefreshError, CatalogStatus};
    config.verify_provider_identity(identity)?;
    let (binding_id, generation) = crate::provider_catalog_live::inventory_scope(config, identity)?;
    let observation_revision =
        crate::provider_catalog_live::inventory_observation_revision(identity, generation)
            .ok_or("Inventory publication in progress; retry the exact route")?;
    let base = config.base_url_for_route(identity);
    let entry = crate::provider_catalog_live::cached_entry_for_route(
        identity.provider,
        identity.key.as_str(),
        &base,
    )
    .map_err(|error| error.to_string())?;
    let mut status = entry
        .as_ref()
        .map(|entry| {
            if matches!(entry.status, CatalogStatus::Failed { .. }) {
                entry.status.clone()
            } else if entry.is_stale(codewhale_config::catalog::now_unix()) {
                CatalogStatus::Stale {
                    age_secs: entry.age_secs(codewhale_config::catalog::now_unix()),
                }
            } else {
                CatalogStatus::Fresh
            }
        })
        .unwrap_or(CatalogStatus::Unknown);
    let codex = (identity.provider == ProviderKind::OpenaiCodex)
        .then(|| crate::codex_model_cache::model_roster_for(config));
    if let Some(roster) = &codex {
        use codewhale_runtime::codex_model_roster::CodexModelCacheFreshness;
        status = match roster.freshness {
            CodexModelCacheFreshness::Fresh => CatalogStatus::Fresh,
            CodexModelCacheFreshness::Stale => CatalogStatus::Stale { age_secs: 0 },
            CodexModelCacheFreshness::Invalid => CatalogStatus::Failed {
                reason: CatalogRefreshError::InvalidResponse,
            },
            CodexModelCacheFreshness::Missing => CatalogStatus::Unknown,
        };
    }
    if let Some(reason) = crate::provider_catalog_live::inventory_error(identity, generation) {
        status = CatalogStatus::Failed { reason };
    }
    let go_requires_live_proof = identity.provider == ProviderKind::OpencodeGo
        && crate::client::opencode_catalog::official_listing(&base);
    let discovery_supported = identity.provider == ProviderKind::OpenaiCodex
        || !crate::client::model_listing_unavailable(identity.provider, &base)
            && !crate::provider_lake::live_catalog_unavailable(config, identity)
            && !matches!(
                status,
                CatalogStatus::Failed {
                    reason: CatalogRefreshError::NotFound
                }
            );
    let default_model = (config.active_provider_identity().ok().as_ref() == Some(identity))
        .then(|| provider_default_model(config, identity));
    let configured = config
        .provider_config_for(identity)
        .and_then(|row| row.model.as_deref());
    let mut ids: Vec<_> = configured
        .map(str::to_string)
        .into_iter()
        .chain(default_model.iter().cloned())
        .collect();
    if let Some(roster) = &codex {
        ids.extend(roster.model_ids());
    } else if !config.model_ids_pass_through_for_provider(identity)
        || entry.as_ref().is_some_and(|entry| entry.fetched_at > 0)
        || crate::provider_lake::live_catalog_unavailable(config, identity)
    {
        ids.extend(models_for_provider(config, identity));
    }
    ids.extend(retained.iter().cloned());
    if let Some(entry) = &entry {
        ids.extend(entry.offerings.iter().map(|row| row.wire_model_id.clone()));
    }
    ids.extend(
        config
            .custom_models
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|model| {
                codewhale_runtime::config::configured_model_for_route(
                    config,
                    identity.provider,
                    identity.key.as_str(),
                    &base,
                    &model.id,
                )
                .is_some()
            })
            .map(|model| model.id.clone()),
    );
    let literal_auto = config.literal_auto_for(identity);
    ids.retain(|id| {
        !id.is_empty()
            && (literal_auto || !id.eq_ignore_ascii_case("auto"))
            && (identity.provider != ProviderKind::Ollama
                || !codewhale_runtime::config::is_unresolved_local_ollama_model(id))
    });
    let mut seen = std::collections::HashSet::new();
    ids.retain(|id| seen.insert(id.clone()));
    let readiness = crate::provider_readiness::RouteReadinessScope::for_route(config, identity);
    let models: Vec<_> = ids
        .into_iter()
        .map(|model| {
            let offering = entry
                .as_ref()
                .filter(|entry| entry.fetched_at > 0)
                .and_then(|entry| {
                    entry
                        .offerings
                        .iter()
                        .find(|row| row.wire_model_id == model)
                });
            let advertised = offering.is_some()
                || codex
                    .as_ref()
                    .is_some_and(|roster| roster.models.iter().any(|row| row.id == model));
            let configured_model = codewhale_runtime::config::configured_model_for_route(
                config,
                identity.provider,
                identity.key.as_str(),
                &base,
                &model,
            );
            let manual = default_model.as_deref() == Some(model.as_str())
                || configured == Some(model.as_str())
                || (retained.contains(&model)
                    && crate::provider_lake::configured_catalog_offering_for_route(
                        config,
                        identity.provider,
                        identity.key.as_str(),
                        &base,
                        &model,
                    )
                    .is_none())
                || configured_model.is_some();
            let evidence = if advertised {
                InventoryEvidence::Advertised
            } else if matches!(status, CatalogStatus::Fresh)
                && crate::provider_lake::catalog_offering_for_route(
                    identity.provider,
                    identity.key.as_str(),
                    &base,
                    &model,
                )
                .is_none()
            {
                InventoryEvidence::Absent
            } else if manual {
                InventoryEvidence::ConfiguredUnverified
            } else {
                InventoryEvidence::MetadataOnly
            };
            let route_id = codewhale_runtime::hashing::sha256_hex(
                serde_json::to_vec(&(
                    identity.persisted_kind(),
                    identity.persisted_id(),
                    identity.key.as_str(),
                    &model,
                ))
                .expect("route identity is serializable"),
            );
            let mut ready = readiness.resolve(config, &model, health);
            let advertised_type = offering.and_then(|row| row.model_type.as_deref());
            let declared_type = configured_model.and_then(|row| row.model_type.as_deref());
            let non_chat_type = [advertised_type, declared_type]
                .into_iter()
                .flatten()
                .find(|kind| !kind.eq_ignore_ascii_case("chat"));
            let model_type = non_chat_type
                .or(advertised_type)
                .or(declared_type)
                .map(str::to_ascii_lowercase)
                .or_else(|| {
                    (ready == crate::provider_readiness::ResolvedProviderReadiness::Ready)
                        .then(|| "chat".to_string())
                });
            let live_tools = offering.and_then(|row| row.tool_call);
            let configured_tools = configured_model.and_then(|row| row.tool_call);
            let tools_supported = if live_tools == Some(false) || configured_tools == Some(false) {
                Some(false)
            } else {
                live_tools.or(configured_tools)
            };
            if evidence == InventoryEvidence::Absent
                || non_chat_type.is_some()
                || (go_requires_live_proof
                    && (!matches!(status, CatalogStatus::Fresh)
                        || offering.is_none_or(|row| {
                            row.model_type.as_deref() != Some("chat") || row.provider_api.is_none()
                        })))
                || offering.is_some_and(|row| {
                    row.status.as_deref().is_some_and(|status| {
                        status.eq_ignore_ascii_case("disabled")
                            || status.eq_ignore_ascii_case("deprecated")
                    }) || (identity.provider == ProviderKind::OpencodeGo
                        && row.model_type.is_some()
                        && (!matches!(status, CatalogStatus::Fresh)
                            || row.endpoint_key == "unproven"))
                })
            {
                ready = crate::provider_readiness::ResolvedProviderReadiness::InvalidRoute;
            }
            let provider_rank = codex
                .as_ref()
                .and_then(|roster| roster.models.iter().position(|row| row.id == model));
            ExactRouteModel {
                model_type,
                tools_supported,
                provider_rank,
                selection: RouteSelection {
                    route_id,
                    binding_id: binding_id.clone(),
                },
                readiness: ready,
                evidence,
                model,
            }
        })
        .collect();
    let revision_status = if matches!(status, CatalogStatus::Stale { .. }) {
        CatalogStatus::Stale { age_secs: 0 }
    } else {
        status.clone()
    };
    let revision = codewhale_runtime::hashing::sha256_hex(
        serde_json::to_vec(&(
            &binding_id,
            generation,
            observation_revision,
            &revision_status,
            &models,
        ))
        .map_err(|error| error.to_string())?,
    );
    if crate::provider_catalog_live::inventory_observation_revision(identity, generation)
        != Some(observation_revision)
    {
        return Err("Inventory changed while reading; retry the exact route".to_string());
    }
    Ok(ExactRouteInventory {
        generation,
        observation_revision,
        fetched_at: if let Some(roster) = &codex {
            roster
                .observed_at
                .or(roster.fetched_at)
                .and_then(|time| u64::try_from(time.timestamp()).ok())
        } else {
            entry.as_ref().map(|entry| entry.fetched_at)
        }
        .filter(|time| *time > 0),
        binding_id,
        revision,
        status,
        discovery_supported,
        models,
    })
}

pub async fn validate_inventory_selection(
    config: &Config,
    identity: &ProviderIdentity,
    model: &str,
    selection: &RouteSelection,
) -> Result<(), String> {
    let config = config.clone();
    let identity = identity.clone();
    let model = model.to_string();
    let selection = selection.clone();
    #[cfg(any(test, feature = "test-support"))]
    let ticket = crate::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = crate::test_support::join_env_scope(ticket);
        resolve_inventory_selection(&config, &identity, &model, &selection).map(|_| ())
    })
    .await
    .map_err(|error| error.to_string())?
}

pub fn resolve_inventory_selection(
    config: &Config,
    identity: &ProviderIdentity,
    model: &str,
    selection: &RouteSelection,
) -> Result<crate::route_runtime::ResolvedRuntimeRoute, String> {
    let inventory =
        exact_route_inventory(config, identity, &Default::default(), &[model.to_string()])?;
    let row = inventory
        .models
        .iter()
        .find(|row| row.model == model && row.selection == *selection)
        .ok_or("Route binding changed; refresh the inventory and explicitly reselect the model")?;
    if !row.readiness.can_attempt() {
        return Err("Selected exact route is unavailable".to_string());
    }
    let resolved =
        crate::route_runtime::resolve_runtime_route_for_identity(config, identity, Some(model))?;
    if resolved.candidate.wire_model_id().as_str() != model {
        return Err(
            "Selection did not resolve to the exact wire model; reselect the route".to_string(),
        );
    }
    if crate::provider_catalog_live::inventory_scope(config, identity)?.0 != selection.binding_id {
        return Err("Route binding changed; explicitly reselect the model".to_string());
    }
    Ok(resolved)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelAuthSource {
    Config,
    Env,
    OAuthCli,
    ImportedToken,
    NoAuth,
    KeylessLocal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelRouteCandidate {
    #[serde(rename = "provider")]
    pub provider_tag: String,
    #[serde(skip)]
    pub provider: ProviderKind,
    #[serde(skip)]
    pub identity: ProviderIdentity,
    pub provider_name: String,
    pub provider_display_name: String,
    pub model: String,
    /// Explicit declarations keep case-sensitive wire identity; bundled aliases
    /// retain the existing case-insensitive convenience lookup.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub user_declared: bool,
    pub context_window: u32,
    /// The context window came from the legacy capability fallback (an `_Nk`
    /// name-suffix parse or a vendor-family heuristic), not a route fact
    /// (#5441). Serialized only when true so existing payloads stay stable.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub context_window_unverified: bool,
    /// Known output ceiling, or `None` when this route publishes none. The
    /// classifier is told "unknown" rather than a fabricated number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output: Option<u32>,
    pub thinking_supported: bool,
    pub cache_telemetry_supported: bool,
    pub auth_source: ModelAuthSource,
    pub readiness: crate::provider_readiness::ResolvedProviderReadiness,
    pub default_for_provider: bool,
    pub tags: Vec<&'static str>,
}

/// Why a declared `[auto.router]` cannot run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoRouterSetupIssue {
    /// `kind` is neither `"chat"` nor `"decision"`.
    UnknownKind,
    /// `kind = "decision"` names a provider that serves no decision API.
    UnsupportedDecisionProvider,
    /// `provider` or `model` is missing (or the chat provider is unknown).
    Incomplete,
    /// The route is complete but its credential is missing.
    MissingKey,
    /// `thinking` is not a reasoning tier; the classifier call would carry
    /// an effort the provider rejects or silently reinterprets.
    InvalidThinking,
    /// `model` is not one the chat router's provider serves (checked where
    /// the provider's model namespace is known; pass-through providers such
    /// as OpenRouter or a custom endpoint are validated upstream).
    InvalidModel,
    /// `shadow_gate = true` on a router that is not `kind = "decision"`: a
    /// chat router has no decision request for the gate's questions to ride.
    ShadowGateNeedsDecision,
}

impl AutoRouterSetupIssue {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::UnknownKind => "unknown [auto.router] kind (expected \"chat\" or \"decision\")",
            Self::UnsupportedDecisionProvider => {
                "decision routers are served by OpenRouter or TypeSafe"
            }
            Self::Incomplete => "[auto.router] needs a known provider and a model",
            Self::MissingKey => "no API key for the router route",
            Self::InvalidThinking => {
                "[auto.router] thinking must be auto, off, minimal, low, medium, high, xhigh, ultra, or max"
            }
            Self::InvalidModel => "[auto.router] model is not served by the router provider",
            Self::ShadowGateNeedsDecision => "[auto.router] shadow_gate needs kind = \"decision\"",
        }
    }
}

/// Probability or confidence (0..=1) as basis points, so receipts and the
/// inventory stay `Eq` and never re-render a float.
#[must_use]
pub fn probability_bp(value: f64) -> u16 {
    if !value.is_finite() {
        return 0;
    }
    // Bounded to 0..=10000 before the cast.
    (value.clamp(0.0, 1.0) * 10_000.0).round() as u16
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInventory {
    pub active_provider: ProviderKind,
    pub active_identity: ProviderIdentity,
    pub router_provider: ProviderKind,
    pub router_identity: Option<ProviderIdentity>,
    pub router_model: String,
    /// Thinking tier for the classifier call (None = off) (#auto.router).
    pub router_thinking: Option<String>,
    /// Classifier call timeout in seconds (default 4; clamped at config load).
    pub router_timeout_secs: u64,
    /// Whether an explicit legacy `[auto.router]` classifier route is
    /// configured. Absent configuration means legacy Auto stays local/free —
    /// holding a provider key never elects a network classifier by itself.
    pub router_configured: bool,
    pub router_available: bool,
    /// `[auto.router] kind` (#6525); an unknown kind leaves the router
    /// unconfigured and sets [`Self::router_setup_issue`].
    pub router_kind: AutoRouterKind,
    /// Endpoint for a decision router (`None` for chat routers).
    pub router_decision_route: Option<DecisionRouterRoute>,
    /// Decision-router endpoint override (TypeSafe only).
    pub router_base_url: Option<String>,
    /// Decision-router confidence floor in basis points (0..=10000).
    pub router_min_confidence_bp: u16,
    /// Why a declared `[auto.router]` cannot run. `None` when no router is
    /// declared or the router is available. A declared-but-unusable router is
    /// shown as failing, never silently ignored.
    pub router_setup_issue: Option<AutoRouterSetupIssue>,
    /// `[auto] cross_provider = true` opt-in (#4411). When false (the
    /// default), Auto routing — classifier payload included — is confined to
    /// `active_provider`. The full candidate list still carries every
    /// authenticated provider because pickers and explicit `/model` lookups
    /// legitimately need it; only the Auto paths are scoped.
    pub cross_provider_auto: bool,
    pub candidates: Vec<ModelRouteCandidate>,
}

impl Serialize for ModelInventory {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let active = codewhale_config::descriptors::tui_wire_tag_for_route(
            self.active_provider,
            self.active_identity.key.as_str(),
        )
        .ok_or_else(|| serde::ser::Error::custom("contradictory active inventory identity"))?;
        let router = self
            .router_identity
            .as_ref()
            .map_or_else(
                || {
                    Some(
                        codewhale_config::descriptors::compatibility_for_kind(self.router_provider)
                            .tui_wire_tag,
                    )
                },
                |identity| {
                    codewhale_config::descriptors::tui_wire_tag_for_route(
                        self.router_provider,
                        identity.key.as_str(),
                    )
                },
            )
            .ok_or_else(|| serde::ser::Error::custom("contradictory router inventory identity"))?;
        let mut state = serializer.serialize_struct("ModelInventory", 14)?;
        state.serialize_field("active_provider", active)?;
        state.serialize_field("router_provider", router)?;
        state.serialize_field("router_model", &self.router_model)?;
        state.serialize_field("router_thinking", &self.router_thinking)?;
        state.serialize_field("router_timeout_secs", &self.router_timeout_secs)?;
        state.serialize_field("router_configured", &self.router_configured)?;
        state.serialize_field("router_available", &self.router_available)?;
        state.serialize_field("router_kind", &self.router_kind)?;
        state.serialize_field("router_decision_route", &self.router_decision_route)?;
        state.serialize_field("router_base_url", &self.router_base_url)?;
        state.serialize_field("router_min_confidence_bp", &self.router_min_confidence_bp)?;
        state.serialize_field("router_setup_issue", &self.router_setup_issue)?;
        state.serialize_field("cross_provider_auto", &self.cross_provider_auto)?;
        state.serialize_field("candidates", &self.candidates)?;
        state.end()
    }
}

impl ModelInventory {
    pub fn from_config(config: &Config) -> Result<Self, String> {
        Self::from_config_with_health(
            config,
            &crate::provider_readiness::ProviderReadinessSnapshot::default(),
        )
    }

    pub fn from_config_with_health(
        config: &Config,
        health: &crate::provider_readiness::ProviderReadinessSnapshot,
    ) -> Result<Self, String> {
        Self::from_config_scoped(config, health, true)
    }

    /// The Auto-router decision alone, without the per-model candidate
    /// inventory.
    ///
    /// Wording one line of `/model`'s `auto` hint needs four router facts.
    /// The router block below never reads `candidates`, so the same code
    /// answers both callers; only the loop is skipped.
    pub fn auto_router_only(config: &Config) -> Result<Self, String> {
        Self::from_config_scoped(
            config,
            &crate::provider_readiness::ProviderReadinessSnapshot::default(),
            false,
        )
    }

    fn from_config_scoped(
        config: &Config,
        health: &crate::provider_readiness::ProviderReadinessSnapshot,
        include_candidates: bool,
    ) -> Result<Self, String> {
        let active_identity = config.active_provider_identity()?;
        let active_provider = active_identity.provider;
        let mut candidates = Vec::new();
        let identities = if include_candidates {
            config.provider_identities()
        } else {
            Vec::new()
        };

        for identity in identities {
            let provider = identity.provider;
            let Some(auth_source) = auth_source_for_provider(config, &identity) else {
                continue;
            };
            let literal_auto = config.literal_auto_for(&identity);
            let default_model = provider_default_model(config, &identity);
            let mut models = Vec::<String>::new();
            if let Some(model) = configured_model_for_provider(config, &identity) {
                push_model(&mut models, provider, &model, literal_auto);
            }
            if active_identity == identity {
                let active_model = config.default_model();
                if literal_auto || !active_model.trim().eq_ignore_ascii_case("auto") {
                    push_model(&mut models, provider, &active_model, literal_auto);
                }
            }
            for model in models_for_provider(config, &identity) {
                push_model(&mut models, provider, &model, literal_auto);
            }
            for declaration in config.custom_models.as_deref().unwrap_or_default() {
                if codewhale_runtime::config::configured_model_for_route(
                    config,
                    provider,
                    identity.key.as_str(),
                    &config.base_url_for_route(&identity),
                    &declaration.id,
                )
                .is_some()
                    && !models.contains(&declaration.id)
                {
                    models.push(declaration.id.clone());
                }
            }
            if models.is_empty() {
                push_model(&mut models, provider, &default_model, literal_auto);
            }

            for model in models {
                let readiness =
                    crate::provider_readiness::resolve_for_model(config, &identity, &model, health);
                let mut capability = provider_capability(provider, &model);
                let mut user_declared = false;
                // #5239/#5441: a candidate whose window came from the legacy
                // capability fallback (a `_Nk` name-suffix parse or a
                // vendor-family heuristic) carries the number *and* the fact
                // that nobody verified it — the auto-router must not read a
                // guessed window as a route capability.
                let mut context_window_unverified = true;
                if let Ok(route) = crate::route_runtime::resolve_runtime_route_for_identity(
                    config,
                    &identity,
                    Some(&model),
                ) {
                    capability.context_window = route.context_window.tokens;
                    context_window_unverified = !route.context_window.source.is_verified();
                    capability.max_output = route
                        .candidate
                        .limits()
                        .output_tokens
                        .and_then(|tokens| u32::try_from(tokens).ok())
                        .filter(|tokens| *tokens > 0);
                    user_declared = route
                        .candidate
                        .applied_limit_overrides()
                        .iter()
                        .any(|entry| {
                            entry.source
                                == codewhale_config::route::OverrideSource::UserModelMetadata
                        });
                    if user_declared {
                        capability.thinking_supported = route.candidate.capabilities().reasoning
                            == codewhale_config::route::CapabilityState::Supported;
                    }
                    // Do not promote bare `k3` into the global capability
                    // catalog. Its thinking trace contract — shared by the
                    // K3.1 family spellings — belongs only to Kimi Code's
                    // exact membership-plan route.
                    if !user_declared
                        && (codewhale_runtime::config::is_exact_kimi_code_k3_route(
                            provider,
                            &route.candidate.endpoint().base_url,
                            route.candidate.wire_model_id().as_str(),
                        ) || codewhale_runtime::config::is_kimi_code_k31_route(
                            provider,
                            &route.candidate.endpoint().base_url,
                            route.candidate.wire_model_id().as_str(),
                        ))
                    {
                        capability.thinking_supported = true;
                    }
                }
                let mut tags = Vec::new();
                if capability.context_window >= 1_000_000 {
                    tags.push("long_context");
                }
                if capability.thinking_supported {
                    tags.push("thinking");
                }
                if matches!(
                    provider,
                    ProviderKind::Ollama | ProviderKind::Sglang | ProviderKind::Vllm
                ) {
                    tags.push("local");
                }
                // Unready routes stay visible (annotated) so an operator can
                // override explicitly, but they are never a silent default.
                let default_for_provider = readiness.can_attempt()
                    && (model == default_model
                        || (!user_declared && model.eq_ignore_ascii_case(&default_model)));
                if default_for_provider {
                    tags.push("default");
                }
                if !readiness.can_attempt() {
                    tags.push("unready");
                }

                candidates.push(ModelRouteCandidate {
                    provider,
                    provider_tag: codewhale_config::descriptors::tui_wire_tag_for_route(
                        provider,
                        identity.key.as_str(),
                    )
                    .expect("admitted identity has a wire projection")
                    .to_string(),
                    identity: identity.clone(),
                    provider_name: identity.key.to_string(),
                    provider_display_name: identity.compatibility().map_or_else(
                        || format!("{} (custom)", identity.key),
                        |row| row.label.to_string(),
                    ),
                    default_for_provider,
                    model,
                    user_declared,
                    context_window: capability.context_window,
                    context_window_unverified,
                    max_output: capability.max_output,
                    thinking_supported: capability.thinking_supported,
                    cache_telemetry_supported: capability.cache_telemetry_supported,
                    auth_source: auth_source.clone(),
                    readiness: readiness.clone(),
                    tags,
                });
            }
        }

        // `[auto.router]` is legacy `model = auto` configuration and stays that
        // way — it is NOT a Fleet Router. Explicit configuration still works.
        //
        // What is gone is the implicit half: merely holding a DeepSeek key used
        // to silently elect `deepseek-v4-flash` as a network classifier for
        // every Auto turn, spending a user's tokens on a route they never asked
        // for and privileging one provider. With no explicit `[auto.router]`,
        // legacy Auto is now local/free (heuristic-only).
        let router_table = config.auto.as_ref().and_then(|auto| auto.router.as_ref());
        // Any populated key declares a router: a table holding only
        // `timeout_secs`, `base_url` or `shadow_gate` is a malformed router to
        // diagnose, not an absent one to skip silently.
        let router_declared = router_table.is_some_and(|router| {
            router.provider.is_some()
                || router.model.is_some()
                || router.kind.is_some()
                || router.thinking.is_some()
                || router.timeout_secs.is_some()
                || router.min_confidence.is_some()
                || router.base_url.is_some()
                || router.shadow_gate.is_some()
        });
        let router_kind = AutoRouterKind::parse(router_table.and_then(|r| r.kind.as_deref()));
        let router_model_setting = router_table
            .and_then(|router| router.model.as_deref())
            .map(str::trim)
            .filter(|model| !model.is_empty());
        let router_provider_setting = router_table
            .and_then(|router| router.provider.as_deref())
            .map(str::trim)
            .filter(|provider| !provider.is_empty());
        let mut router_setup_issue = None;
        let mut router_decision_route = None;
        let explicit_router = match router_kind {
            None => {
                router_setup_issue = Some(AutoRouterSetupIssue::UnknownKind);
                None
            }
            Some(AutoRouterKind::Chat) => {
                let thinking = router_table
                    .and_then(|router| router.thinking.as_deref())
                    .map(str::trim)
                    .filter(|t| !t.is_empty());
                // A typo here would otherwise ride every classifier request
                // as an effort string the provider rejects, failing Auto back
                // to the local fallback on every turn.
                if thinking.is_some_and(|thinking| {
                    crate::reasoning_preference::ReasoningEffort::parse_strict(thinking).is_err()
                }) {
                    router_setup_issue = Some(AutoRouterSetupIssue::InvalidThinking);
                    None
                } else {
                    let route = router_provider_setting
                        .and_then(|name| config.resolve_provider_pin_identity(name).ok())
                        .zip(router_model_setting);
                    // Same check a session route gets: a model the provider
                    // cannot serve would 404 every classifier call and fall
                    // back to local routing on every turn.
                    if route.as_ref().is_some_and(|(identity, model)| {
                        codewhale_runtime::config::validate_route(identity.provider, model).is_err()
                    }) {
                        router_setup_issue = Some(AutoRouterSetupIssue::InvalidModel);
                        None
                    } else {
                        route.map(|(identity, model)| {
                            (
                                identity.provider,
                                Some(identity),
                                model.to_string(),
                                thinking.map(str::to_string),
                            )
                        })
                    }
                }
            }
            Some(AutoRouterKind::Decision) => {
                match router_provider_setting.map(DecisionRouterRoute::parse) {
                    Some(None) => {
                        router_setup_issue =
                            Some(AutoRouterSetupIssue::UnsupportedDecisionProvider);
                        None
                    }
                    Some(Some(route)) => router_model_setting.map(|model| {
                        router_decision_route = Some(route);
                        // A decision model has no reasoning knob, so the
                        // configured `thinking` is ignored. TypeSafe is not a
                        // chat provider; `router_provider` is only a label
                        // there, and `router_decision_route` is authoritative.
                        (
                            ProviderKind::Openrouter,
                            config
                                .builtin_provider_identity(ProviderKind::Openrouter)
                                .ok(),
                            model.to_string(),
                            None,
                        )
                    }),
                    None => None,
                }
            }
        };
        let explicit_router = if router_kind == Some(AutoRouterKind::Chat)
            && router_table.is_some_and(|router| router.shadow_gate == Some(true))
        {
            router_setup_issue = Some(AutoRouterSetupIssue::ShadowGateNeedsDecision);
            None
        } else {
            explicit_router
        };
        let router_configured = explicit_router.is_some();
        let (router_provider, router_identity, router_model, router_thinking) = explicit_router
            // Kept only as an inert display/default label for the router fields;
            // `router_available` below is what gates any classifier call.
            .unwrap_or_else(|| {
                (
                    ProviderKind::Deepseek,
                    None,
                    "deepseek-flash".to_string(),
                    None,
                )
            });
        let router_available = router_configured
            && match router_decision_route {
                Some(route) => route.has_key(config),
                None => router_identity
                    .as_ref()
                    .is_some_and(|identity| has_api_key_for(config, identity)),
            };
        if router_declared && router_setup_issue.is_none() && !router_available {
            router_setup_issue = Some(if router_configured {
                AutoRouterSetupIssue::MissingKey
            } else {
                AutoRouterSetupIssue::Incomplete
            });
        }

        let cross_provider_auto = config.auto_cross_provider();
        let router_timeout_secs = config.auto_router_timeout_secs();
        let router_min_confidence_bp = probability_bp(config.auto_router_min_confidence());

        Ok(Self {
            active_provider,
            active_identity,
            router_provider,
            router_identity,
            router_configured,
            router_available,
            router_model,
            router_thinking,
            router_timeout_secs,
            router_kind: router_kind.unwrap_or(AutoRouterKind::Chat),
            router_decision_route,
            router_base_url: router_table
                .and_then(|router| router.base_url.as_deref())
                .map(str::trim)
                .filter(|url| !url.is_empty())
                .map(str::to_string),
            router_min_confidence_bp,
            router_setup_issue,
            cross_provider_auto,
            candidates,
        })
    }

    /// Whether Auto routing may select `provider` (#4411).
    pub fn auto_scope_allows(&self, provider_id: &str) -> bool {
        self.cross_provider_auto || self.active_identity.key.as_str() == provider_id
    }

    pub fn candidate(&self, provider_id: &str, model: &str) -> Option<&ModelRouteCandidate> {
        let model = model.trim();
        self.candidates
            .iter()
            .find(|candidate| {
                candidate.identity.key.as_str() == provider_id && candidate.model == model
            })
            .or_else(|| {
                self.candidates.iter().find(|candidate| {
                    candidate.identity.key.as_str() == provider_id
                        && !candidate.user_declared
                        && candidate.model.eq_ignore_ascii_case(model)
                })
            })
    }

    pub fn active_default(&self) -> Option<&ModelRouteCandidate> {
        self.candidates
            .iter()
            .find(|candidate| {
                self.active_identity == candidate.identity && candidate.default_for_provider
            })
            .or_else(|| {
                self.candidates.iter().find(|candidate| {
                    self.active_identity == candidate.identity && candidate.readiness.can_attempt()
                })
            })
            .or_else(|| {
                // Falling through to another provider is a cross-provider Auto
                // route (#4411): allowed only under the persisted opt-in. With
                // it off, an unusable active provider surfaces as "no runnable
                // candidate" instead of silently borrowing another provider's
                // credentials.
                self.cross_provider_auto
                    .then(|| {
                        self.candidates
                            .iter()
                            .find(|candidate| candidate.readiness.can_attempt())
                    })
                    .flatten()
            })
    }

    pub fn router_context_json(&self) -> String {
        #[derive(Serialize)]
        struct RouterInventoryContext<'a> {
            active_provider: &'a str,
            candidates: Vec<RouterCandidateContext<'a>>,
        }

        #[derive(Serialize)]
        struct RouterCandidateContext<'a> {
            provider: &'a str,
            provider_name: &'a str,
            provider_display_name: &'a str,
            model: &'a str,
            context_window: u32,
            #[serde(skip_serializing_if = "std::ops::Not::not")]
            context_window_unverified: bool,
            #[serde(skip_serializing_if = "Option::is_none")]
            max_output: Option<u32>,
            thinking_supported: bool,
            cache_telemetry_supported: bool,
            default_for_provider: bool,
            tags: &'a [&'static str],
        }

        // The classifier needs route capabilities, not credentials, endpoint
        // configuration, or provider error text. Filter to runnable candidates
        // and project only non-secret routing facts before serializing.
        //
        // Scope (#4411): without the persisted `[auto] cross_provider` opt-in,
        // the payload names only the active provider's routes. Which other
        // providers a user has credentials for is not something Auto discloses
        // to a classifier by default.
        let candidates = self
            .candidates
            .iter()
            .filter(|candidate| {
                candidate.readiness.can_attempt()
                    && self.auto_scope_allows(candidate.identity.key.as_str())
            })
            .map(|candidate| RouterCandidateContext {
                provider: &candidate.provider_tag,
                provider_name: &candidate.provider_name,
                provider_display_name: &candidate.provider_display_name,
                model: &candidate.model,
                context_window: candidate.context_window,
                context_window_unverified: candidate.context_window_unverified,
                max_output: candidate.max_output,
                thinking_supported: candidate.thinking_supported,
                cache_telemetry_supported: candidate.cache_telemetry_supported,
                default_for_provider: candidate.default_for_provider,
                tags: &candidate.tags,
            })
            .collect();
        serde_json::to_string(&RouterInventoryContext {
            active_provider: self.active_identity.key.as_str(),
            candidates,
        })
        .unwrap_or_else(|_| "{}".to_string())
    }
}

fn push_model(models: &mut Vec<String>, provider: ProviderKind, model: &str, literal_auto: bool) {
    if provider == ProviderKind::Ollama
        && codewhale_runtime::config::is_unresolved_local_ollama_model(model)
    {
        return;
    }
    let Some(model) = codewhale_config::route::resolve_model_with_literal_auto(
        provider,
        model,
        None,
        literal_auto,
    )
    .ok()
    .map(|resolved| resolved.wire_id)
    .or_else(|| codewhale_runtime::config::normalize_custom_model_id(model)) else {
        return;
    };
    if !models
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&model))
    {
        models.push(model);
    }
}

fn configured_model_for_provider(config: &Config, identity: &ProviderIdentity) -> Option<String> {
    config
        .provider_config_for(identity)
        .and_then(|entry| entry.model.clone())
        .map(|model| model.trim().to_string())
        .filter(|model| !model.is_empty())
}

pub fn provider_default_model(config: &Config, identity: &ProviderIdentity) -> String {
    let provider = identity.provider;
    let configured = configured_model_for_provider(config, identity).or_else(|| {
        (config.active_provider_identity().ok().as_ref() == Some(identity)
            && config.default_text_model.is_some())
        .then(|| config.default_model())
    });
    let literal_auto = config.literal_auto_for(identity);
    let selector = configured.as_deref().filter(|model| {
        (literal_auto || !model.trim().eq_ignore_ascii_case("auto"))
            && !(provider == ProviderKind::Ollama
                && codewhale_runtime::config::is_unresolved_local_ollama_model(model))
    });
    // Inventory labels must use the executable route's exact endpoint default,
    // not whichever provider-wide snapshot happened to refresh most recently.
    crate::route_runtime::resolve_runtime_route_for_identity(config, identity, selector)
        .map(|route| route.model)
        .unwrap_or_else(|_| {
            configured.unwrap_or_else(|| {
                identity
                    .compatibility()
                    .map_or("", |row| row.default_model)
                    .to_string()
            })
        })
}

fn auth_source_for_provider(
    config: &Config,
    identity: &ProviderIdentity,
) -> Option<ModelAuthSource> {
    let provider = identity.provider;
    let credential_state =
        crate::provider_readiness::credential_state_for_provider(config, identity);
    match credential_state {
        crate::provider_readiness::CredentialState::NoAuth => {
            return Some(ModelAuthSource::NoAuth);
        }
        crate::provider_readiness::CredentialState::Local => {
            return Some(ModelAuthSource::KeylessLocal);
        }
        crate::provider_readiness::CredentialState::ImportedToken => {
            return Some(ModelAuthSource::ImportedToken);
        }
        crate::provider_readiness::CredentialState::MissingKey
        | crate::provider_readiness::CredentialState::MissingLogin
        | crate::provider_readiness::CredentialState::ExternalConsent
        | crate::provider_readiness::CredentialState::Legacy => return None,
        crate::provider_readiness::CredentialState::Saved => {}
    }

    if provider == ProviderKind::Custom {
        let configured = config.provider_config_for(identity)?;
        if configured
            .api_key_env
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .is_some_and(|name| std::env::var(name).is_ok_and(|value| !value.trim().is_empty()))
        {
            return Some(ModelAuthSource::Env);
        }
        return (configured.api_key.as_deref().is_some_and(|value| {
            codewhale_config::classify_config_api_key_value(value)
                == codewhale_config::ConfigApiKeyValueKind::Literal
        }) || codewhale_runtime::config::explicit_cli_api_key_override().is_some())
        .then_some(ModelAuthSource::Config);
    }
    if provider_uses_oauth_cli(config, identity) {
        return Some(ModelAuthSource::OAuthCli);
    }
    if config
        .provider_config_for(identity)
        .and_then(|entry| entry.api_key_env.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .is_some_and(|name| std::env::var(name).is_ok_and(|value| !value.trim().is_empty()))
    {
        return Some(ModelAuthSource::Env);
    }
    if !config.should_skip_secret_store_for_provider(identity) && env_has_key_for(provider) {
        return Some(ModelAuthSource::Env);
    }
    Some(ModelAuthSource::Config)
}

fn provider_uses_oauth_cli(config: &Config, identity: &ProviderIdentity) -> bool {
    let provider = identity.provider;
    if config.provider_uses_custom_endpoint(identity) {
        return false;
    }
    match provider {
        ProviderKind::OpenaiCodex => true,
        ProviderKind::Xai => config
            .provider_config_for(identity)
            .and_then(|entry| entry.auth_mode.as_deref())
            .is_some_and(codewhale_runtime::oauth::auth_mode_uses_xai_oauth),
        _ => false,
    }
}

fn env_has_key_for(provider: ProviderKind) -> bool {
    env_keys_for_provider(provider)
        .iter()
        .any(|key| std::env::var(key).is_ok_and(|value| !value.trim().is_empty()))
}

fn env_keys_for_provider(provider: ProviderKind) -> &'static [&'static str] {
    provider.provider().env_vars()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_inventory_selection_and_observation_matrix() {
        use crate::provider_catalog_live::{
            begin_refresh_for_identity, record_failure_if_current, record_success_if_current,
        };
        use codewhale_config::catalog::{
            CatalogOffering, CatalogRefreshError, CatalogStatus, ProviderCatalogDelta,
            base_url_fingerprint, now_unix,
        };
        let _env = crate::test_support::lock_test_env();
        let _live = crate::provider_lake::lock_live_snapshot();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        crate::provider_catalog_live::reset_cache_for_test();
        let mut config: Config = toml::from_str(
            r#"
provider = "alpha"
[[custom_models]]
provider = "alpha"
base_url = "http://127.0.0.1:18001/v1"
id = "Same"
type = "chat"
tool_call = true
modalities = { input = ["text", "image"], output = ["text"] }
[[custom_models]]
provider = "beta"
base_url = "http://127.0.0.1:18002/v1"
id = "Same"
modalities = { input = ["text"], output = ["text"] }
[providers.alpha]
kind = "openai-compatible"
base_url = "http://127.0.0.1:18001/v1"
auth_mode = "none"
model = "Same"
[providers.beta]
kind = "openai-compatible"
base_url = "http://127.0.0.1:18002/v1"
auth_mode = "none"
model = "Same"
"#,
        )
        .unwrap();
        config.session_provider_keys_only = true;
        let alpha = config.resolve_provider_pin_identity("alpha").unwrap();
        let beta = config.resolve_provider_pin_identity("beta").unwrap();
        let read = |config: &Config, identity: &ProviderIdentity| {
            exact_route_inventory(config, identity, &Default::default(), &[]).unwrap()
        };
        let row = |inventory: &ExactRouteInventory, id: &str| {
            inventory
                .models
                .iter()
                .find(|row| row.model == id)
                .unwrap()
                .clone()
        };
        let a = row(&read(&config, &alpha), "Same");
        let b = row(&read(&config, &beta), "Same");
        assert_eq!(a.evidence, InventoryEvidence::ConfiguredUnverified);
        assert_eq!(a.model_type.as_deref(), Some("chat"));
        assert_eq!(a.tools_supported, Some(true));
        assert_eq!(b.model_type, None);
        assert_eq!(b.tools_supported, None);
        assert_ne!(a.selection.route_id, b.selection.route_id);
        for (identity, selected) in [(&alpha, &a), (&beta, &b)] {
            let route = resolve_inventory_selection(&config, identity, "Same", &selected.selection)
                .unwrap();
            assert_eq!(route.candidate.wire_model_id().as_str(), "Same");
            assert_eq!(
                route.candidate.capabilities().image_input,
                if identity == &alpha {
                    codewhale_config::route::CapabilityState::Supported
                } else {
                    codewhale_config::route::CapabilityState::Unsupported
                },
                "executable image capability for {identity:?}"
            );
            assert_eq!(
                route.candidate.endpoint().base_url,
                config.base_url_for_route(identity)
            );
        }
        assert!(resolve_inventory_selection(&config, &beta, "Same", &a.selection).is_err());
        let base = config.base_url_for_route(&alpha);
        let fingerprint = base_url_fingerprint(&base);
        let delta = |ids: &[&str], fetched_at| ProviderCatalogDelta {
            provider: alpha.key.to_string(),
            base_url_fingerprint: fingerprint.clone(),
            fetched_at,
            offerings: ids
                .iter()
                .map(|id| CatalogOffering {
                    provider: alpha.key.to_string(),
                    wire_model_id: (*id).to_string(),
                    endpoint_key: "chat".into(),
                    ..Default::default()
                })
                .collect(),
        };
        let ticket = begin_refresh_for_identity(alpha.provider, alpha.key.as_str(), &base);
        let (_, generation) =
            crate::provider_catalog_live::inventory_scope(&config, &alpha).unwrap();
        let before_publication =
            crate::provider_catalog_live::inventory_observation_revision(&alpha, generation)
                .unwrap();
        record_success_if_current(&ticket, delta(&["Same", "same"], now_unix())).unwrap();
        assert_ne!(
            Some(before_publication),
            crate::provider_catalog_live::inventory_observation_revision(&alpha, generation)
        );
        let mut restricted = delta(&["Same", "same"], now_unix());
        restricted.offerings[0].model_type = Some("embedding".into());
        restricted.offerings[0].tool_call = Some(false);
        record_success_if_current(&ticket, restricted).unwrap();
        let blocked = row(&read(&config, &alpha), "Same");
        assert_eq!(blocked.model_type.as_deref(), Some("embedding"));
        assert_eq!(blocked.tools_supported, Some(false));
        assert!(!blocked.readiness.can_attempt());
        assert_eq!(row(&read(&config, &beta), "Same"), b);
        record_success_if_current(&ticket, delta(&["Same", "same"], now_unix())).unwrap();

        let full = read(&config, &alpha);
        assert_eq!(row(&full, "Same").evidence, InventoryEvidence::Advertised);
        assert_ne!(
            row(&full, "Same").selection.route_id,
            row(&full, "same").selection.route_id
        );
        assert_ne!(full.revision, read(&config, &beta).revision);
        record_failure_if_current(
            &ticket,
            alpha.key.as_str(),
            &fingerprint,
            CatalogRefreshError::Network,
        )
        .unwrap();
        let failed = read(&config, &alpha);
        assert!(matches!(failed.status, CatalogStatus::Failed { .. }));
        assert_eq!(row(&failed, "Same").evidence, InventoryEvidence::Advertised);
        assert_ne!(failed.revision, full.revision);
        record_success_if_current(&ticket, delta(&["Same"], 1)).unwrap();
        assert!(matches!(
            read(&config, &alpha).status,
            CatalogStatus::Stale { .. }
        ));
        record_success_if_current(&ticket, delta(&[], now_unix())).unwrap();
        let empty = read(&config, &alpha);
        assert_eq!(empty.status, CatalogStatus::Fresh);
        assert_eq!(row(&empty, "Same").evidence, InventoryEvidence::Absent);
        assert!(resolve_inventory_selection(&config, &alpha, "Same", &a.selection).is_err());
        record_failure_if_current(
            &ticket,
            alpha.key.as_str(),
            &fingerprint,
            CatalogRefreshError::NotFound,
        )
        .unwrap();
        let unsupported = read(&config, &alpha);
        assert!(!unsupported.discovery_supported);
        assert_eq!(
            row(&unsupported, "Same").evidence,
            InventoryEvidence::ConfiguredUnverified
        );
        let mut changed = config.clone();
        changed.provider_config_for_mut(&alpha).unwrap().base_url =
            Some("http://127.0.0.1:18003/v1".into());
        let rebound = row(&read(&changed, &alpha), "Same");
        assert_eq!(rebound.selection.route_id, a.selection.route_id);
        assert_ne!(rebound.selection.binding_id, a.selection.binding_id);
        assert!(resolve_inventory_selection(&changed, &alpha, "Same", &a.selection).is_err());
        assert!(record_success_if_current(&ticket, delta(&["late-old"], now_unix())).is_none());
        assert!(
            !read(&changed, &alpha)
                .models
                .iter()
                .any(|row| row.model == "late-old")
        );
        crate::provider_catalog_live::reset_cache_for_test();
        crate::provider_lake::clear_live_snapshot();
    }

    #[test]
    fn exact_inventory_account_renewal_and_delayed_account_change() {
        use crate::provider_catalog_live::{
            begin_refresh_for_identity, inventory_scope, record_failure_if_current,
            record_success_if_current,
        };
        use codewhale_config::catalog::{
            CatalogRefreshError, ProviderCatalogDelta, base_url_fingerprint, now_unix,
        };
        use codewhale_runtime::credentials::Credential;
        let _env = crate::test_support::lock_test_env();
        let _live = crate::provider_lake::lock_live_snapshot();
        let home = tempfile::tempdir().unwrap();
        let home_path = home.path().canonicalize().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home_path);
        crate::provider_catalog_live::reset_cache_for_test();
        let mut config = Config::default();
        config.session_provider_keys_only = true;
        config.provider = Some("codewhale".to_string());
        let identity = config
            .builtin_provider_identity(ProviderKind::Codewhale)
            .unwrap();
        let base = config.base_url_for_route(&identity);
        let attach = |account: &str, key: &str| {
            let credential = Credential::ApiKey {
                key: key.to_string(),
            };
            config.session_provider_keys.insert(
                identity.clone(),
                base.clone(),
                credential.clone(),
                None,
            );
            *config.account_model_access.write() =
                Some(codewhale_runtime::config::AccountModelAccess {
                    session_id: account.to_string(),
                    credential,
                    expires_at: i64::MAX,
                    profile: None,
                });
        };
        attach("fixture-account-a", "fixture-key-a");
        let a = inventory_scope(&config, &identity).unwrap();
        let refresh_guard = crate::provider_catalog_live::try_inventory_refresh(&identity).unwrap();
        assert!(crate::provider_catalog_live::try_inventory_refresh(&identity).is_none());
        let old = begin_refresh_for_identity(identity.provider, identity.key.as_str(), &base);
        let late = || ProviderCatalogDelta {
            provider: identity.key.to_string(),
            base_url_fingerprint: base_url_fingerprint(&base),
            fetched_at: now_unix(),
            offerings: vec![codewhale_config::catalog::CatalogOffering {
                provider: identity.key.to_string(),
                wire_model_id: "account-a-only".to_string(),
                endpoint_key: "chat".to_string(),
                ..Default::default()
            }],
        };
        record_success_if_current(&old, late()).unwrap();
        assert!(
            exact_route_inventory(&config, &identity, &Default::default(), &[])
                .unwrap()
                .models
                .iter()
                .any(|row| row.model == "account-a-only"
                    && row.evidence == InventoryEvidence::Advertised)
        );
        attach("fixture-account-a", "fixture-renewed-key-a");
        let renewed = inventory_scope(&config, &identity).unwrap();
        assert!(crate::provider_catalog_live::try_inventory_refresh(&identity).is_some());
        drop(refresh_guard);
        assert_eq!(a.0, renewed.0);
        assert_ne!(a.1, renewed.1);
        assert!(record_success_if_current(&old, late()).is_none());
        let renewed_ticket =
            begin_refresh_for_identity(identity.provider, identity.key.as_str(), &base);
        attach("fixture-account-b", "fixture-key-b");
        let b = inventory_scope(&config, &identity).unwrap();
        assert_ne!(renewed.0, b.0);
        assert!(
            crate::provider_catalog_live::inventory_observation_revision(&identity, renewed.1)
                .is_none()
        );
        assert!(
            crate::provider_catalog_live::begin_inventory_refresh(&identity, &base, renewed.1)
                .is_none()
        );

        let current = begin_refresh_for_identity(identity.provider, identity.key.as_str(), &base);
        record_failure_if_current(
            &current,
            identity.key.as_str(),
            &base_url_fingerprint(&base),
            CatalogRefreshError::Network,
        )
        .unwrap();
        assert!(record_success_if_current(&renewed_ticket, late()).is_none());
        let inventory =
            exact_route_inventory(&config, &identity, &Default::default(), &[]).unwrap();
        assert!(
            inventory
                .models
                .iter()
                .all(|row| row.evidence != InventoryEvidence::Advertised)
        );
        let mut codex = Config::default();
        codewhale_runtime::oauth::install_test_chatgpt_registration_for(
            &mut codex,
            "fixture-oauth-account",
            "oaiapp_fixture_workspace",
        )
        .unwrap();
        let codex_identity = codex
            .builtin_provider_identity(ProviderKind::OpenaiCodex)
            .unwrap();
        codewhale_runtime::codex_model_roster::install_test_chatgpt_roster(
            &codex,
            &["first-model"],
        )
        .unwrap();
        let first =
            exact_route_inventory(&codex, &codex_identity, &Default::default(), &[]).unwrap();
        let metadata_revision = crate::provider_lake::catalog_revision();
        codewhale_runtime::codex_model_roster::install_test_chatgpt_roster(
            &codex,
            &["second-model"],
        )
        .unwrap();
        let second =
            exact_route_inventory(&codex, &codex_identity, &Default::default(), &[]).unwrap();
        assert_eq!(metadata_revision, crate::provider_lake::catalog_revision());
        assert_ne!(first.revision, second.revision);
        let codex_ticket = crate::provider_catalog_live::begin_scoped_refresh(
            &codex,
            &codex_identity,
            &codex.base_url_for_route(&codex_identity),
        )
        .unwrap();
        crate::provider_catalog_live::record_inventory_error(
            &codex_ticket,
            Some(CatalogRefreshError::Network),
        );
        let failed_codex =
            exact_route_inventory(&codex, &codex_identity, &Default::default(), &[]).unwrap();
        assert!(matches!(
            failed_codex.status,
            codewhale_config::catalog::CatalogStatus::Failed { .. }
        ));
        assert!(failed_codex.models.iter().any(
            |row| row.model == "second-model" && row.evidence == InventoryEvidence::Advertised
        ));
        crate::provider_catalog_live::record_inventory_error(&codex_ticket, None);

        assert!(second.models.iter().any(
            |row| row.model == "second-model" && row.evidence == InventoryEvidence::Advertised
        ));

        crate::provider_catalog_live::reset_cache_for_test();
        crate::provider_lake::clear_live_snapshot();
    }

    #[test]
    fn chatgpt_roster_context_window_marks_verified_vs_fallback_candidates() {
        let _lock = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &root);
        let mut config = Config::default();
        config.provider = Some(ProviderKind::OpenaiCodex.as_str().to_string());
        codewhale_runtime::oauth::install_test_chatgpt_registration(&mut config).unwrap();
        codewhale_runtime::codex_model_roster::install_test_chatgpt_roster_with_metadata(
            &config,
            vec![
                codewhale_runtime::codex_model_roster::CodexModelMetadata {
                    id: "gpt-6.2-sol".into(),
                    display_name: Some("GPT-6.2-Sol".into()),
                    context_window: Some(500_000),
                    image_input: None,
                    reasoning: Some(true),
                    efforts: vec![
                        "low".into(),
                        "medium".into(),
                        "high".into(),
                        "xhigh".into(),
                        "max".into(),
                        "ultra".into(),
                    ],
                },
                codewhale_runtime::codex_model_roster::CodexModelMetadata {
                    id: "gpt-unlisted-window".into(),
                    display_name: Some("GPT Unlisted".into()),
                    context_window: None,
                    image_input: None,
                    reasoning: None,
                    efforts: Vec::new(),
                },
            ],
        )
        .unwrap();

        let inventory = ModelInventory::from_config(&config).unwrap();
        let verified = inventory
            .candidates
            .iter()
            .find(|row| row.provider == ProviderKind::OpenaiCodex && row.model == "gpt-6.2-sol")
            .expect("verified ChatGPT candidate");
        assert_eq!(verified.context_window, 500_000);
        assert!(!verified.context_window_unverified);

        let fallback = inventory
            .candidates
            .iter()
            .find(|row| {
                row.provider == ProviderKind::OpenaiCodex && row.model == "gpt-unlisted-window"
            })
            .expect("fallback ChatGPT candidate");
        assert_eq!(fallback.context_window, 128_000);
        assert!(fallback.context_window_unverified);
    }

    #[test]
    fn inventory_env_keys_follow_provider_metadata() {
        for provider in ProviderKind::all() {
            assert_eq!(
                env_keys_for_provider(*provider),
                provider.provider().env_vars()
            );
        }
    }

    #[test]
    fn inventory_includes_only_usable_authenticated_providers() {
        let _env_lock = crate::test_support::lock_test_env();
        let _deepseek = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "ds-key");
        let _zai = crate::test_support::EnvVarGuard::set("ZAI_API_KEY", "zai-key");
        let _minimax = crate::test_support::EnvVarGuard::remove("MINIMAX_API_KEY");
        let config = {
            let __cw_config_init_0_0 = Some("zai".to_string());
            let __cw_config_init_0_1 = Some("deepseek-v4-pro".to_string());
            let mut __cw_config_init_0_value: Config = Default::default();
            __cw_config_init_0_value.provider = __cw_config_init_0_0;
            __cw_config_init_0_value.default_text_model = __cw_config_init_0_1;
            __cw_config_init_0_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();

        // A DeepSeek key alone no longer elects a network classifier: with no
        // explicit `[auto.router]`, legacy Auto stays local/free.
        assert!(!inventory.router_configured);
        assert!(!inventory.router_available);
        assert!(
            inventory
                .candidate(
                    ProviderKind::Zai.as_str(),
                    codewhale_config::catalog::reviewed::constants::ZAI_GLM_5_2_MODEL
                )
                .is_some()
        );
        assert!(
            inventory
                .candidates
                .iter()
                .all(|candidate| candidate.provider != ProviderKind::Minimax)
        );
    }

    #[test]
    fn inventory_marks_local_providers_keyless() {
        let _env_lock = crate::test_support::lock_test_env();
        let _deepseek = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
        let mut config = Config::default();
        config
            .set_provider_model_override(
                &config.test_identity_for_kind(ProviderKind::Ollama),
                Some("local-tag:latest".into()),
            )
            .unwrap();

        let inventory = ModelInventory::from_config(&config).unwrap();

        assert!(
            inventory
                .candidates
                .iter()
                .any(|candidate| candidate.provider == ProviderKind::Ollama
                    && candidate.auth_source == ModelAuthSource::KeylessLocal)
        );
    }

    #[test]
    fn inventory_never_marks_ollama_cloud_keyless_or_local() {
        let _env_lock = crate::test_support::lock_test_env();
        let _cloud_env = crate::test_support::EnvVarGuard::remove("OLLAMA_CLOUD_API_KEY");
        let _official_env = crate::test_support::EnvVarGuard::remove("OLLAMA_API_KEY");
        let config = {
            let __cw_config_init_1_0 = Some("ollama-cloud".to_string());
            let __cw_config_init_1_1 = Some(codewhale_runtime::config::ProvidersConfig {
                ollama_cloud: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("cloud-key".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_1_value: Config = Default::default();
            __cw_config_init_1_value.provider = __cw_config_init_1_0;
            __cw_config_init_1_value.providers = __cw_config_init_1_1;
            __cw_config_init_1_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();
        let candidate = inventory
            .candidate(
                ProviderKind::OllamaCloud.as_str(),
                codewhale_config::descriptors::defaults::DEFAULT_OLLAMA_CLOUD_MODEL,
            )
            .expect("authenticated Ollama Cloud candidate");
        assert_eq!(candidate.auth_source, ModelAuthSource::Config);
        assert!(!candidate.tags.contains(&"local"));
        assert_ne!(candidate.readiness.label(), "local · not checked");
    }

    #[test]
    fn inventory_never_admits_kimi_cli_oauth_import() {
        let _env_lock = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("Kimi import fixture root");
        let kimi_home = temp.path().join("kimi-code");
        std::fs::create_dir_all(kimi_home.join("credentials")).expect("Kimi credential directory");
        let expires_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_secs_f64()
            + 3600.0;
        let credential_path = kimi_home.join("credentials/kimi-code.json");
        let credential_raw = serde_json::json!({
            "access_token": "unexpired-user-owned-token",
            "refresh_token": "must-not-be-used",
            "expires_at": expires_at,
        })
        .to_string();
        std::fs::write(&credential_path, &credential_raw).expect("write Kimi import fixture");
        let _kimi_home = crate::test_support::EnvVarGuard::set(
            "KIMI_CODE_HOME",
            kimi_home.to_str().expect("utf8 path"),
        );
        let config = {
            let __cw_config_init_2_0 = Some("moonshot".to_string());
            let __cw_config_init_2_1 = Some(codewhale_runtime::config::ProvidersConfig {
                moonshot: codewhale_runtime::config::ProviderConfig {
                    auth_mode: Some("kimi_oauth".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_2_value: Config = Default::default();
            __cw_config_init_2_value.provider = __cw_config_init_2_0;
            __cw_config_init_2_value.providers = __cw_config_init_2_1;
            __cw_config_init_2_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();
        assert!(
            inventory
                .candidates
                .iter()
                .all(|candidate| candidate.provider != ProviderKind::Moonshot),
            "unsupported Kimi CLI OAuth must not enter the routing inventory"
        );
        assert_eq!(
            std::fs::read_to_string(credential_path).expect("Kimi file remains untouched"),
            credential_raw
        );
    }

    #[test]
    fn inventory_uses_kimi_code_k3_route_context_not_generic_fallback() {
        let config = {
            let __cw_config_init_3_0 = Some("moonshot".to_string());
            let __cw_config_init_3_1 = Some(codewhale_runtime::config::ProvidersConfig {
                moonshot: codewhale_runtime::config::ProviderConfig {
                    api_key: Some("test-kimi-key".to_string()),
                    base_url: Some(
                        codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL
                            .to_string(),
                    ),
                    model: Some(
                        codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL
                            .to_string(),
                    ),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_3_value: Config = Default::default();
            __cw_config_init_3_value.provider = __cw_config_init_3_0;
            __cw_config_init_3_value.providers = __cw_config_init_3_1;
            __cw_config_init_3_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();
        let candidate = inventory
            .candidate(
                ProviderKind::Moonshot.as_str(),
                codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL,
            )
            .expect("configured Kimi Code K3 route");

        assert_eq!(candidate.context_window, 262_144);
        assert!(candidate.thinking_supported);
        assert!(candidate.tags.contains(&"thinking"));
        assert!(!candidate.tags.contains(&"long_context"));
    }

    /// #5441: the auto-router inventory carries a `_Nk` name-suffix window
    /// together with the fact that nobody verified it, so a classifier never
    /// reads a naming convention as a route capability.
    #[test]
    fn router_inventory_marks_name_suffix_windows_unverified() {
        let config = {
            let __cw_config_init_4_0 = Some("vllm".to_string());
            let __cw_config_init_4_1 = Some(codewhale_runtime::config::ProvidersConfig {
                vllm: codewhale_runtime::config::ProviderConfig {
                    base_url: Some("http://localhost:8000/v1".to_string()),
                    model: Some("qwen3-32b-256k".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut __cw_config_init_4_value: Config = Default::default();
            __cw_config_init_4_value.provider = __cw_config_init_4_0;
            __cw_config_init_4_value.providers = __cw_config_init_4_1;
            __cw_config_init_4_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();
        let candidate = inventory
            .candidate(ProviderKind::Vllm.as_str(), "qwen3-32b-256k")
            .expect("configured self-hosted route");
        assert_eq!(candidate.context_window, 256_000);
        assert!(
            candidate.context_window_unverified,
            "a name-suffix window must not enter the router payload as a fact"
        );

        let payload = inventory.router_context_json();
        assert!(
            payload.contains("\"context_window_unverified\":true"),
            "payload must serialize the marker: {payload}"
        );
    }

    #[test]
    fn inventory_includes_custom_api_key_env_route() {
        let _env_lock = crate::test_support::lock_test_env();
        let _custom_key = crate::test_support::EnvVarGuard::set("ACME_CUSTOM_KEY", "custom-key");
        let config = {
            let __cw_config_init_5_0 = Some("acme".to_string());
            let __cw_config_init_5_1 = Some(codewhale_runtime::config::ProvidersConfig {
                custom: std::collections::HashMap::from([(
                    "acme".to_string(),
                    codewhale_runtime::config::ProviderConfig {
                        kind: Some("openai-compatible".to_string()),
                        base_url: Some("https://api.acme.test/v1".to_string()),
                        model: Some("acme-coder".to_string()),
                        api_key_env: Some("ACME_CUSTOM_KEY".to_string()),
                        ..Default::default()
                    },
                )]),
                ..Default::default()
            });
            let mut __cw_config_init_5_value: Config = Default::default();
            __cw_config_init_5_value.provider = __cw_config_init_5_0;
            __cw_config_init_5_value.providers = __cw_config_init_5_1;
            __cw_config_init_5_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();
        assert!(
            inventory
                .candidates
                .iter()
                .any(|candidate| candidate.provider == ProviderKind::Custom
                    && candidate.model == "acme-coder"
                    && candidate.auth_source == ModelAuthSource::Env)
        );
    }

    #[test]
    fn inventory_router_timeout_secs_respects_config_with_clamp() {
        let _env_lock = crate::test_support::lock_test_env();

        // Unset: the legacy default (4 s) survives.
        let config = <Config as Default>::default();
        assert_eq!(
            ModelInventory::from_config(&config)
                .unwrap()
                .router_timeout_secs,
            4
        );

        // Explicit value is honored.
        let config = {
            let __cw_config_init_7_0 = Some(codewhale_runtime::config::AutoConfig {
                router: Some(codewhale_runtime::config::AutoRouterConfig {
                    provider: Some("custom".to_string()),
                    model: Some("local-router".to_string()),
                    thinking: None,
                    timeout_secs: Some(15),
                    ..Default::default()
                }),
                ..Default::default()
            });
            let mut __cw_config_init_7_value: Config = Default::default();
            __cw_config_init_7_value.auto = __cw_config_init_7_0;
            __cw_config_init_7_value
        };
        assert_eq!(
            ModelInventory::from_config(&config)
                .unwrap()
                .router_timeout_secs,
            15
        );

        // Out-of-range values clamp to the safety ceiling, never to zero.
        let config = {
            let __cw_config_init_8_0 = Some(codewhale_runtime::config::AutoConfig {
                router: Some(codewhale_runtime::config::AutoRouterConfig {
                    provider: Some("custom".to_string()),
                    model: Some("local-router".to_string()),
                    thinking: None,
                    timeout_secs: Some(9_999),
                    ..Default::default()
                }),
                ..Default::default()
            });
            let mut __cw_config_init_8_value: Config = Default::default();
            __cw_config_init_8_value.auto = __cw_config_init_8_0;
            __cw_config_init_8_value
        };
        assert_eq!(
            ModelInventory::from_config(&config)
                .unwrap()
                .router_timeout_secs,
            codewhale_runtime::config::MAX_AUTO_ROUTER_TIMEOUT_SECS
        );

        // Zero means "use the default", not an instant timeout.
        let config = {
            let __cw_config_init_9_0 = Some(codewhale_runtime::config::AutoConfig {
                router: Some(codewhale_runtime::config::AutoRouterConfig {
                    provider: Some("custom".to_string()),
                    model: Some("local-router".to_string()),
                    thinking: None,
                    timeout_secs: Some(0),
                    ..Default::default()
                }),
                ..Default::default()
            });
            let mut __cw_config_init_9_value: Config = Default::default();
            __cw_config_init_9_value.auto = __cw_config_init_9_0;
            __cw_config_init_9_value
        };
        assert_eq!(
            ModelInventory::from_config(&config)
                .unwrap()
                .router_timeout_secs,
            4
        );
    }

    #[test]
    fn inventory_ignores_unresolved_command_and_secret_auth_metadata() {
        let _env_lock = crate::test_support::lock_test_env();
        let temp = tempfile::tempdir().expect("isolated credential home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", temp.path());
        let _backend = crate::test_support::EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
        let _deepseek = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
        let _openai = crate::test_support::EnvVarGuard::remove("OPENAI_API_KEY");
        let _xai = crate::test_support::EnvVarGuard::remove("XAI_API_KEY");
        let mut providers = codewhale_runtime::config::ProvidersConfig::default();
        providers.openai.auth = Some(codewhale_config::ProviderAuthSourceToml {
            source: codewhale_config::AuthSourceKind::Command,
            command: vec!["secret-tool".to_string(), "lookup".to_string()],
            timeout_ms: Some(2000),
            secret_id: None,
        });
        providers.xai.auth = Some(codewhale_config::ProviderAuthSourceToml {
            source: codewhale_config::AuthSourceKind::Secret,
            command: Vec::new(),
            timeout_ms: None,
            secret_id: Some("codewhale/xai".to_string()),
        });
        let config = {
            let __cw_config_init_10_0 = Some("openai".to_string());
            let __cw_config_init_10_1 = Some(providers);
            let mut __cw_config_init_10_value: Config = Default::default();
            __cw_config_init_10_value.provider = __cw_config_init_10_0;
            __cw_config_init_10_value.providers = __cw_config_init_10_1;
            __cw_config_init_10_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();
        assert!(inventory.candidates.iter().all(|candidate| !matches!(
            candidate.provider,
            ProviderKind::Openai | ProviderKind::Xai
        )));
    }

    #[test]
    fn auto_router_config_overrides_default_classifier_route() {
        let config = {
            let __cw_config_init_11_0 = Some(codewhale_runtime::config::AutoConfig {
                cost_saving: None,
                cross_provider: None,
                router: Some(codewhale_runtime::config::AutoRouterConfig {
                    provider: Some("zai".to_string()),
                    model: Some("glm-5-turbo".to_string()),
                    thinking: Some("low".to_string()),
                    timeout_secs: None,
                    ..Default::default()
                }),
            });
            let mut __cw_config_init_11_value: Config = Default::default();
            __cw_config_init_11_value.auto = __cw_config_init_11_0;
            __cw_config_init_11_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();
        assert!(inventory.router_configured);
        assert_eq!(inventory.router_provider, ProviderKind::Zai);
        assert_eq!(inventory.router_model, "glm-5-turbo");
        assert_eq!(inventory.router_thinking.as_deref(), Some("low"));
    }

    /// A DeepSeek key must never, on its own, turn on a network classifier.
    /// `[auto.router]` stays legacy `model = auto` configuration; absent it,
    /// legacy Auto is local/free.
    #[test]
    fn a_deepseek_key_alone_never_elects_an_implicit_flash_classifier() {
        let _env_lock = crate::test_support::lock_test_env();
        let _deepseek = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "ds-key");
        let config = {
            let __cw_config_init_12_0 = Some("deepseek".to_string());
            let mut __cw_config_init_12_value: Config = Default::default();
            __cw_config_init_12_value.provider = __cw_config_init_12_0;
            __cw_config_init_12_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();

        assert!(
            !inventory.router_configured,
            "no [auto.router] means no configured classifier"
        );
        assert!(
            !inventory.router_available,
            "holding a DeepSeek key must not silently select deepseek-v4-flash as a classifier"
        );
    }

    #[test]
    fn an_explicit_legacy_auto_router_still_works_when_its_key_is_present() {
        let _env_lock = crate::test_support::lock_test_env();
        let _zai = crate::test_support::EnvVarGuard::set("ZAI_API_KEY", "zai-key");
        let config = {
            let __cw_config_init_13_0 = Some(codewhale_runtime::config::AutoConfig {
                cost_saving: None,
                router: Some(codewhale_runtime::config::AutoRouterConfig {
                    provider: Some("zai".to_string()),
                    model: Some("glm-5-turbo".to_string()),
                    thinking: None,
                    timeout_secs: None,
                    ..Default::default()
                }),
                cross_provider: None,
            });
            let mut __cw_config_init_13_value: Config = Default::default();
            __cw_config_init_13_value.auto = __cw_config_init_13_0;
            __cw_config_init_13_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();

        assert!(inventory.router_configured);
        assert!(inventory.router_available);
        assert_eq!(inventory.router_model, "glm-5-turbo");
    }

    #[test]
    fn inventory_marks_explicit_no_auth_separately_from_keyless_local() {
        let mut providers = codewhale_runtime::config::ProvidersConfig::default();
        providers.vllm.auth_mode = Some("none".to_string());
        providers.vllm.model = Some("local-model".to_string());
        let config = {
            let __cw_config_init_14_0 = Some("vllm".to_string());
            let __cw_config_init_14_1 = Some(providers);
            let mut __cw_config_init_14_value: Config = Default::default();
            __cw_config_init_14_value.provider = __cw_config_init_14_0;
            __cw_config_init_14_value.providers = __cw_config_init_14_1;
            __cw_config_init_14_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();
        let candidate = inventory
            .candidates
            .iter()
            .find(|candidate| {
                candidate.provider == ProviderKind::Vllm && candidate.model == "local-model"
            })
            .expect("vLLM no-auth candidate");

        assert_eq!(candidate.auth_source, ModelAuthSource::NoAuth);
        assert_eq!(
            candidate.readiness,
            crate::provider_readiness::ResolvedProviderReadiness::NoAuthUnchecked
        );
    }

    #[test]
    fn unready_candidates_are_never_provider_defaults() {
        use crate::provider_readiness::ResolvedProviderReadiness;

        let candidate = ModelRouteCandidate {
            provider: ProviderKind::Openai,
            provider_tag: "openai".into(),
            identity: Config::default()
                .builtin_provider_identity(ProviderKind::Openai)
                .unwrap(),
            provider_name: "openai".into(),
            provider_display_name: "OpenAI".into(),
            model: "gpt-5.5".to_string(),
            context_window: 128_000,
            context_window_unverified: false,
            user_declared: false,
            max_output: Some(16_384),
            thinking_supported: true,
            cache_telemetry_supported: false,
            auth_source: ModelAuthSource::Config,
            readiness: ResolvedProviderReadiness::MissingLogin,
            default_for_provider: false,
            tags: vec!["unready"],
        };
        assert!(!candidate.readiness.can_attempt());
        assert!(!candidate.default_for_provider);
        assert!(candidate.tags.contains(&"unready"));
    }

    #[test]
    fn active_default_never_falls_back_to_unready_candidate() {
        let inventory = ModelInventory {
            active_provider: ProviderKind::Openai,
            active_identity: Config::default()
                .builtin_provider_identity(ProviderKind::Openai)
                .unwrap(),
            router_provider: ProviderKind::Deepseek,
            router_identity: None,
            router_model: "deepseek-v4-flash".to_string(),
            router_thinking: None,
            router_timeout_secs: 4,
            router_configured: false,
            router_available: false,
            router_kind: AutoRouterKind::Chat,
            router_decision_route: None,
            router_base_url: None,
            router_min_confidence_bp: 5_000,
            router_setup_issue: None,
            cross_provider_auto: false,
            candidates: vec![ModelRouteCandidate {
                provider: ProviderKind::Openai,
                provider_tag: "openai".into(),
                identity: Config::default()
                    .builtin_provider_identity(ProviderKind::Openai)
                    .unwrap(),
                provider_name: "openai".into(),
                provider_display_name: "OpenAI".into(),
                model: "unsupported-model".to_string(),
                context_window: 1,
                context_window_unverified: false,
                user_declared: false,
                max_output: Some(1),
                thinking_supported: false,
                cache_telemetry_supported: false,
                auth_source: ModelAuthSource::Config,
                readiness: crate::provider_readiness::ResolvedProviderReadiness::InvalidRoute,
                default_for_provider: false,
                tags: vec!["unready"],
            }],
        };

        assert!(inventory.active_default().is_none());
    }

    #[test]
    fn router_context_is_runnable_and_redacts_auth_and_failure_details() {
        let _env_lock = crate::test_support::lock_test_env();
        let _deepseek = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "ds-key");
        let mut inventory = ModelInventory::from_config(&Config::default()).unwrap();
        let candidate = inventory
            .candidates
            .iter_mut()
            .find(|candidate| candidate.provider == ProviderKind::Deepseek)
            .expect("DeepSeek inventory candidate");
        candidate.readiness =
            crate::provider_readiness::ResolvedProviderReadiness::SavedLastCheckFailed {
                category: codewhale_error_taxonomy::ErrorCategory::Authentication,
                message: "Bearer super-secret-router-token".to_string(),
            };
        inventory.candidates.push(ModelRouteCandidate {
            provider: ProviderKind::Openai,
            provider_tag: "openai".into(),
            identity: Config::default()
                .builtin_provider_identity(ProviderKind::Openai)
                .unwrap(),
            provider_name: "openai".into(),
            provider_display_name: "OpenAI".into(),
            model: "unsupported-model".to_string(),
            context_window: 1,
            context_window_unverified: false,
            user_declared: false,
            max_output: Some(1),
            thinking_supported: false,
            cache_telemetry_supported: false,
            auth_source: ModelAuthSource::Config,
            readiness: crate::provider_readiness::ResolvedProviderReadiness::InvalidRoute,
            default_for_provider: false,
            tags: vec!["unready"],
        });

        let json = inventory.router_context_json();

        assert!(json.contains("deepseek-v4"));
        assert!(!json.contains("super-secret-router-token"));
        assert!(!json.contains("auth_source"));
        assert!(!json.contains("unsupported-model"));
    }

    #[test]
    fn router_context_names_only_the_active_provider_by_default() {
        // #4411: a Z.ai session with a DeepSeek key in the environment must
        // not disclose the DeepSeek routes — or the fact that a DeepSeek
        // credential exists — to the classifier.
        let _env_lock = crate::test_support::lock_test_env();
        let _deepseek = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "ds-key");
        let _zai = crate::test_support::EnvVarGuard::set("ZAI_API_KEY", "zai-key");
        let config = {
            let __cw_config_init_15_0 = Some("zai".to_string());
            let mut __cw_config_init_15_value: Config = Default::default();
            __cw_config_init_15_value.provider = __cw_config_init_15_0;
            __cw_config_init_15_value
        };

        let inventory = ModelInventory::from_config(&config).unwrap();
        assert!(
            inventory
                .candidates
                .iter()
                .any(|candidate| candidate.provider == ProviderKind::Deepseek),
            "the full inventory still knows about DeepSeek for pickers/explicit routes"
        );

        let json = inventory.router_context_json();
        let payload: serde_json::Value =
            serde_json::from_str(&json).expect("router context is JSON");
        let providers: Vec<&str> = payload["candidates"]
            .as_array()
            .expect("candidate array")
            .iter()
            .map(|candidate| candidate["provider_name"].as_str().expect("provider name"))
            .collect();

        assert!(!providers.is_empty(), "active provider routes must remain");
        assert!(
            providers.iter().all(|provider| *provider == "zai"),
            "classifier payload leaked another provider: {json}"
        );
        assert!(!json.contains("deepseek"), "{json}");
    }

    #[test]
    fn router_context_includes_other_providers_under_persisted_opt_in() {
        let _env_lock = crate::test_support::lock_test_env();
        let _deepseek = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "ds-key");
        let _zai = crate::test_support::EnvVarGuard::set("ZAI_API_KEY", "zai-key");
        let config = {
            let __cw_config_init_16_0 = Some("zai".to_string());
            let __cw_config_init_16_1 = Some(codewhale_runtime::config::AutoConfig {
                cost_saving: None,
                cross_provider: Some(true),
                router: None,
            });
            let mut __cw_config_init_16_value: Config = Default::default();
            __cw_config_init_16_value.provider = __cw_config_init_16_0;
            __cw_config_init_16_value.auto = __cw_config_init_16_1;
            __cw_config_init_16_value
        };

        let json = ModelInventory::from_config(&config)
            .unwrap()
            .router_context_json();

        assert!(json.contains("\"zai\""), "{json}");
        assert!(json.contains("deepseek"), "{json}");
    }

    #[test]
    fn implicit_deepseek_classifier_is_out_of_scope_for_another_active_provider() {
        // #4411: the default classifier route is DeepSeek flash. Calling it
        // from a Z.ai session would send the turn's prompt to a second
        // provider, so it stays unavailable without an explicit opt-in.
        let _env_lock = crate::test_support::lock_test_env();
        let _deepseek = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "ds-key");
        let _zai = crate::test_support::EnvVarGuard::set("ZAI_API_KEY", "zai-key");
        let zai = {
            let __cw_config_init_17_0 = Some("zai".to_string());
            let mut __cw_config_init_17_value: Config = Default::default();
            __cw_config_init_17_value.provider = __cw_config_init_17_0;
            __cw_config_init_17_value
        };
        assert!(!ModelInventory::from_config(&zai).unwrap().router_available);

        // `cross_provider = true` widens which candidates Auto may pick; it is
        // NOT a classifier election. With the implicit DeepSeek-flash default
        // removed, no network classifier runs without an explicit
        // `[auto.router]` route — a scope opt-in alone stays local/free.
        let opted_in = {
            let __cw_config_init_18_0 = Some(codewhale_runtime::config::AutoConfig {
                cost_saving: None,
                cross_provider: Some(true),
                router: None,
            });
            let mut __cw_config_init_18_value: Config = zai.clone();
            __cw_config_init_18_value.auto = __cw_config_init_18_0;
            __cw_config_init_18_value
        };
        let widened = ModelInventory::from_config(&opted_in).unwrap();
        assert!(!widened.router_available);
        assert!(widened.auto_scope_allows(ProviderKind::Deepseek.as_str()));

        // An explicitly configured `[auto.router]` is itself a persisted
        // opt-in for that classifier route.
        let explicit_router = {
            let __cw_config_init_19_0 = Some(codewhale_runtime::config::AutoConfig {
                cost_saving: None,
                cross_provider: None,
                router: Some(codewhale_runtime::config::AutoRouterConfig {
                    provider: Some("deepseek".to_string()),
                    model: Some("deepseek-v4-flash".to_string()),
                    thinking: None,
                    timeout_secs: None,
                    ..Default::default()
                }),
            });
            let mut __cw_config_init_19_value: Config = zai.clone();
            __cw_config_init_19_value.auto = __cw_config_init_19_0;
            __cw_config_init_19_value
        };
        assert!(
            ModelInventory::from_config(&explicit_router)
                .unwrap()
                .router_available
        );

        // A DeepSeek session gets no free classifier either: with the
        // implicit flash default removed, only an explicit `[auto.router]`
        // elects a network classifier, active provider or not.
        let deepseek = {
            let __cw_config_init_20_0 = Some("deepseek".to_string());
            let mut __cw_config_init_20_value: Config = Default::default();
            __cw_config_init_20_value.provider = __cw_config_init_20_0;
            __cw_config_init_20_value
        };
        assert!(
            !ModelInventory::from_config(&deepseek)
                .unwrap()
                .router_available
        );
    }

    #[test]
    fn declared_inventory_ids_remain_case_distinct() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let mut config: Config = toml::from_str(include_str!(
            "../../config/tests/fixtures/custom_models.toml"
        ))
        .unwrap();
        let declaration = config.custom_models.as_mut().unwrap().first_mut().unwrap();
        declaration.id = "Preview-fixture".into();
        let mut other = declaration.clone();
        other.id = "preview-fixture".into();
        other.limit.as_mut().unwrap().context = Some(128000);
        config.custom_models.as_mut().unwrap().push(other);
        config
            .set_provider_api_key_override(
                &config.test_identity_for_kind(ProviderKind::Deepseek),
                Some("fixture-key".into()),
            )
            .unwrap();
        let inventory = ModelInventory::from_config(&config).unwrap();
        for (id, context) in [("Preview-fixture", 96000), ("preview-fixture", 128000)] {
            let candidate = inventory
                .candidate(ProviderKind::Deepseek.as_str(), id)
                .unwrap();
            assert!(candidate.user_declared);
            assert_eq!(candidate.model, id);
            assert_eq!(candidate.context_window, context);
        }
        assert!(
            inventory
                .candidate(ProviderKind::Deepseek.as_str(), "PREVIEW-FIXTURE")
                .is_none()
        );
    }

    #[test]
    fn ollama_inventory_default_uses_only_the_fresh_exact_endpoint_roster() {
        use codewhale_config::catalog::{
            CatalogOffering, CatalogRefreshError, CatalogSource, ProviderCatalogDelta,
            base_url_fingerprint, now_unix,
        };

        let _env = crate::test_support::lock_test_env();
        let _live = crate::provider_lake::lock_live_snapshot();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        crate::provider_catalog_live::reset_cache_for_test();
        crate::provider_lake::clear_live_snapshot();
        let mut config = {
            let __cw_config_init_21_0 = Some("ollama".to_string());
            let mut __cw_config_init_21_value: Config = Default::default();
            __cw_config_init_21_value.provider = __cw_config_init_21_0;
            __cw_config_init_21_value
        };
        let endpoint = "http://localhost:11445/v1";
        config
            .provider_config_for_mut(&config.test_identity_for_kind(ProviderKind::Ollama))
            .unwrap()
            .base_url = Some(endpoint.into());
        assert_eq!(
            provider_default_model(
                &config,
                &(config).test_identity_for_kind(ProviderKind::Ollama)
            ),
            "unknown"
        );
        assert!(
            ModelInventory::from_config(&config)
                .unwrap()
                .candidates
                .iter()
                .all(|row| { row.provider != ProviderKind::Ollama || row.model != "unknown" })
        );
        let fingerprint = base_url_fingerprint(endpoint);
        let now = now_unix();
        let ticket = crate::provider_catalog_live::begin_refresh_for_identity(
            ProviderKind::Ollama,
            "ollama",
            endpoint,
        );
        crate::provider_catalog_live::record_success_if_current(
            &ticket,
            ProviderCatalogDelta {
                provider: "ollama".into(),
                base_url_fingerprint: fingerprint.clone(),
                fetched_at: now,
                offerings: vec![CatalogOffering {
                    provider: "ollama".into(),
                    wire_model_id: "qwen2.5:0.5b".into(),
                    endpoint_key: "chat".into(),
                    default_for_provider: true,
                    source: CatalogSource::Live {
                        base_url_fingerprint: fingerprint.clone(),
                        fetched_at: now,
                    },
                    ..Default::default()
                }],
            },
        );
        assert_eq!(
            provider_default_model(
                &config,
                &(config).test_identity_for_kind(ProviderKind::Ollama)
            ),
            "qwen2.5:0.5b"
        );
        let inventory = ModelInventory::from_config(&config).unwrap();
        assert!(inventory.candidates.iter().any(|row| {
            row.provider == ProviderKind::Ollama
                && row.model == "qwen2.5:0.5b"
                && row.default_for_provider
        }));
        let mut other = config.clone();
        other
            .provider_config_for_mut(&other.test_identity_for_kind(ProviderKind::Ollama))
            .unwrap()
            .base_url = Some("http://localhost:11446/v1".into());
        assert_eq!(
            provider_default_model(
                &other,
                &(other).test_identity_for_kind(ProviderKind::Ollama)
            ),
            "unknown"
        );
        crate::provider_catalog_live::record_failure_if_current(
            &ticket,
            "ollama",
            &fingerprint,
            CatalogRefreshError::Network,
        );
        assert_eq!(
            provider_default_model(
                &config,
                &(config).test_identity_for_kind(ProviderKind::Ollama)
            ),
            "unknown"
        );
        config
            .set_provider_model_override(
                &config.test_identity_for_kind(ProviderKind::Ollama),
                Some("chosen:tag".into()),
            )
            .unwrap();
        assert_eq!(
            provider_default_model(
                &config,
                &(config).test_identity_for_kind(ProviderKind::Ollama)
            ),
            "chosen:tag"
        );
        crate::provider_catalog_live::reset_cache_for_test();
        crate::provider_lake::clear_live_snapshot();
    }
}

#[cfg(test)]
mod decision_router_inventory_tests {
    use super::*;

    fn with_router(
        router: codewhale_runtime::config::AutoRouterConfig,
        openrouter_key: bool,
    ) -> Config {
        {
            let __cw_config_init_22_0 = Some("deepseek".to_string());
            let __cw_config_init_22_1 = Some(codewhale_runtime::config::ProvidersConfig {
                openrouter: codewhale_runtime::config::ProviderConfig {
                    api_key: openrouter_key.then(|| "or-test-key".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            });
            let __cw_config_init_22_2 = Some(codewhale_runtime::config::AutoConfig {
                cost_saving: None,
                cross_provider: None,
                router: Some(router),
            });
            let mut __cw_config_init_22_value: Config = Default::default();
            __cw_config_init_22_value.provider = __cw_config_init_22_0;
            __cw_config_init_22_value.providers = __cw_config_init_22_1;
            __cw_config_init_22_value.auto = __cw_config_init_22_2;
            __cw_config_init_22_value
        }
    }

    fn decision(provider: &str) -> codewhale_runtime::config::AutoRouterConfig {
        codewhale_runtime::config::AutoRouterConfig {
            kind: Some("decision".to_string()),
            provider: Some(provider.to_string()),
            model: Some("typesafe/jev-1.13".to_string()),
            ..Default::default()
        }
    }

    /// Tuple fields drop in order: restore the environment, then unlock.
    fn hermetic() -> (
        crate::test_support::EnvVarGuard,
        crate::test_support::EnvVarGuard,
        crate::test_support::TestEnvLock,
    ) {
        let lock = crate::test_support::lock_test_env();
        (
            crate::test_support::EnvVarGuard::remove("OPENROUTER_API_KEY"),
            crate::test_support::EnvVarGuard::remove("TYPESAFE_API_KEY"),
            lock,
        )
    }

    #[test]
    fn decision_router_on_openrouter_needs_the_openrouter_key() {
        let _env = hermetic();
        let with_key =
            ModelInventory::from_config(&with_router(decision("openrouter"), true)).unwrap();
        assert!(with_key.router_configured);
        assert!(with_key.router_available);
        assert_eq!(with_key.router_kind, AutoRouterKind::Decision);
        assert_eq!(
            with_key.router_decision_route,
            Some(DecisionRouterRoute::Openrouter)
        );
        assert_eq!(
            with_key.router_thinking, None,
            "decision models ignore thinking"
        );
        assert_eq!(with_key.router_min_confidence_bp, 5_000);
        assert_eq!(with_key.router_setup_issue, None);

        let without_key =
            ModelInventory::from_config(&with_router(decision("openrouter"), false)).unwrap();
        assert!(without_key.router_configured);
        assert!(!without_key.router_available);
        assert_eq!(
            without_key.router_setup_issue,
            Some(AutoRouterSetupIssue::MissingKey)
        );
    }

    #[test]
    fn unknown_kind_or_unsupported_decision_provider_is_not_configured() {
        let _env = hermetic();
        let bogus = codewhale_runtime::config::AutoRouterConfig {
            kind: Some("bogus".to_string()),
            ..decision("openrouter")
        };
        let inventory = ModelInventory::from_config(&with_router(bogus, true)).unwrap();
        assert!(!inventory.router_configured);
        assert!(!inventory.router_available);
        assert_eq!(
            inventory.router_setup_issue,
            Some(AutoRouterSetupIssue::UnknownKind)
        );

        let zai = ModelInventory::from_config(&with_router(decision("zai"), true)).unwrap();
        assert!(!zai.router_configured);
        assert_eq!(
            zai.router_setup_issue,
            Some(AutoRouterSetupIssue::UnsupportedDecisionProvider)
        );
    }

    #[test]
    fn a_chat_router_with_an_unknown_thinking_tier_is_not_configured() {
        let _env = hermetic();
        let chat = |thinking: &str| codewhale_runtime::config::AutoRouterConfig {
            kind: Some("chat".to_string()),
            provider: Some("openrouter".to_string()),
            model: Some("openai/gpt-5-mini".to_string()),
            thinking: Some(thinking.to_string()),
            ..Default::default()
        };
        let typo = ModelInventory::from_config(&with_router(chat("hgih"), true)).unwrap();
        assert!(!typo.router_configured);
        assert!(!typo.router_available);
        assert_eq!(
            typo.router_setup_issue,
            Some(AutoRouterSetupIssue::InvalidThinking)
        );

        let valid = ModelInventory::from_config(&with_router(chat("low"), true)).unwrap();
        assert!(valid.router_available);
        assert_eq!(valid.router_setup_issue, None);
        assert_eq!(valid.router_thinking.as_deref(), Some("low"));
    }

    #[test]
    fn a_chat_router_whose_provider_cannot_serve_the_model_is_not_configured() {
        let _env = hermetic();
        let chat = |provider: &str, model: &str| codewhale_runtime::config::AutoRouterConfig {
            kind: Some("chat".to_string()),
            provider: Some(provider.to_string()),
            model: Some(model.to_string()),
            ..Default::default()
        };
        // A model from another provider's namespace, either direction.
        for (provider, model) in [("deepseek", "gpt-5-mini"), ("zai", "deepseek-v4-flash")] {
            let wrong =
                ModelInventory::from_config(&with_router(chat(provider, model), true)).unwrap();
            assert!(!wrong.router_configured, "{provider}/{model}");
            assert_eq!(
                wrong.router_setup_issue,
                Some(AutoRouterSetupIssue::InvalidModel),
                "{provider}/{model}"
            );
        }

        let valid =
            ModelInventory::from_config(&with_router(chat("deepseek", "deepseek-v4-flash"), true))
                .unwrap();
        assert!(valid.router_configured);
        assert_ne!(
            valid.router_setup_issue,
            Some(AutoRouterSetupIssue::InvalidModel)
        );
    }

    #[test]
    fn a_router_table_with_only_tuning_keys_is_declared_and_incomplete() {
        let _env = hermetic();
        let tuning_only = [
            codewhale_runtime::config::AutoRouterConfig {
                timeout_secs: Some(3),
                ..Default::default()
            },
            codewhale_runtime::config::AutoRouterConfig {
                min_confidence: Some(0.6),
                ..Default::default()
            },
            codewhale_runtime::config::AutoRouterConfig {
                thinking: Some("off".to_string()),
                ..Default::default()
            },
            codewhale_runtime::config::AutoRouterConfig {
                base_url: Some("https://api.typesafe.ai/v1".to_string()),
                ..Default::default()
            },
        ];
        for router in tuning_only {
            let inventory =
                ModelInventory::from_config(&with_router(router.clone(), true)).unwrap();
            assert!(!inventory.router_available, "{router:?}");
            assert_eq!(
                inventory.router_setup_issue,
                Some(AutoRouterSetupIssue::Incomplete),
                "{router:?}"
            );
        }
    }

    #[test]
    fn min_confidence_is_clamped() {
        let _env = hermetic();
        for (configured, expected) in [
            (Some(2.0), 10_000),
            (Some(-1.0), 0),
            (Some(0.35), 3_500),
            (None, 5_000),
        ] {
            let router = codewhale_runtime::config::AutoRouterConfig {
                min_confidence: configured,
                ..decision("openrouter")
            };
            assert_eq!(
                ModelInventory::from_config(&with_router(router, true))
                    .unwrap()
                    .router_min_confidence_bp,
                expected,
                "{configured:?}"
            );
        }
    }
}
