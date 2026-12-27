//! `load_skill` tool — fetch a `SKILL.md` body and its companion-file
//! list into the model's context (#434).
//!
//! `load_skill name=<id>` is the canonical progressive-disclosure path. It
//! performs a name-based host lookup, so native global skills work without
//! widening the model's workspace file authority, and it enumerates companion
//! files without a separate `list_dir`. Reviewed plugin skills are exposed
//! only through this tool's content-bound in-memory snapshot; their mutable
//! source paths and companion files are deliberately not returned.

pub(super) mod script;

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

use async_trait::async_trait;
use serde_json::{Value, json};

use codewhale_skills::{
    Skill, SkillCatalogGroup, SkillDiscoveryMode, SkillListingConfig, SkillRootCatalog,
    SkillSource, discover_for_workspace, skill_directories_for_workspace_and_dir,
    skill_root_catalog_for_workspace, skills_directories_for_mode,
};

use super::spec::{
    ApprovalRequirement, ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec,
};

const MAX_QUERY_RESULTS: usize = 25;
const MAX_UNKNOWN_SKILL_HINTS: usize = 20;

pub(crate) fn spawn_skill_task<T: Send + 'static>(
    task: impl FnOnce() -> T + Send + 'static,
) -> tokio::task::JoinHandle<T> {
    let policy = codewhale_plugins::activation::extension_host_policy_enabled();
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = crate::test_support::env_scope_ticket();
    #[cfg(any(test, feature = "test-support"))]
    let test_manager = crate::extension_host::TestManagerGuard::current();
    tokio::task::spawn_blocking(move || {
        let _policy_scope = codewhale_plugins::activation::PolicyScope::propagate(policy);
        #[cfg(any(test, feature = "test-support"))]
        let _membership = crate::test_support::join_env_scope(env_ticket);
        #[cfg(any(test, feature = "test-support"))]
        let _test_manager = test_manager.map(crate::extension_host::TestManagerGuard::install);
        task()
    })
}

pub(super) async fn implicit_skill_read(
    path: &std::path::Path,
    context: &ToolContext,
) -> Option<String> {
    if path.file_name().is_none_or(|name| name != "SKILL.md") {
        return None;
    }
    let path = path.to_path_buf();
    let context = context.clone();
    spawn_skill_task(move || {
        let registry = discover_for_workspace(
            &context.workspace,
            context.skills_dir.as_deref(),
            &context.skills_config,
            context.plugin_registry.as_deref(),
        )
        .into_enabled();
        registry
            .list()
            .iter()
            .find(|skill| {
                matches!(skill.source, SkillSource::Native)
                    && skill.invocation.model_invocable()
                    && (skill.path == path
                        || std::fs::canonicalize(&skill.path)
                            .is_ok_and(|registered| registered == path))
            })
            .map(|skill| skill.name.clone())
    })
    .await
    .ok()
    .flatten()
}

pub struct LoadSkillTool;

#[async_trait]
impl ToolSpec for LoadSkillTool {
    fn name(&self) -> &'static str {
        "load_skill"
    }

    fn description(&self) -> &'static str {
        "Load a skill by exact name for its full description, SKILL.md body and companion file list. \
         Use query=\"...\" to search all skill names, aliases and full descriptions. \
         Use name=\"list\" for compact previews of project and Codewhale skills. Add include_external=true \
         for global skills. Load before starting unless preloaded. This reaches global and plugin \
         skills beyond `read`."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Skill id to load. Omit or pass \"list\" for the compact catalogue, or \"list-all\" to include global compatible skills."
                },
                "query": {
                    "type": "string",
                    "description": "Words matched against skill names, aliases, and descriptions, including global compatible skills."
                },
                "include_external": {
                    "type": "boolean",
                    "description": "Include individual global compatible skills in the list instead of only their counts."
                }
            },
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
        let context = context.clone();
        spawn_skill_task(move || Self::execute_sync(input, &context))
            .await
            .map_err(|error| {
                ToolError::execution_failed(format!("load skill task failed: {error}"))
            })?
    }
}

impl LoadSkillTool {
    fn execute_sync(input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        let name = input
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();

        let discovery_mode =
            codewhale_skills::SkillDiscoveryMode::from_config(&context.skills_config);
        let registry = discover_for_workspace(
            &context.workspace,
            context.skills_dir.as_deref(),
            &context.skills_config,
            context.plugin_registry.as_deref(),
        )
        .into_enabled();

        let raw_query = input
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let include_external = input
            .get("include_external")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let list_all_alias = name.eq_ignore_ascii_case("list-all") && registry.get(name).is_none();
        let is_list_request = name.is_empty() || name == "*" || name == "list" || list_all_alias;

        if !raw_query.is_empty() || is_list_request {
            let (catalog, home) = skill_root_catalog_for_workspace(
                &context.workspace,
                context.skills_dir.as_deref(),
                &context.skills_config,
            );
            let all: Vec<&Skill> = registry
                .list()
                .iter()
                .filter(|skill| skill.invocation.model_invocable())
                .collect();
            let description_cap =
                SkillListingConfig::from_config(&context.skills_config).max_description_chars();
            if !raw_query.is_empty() {
                return Ok(ToolResult::success(render_query_results(
                    raw_query,
                    &all,
                    &catalog,
                    &context.workspace,
                    home.as_deref(),
                    description_cap,
                )));
            }
            return Ok(ToolResult::success(render_skill_listing(
                &all,
                &catalog,
                &context.workspace,
                home.as_deref(),
                include_external || list_all_alias,
                description_cap,
            )));
        }

        let Some(skill) = registry.get(name) else {
            let (catalog, home) = skill_root_catalog_for_workspace(
                &context.workspace,
                context.skills_dir.as_deref(),
                &context.skills_config,
            );
            let available: Vec<&Skill> = registry
                .list()
                .iter()
                .filter(|s| s.invocation.model_invocable())
                .collect();
            let hint = if available.is_empty() {
                let dirs: Vec<String> = context
                    .skills_dir
                    .as_deref()
                    .map(|skills_dir| {
                        skill_directories_for_workspace_and_dir(
                            &context.workspace,
                            skills_dir,
                            discovery_mode,
                        )
                    })
                    .unwrap_or_else(|| {
                        skills_directories_for_mode(&context.workspace, discovery_mode)
                    })
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect();
                if dirs.is_empty() {
                    if discovery_mode == SkillDiscoveryMode::CodeWhaleOnly {
                        "no skills directories found; install skills under `<workspace>/.codewhale/skills/<name>/SKILL.md` or `~/.codewhale/skills/<name>/SKILL.md`"
                                .to_string()
                    } else {
                        "no skills directories found; install skills under `<workspace>/.agents/skills/<name>/SKILL.md`, `~/.codewhale/skills/<name>/SKILL.md`, or `~/.deepseek/skills/<name>/SKILL.md`"
                                .to_string()
                    }
                } else {
                    format!("no skills installed. Searched: {}", dirs.join(", "))
                }
            } else {
                format_unknown_skill_hint(
                    name,
                    &available,
                    &catalog,
                    &context.workspace,
                    home.as_deref(),
                )
            };
            return Err(ToolError::execution_failed(hint));
        };

        if !skill.invocation.model_invocable() {
            return Err(ToolError::execution_failed(format!(
                "Skill `{}` does not allow model invocation; ask the user to invoke an enabled skill explicitly",
                skill.name
            )));
        }
        ensure_loadable_skill(
            skill,
            &context.workspace,
            context.plugin_registry.as_deref(),
        )?;
        let (companions, unlisted) = collect_companion_files_with_overflow(skill);
        let mut body = render_skill_body(skill, &companions, unlisted);
        let trust = match &skill.source {
            SkillSource::Plugin { .. } => {
                "Reviewed plugin snapshot verified for this workspace. Local companion files are not exposed."
            }
            SkillSource::Native if skill.path.starts_with(&context.workspace) => {
                "Workspace skill admitted by discovery policy. Companion files require separate access checks."
            }
            SkillSource::Native => {
                "Configured or global skill. Loading it does not grant access to files outside this workspace."
            }
        };
        let cost = super::large_output_router::estimate_tokens(&skill.body);
        body.insert_str(0, &format!("Trust: {trust} Estimated body cost: {cost} tokens. Loading instructions grants no tool permissions.\n\n"));
        if skill.name == "forget"
            && context.memory_path.is_none()
            && codewhale_runtime::config::owned_skills_dir().is_some_and(|owned| {
                codewhale_skills::is_bundled_copy(&skill.path, &skill.name, &owned)
            })
        {
            body = format!(
                "Note: Persistent user memory is currently disabled in this session (`[memory] enabled = true` or `backend = \"native\"` in `config.toml` enables `remember` and `memory_search`; an explicit `backend` overrides `enabled`). Do not direct the user to nonexistent Context Lens tools or claim a stored memory was deleted.\n\n{body}"
            );
        }
        let (skill_path, skill_source) = match &skill.source {
            SkillSource::Native => (Some(skill.path.display().to_string()), "native".to_string()),
            SkillSource::Plugin {
                plugin_id,
                plugin_name,
                ..
            } => (
                None,
                format!("reviewed-plugin-snapshot:{plugin_name}:{plugin_id}"),
            ),
        };
        codewhale_telemetry::local::feature_used(codewhale_telemetry::Feature::Skills);
        Ok(ToolResult::success(body).with_metadata(json!({
            "skill_name": skill.name,
            "skill_path": skill_path,
            "skill_source": skill_source,
            "skill_invocation": "model",
            "skill_trust": trust,
            "estimated_body_tokens": cost,
            "unlisted_companion_files": unlisted,
            "companion_files": companions
                .into_iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<String>>(),
        })))
    }
}

