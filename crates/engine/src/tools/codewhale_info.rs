use async_trait::async_trait;
use codewhale_config::AppMode;
use codewhale_execpolicy::ApprovalMode;
use codewhale_runtime::config::Config;
use serde_json::{Value, json};

use crate::install_info::{self, InstallCatalog};

use super::spec::{
    ApprovalRequirement, ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec,
};

const ACTIONS: &[&str] = &["overview", "providers", "models", "agent_routes", "docs"];
const DEFAULT_MODELS: usize = 25;
const MAX_MODELS: usize = 100;
const MAX_PROFILES: usize = 64;
const MAX_FLEET_ROUTES: usize = 64;

pub struct InstallSession {
    pub config: Config,
    pub route: Option<SessionRoute>,
}

pub struct SessionRoute {
    pub model: String,
    pub auto_model: bool,
    pub mode: AppMode,
}

impl InstallSession {
    fn provider(&self) -> Option<String> {
        self.config
            .active_provider_identity()
            .ok()
            .map(|identity| identity.key.as_str().to_string())
    }

    fn model(&self) -> String {
        self.route
            .as_ref()
            .map_or_else(|| self.config.default_model(), |route| route.model.clone())
    }
}

struct Request {
    action: &'static str,
    query: String,
    provider: Option<String>,
    offset: usize,
    limit: usize,
}

pub struct CodewhaleInfoTool;

#[async_trait]
impl ToolSpec for CodewhaleInfoTool {
    fn name(&self) -> &'static str {
        "codewhale_info"
    }

    fn description(&self) -> &'static str {
        "Look up what this Codewhale install can do: version and session route, providers and whether each has a credential, models with price, limits and whether this session can route to them, the routes the agent tool accepts, and documentation links. Use it instead of reading config files or source. Never returns credential values."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ACTIONS,
                    "description": "overview: version, session route, Fleet, permissions, model list source and counts. providers: every known provider, configured or not. models: search the model list; also names the providers serving each match and the providers usable now. agent_routes: what agent accepts here and how to use another provider. docs: stable documentation links for a topic; the full index is https://codewhale.net/llms.txt."
                },
                "query": {
                    "type": "string",
                    "description": "models: words in a model id or name, such as \"hy4.1 flash\". docs: a topic. Required for docs, and for models unless provider is given."
                },
                "provider": {
                    "type": "string",
                    "description": "models: only this provider id."
                },
                "limit": {
                    "type": "integer", "minimum": 1, "maximum": MAX_MODELS,
                    "description": "models: rows to return, default 25."
                },
                "offset": {
                    "type": "integer", "minimum": 0,
                    "description": "models: the next_offset from the previous page."
                }
            },
            "required": ["action"],
            "additionalProperties": false
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly]
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        ApprovalRequirement::Auto
    }

    fn supports_parallel(&self) -> bool {
        true
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        let request = parse_request(&input)?;
        if request.action == "docs" {
            return to_result(&docs(&request.query));
        }
        let session = context.install_session.clone().ok_or_else(|| {
            ToolError::not_available("this host did not attach its install configuration")
        })?;
        install_info::ensure_model_list(&session.config).await;
        let context = context.clone();
        #[cfg(any(test, feature = "test-support"))]
        let env_ticket = crate::test_support::env_scope_ticket();
        let answer = tokio::task::spawn_blocking(move || {
            #[cfg(any(test, feature = "test-support"))]
            let _membership = crate::test_support::join_env_scope(env_ticket);
            let catalog = InstallCatalog::load(&session.config);
            match request.action {
                "overview" => overview(&session, &catalog, &context),
                "providers" => providers(&catalog),
                "models" => models(&session, &catalog, &request),
                _ => agent_routes(&session, &catalog, &context),
            }
        })
        .await
        .map_err(|error| ToolError::execution_failed(error.to_string()))?;
        to_result(&answer)
    }
}

fn to_result(answer: &Value) -> Result<ToolResult, ToolError> {
    ToolResult::json(answer).map_err(|error| ToolError::execution_failed(error.to_string()))
}

