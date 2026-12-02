use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::{Query, State};
use serde::Deserialize;
use serde_json::{Value, json};

use codewhale_engine::project_context::{
    InstructionBudgets, InstructionSettings, assemble_instruction_block,
    capture_instruction_context, estimate_instruction_tokens,
};
use codewhale_engine::runtime_threads::ThreadRecord;
use codewhale_runtime::config::Config;
use codewhale_skills::{SkillListingConfig, SkillSource};

use super::context::{STANDING_MAX_ITEMS, inert_text, standing_display_path};
use super::{ApiError, RuntimeApiState};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CustomizationsQuery {
    workspace: PathBuf,
    thread_id: Option<String>,
}

fn denied() -> ApiError {
    ApiError::forbidden("workspace is unknown or outside the selected thread")
        .with_code("workspace_mismatch")
}

pub(super) async fn get(
    State(state): State<RuntimeApiState>,
    Query(query): Query<CustomizationsQuery>,
) -> Result<Json<Value>, ApiError> {
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        let same_recorded_root = |recorded: &Path, canonical: &Path| {
            use codewhale_util::path_identity::metadata_is_link_or_reparse;

            recorded == canonical
                || (recorded.is_absolute()
                    && std::fs::symlink_metadata(recorded).is_ok_and(|metadata| {
                        metadata.is_dir() && !metadata_is_link_or_reparse(&metadata)
                    })
                    && recorded.canonicalize().is_ok_and(|path| path == canonical))
        };
        if !query.workspace.is_absolute() {
            return Err(denied());
        }
        let canonical = query.workspace.canonicalize().map_err(|_| denied())?;
        let scope = {
            let scopes = state.workspace_scopes.scopes.lock();
            scopes.get(&query.workspace).cloned().or_else(|| {
                scopes
                    .values()
                    .find(|scope| scope.canonical == canonical)
                    .cloned()
            })
        };
        if let Some(scope) = &scope {
            if scope.canonical != canonical {
                return Err(denied());
            }
            scope.validate_sync().map_err(|_| denied())?;
        }

        let thread = query
            .thread_id
            .as_deref()
            .map(|id| state.runtime_threads.read_thread_record(id))
            .transpose()
            .map_err(|_| denied())?;
        if let Some(thread) = &thread {
            if !scope
                .as_ref()
                .is_some_and(|scope| scope.lexical == thread.workspace)
                && !same_recorded_root(&thread.workspace, &canonical)
            {
                return Err(denied());
            }
        } else if scope.is_none()
            && !codewhale_runtime::config::is_workspace_trusted(&canonical)
            && !state
                .runtime_threads
                .has_recorded_workspace(|recorded| same_recorded_root(recorded, &canonical))
                .map_err(|_| denied())?
        {
            return Err(denied());
        }
        let (workspace, directory) =
            codewhale_util::workspace_dir::open_pinned_workspace_directory(&canonical)
                .map_err(|_| denied())?;
        if workspace != canonical
            || scope.as_ref().is_some_and(|scope| {
                !codewhale_util::files::same_file(&scope.directory, &directory).unwrap_or(false)
            })
        {
            return Err(denied());
        }

        let config = state.config.read().clone();
        let (window, instruction_window, output) = route_budget(&config, thread.as_ref());
        let settings = InstructionSettings::from_config(&config);
        let mut homes = settings.home.iter().cloned().collect::<Vec<_>>();
        if let Some(canonical) = homes.first().and_then(|home| home.canonicalize().ok())
            && !homes.contains(&canonical)
        {
            homes.push(canonical);
        }
        let rules = measure_rules(
            &workspace,
            &config,
            &settings,
            &homes,
            instruction_window,
            output,
        )?;
        let plugins = state
            .plugin_discovery
            .inspect_registry_for_workspace(&workspace);
        let skills = measure_skills(&workspace, &config, &plugins, window);
        let (agents, agents_complete) = measure_agents(&workspace, &config, &plugins);
        let mcp_tools = thread.as_ref().and_then(|thread| {
            let mut estimate = state
                .runtime_threads
                .latest_prepared_mcp_tools(thread, &workspace, &directory)?;
            for row in &mut estimate.items {
                row.server = inert_text(&row.server);
            }
            Some(json!({
                "basis": "last_prepared_request",
                "turn_id": thread.latest_turn_id,
                "step": estimate.step,
                "tokens": estimate.tokens,
                "items": estimate.items,
            }))
        });
        let mut not_measured = Vec::new();
        if mcp_tools.is_none() {
            not_measured.push("mcp_tools");
        }
        if !agents_complete {
            not_measured.push("agents");
        }

        let (reopened, current) =
            codewhale_util::workspace_dir::open_workspace_directory(&query.workspace)
                .map_err(|_| denied())?;
        if reopened != workspace
            || !codewhale_util::files::same_file(&directory, &current).map_err(|_| denied())?
        {
            return Err(denied());
        }
        if let Some(scope) = &scope {
            scope.validate_sync().map_err(|_| denied())?;
        }
        Ok(Json(json!({
            "schema_version": 1,
            "workspace": workspace,
            "estimated": true,
            "estimator": "conservative_ascii_div3_non_ascii_scalar",
            "rules": rules,
            "skills": skills,
            "agents": agents,
            "mcp_tools": mcp_tools,
            "not_measured": not_measured,
        })))
    })
    .await
    .map_err(|_| ApiError::internal("workspace customizations inspection failed"))?
}