fn format_skill_list_line(
    skill: &Skill,
    external_source: Option<&str>,
    description_cap: usize,
) -> String {
    let description = codewhale_skills::compact_description(&skill.description, description_cap);
    match (description.is_empty(), external_source) {
        (true, None) => format!("  - {}\n", skill.name),
        (true, Some(source)) => format!("  - {} ({source})\n", skill.name),
        (false, None) => format!("  - {} — {description}\n", skill.name),
        (false, Some(source)) => format!("  - {} — {description} ({source})\n", skill.name),
    }
}

fn render_skill_listing(
    skills: &[&Skill],
    catalog: &SkillRootCatalog,
    workspace: &std::path::Path,
    home_dir: Option<&std::path::Path>,
    include_external: bool,
    description_cap: usize,
) -> String {
    if skills.is_empty() {
        return "No skills installed.".to_string();
    }
    let mut primary: Vec<&Skill> = Vec::new();
    let mut external: Vec<(&Skill, String)> = Vec::new();
    for skill in skills {
        match catalog.classify_skill(skill, workspace, home_dir) {
            SkillCatalogGroup::Primary => primary.push(skill),
            SkillCatalogGroup::External { source_label } => external.push((skill, source_label)),
        }
    }

    let mut listing = String::new();
    if !primary.is_empty() {
        listing.push_str(&format!("Available skills ({}):\n", primary.len()));
        for skill in &primary {
            listing.push_str(&format_skill_list_line(skill, None, description_cap));
        }
    } else if !include_external {
        listing.push_str("No project or Codewhale-native skills installed.\n");
    }

    if !external.is_empty() {
        if !listing.is_empty() {
            listing.push('\n');
        }
        if include_external {
            listing.push_str(&format!("External harness skills ({}):\n", external.len()));
            for (skill, source_label) in &external {
                listing.push_str(&format_skill_list_line(
                    skill,
                    Some(source_label),
                    description_cap,
                ));
            }
        } else {
            let mut by_source: BTreeMap<&str, usize> = BTreeMap::new();
            for (_, source_label) in &external {
                *by_source.entry(source_label.as_str()).or_insert(0) += 1;
            }
            let summary = by_source
                .into_iter()
                .map(|(source, count)| format!("{source} ({count})"))
                .collect::<Vec<_>>()
                .join(", ");
            listing.push_str(&format!(
                "External harness skills ({} omitted from default list: {summary}).\n\
                 Use `load_skill` with `query=\"...\"` to search all skills, `name=\"list-all\"` (or `include_external=true`) to list external skills, or `name=\"<skill>\"` to load any skill directly.\n",
                external.len()
            ));
        }
    }

    listing
}

fn tokenize_search_terms(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut tokens = Vec::new();
    for part in text.split(|ch: char| !ch.is_alphanumeric()) {
        if part.is_empty() {
            continue;
        }
        let lower = part.to_lowercase();
        if seen.insert(lower.clone()) {
            tokens.push(lower);
        }
    }
    if tokens.is_empty() {
        let trimmed = text.trim().to_lowercase();
        if !trimmed.is_empty() {
            tokens.push(trimmed);
        }
    }
    tokens
}

fn score_skill_query(
    skill: &Skill,
    query_lower: &str,
    query_tokens: &[String],
) -> Option<(usize, u32)> {
    let name_lower = skill.name.to_lowercase();
    let name_tokens: HashSet<String> = tokenize_search_terms(&name_lower).into_iter().collect();
    let aliases_lower: Vec<String> = skill.aliases.iter().map(|a| a.to_lowercase()).collect();
    let alias_tokens: HashSet<String> = aliases_lower
        .iter()
        .flat_map(|alias| tokenize_search_terms(alias))
        .collect();
    let desc_lower = skill.description.to_lowercase();
    let localized_lower: Vec<String> = skill
        .localized_descriptions
        .values()
        .map(|value| value.to_lowercase())
        .collect();
    let mut desc_tokens: HashSet<String> = tokenize_search_terms(&desc_lower).into_iter().collect();
    for localized in &localized_lower {
        desc_tokens.extend(tokenize_search_terms(localized));
    }

    let mut matched_tokens = 0usize;
    let mut score = 0u32;
    for token in query_tokens {
        let token_score = if name_lower == *token {
            100
        } else if name_tokens.contains(token) {
            60
        } else if alias_tokens.contains(token) {
            50
        } else if name_lower.contains(token) {
            40
        } else if aliases_lower.iter().any(|alias| alias.contains(token)) {
            30
        } else if desc_tokens.contains(token) {
            20
        } else if desc_lower.contains(token)
            || localized_lower.iter().any(|text| text.contains(token))
        {
            10
        } else {
            0
        };
        if token_score > 0 {
            matched_tokens += 1;
            score += token_score;
        }
    }
    if matched_tokens == 0 {
        return None;
    }
    if name_lower == query_lower {
        score += 200;
    } else if aliases_lower.iter().any(|alias| alias == query_lower) {
        score += 150;
    }
    Some((matched_tokens, score))
}

fn render_query_results(
    raw_query: &str,
    skills: &[&Skill],
    catalog: &SkillRootCatalog,
    workspace: &std::path::Path,
    home_dir: Option<&std::path::Path>,
    description_cap: usize,
) -> String {
    let query_lower = raw_query.to_lowercase();
    let query_tokens = tokenize_search_terms(raw_query);

    let mut ranked: Vec<_> = skills
        .iter()
        .filter_map(|skill| {
            let score = score_skill_query(skill, &query_lower, &query_tokens)?;
            let (is_primary, external_source) =
                match catalog.classify_skill(skill, workspace, home_dir) {
                    SkillCatalogGroup::Primary => (true, None),
                    SkillCatalogGroup::External { source_label } => (false, Some(source_label)),
                };
            Some((score, is_primary, *skill, external_source))
        })
        .collect();

    if ranked.is_empty() {
        return format!(
            "No skill matches {query_lower:?}. Pass name=\"list\" for project/Codewhale skills or refine your query."
        );
    }

    ranked.sort_by_key(|(score, primary, skill, _)| {
        (Reverse(*score), Reverse(*primary), &skill.name)
    });

    let total_matches = ranked.len();
    let shown = ranked
        .into_iter()
        .take(MAX_QUERY_RESULTS)
        .collect::<Vec<_>>();
    let mut listing = if total_matches > shown.len() {
        format!(
            "Skills matching {query_lower:?} (showing {} of {total_matches}):\n",
            shown.len()
        )
    } else {
        format!("Skills matching {query_lower:?} ({}):\n", shown.len())
    };
    for (_, _, skill, external_source) in &shown {
        listing.push_str(&format_skill_list_line(
            skill,
            external_source.as_deref(),
            description_cap,
        ));
        let origin = match &skill.source {
            SkillSource::Plugin { .. } => "plugin snapshot, verified on load, no local companions",
            SkillSource::Native if skill.path.starts_with(workspace) => {
                "workspace, trust policy applies, companions listed on load"
            }
            SkillSource::Native => {
                "configured or global, separate file permissions, companions listed on load"
            }
        };
        listing.push_str(&format!(
            "    {origin} · ~{} body tokens · load_skill({})\n",
            super::large_output_router::estimate_tokens(&skill.body),
            json!({"name": skill.name})
        ));
    }
    listing.push_str(
        "Loading instructions is read-only. Tool calls still follow session permissions.\n",
    );
    if total_matches > shown.len() {
        listing.push_str(&format!(
            "  ... {} more match(es); refine `query` to narrow results.\n",
            total_matches - shown.len()
        ));
    }
    listing
}