fn parse_request(input: &Value) -> Result<Request, ToolError> {
    let text = |key: &str| match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => {
            Ok(Some(value.trim().to_string()).filter(|value| !value.is_empty()))
        }
        Some(_) => Err(ToolError::invalid_input(format!(
            "`{key}` must be a string"
        ))),
    };
    let number = |key: &str| match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => codewhale_tools::json_nonnegative_integer(value)
            .and_then(|value| usize::try_from(value).ok())
            .map(Some)
            .ok_or_else(|| {
                ToolError::invalid_input(format!("`{key}` must be a non-negative integer"))
            }),
    };
    let requested = text("action")?.unwrap_or_default();
    let action = ACTIONS
        .iter()
        .copied()
        .find(|action| *action == requested)
        .ok_or_else(|| {
            ToolError::invalid_input(format!("`action` must be one of {}", ACTIONS.join(", ")))
        })?;
    let query = text("query")?;
    let provider = text("provider")?;
    if action == "docs" && query.is_none() {
        return Err(ToolError::invalid_input("docs needs a `query` topic"));
    }
    if action == "models" && query.is_none() && provider.is_none() {
        return Err(ToolError::invalid_input(
            "models needs a `query`, a `provider`, or both",
        ));
    }
    Ok(Request {
        action,
        query: query.unwrap_or_default(),
        provider,
        offset: number("offset")?.unwrap_or(0),
        limit: number("limit")?
            .unwrap_or(DEFAULT_MODELS)
            .clamp(1, MAX_MODELS),
    })
}

fn overview(session: &InstallSession, catalog: &InstallCatalog, context: &ToolContext) -> Value {
    let (fleet, fleet_error) = selected_fleet(context);
    let configured = catalog.providers().filter(|info| info.configured).count();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "build": env!("CODEWHALE_BUILD_VERSION"),
        "session": session.route.as_ref().map(|route| json!({
            "provider": session.provider(),
            "model": route.model,
            "auto_model": route.auto_model,
            "mode": match route.mode {
                AppMode::Plan => "plan",
                _ => "work",
            },
            "permissions": permission_label(context.approval_mode),
        })),
        "default_route": {
            "provider": session.provider(),
            "model": session.config.default_model(),
        },
        "fleet": fleet,
        "fleet_error": fleet_error,
        "model_list": install_info::model_list_info(),
        "counts": {
            "providers_known": catalog.providers().count(),
            "providers_configured": configured,
            "providers_usable": catalog.usable_provider_ids().len(),
            "providers_in_model_list": catalog.catalog_provider_count(),
            "models": catalog.model_count(),
        },
    })
}

fn permission_label(mode: ApprovalMode) -> &'static str {
    match mode {
        ApprovalMode::Suggest => "ask",
        ApprovalMode::AcceptEdits => "accept_edits",
        ApprovalMode::Auto => "auto_review",
        ApprovalMode::Bypass => "full_access",
        ApprovalMode::Never => "never",
    }
}

fn selected_fleet(context: &ToolContext) -> (Option<Value>, Option<&'static str>) {
    match crate::fleet::store::resolve_selected_fleet(&context.workspace) {
        Ok(selected) => (
            selected.map(|fleet| json!({"name": fleet.name, "scope": fleet.scope.label()})),
            None,
        ),
        Err(_) => (
            None,
            Some("the selected Fleet is missing or unreadable; the user can repair it in /fleet"),
        ),
    }
}

fn providers(catalog: &InstallCatalog) -> Value {
    let mut rows: Vec<_> = catalog.providers().collect();
    rows.sort_by_key(|info| (!info.active, !info.usable, !info.configured));
    json!({
        "usable_now": catalog.usable_provider_ids(),
        "providers": rows,
        "help": "usable means configured with a credential present; no request was sent to check it. The user adds a credential with /provider or `codewhale auth set --provider <id>`.",
    })
}

fn models(session: &InstallSession, catalog: &InstallCatalog, request: &Request) -> Value {
    let found = catalog.search(
        &session.config,
        &request.query,
        request.provider.as_deref(),
        request.offset,
        Some(request.limit),
    );
    let mut answer = json!({
        "query": request.query,
        "provider": request.provider,
        "session_provider": session.provider(),
        "usable_providers": catalog.usable_provider_ids(),
        "model_list": install_info::model_list_info(),
        "result": found,
    });
    if found.total == 0 {
        answer["help"] = json!(
            "No match. Try fewer words. `codewhale models --update` downloads the current model list."
        );
    }
    answer
}