fn route_budget(
    config: &Config,
    thread: Option<&ThreadRecord>,
) -> (Option<u32>, Option<usize>, Option<usize>) {
    let explicit_route = thread.filter(|thread| {
        thread.model_provider_id.is_some()
            || thread
                .model_provider
                .as_deref()
                .is_some_and(|kind| !kind.trim().is_empty())
    });
    let identity = if let Some(thread) = explicit_route {
        config.resolve_persisted_provider_identity(
            thread.model_provider.as_deref(),
            thread.model_provider_id.as_deref(),
        )
    } else {
        config.active_provider_identity()
    };
    let route = identity.ok().and_then(|identity| {
        codewhale_engine::route_runtime::resolve_runtime_route_for_identity(
            config,
            &identity,
            thread
                .map(|thread| thread.model.as_str())
                .filter(|model| !model.trim().eq_ignore_ascii_case("auto")),
        )
        .ok()
    });
    let Some(route) = route else {
        return (None, None, None);
    };
    let limits = codewhale_engine::route_budget::known_route_limits(route.candidate.limits());
    let output = codewhale_engine::route_budget::effective_max_output_tokens_for_turn_with_window(
        route.identity.provider,
        &route.model,
        limits,
        Some(route.context_window.tokens),
        None,
        thread
            .and_then(|thread| thread.reasoning_effort.as_deref())
            .or_else(|| route.config.reasoning_effort()),
    );
    (
        Some(route.context_window.tokens),
        route.context_window.instruction_budget_tokens(),
        Some(output as usize),
    )
}