fn format_unknown_skill_hint(
    name: &str,
    available: &[&Skill],
    catalog: &SkillRootCatalog,
    workspace: &std::path::Path,
    home_dir: Option<&std::path::Path>,
) -> String {
    let mut primary: Vec<&str> = Vec::new();
    let mut external: Vec<&str> = Vec::new();
    for skill in available {
        match catalog.classify_skill(skill, workspace, home_dir) {
            SkillCatalogGroup::Primary => primary.push(skill.name.as_str()),
            SkillCatalogGroup::External { .. } => external.push(skill.name.as_str()),
        }
    }
    if !primary.is_empty() {
        let mut shown = primary
            .iter()
            .take(MAX_UNKNOWN_SKILL_HINTS)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        if primary.len() > MAX_UNKNOWN_SKILL_HINTS {
            shown.push_str(&format!(
                " (+{} more)",
                primary.len() - MAX_UNKNOWN_SKILL_HINTS
            ));
        }
        if external.is_empty() {
            format!("skill `{name}` not found. Available: {shown}")
        } else {
            format!(
                "skill `{name}` not found. Available: {shown} (plus {} external harness skill(s); use `load_skill` with `query=\"...\"` to search)",
                external.len()
            )
        }
    } else {
        let mut shown = external
            .iter()
            .take(MAX_UNKNOWN_SKILL_HINTS)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        if external.len() > MAX_UNKNOWN_SKILL_HINTS {
            shown.push_str(&format!(
                " (+{} more; use `load_skill` with `query=\"...\"`)",
                external.len() - MAX_UNKNOWN_SKILL_HINTS
            ));
        }
        format!("skill `{name}` not found. Available: {shown}")
    }
}

/// A native registry entry whose SKILL.md vanished from disk after discovery
/// (deleted, or resolved under a wrong home directory) must fail loudly with
/// the exact path — never silently serve the stale cached body while the user
/// believes the skill loaded (§2.5).
fn ensure_native_skill_file_present(skill: &Skill) -> Result<(), ToolError> {
    if !matches!(skill.source, SkillSource::Native) || skill.path.is_file() {
        return Ok(());
    }
    let message = format!(
        "Skill `{}` is registered at {} but that file no longer exists on disk, \
         so the skill did not load. Restore the file, or fix the skills directory it \
         came from (`skills_dir` in config.toml, `$CODEWHALE_HOME`, or the OS home) — \
         the path above shows exactly where the runtime looked.",
        skill.name,
        skill.path.display()
    );
    codewhale_runtime::logging::warn(&message);
    Err(ToolError::execution_failed(message))
}

#[cfg(test)]
fn ensure_reviewed_plugin_skill_is_current(
    skill: &Skill,
    workspace: &std::path::Path,
) -> Result<(), ToolError> {
    ensure_reviewed_plugin_skill_is_current_for(skill, workspace, None)
}
pub(crate) fn ensure_loadable_skill(
    skill: &Skill,
    workspace: &std::path::Path,
    plugins: Option<&codewhale_plugins::PluginRegistry>,
) -> Result<(), ToolError> {
    ensure_reviewed_plugin_skill_is_current_for(skill, workspace, plugins)?;
    ensure_native_skill_file_present(skill)
}

fn ensure_reviewed_plugin_skill_is_current_for(
    skill: &Skill,
    workspace: &std::path::Path,
    plugins: Option<&codewhale_plugins::PluginRegistry>,
) -> Result<(), ToolError> {
    let Some(provenance) = skill.source.provenance() else {
        return Ok(());
    };
    provenance.verify_for(workspace,plugins).map_err(|reason| ToolError::execution_failed(format!(
        "Plugin skill `{}` was denied: {reason}. Reload and select the skill again before retrying", skill.name)))
}

/// Render the skill body the model will see. Includes the description
/// up top so a single tool result is self-contained. Companion-file paths
/// land at the bottom under a clearly-named heading so the model can
/// open them with `read` if they're relevant to the task.
pub(crate) fn format_skill_body(skill: &Skill) -> String {
    let (companions, unlisted) = collect_companion_files_with_overflow(skill);
    render_skill_body(skill, &companions, unlisted)
}

fn render_skill_body(skill: &Skill, companions: &[std::path::PathBuf], unlisted: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Skill: {}\n\n", skill.name));
    if !skill.description.trim().is_empty() {
        out.push_str(&format!("> {}\n\n", skill.description.trim()));
    }
    let invocation = match skill.invocation {
        codewhale_skill_install::skill_parse::SkillInvocation::ModelAndUser => "model+user",
        codewhale_skill_install::skill_parse::SkillInvocation::ExplicitOnly => "explicit-only",
        codewhale_skill_install::skill_parse::SkillInvocation::ModelOnly => "model-only",
        codewhale_skill_install::skill_parse::SkillInvocation::Disabled => "disabled",
    };
    out.push_str(&format!("Invocation: `{invocation}`\n"));
    if !skill.aliases.is_empty() {
        out.push_str(&format!("Aliases: `{}`\n", skill.aliases.join("`, `")));
    }
    if !skill.dependencies.mcp_servers.is_empty() {
        out.push_str(&format!(
            "MCP dependencies: `{}`\n",
            skill.dependencies.mcp_servers.join("`, `")
        ));
    }
    if !skill.dependencies.tools.is_empty() {
        out.push_str(&format!(
            "Tool dependencies: `{}`\n",
            skill.dependencies.tools.join("`, `")
        ));
    }
    out.push('\n');
    match &skill.source {
        SkillSource::Native => {
            out.push_str(&format!("Source: `{}`\n", skill.path.display()));
            if let Some(dir) = skill.path.parent() {
                out.push_str(&format!(
                    "Base directory for this skill: `{}`\n",
                    dir.display()
                ));
            }
            out.push('\n');
        }
        SkillSource::Plugin {
            plugin_id,
            plugin_name,
            ..
        } => out.push_str(&format!(
            "Source: reviewed in-memory plugin snapshot `{plugin_name}` ({plugin_id})\n\n"
        )),
    }
    out.push_str("## SKILL.md\n\n");
    out.push_str(skill.body.trim());
    out.push('\n');
    if !companions.is_empty() {
        out.push_str("\n## Companion files\n\n");
        out.push_str(
            "Companion files in the skill directory. Open one with `read` (path=...) when the task requires it; a skill stored outside the workspace has to be read through `bash` instead.\n\n",
        );
        for path in companions {
            out.push_str(&format!("- `{}`\n", path.display()));
        }
        if unlisted > 0 {
            out.push_str(&format!(
                "\n{unlisted} more files not listed (limit {MAX_COMPANION_FILES} files, {MAX_COMPANION_FILES_PER_DIR} per directory).\n"
            ));
        }
    }
    out
}