fn agent_routes(
    session: &InstallSession,
    catalog: &InstallCatalog,
    context: &ToolContext,
) -> Value {
    let config = &session.config;
    let provider = session.provider().unwrap_or_default();
    let route = |route_provider: &str, model: &str| {
        let (routable, status) = catalog.route_status(config, route_provider, model);
        json!({
            "provider": route_provider,
            "model": model,
            "routable": routable,
            "route_status": status,
        })
    };
    let (fleet, mut fleet_error) = selected_fleet(context);
    let fleet_models = match crate::fleet::members::fleet_models(&context.workspace) {
        Ok(models) => models,
        Err(_) => {
            fleet_error.get_or_insert(
                "the selected Fleet is missing or unreadable; the user can repair it in /fleet",
            );
            Vec::new()
        }
    };
    let fleet_routes: Vec<_> = fleet_models
        .iter()
        .take(MAX_FLEET_ROUTES)
        .map(|model| {
            let mut row = route(&model.provider, &model.model);
            row["selector"] = json!({"model": format!("{}/{}", model.provider, model.model)});
            row["roles"] = json!(model.roles);
            row
        })
        .collect();

    let roster = crate::fleet::identity::load_effective_roster(
        &config.fleet_config(),
        &context.workspace,
        context.plugin_registry.as_deref(),
    );
    let saved: Vec<_> = roster
        .members()
        .iter()
        .filter(|member| member.origin != crate::fleet::roster::ProfileOrigin::BuiltIn)
        .collect();
    let profiles: Vec<_> = saved
        .iter()
        .take(MAX_PROFILES)
        .map(|member| {
            let identity = crate::fleet::identity::FleetMemberIdentity::from_member(member);
            let exact = identity
                .model_id
                .as_deref()
                .filter(|model| !model.eq_ignore_ascii_case("auto"));
            json!({
                "profile": identity.member_id,
                "type": crate::fleet::worker_runtime::roster_member_agent_type(member).as_str(),
                "route": match (exact, identity.provider_id.as_deref()) {
                    (Some(model), pinned) => route(pinned.unwrap_or(&provider), model),
                    (None, Some(pinned)) => json!({"provider": pinned, "model": "provider default"}),
                    (None, None) => json!("session"),
                },
            })
        })
        .collect();

    let mut role_pins: Vec<_> = config.subagent_model_overrides().into_iter().collect();
    role_pins.sort_by(|left, right| left.0.cmp(&right.0));
    let role_pins: Vec<_> = role_pins
        .iter()
        .map(|(role, pin)| {
            json!({
                "type": role,
                "route": route(pin.provider.as_deref().unwrap_or(&provider), &pin.model),
            })
        })
        .collect();

    let task_model = if fleet_error.is_some() {
        "A task `model` is refused until the selected Fleet can be read.".to_string()
    } else if fleet_models.is_empty() {
        format!(
            "No Fleet is selected: a task `model` may be the session model or an exact provider/model this install can route with a credential present. A bare model uses the session provider ({provider}). Selecting another credentialed provider can start paid work on that provider."
        )
    } else {
        "A task `model` must be the session model or a selector in fleet_routes.".to_string()
    };
    let other_provider = "Pass `model` as an exact `provider/model` for any provider in usable_providers; selecting one can start paid work on that provider. A saved profile that names another provider is passed through `profile` (omit `type`); `/fleet add <provider> <model>` makes it a Fleet route.";
    json!({
        "session_route": {"provider": provider, "model": session.model()},
        "usable_providers": catalog.usable_provider_ids(),
        "task_model": task_model,
        "other_provider": other_provider,
        "fleet": fleet,
        "fleet_error": fleet_error,
        "fleet_routes": fleet_routes,
        "fleet_route_count": fleet_models.len(),
        "role_pins": role_pins,
        "profiles": profiles,
        "profile_count": saved.len(),
        "profile_load_issue_count": roster.profile_load_issues().len(),
        "cwd": "A child `cwd` must be inside the parent workspace or one of its managed worktrees.",
    })
}

fn docs(query: &str) -> Value {
    let hits = install_info::search_docs(query);
    json!({
        "query": query,
        "pages": hits,
        "index": install_info::DOCS_INDEX_URL,
    })
}

#[cfg(test)]
#[path = "codewhale_info/tests.rs"]
mod tests;