fn measure_rules(
    workspace: &Path,
    config: &Config,
    settings: &InstructionSettings,
    homes: &[PathBuf],
    window: Option<usize>,
    output: Option<usize>,
) -> Result<Value, ApiError> {
    let configured = config
        .instructions_paths()
        .into_iter()
        .map(Into::into)
        .collect::<Vec<_>>();
    let budgets = InstructionBudgets::resolve(Some(&settings.budget), window, output)
        .map_err(ApiError::internal)?;
    let mut context = capture_instruction_context(workspace, &configured, settings);
    let assembly = assemble_instruction_block(&mut context, &[], &budgets);
    let roots = [workspace.to_path_buf()];
    let items = assembly
        .notices
        .iter()
        .take(STANDING_MAX_ITEMS)
        .map(|notice| {
            let scope = notice.scope.as_str();
            let path = notice.path.as_deref().map_or_else(
                || notice.origin.as_str().to_string(),
                |path| standing_display_path(path, scope == "global", &roots, homes),
            );
            json!({
                "path": path,
                "scope": scope,
                "tokens": notice.tokens_kept,
                "action": notice.action.as_str(),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "tokens": assembly.global_tokens.saturating_add(assembly.project_tokens),
        "budget_tokens": budgets.global_tokens.saturating_add(budgets.project_tokens),
        "refused": budgets.first_refused_loss(&assembly.notices).is_some(),
        "items_omitted": assembly.notices.len().saturating_sub(items.len()),
        "items": items,
    }))
}

fn measure_skills(
    workspace: &Path,
    config: &Config,
    plugins: &codewhale_plugins::PluginRegistry,
    window_tokens: Option<u32>,
) -> Value {
    let skills_dir = config.skills_dir();
    let skills_config = config.skills_config();
    let registry = codewhale_skills::discover_for_workspace(
        workspace,
        Some(&skills_dir),
        &skills_config,
        Some(plugins),
    )
    .into_enabled();
    let settings = codewhale_runtime::settings::Settings::load_read_only().unwrap_or_default();
    let locale = codewhale_localization::resolve_locale(&settings.locale).tag();
    let listing = SkillListingConfig::from_config(&skills_config);
    let always = codewhale_skills::render_always_loaded_skills(
        &registry,
        &skills_config.always_load_names(),
        skills_config
            .bundled
            .disabled
            .as_deref()
            .unwrap_or_default(),
    );
    let measurement = codewhale_skills::measure_available_skills_index(
        &registry,
        locale,
        workspace,
        Some(&skills_dir),
        listing,
        listing.budget_chars(window_tokens),
        &always.loaded_names,
    );
    let owned_skills = codewhale_runtime::config::owned_skills_dir();
    let project_root =
        (!codewhale_util::files::workspace_is_user_home(workspace)).then_some(workspace);
    let items = measurement
        .items
        .iter()
        .take(STANDING_MAX_ITEMS)
        .filter_map(|item| {
            let skill = registry.get(item.name)?;
            let (scope, plugin) = match &skill.source {
                SkillSource::Plugin { plugin_id, .. } => ("plugin", Some(inert_text(plugin_id))),
                SkillSource::Native
                    if owned_skills.as_deref().is_some_and(|dir| {
                        codewhale_skills::is_bundled_copy(&skill.path, &skill.name, dir)
                    }) =>
                {
                    ("built_in", None)
                }
                SkillSource::Native
                    if project_root.is_some_and(|root| skill.path.starts_with(root)) =>
                {
                    ("project", None)
                }
                SkillSource::Native => ("global", None),
            };
            Some(json!({
                "name": inert_text(item.name),
                "scope": scope,
                "plugin": plugin,
                "description": bounded_description(skill.description_for_locale(locale)),
                "tokens": item.tokens,
                "state": item.state,
            }))
        })
        .collect::<Vec<_>>();
    json!({
        "tokens": measurement.tokens,
        "budget_tokens": measurement.budget_tokens,
        "estimator": "characters_div4",
        "excluded": measurement.excluded,
        "shortened": measurement.shortened,
        "names_only": measurement.names_only,
        "items_omitted": measurement.items.len().saturating_sub(items.len()),
        "items": items,
    })
}

fn measure_agents(
    workspace: &Path,
    config: &Config,
    plugins: &codewhale_plugins::PluginRegistry,
) -> (Option<Value>, bool) {
    let roster = codewhale_engine::fleet::identity::load_effective_roster(
        &config.fleet_config(),
        workspace,
        Some(plugins),
    );
    if roster.load_error().is_some() {
        return (None, false);
    }
    let mut complete = roster.profile_load_issues().is_empty();
    let mut total = 0;
    let mut measured = 0_usize;
    let mut items = Vec::new();
    for member in roster.members() {
        if member.native_preset.is_some() {
            complete = false;
            continue;
        }
        measured += 1;
        let tokens = member
            .profile
            .role
            .instructions
            .as_deref()
            .map_or(0, estimate_instruction_tokens);
        total += tokens;
        if items.len() < STANDING_MAX_ITEMS {
            items.push(json!({
                "name": inert_text(&member.id),
                "scope": member.origin.to_string(),
                "description": bounded_description(
                    member.description.as_deref()
                        .or(member.profile.role.description.as_deref())
                        .unwrap_or_default()
                ),
                "tokens": tokens,
            }));
        }
    }
    (
        Some(json!({
            "tokens": total,
            "items_omitted": measured.saturating_sub(items.len()),
            "items": items,
        })),
        complete,
    )
}

fn bounded_description(description: &str) -> String {
    inert_text(&description.chars().take(512).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::project_context::{InstructionBudgetConfig, InstructionBudgetPolicy};

    #[test]
    fn workspace_customizations_refuse_policy_reports_measured_rule_loss() -> anyhow::Result<()> {
        let workspace = tempfile::tempdir()?;
        std::fs::write(
            workspace.path().join("AGENTS.md"),
            "instruction ".repeat(500),
        )?;
        let config = Config::default();
        let mut settings = InstructionSettings {
            budget: InstructionBudgetConfig {
                project_budget_tokens: Some(20),
                policy: Some(InstructionBudgetPolicy::Refuse),
                ..Default::default()
            },
            home: None,
            ..Default::default()
        };
        let measure = |settings: &InstructionSettings| {
            measure_rules(workspace.path(), &config, settings, &[], None, None)
                .expect("rule measurement")
        };

        assert_eq!(measure(&settings)["refused"], true);
        settings.budget.policy = Some(InstructionBudgetPolicy::Trim);
        assert_eq!(measure(&settings)["refused"], false);
        settings.budget.policy = Some(InstructionBudgetPolicy::Refuse);
        settings.budget.project_budget_tokens = None;
        assert_eq!(measure(&settings)["refused"], false);
        Ok(())
    }
}