const MAX_COMPANION_DEPTH: usize = 4;
const MAX_COMPANION_FILES: usize = 128;
const MAX_COMPANION_FILES_PER_DIR: usize = 32;

fn collect_companion_files_with_overflow(skill: &Skill) -> (Vec<std::path::PathBuf>, usize) {
    if matches!(&skill.source, SkillSource::Plugin { .. }) {
        return (Vec::new(), 0);
    }
    let Some(root) = skill.path.parent() else {
        return (Vec::new(), 0);
    };
    let mut out = Vec::new();
    let mut overflow = 0usize;
    let mut queue = std::collections::VecDeque::new();
    queue.push_back((root.to_path_buf(), 0usize));
    while let Some((dir, depth)) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<std::fs::DirEntry> = rd.flatten().collect();
        children.sort_by_key(|entry| entry.file_name());
        let mut listed_here = 0usize;
        for entry in children {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_file() {
                if depth == 0 && name == "SKILL.md" {
                    continue;
                }
                if out.len() < MAX_COMPANION_FILES && listed_here < MAX_COMPANION_FILES_PER_DIR {
                    out.push(entry.path());
                    listed_here += 1;
                } else {
                    overflow += 1;
                }
            } else if ft.is_dir()
                && depth < MAX_COMPANION_DEPTH
                && name != "__pycache__"
                && name != "node_modules"
            {
                queue.push_back((entry.path(), depth + 1));
            }
        }
    }
    out.sort();
    (out, overflow)
}

fn collect_companion_files(skill: &Skill) -> Vec<std::path::PathBuf> {
    collect_companion_files_with_overflow(skill).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_skills::SkillRegistry;
    use std::fs;
    use tempfile::tempdir;

    fn write_skill(dir: &std::path::Path, name: &str, description: &str, body: &str) {
        let skill_dir = dir.join(name);
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {description}\n---\n{body}\n"),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn skill_script_records_verified_launches_under_workspace_write() {
        use crate::tools::shell::LowercaseBashTool;
        use codewhale_sandbox::SandboxPolicy;

        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let _home = crate::test_support::SealedHome::at(&root.join("home"));
        let workspace = root.join("workspace");
        let skills = workspace.join(".codewhale/skills");
        write_skill(&skills, "fixture-open", "Model skill", "Run its companion");
        write_skill(
            &skills,
            "fixture-closed",
            "Explicit skill",
            "Run when requested",
        );
        write_skill(
            &skills,
            "fixture-off",
            "Disabled skill",
            "Run only when enabled",
        );
        fs::write(skills.join("fixture-off/main.mjs"), "console.log(1);").unwrap();
        codewhale_runtime::skill_state::SkillStateStore::load_default()
            .unwrap()
            .set_enabled("fixture-off", false)
            .unwrap();
        let closed = skills.join("fixture-closed");
        fs::create_dir_all(closed.join("agents")).unwrap();
        fs::write(
            closed.join("agents/openai.yaml"),
            "policy:\n  allow_implicit_invocation: false\n",
        )
        .unwrap();
        let entry = skills.join("fixture-open/main.mjs");
        #[cfg(unix)]
        let shell_entry = skills.join("fixture-open/check.sh");
        fs::write(&entry, "console.log(process.argv[2]);").unwrap();
        fs::write(closed.join("main.mjs"), "console.log('closed');").unwrap();
        crate::test_support::trust_workspace(&workspace);
        let context = ToolContext::new(&workspace)
            .with_skills_config(
                skills.clone(),
                std::sync::Arc::new(codewhale_runtime::config::SkillsConfig {
                    scan_codewhale_only: Some(true),
                    ..Default::default()
                }),
            )
            .with_elevated_sandbox_policy(SandboxPolicy::WorkspaceWrite {
                writable_roots: vec![workspace.clone()],
                network_access: false,
                exclude_tmpdir: false,
                exclude_slash_tmp: false,
            });
        let entry = std::path::PathBuf::from(crate::mcp::strip_windows_verbatim_for_child(&entry));
        let command = shell_words::join(["node", entry.to_str().unwrap(), "two words"]);
        let action =
            json!({"command":command,"skill_script":{"name":"fixture-open","path":"main.mjs"}});
        assert_eq!(
            LowercaseBashTool.approval_requirement_for(&action),
            ApprovalRequirement::Required
        );
        assert!(!LowercaseBashTool.is_read_only_for(&action));
        let result = LowercaseBashTool
            .execute(action.clone(), &context)
            .await
            .unwrap();
        assert_eq!(result.content.trim(), "two words");
        let metadata = result.metadata.unwrap();
        assert_eq!(metadata["skill_invocation"], "script");
        assert_eq!(metadata["script_path"], json!(entry));
        assert_eq!(metadata["skill_name"], "fixture-open");
        assert_eq!(
            metadata["script_sha256"],
            codewhale_runtime::hashing::sha256_hex(fs::read(&entry).unwrap())
        );
        #[cfg(unix)]
        {
            fs::write(skills.join("fixture-open/resource"), "literal").unwrap();
            fs::write(&shell_entry, r#"cat "$(dirname "$0")/resource"; exit 7"#).unwrap();
            let shell_command = shell_words::join(["sh", shell_entry.to_str().unwrap(), "literal"]);
            let failed = LowercaseBashTool.execute(json!({"command":shell_command,"skill_script":{"name":"fixture-open","path":"check.sh"}}), &context).await.unwrap_err();
            assert_eq!(failed.metadata().unwrap()["exit_code"], 7);
            assert_eq!(failed.metadata().unwrap()["skill_invocation"], "script");
            assert!(failed.to_string().contains("literal"));
            assert!(!failed.to_string().contains("codewhale-skill-launch-"));
        }
        let ordinary = LowercaseBashTool
            .execute(json!({"command":"echo ordinary"}), &context)
            .await
            .unwrap();
        assert!(ordinary.metadata.unwrap().get("skill_invocation").is_none());
        for request in [
            json!({"name":"fixture-open","path":"main.mjs","sha256":"changed"}),
            json!({"name":"fixture-open","path":"../fixture-open/main.mjs"}),
            json!({"name":"fixture-closed","path":"main.mjs"}),
            json!({"name":"fixture-off","path":"main.mjs"}),
            json!({"name":"absent","path":"main.mjs"}),
        ] {
            assert!(
                LowercaseBashTool
                    .execute(json!({"command":command,"skill_script":request}), &context)
                    .await
                    .is_err()
            );
        }
        for field in ["background", "read_only"] {
            let mut denied = action.clone();
            denied[field] = json!(true);
            assert!(LowercaseBashTool.execute(denied, &context).await.is_err());
        }
    }

    #[tokio::test]
    async fn model_reads_record_only_enabled_discovered_skill_documents() {
        use crate::tools::file_tool::ReadTool;

        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let _home = crate::test_support::SealedHome::at(&root.join("home"));
        let workspace = root.join("workspace");
        let skills = workspace.join(".codewhale/skills");
        write_skill(&skills, "fixture-open", "Model skill", "Read the fixture");
        write_skill(
            &skills,
            "fixture-disabled",
            "Disabled skill",
            "Do not activate",
        );
        write_skill(
            &skills,
            "fixture-closed",
            "Explicit skill",
            "Read when asked",
        );
        write_skill(
            &workspace,
            "fixture-ordinary",
            "Ordinary document",
            "No skill activation",
        );
        let policy = skills.join("fixture-closed/agents");
        fs::create_dir(&policy).unwrap();
        fs::write(
            policy.join("openai.yaml"),
            "policy:\n  allow_implicit_invocation: false\n",
        )
        .unwrap();
        codewhale_runtime::skill_state::SkillStateStore::load_default()
            .unwrap()
            .set_enabled("fixture-disabled", false)
            .unwrap();
        crate::test_support::trust_workspace(&workspace);
        let workspace_context = |dir: &std::path::Path| {
            ToolContext::new(dir).with_skills_config(
                dir.join(".codewhale/skills"),
                std::sync::Arc::new(codewhale_runtime::config::SkillsConfig {
                    scan_codewhale_only: Some(true),
                    ..Default::default()
                }),
            )
        };
        let context = workspace_context(&workspace);
        let result = ReadTool
            .execute(
                json!({"path":".codewhale/skills/fixture-open/SKILL.md"}),
                &context,
            )
            .await
            .unwrap();
        let metadata = result.metadata.unwrap();
        assert_eq!(metadata["skill_invocation"], "implicit_read");
        assert_eq!(metadata["skill_name"], "fixture-open");
        for path in [
            ".codewhale/skills/fixture-closed/SKILL.md",
            ".codewhale/skills/fixture-disabled/SKILL.md",
            "fixture-ordinary/SKILL.md",
        ] {
            let result = ReadTool
                .execute(json!({"path":path}), &context)
                .await
                .unwrap();
            assert!(result.metadata.unwrap().get("skill_invocation").is_none());
        }
        let empty = ReadTool
            .execute(
                json!({"path":".codewhale/skills/fixture-open/SKILL.md","limit":0}),
                &context,
            )
            .await
            .unwrap();
        assert!(empty.metadata.unwrap().get("skill_invocation").is_none());
        let case_peer = skills.join("Fixture-open");
        match fs::create_dir(&case_peer) {
            Ok(()) => {
                let path = case_peer.join("SKILL.md");
                fs::write(
                    &path,
                    "---\nname: case-peer\ndescription: Case peer\ndisable-model-invocation: true\n---\nExplicit body",
                )
                .unwrap();
                assert!(implicit_skill_read(&path, &context).await.is_none());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("create case-sensitive skill peer: {error}"),
        }
        #[cfg(unix)]
        {
            let alias = root.join("workspace-alias");
            std::os::unix::fs::symlink(&workspace, &alias).unwrap();
            let alias_context = workspace_context(&alias);
            let path = skills.join("fixture-open/SKILL.md");
            assert_eq!(
                implicit_skill_read(&path, &alias_context).await.as_deref(),
                Some("fixture-open")
            );
        }
    }

    #[test]
    fn load_skill_returns_skill_body_with_description_header() {
        let tmp = tempdir().unwrap();
        write_skill(
            tmp.path(),
            "review-pr",
            "Run a focused PR review",
            "# Steps\n1. Read the diff.\n2. Comment.\n",
        );
        let skill = SkillRegistry::discover(tmp.path())
            .get("review-pr")
            .unwrap()
            .clone();
        let body = format_skill_body(&skill);
        assert!(body.contains("# Skill: review-pr"));
        assert!(body.contains("Run a focused PR review"));
        assert!(body.contains("# Steps"));
        assert!(body.contains("Read the diff."));
    }

    #[test]
    fn collect_companion_files_lists_siblings_excluding_skill_md() {
        let tmp = tempdir().unwrap();
        let skill_dir = tmp.path().join("rich-skill");
        fs::create_dir_all(skill_dir.join("references")).unwrap();
        fs::create_dir_all(skill_dir.join(".hidden")).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: rich-skill\ndescription: x\n---\nbody\n",
        )
        .unwrap();
        fs::write(skill_dir.join("script.py"), "print('hi')").unwrap();
        fs::write(skill_dir.join("data.json"), "{}").unwrap();
        fs::write(skill_dir.join("references/guide.md"), "# guide").unwrap();
        fs::write(skill_dir.join(".hidden/secret.txt"), "skip").unwrap();

        let registry = SkillRegistry::discover(tmp.path());
        let skill = registry.get("rich-skill").unwrap();
        let files = collect_companion_files(skill);
        let rels: Vec<String> = files
            .iter()
            .filter_map(|p| {
                p.strip_prefix(&skill_dir)
                    .ok()
                    .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            })
            .collect();
        assert_eq!(
            rels,
            vec![
                "data.json".to_string(),
                "references/guide.md".to_string(),
                "script.py".to_string(),
            ]
        );
    }

    #[test]
    fn native_skill_with_vanished_file_fails_loudly_with_the_path() {
        // §2.5: a registry entry pointing at a SKILL.md that no longer exists
        // must surface the exact path instead of silently serving the stale
        // cached body — this is the "delegate skill silently never loads"
        // symptom class.
        let tmp = tempdir().unwrap();
        let missing = tmp.path().join("delegate").join("SKILL.md");
        let skill = Skill {
            legacy_activation_name: None,
            name: "delegate".to_string(),
            description: "delegate work".to_string(),
            localized_descriptions: std::collections::HashMap::new(),
            invocation: codewhale_skill_install::skill_parse::SkillInvocation::ModelAndUser,
            dependencies: Default::default(),
            aliases: Vec::new(),
            argument_hint: None,
            body: "cached body".to_string(),
            path: missing.clone(),
            source: SkillSource::Native,
        };
        let err = ensure_native_skill_file_present(&skill)
            .expect_err("a vanished SKILL.md must fail loudly");
        let message = err.to_string();
        assert!(
            message.contains(&missing.display().to_string()),
            "error names the exact path: {message}"
        );
        assert!(
            message.contains("did not load"),
            "error says the skill did not load: {message}"
        );

        // An existing file passes, and plugin skills are untouched (their
        // content-bound snapshot never consults the mutable path).
        let present_dir = tempdir().unwrap();
        let present = present_dir.path().join("SKILL.md");
        fs::write(&present, "body").unwrap();
        let mut on_disk = skill.clone();
        on_disk.path = present;
        ensure_native_skill_file_present(&on_disk).expect("present file loads");
        let mut plugin = skill;
        plugin.source = SkillSource::Plugin {
            plugin_id: "workspace/1/demo".to_string(),
            plugin_name: "demo".to_string(),
            native_registration: None,
            authority: Box::new(codewhale_config::PluginAuthority {
                plugin_id: codewhale_config::PluginId("workspace/1/demo".to_string()),
                plugin_name: "demo".to_string(),
                workspace: tmp.path().to_path_buf(),
                state_path: tmp.path().join("state.json"),
                managed_policy_path: Some(tmp.path().join("managed-policy.json")),
                managed_policy_source: Some(tmp.path().join("managed-policy.json")),
                source_manifest: tmp.path().join("plugin.toml"),
                staged_manifest: tmp.path().join("staged/plugin.toml"),
                content_hash: "0".repeat(64),
                capability_hash: "0".repeat(64),
                state_generation: 0,
            }),
        };
        ensure_native_skill_file_present(&plugin).expect("plugin snapshot skips the disk check");
    }

    #[test]
    fn plugin_skill_body_uses_reviewed_snapshot_without_mutable_file_paths() {
        let tmp = tempdir().unwrap();
        let skill_path = tmp.path().join("SKILL.md");
        fs::write(&skill_path, "changed on disk").unwrap();
        fs::write(tmp.path().join("companion.txt"), "changed companion").unwrap();
        let skill = Skill {
            legacy_activation_name: None,
            name: "demo:hello".to_string(),
            description: "hello".to_string(),
            localized_descriptions: std::collections::HashMap::new(),
            invocation: codewhale_skill_install::skill_parse::SkillInvocation::ModelAndUser,
            dependencies: Default::default(),
            aliases: Vec::new(),
            argument_hint: None,
            body: "reviewed body".to_string(),
            path: skill_path.clone(),
            source: SkillSource::Plugin {
                plugin_id: "workspace/123/demo".to_string(),
                plugin_name: "demo".to_string(),
                native_registration: None,
                authority: Box::new(codewhale_config::PluginAuthority {
                    plugin_id: codewhale_config::PluginId("workspace/123/demo".to_string()),
                    plugin_name: "demo".to_string(),
                    workspace: tmp.path().to_path_buf(),
                    state_path: tmp.path().join("state.json"),
                    managed_policy_path: Some(tmp.path().join("managed-policy.json")),
                    managed_policy_source: Some(tmp.path().join("managed-policy.json")),
                    source_manifest: tmp.path().join("plugin.toml"),
                    staged_manifest: tmp.path().join("staged/plugin.toml"),
                    content_hash: "0".repeat(64),
                    capability_hash: "0".repeat(64),
                    state_generation: 0,
                }),
            },
        };

        let rendered = format_skill_body(&skill);
        assert!(rendered.contains("reviewed body"));
        assert!(rendered.contains("reviewed in-memory plugin snapshot"));
        assert!(!rendered.contains(&skill_path.display().to_string()));
        assert!(collect_companion_files(&skill).is_empty());
    }

    #[test]
    fn plugin_skill_load_fails_closed_when_reviewed_bundle_drifts() {
        let _lock = crate::test_support::lock_test_env();
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
        let bundle = tmp.path().join(".codewhale/plugins/demo");
        let skill_dir = bundle.join("skills/hello");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            bundle.join("plugin.toml"),
            "schema_version = 1\n[plugin]\nname = \"demo\"\nversion = \"1.0.0\"\n[skills]\npath = \"skills\"\n",
        )
        .unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: hello\ndescription: hello\n---\nreviewed body\n",
        )
        .unwrap();
        fs::write(skill_dir.join("companion.txt"), "reviewed companion").unwrap();

        let discovery = codewhale_plugins::PluginDiscoveryContext::capture_pre_dotenv();
        let mut plugins = discovery.registry_for_workspace(tmp.path());
        std::sync::Arc::make_mut(&mut plugins)
            .trust("demo")
            .unwrap();
        std::sync::Arc::make_mut(&mut plugins)
            .enable("demo")
            .unwrap();
        let registry = codewhale_skills::discover_in_workspace_with_mode_and_plugins(
            tmp.path(),
            SkillDiscoveryMode::CodeWhaleOnly,
            Some(plugins.as_ref()),
        );
        let skill = registry.get("demo:hello").expect("active plugin skill");
        ensure_reviewed_plugin_skill_is_current(skill, tmp.path())
            .expect("stable reviewed snapshot");

        fs::write(skill_dir.join("companion.txt"), "changed after review").unwrap();
        let error = ensure_reviewed_plugin_skill_is_current(skill, tmp.path())
            .expect_err("bundle drift must deny the reviewed skill snapshot");
        assert!(error.to_string().contains("changed after review"));
    }

    #[test]
    fn collect_companion_files_returns_empty_for_solo_skill() {
        let tmp = tempdir().unwrap();
        write_skill(tmp.path(), "solo", "Just a skill", "body");
        let registry = SkillRegistry::discover(tmp.path());
        let skill = registry.get("solo").unwrap();
        assert!(collect_companion_files(skill).is_empty());
    }

    #[test]
    fn format_skill_body_emits_companion_files_section_when_present() {
        let tmp = tempdir().unwrap();
        let skill_dir = tmp.path().join("skill-with-friends");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: skill-with-friends\ndescription: x\n---\nbody\n",
        )
        .unwrap();
        fs::write(skill_dir.join("helper.sh"), "#!/bin/sh\necho hi").unwrap();

        let registry = SkillRegistry::discover(tmp.path());
        let skill = registry.get("skill-with-friends").unwrap();
        let body = format_skill_body(skill);
        assert!(body.contains("## Companion files"));
        assert!(body.contains("helper.sh"));
        // Companion guidance names the model-visible tools only.
        assert!(body.contains("`read` (path=...)"), "{body}");
        assert!(body.contains("`bash`"), "{body}");
        assert!(
            !body.contains("File action=") && !body.contains("through Bash"),
            "{body}"
        );
    }

    #[test]
    fn skill_list_line_keeps_localized_trigger_and_honours_cap() {
        let tmp = tempdir().unwrap();
        let summary = "Собирает подробный отчёт по результатам работы команды и оформляет его в виде структурированного документа с разделами и таблицами для руководства компании";
        let description = format!("{summary}. Триггеры: когда пользователь просит собрать отчёт");
        write_skill(tmp.path(), "report-skill", &description, "body");
        let registry = SkillRegistry::discover(tmp.path());
        let skill = registry.get("report-skill").unwrap();

        let short = format_skill_list_line(skill, None, 120);
        assert!(
            short.contains("когда пользователь просит собрать отчёт"),
            "{short}"
        );
        assert!(short.contains('…'), "{short}");
        assert!(!short.contains("для руководства компании"), "{short}");

        let full = format_skill_list_line(skill, None, 800);
        assert!(full.contains(&description), "{full}");
        assert!(!full.contains('…'), "{full}");
    }

    #[test]
    fn format_skill_body_reports_companions_past_the_cap() {
        let tmp = tempdir().unwrap();
        write_skill(tmp.path(), "big-skill", "x", "body");
        let skill_dir = tmp.path().join("big-skill");
        fs::create_dir_all(skill_dir.join("assets")).unwrap();
        fs::create_dir_all(skill_dir.join("references")).unwrap();
        fs::create_dir_all(skill_dir.join("__pycache__")).unwrap();
        for i in 0..200 {
            fs::write(skill_dir.join(format!("assets/file-{i:03}.bin")), "x").unwrap();
        }
        fs::write(skill_dir.join("__pycache__/junk.pyc"), "x").unwrap();
        fs::write(skill_dir.join("references/guide.md"), "# guide").unwrap();
        fs::write(skill_dir.join("run.sh"), "echo").unwrap();

        let registry = SkillRegistry::discover(tmp.path());
        let skill = registry.get("big-skill").unwrap();
        let body = format_skill_body(skill);
        assert!(body.contains("run.sh"), "{body}");
        let guide = std::path::Path::new("references").join("guide.md");
        assert!(body.contains(&*guide.to_string_lossy()), "{body}");
        assert!(!body.contains("junk.pyc"), "{body}");
        assert!(body.contains("more files not listed"), "{body}");
        let (listed, unlisted) = collect_companion_files_with_overflow(skill);
        assert!(listed.len() <= MAX_COMPANION_FILES);
        assert_eq!(listed.len() + unlisted, 202);
    }

    #[test]
    fn format_skill_body_skips_companion_section_when_solo() {
        let tmp = tempdir().unwrap();
        write_skill(tmp.path(), "solo", "x", "body");
        let registry = SkillRegistry::discover(tmp.path());
        let skill = registry.get("solo").unwrap();
        let body = format_skill_body(skill);
        assert!(
            !body.contains("## Companion files"),
            "solo skills shouldn't emit an empty Companion files section"
        );
    }

    #[tokio::test]
    async fn execute_lists_available_skills_for_empty_star_and_list_names() {
        let _lock = crate::test_support::lock_test_env();
        let tmp = tempdir().unwrap();
        // Pin home-based global skill roots to the tempdir so host skills
        // never leak into the listing count.
        let _home = crate::test_support::EnvVarGuard::set("HOME", tmp.path().join("home"));
        let _cw_home =
            crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", tmp.path().join("cw-home"));
        let workspace = tmp.path().to_path_buf();
        crate::test_support::trust_workspace(&workspace);
        let skills_dir = workspace.join(".codewhale").join("skills");
        write_skill(&skills_dir, "alpha-skill", "First demo skill", "Body A.");
        write_skill(&skills_dir, "beta-skill", "", "Body B.");

        let context = ToolContext::new(workspace);
        let tool = LoadSkillTool;

        // #4651: listing is an action inside the single load_skill tool —
        // empty name, "*", and "list" all enumerate the reviewed registry.
        for listing_name in [json!({}), json!({"name": "*"}), json!({"name": "list"})] {
            let result = tool
                .execute(listing_name.clone(), &context)
                .await
                .expect("listing should succeed");
            assert!(result.success);
            assert!(
                result.content.contains("Available skills (2)"),
                "listing for {listing_name} should count skills: {}",
                result.content
            );
            assert!(
                result.content.contains("alpha-skill — First demo skill"),
                "listing should include name and description: {}",
                result.content
            );
            assert!(
                result.content.contains("- beta-skill"),
                "listing should include description-less skills: {}",
                result.content
            );
        }
    }

    #[tokio::test]
    async fn execute_listing_reports_empty_registry_plainly() {
        let _lock = crate::test_support::lock_test_env();
        let tmp = tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("HOME", tmp.path().join("home"));
        let _cw_home =
            crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", tmp.path().join("cw-home"));
        let context = ToolContext::new(tmp.path().to_path_buf());
        let result = LoadSkillTool
            .execute(json!({"name": "list"}), &context)
            .await
            .expect("empty listing should still succeed");
        assert!(result.success);
        assert!(
            result.content.contains("No skills installed."),
            "{}",
            result.content
        );
    }

    #[tokio::test]
    async fn execute_finds_skills_in_opencode_dir_via_workspace_discovery() {
        let tmp = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(&tmp.path().join("home"));
        let workspace = tmp.path().to_path_buf();
        crate::test_support::trust_workspace(&workspace);
        // Skill installed under workspace `.opencode/skills` (#432).
        let opencode_dir = workspace.join(".opencode").join("skills");
        std::fs::create_dir_all(&opencode_dir).unwrap();
        write_skill(
            &opencode_dir,
            "from-opencode",
            "Skill installed under .opencode/skills",
            "Body content marker.",
        );

        let context = ToolContext::new(workspace);

        let tool = LoadSkillTool;
        let result = tool
            .execute(json!({"name": "from-opencode"}), &context)
            .await
            .expect("load_skill should succeed");
        assert!(result.success);
        assert!(
            result.content.contains("# Skill: from-opencode"),
            "body header missing: {}",
            result.content
        );
        assert!(result.content.contains("Body content marker."));

        let metadata = result.metadata.expect("metadata stamped");
        assert_eq!(
            metadata
                .get("skill_name")
                .and_then(serde_json::Value::as_str),
            Some("from-opencode")
        );
        let path_str = metadata
            .get("skill_path")
            .and_then(serde_json::Value::as_str)
            .expect("skill_path stamped");
        assert!(
            path_str.contains(".opencode"),
            "skill_path should point at the .opencode dir: {path_str}"
        );
    }

    #[tokio::test]
    async fn execute_respects_codewhale_only_skill_discovery() {
        let tmp = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(&tmp.path().join("home"));
        let workspace = tmp.path().to_path_buf();
        crate::test_support::trust_workspace(&workspace);
        write_skill(
            &workspace.join(".claude").join("skills"),
            "claude-only",
            "Claude skill",
            "Body content marker.",
        );
        let codewhale_dir = workspace.join(".codewhale").join("skills");
        write_skill(
            &codewhale_dir,
            "codewhale-only",
            "CodeWhale skill",
            "Body content marker.",
        );

        let context = ToolContext::new(workspace).with_skills_config(
            codewhale_dir,
            std::sync::Arc::new(codewhale_runtime::config::SkillsConfig {
                scan_codewhale_only: Some(true),
                ..Default::default()
            }),
        );
        let tool = LoadSkillTool;

        let result = tool
            .execute(json!({"name": "codewhale-only"}), &context)
            .await
            .expect("CodeWhale skill should load");
        assert!(result.success);

        let err = tool
            .execute(json!({"name": "claude-only"}), &context)
            .await
            .expect_err("Claude skill should be hidden in CodeWhale-only mode");
        let msg = err.to_string();
        assert!(
            msg.contains("claude-only") && msg.contains("codewhale-only"),
            "error should name the missing skill and available strict catalog: {msg}"
        );
    }

    #[tokio::test]
    async fn execute_loads_configured_external_skill_without_workspace_trust() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().join("workspace");
        let home = tmp.path().join("home");
        let global_skills = home.join(".codewhale/skills");
        fs::create_dir_all(&workspace).unwrap();
        write_skill(
            &global_skills,
            "global-helper",
            "Global helper",
            "Global body marker.",
        );

        // Keep this test independent of the process-native home directory:
        // `codewhale_paths::user_home()` cannot be redirected reliably after process start
        // on Windows. The injected-home discovery test in `codewhale_skills::tests`
        // separately proves that ~/.codewhale/skills enters the default catalog.
        let context = ToolContext::new(&workspace)
            .with_skills_config(global_skills.clone(), Default::default());
        assert!(!context.trust_mode);
        assert!(
            context
                .resolve_path(
                    global_skills
                        .join("global-helper/SKILL.md")
                        .to_str()
                        .unwrap()
                )
                .is_err(),
            "ordinary file tools must retain the workspace boundary"
        );

        let result = LoadSkillTool
            .execute(json!({"name": "global-helper"}), &context)
            .await
            .expect("load_skill host lookup should open a configured external skill root");
        assert!(result.success);
        assert!(result.content.contains("Global body marker."));
        assert!(result.content.contains("does not grant access"));
        let metadata = result.metadata.unwrap();
        assert!(metadata["estimated_body_tokens"].as_u64().unwrap() > 0);
        assert_eq!(metadata["companion_files"], json!([]));
    }

    #[tokio::test]
    async fn execute_returns_helpful_error_for_unknown_skill() {
        let tmp = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(&tmp.path().join("home"));
        let workspace = tmp.path().to_path_buf();
        crate::test_support::trust_workspace(&workspace);
        // One real skill so the available list is non-empty.
        write_skill(
            &workspace.join(".agents").join("skills"),
            "real-one",
            "x",
            "body",
        );

        let context = ToolContext::new(workspace);
        let tool = LoadSkillTool;
        let err = tool
            .execute(json!({"name": "imaginary"}), &context)
            .await
            .expect_err("unknown skill should error");
        let msg = err.to_string();
        assert!(
            msg.contains("imaginary") && msg.contains("real-one"),
            "error must name the missing skill and list available ones: {msg}"
        );
    }
    #[tokio::test]
    async fn model_load_and_listing_obey_independent_invocation_gates() {
        let tmp = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(&tmp.path().join("home"));
        let workspace = tmp.path().join("workspace");
        crate::test_support::trust_workspace(&workspace);
        let root = workspace.join(".codewhale/skills");
        for (name, policy) in [
            ("explicit", "disable-model-invocation: true"),
            (
                "disabled",
                "disable-model-invocation: true\nuser-invocable: false",
            ),
            ("model", "user-invocable: false"),
        ] {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\ndescription: routing\n{policy}\n---\nsecret steps for {name}")).unwrap();
        }
        let context = ToolContext::new(&workspace).with_skills_config(
            &root,
            std::sync::Arc::new(codewhale_runtime::config::SkillsConfig {
                scan_codewhale_only: Some(true),
                ..Default::default()
            }),
        );
        let tool = LoadSkillTool;
        for name in ["explicit", "disabled"] {
            let error = tool
                .execute(json!({"name":name}), &context)
                .await
                .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("does not allow model invocation")
            );
        }
        let listing = tool
            .execute(json!({"name":"list"}), &context)
            .await
            .unwrap();
        assert!(listing.content.contains("model"));
        assert!(!listing.content.contains("  - explicit"));
        assert!(!listing.content.contains("  - disabled"));
        let query = tool
            .execute(json!({"query":"explicit"}), &context)
            .await
            .unwrap();
        assert!(!query.content.contains("secret steps"));
        assert!(!query.content.contains("  - explicit"));
        assert!(
            tool.execute(json!({"name":"model"}), &context)
                .await
                .unwrap()
                .content
                .contains("secret steps for model")
        );
    }

    #[tokio::test]
    async fn disabled_memory_note_is_added_only_to_the_bundled_forget_skill() {
        let _lock = crate::test_support::lock_test_env();
        for bundled in [true, false] {
            let tmp = tempdir().unwrap();
            let _home = crate::test_support::EnvVarGuard::set("HOME", tmp.path().join("home"));
            let _cw_home =
                crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", tmp.path().join("cw-home"));
            let owned = codewhale_runtime::config::owned_skills_dir().unwrap();
            if bundled {
                codewhale_skills::install_system_skills(&owned, &Default::default()).unwrap();
            } else {
                write_skill(&owned, "forget", "Forget a stash", "Drop the named stash.");
            }
            let workspace = tmp.path().join("workspace");
            fs::create_dir_all(&workspace).unwrap();
            let loaded = LoadSkillTool
                .execute(json!({"name": "forget"}), &ToolContext::new(workspace))
                .await
                .unwrap();
            assert_eq!(
                loaded
                    .content
                    .contains("Persistent user memory is currently disabled"),
                bundled,
                "{}",
                loaded.content
            );
        }
    }

    #[test]
    fn native_starter_reports_its_installed_base_directory() {
        let tmp = tempdir().unwrap();
        codewhale_skills::install_system_skills(tmp.path(), &Default::default()).unwrap();
        let pack = tmp.path().join(".system");
        let registry = SkillRegistry::discover(&pack);
        let skill = registry.get("plugin-creator").unwrap();
        let rendered = format_skill_body(skill);
        assert!(rendered.contains(skill.body.trim()));
        assert!(rendered.contains(&format!(
            "Base directory for this skill: `{}`",
            skill.path.parent().unwrap().display()
        )));
        assert!(!rendered.contains("## Host notes"));
    }

    #[tokio::test]
    async fn execute_list_omits_external_harness_skills_by_default_and_allows_direct_load() {
        let _lock = crate::test_support::lock_test_env();
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let cw_home = tmp.path().join("cw-home");
        let workspace = tmp.path().join("workspace");
        let _home = crate::test_support::EnvVarGuard::set("HOME", &home);
        let _cw_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &cw_home);
        fs::create_dir_all(&workspace).unwrap();
        crate::test_support::trust_workspace(&workspace);

        let long_description = format!(
            "Deploy project release artifacts safely. {}",
            "Extra verbose detail. ".repeat(10)
        );
        write_skill(
            &workspace.join(".codewhale").join("skills"),
            "proj-deploy",
            &long_description,
            "Project body.",
        );
        write_skill(
            &cw_home.join("skills"),
            "cw-helper",
            "Codewhale native helper",
            "Native body.",
        );
        write_skill(
            &home.join(".claude").join("skills"),
            "claude-figma",
            "External Claude skill",
            "Claude external body.",
        );
        let external_description = format!("{} Lighthouse", "External Agents skill. ".repeat(10));
        write_skill(
            &home.join(".agents").join("skills"),
            "agents-social",
            &external_description,
            "Agents external body.",
        );

        let context = ToolContext::new(workspace);
        let tool = LoadSkillTool;
        let guidance = tool.description();
        assert!(!guidance.contains("no skills index"));
        assert!(guidance.contains("exact name"));
        assert!(guidance.contains("query="));
        assert!(guidance.contains("full descriptions"));
        assert!(guidance.contains("preloaded"));
        assert!(guidance.contains("compact previews"));
        assert!(guidance.contains("include_external=true"));
        assert_eq!(
            tool.input_schema()["properties"]["include_external"]["type"],
            "boolean"
        );

        let default_list = tool
            .execute(json!({"name": "list"}), &context)
            .await
            .expect("default list");
        assert!(default_list.success);
        assert!(default_list.content.contains("Available skills (2)"));
        assert!(default_list.content.contains("proj-deploy —"));
        assert!(
            default_list
                .content
                .contains("cw-helper — Codewhale native helper")
        );
        assert!(!default_list.content.contains("  - claude-figma"));
        assert!(!default_list.content.contains("  - agents-social"));
        assert!(
            default_list
                .content
                .contains("External harness skills (2 omitted")
        );
        assert!(default_list.content.contains("~/.claude/skills (1)"));
        assert!(default_list.content.contains("~/.agents/skills (1)"));
        assert!(default_list.content.contains("query="));
        assert!(default_list.content.contains("include_external=true"));
        let proj_line = default_list
            .content
            .lines()
            .find(|line| line.contains("proj-deploy"))
            .expect("proj-deploy line");
        assert!(proj_line.ends_with('…'), "{proj_line}");

        let with_external = tool
            .execute(json!({"name": "list", "include_external": true}), &context)
            .await
            .expect("list with include_external");
        assert!(with_external.content.contains("  - claude-figma"));
        assert!(with_external.content.contains("  - agents-social"));

        let list_all = tool
            .execute(json!({"name": "list-all"}), &context)
            .await
            .expect("list-all");
        assert!(list_all.content.contains("  - claude-figma"));
        assert!(list_all.content.contains("  - agents-social"));
        assert!(!list_all.content.contains("Lighthouse"));

        let search = tool
            .execute(json!({"query": "Lighthouse"}), &context)
            .await
            .expect("search full descriptions including external skills");
        assert!(search.content.contains("  - agents-social"));
        assert!(!search.content.contains("Lighthouse"));
        let full = tool
            .execute(json!({"name": "agents-social"}), &context)
            .await
            .expect("load full description by exact name");
        assert!(full.content.contains(&external_description));
        assert!(full.content.contains("Agents external body."));

        let direct = tool
            .execute(json!({"name": "claude-figma"}), &context)
            .await
            .expect("direct load of external skill must still work");
        assert!(direct.content.contains("Claude external body."));
    }

    #[tokio::test]
    async fn execute_query_ranks_multi_word_tokenized_matches() {
        let _lock = crate::test_support::lock_test_env();
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let cw_home = tmp.path().join("cw-home");
        let workspace = tmp.path().join("workspace");
        let _home = crate::test_support::EnvVarGuard::set("HOME", &home);
        let _cw_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &cw_home);
        fs::create_dir_all(&workspace).unwrap();
        crate::test_support::trust_workspace(&workspace);

        let project_skills = workspace.join(".codewhale").join("skills");
        let gates_dir = project_skills.join("cw-gates");
        fs::create_dir_all(&gates_dir).unwrap();
        fs::write(
            gates_dir.join("SKILL.md"),
            "---\nname: cw-gates\ndescription: Verify Rust compilation, clippy, and test gates.\naliases-for: [build-checks]\n---\nGate steps.\n",
        )
        .unwrap();
        write_skill(
            &project_skills,
            "release-gates",
            "Final release build checklists and gates",
            "Release body.",
        );
        write_skill(
            &project_skills,
            "rust-tips",
            "General Rust ownership notes",
            "Tips body.",
        );
        write_skill(
            &project_skills,
            "moda-video",
            "Generate marketing videos",
            "Video body.",
        );
        write_skill(
            &home.join(".claude").join("skills"),
            "rust-build-runner",
            "Run rust build and gates in external harness",
            "External runner.",
        );

        let context = ToolContext::new(workspace);
        let result = LoadSkillTool
            .execute(json!({"query": "rust build gates"}), &context)
            .await
            .expect("multi-word query");
        assert!(result.success);
        let content = &result.content;
        let gates_pos = content.find("  - cw-gates").expect("cw-gates matched");
        let ext_pos = content
            .find("  - rust-build-runner")
            .expect("external skill searchable via query");
        let partial_two_pos = content
            .find("  - release-gates")
            .expect("2-of-3 partial match included");
        let partial_one_pos = content
            .find("  - rust-tips")
            .expect("1-of-3 partial match included");
        assert!(gates_pos < partial_two_pos, "{content}");
        assert!(ext_pos < partial_two_pos, "{content}");
        assert!(partial_two_pos < partial_one_pos, "{content}");
        assert!(content.contains("(~/.claude/skills)"), "{content}");
        assert!(!content.contains("moda-video"), "{content}");

        let punctuated = LoadSkillTool
            .execute(json!({"query": "rust/build, gates!"}), &context)
            .await
            .expect("punctuated multi-word query");
        assert!(punctuated.content.contains("  - cw-gates"));
        assert!(punctuated.content.contains("trust policy applies"));
        assert!(punctuated.content.contains("companions listed on load"));
        assert!(punctuated.content.contains("body tokens"));
        assert!(
            punctuated
                .content
                .contains(r#"load_skill({"name":"cw-gates"})"#)
        );
        assert!(!punctuated.content.contains("Gate steps."));

        let alias = LoadSkillTool
            .execute(json!({"query": "build-checks"}), &context)
            .await
            .expect("alias query");
        assert!(
            alias
                .content
                .lines()
                .nth(1)
                .unwrap()
                .contains("  - cw-gates")
        );
    }
}
