//! Tool approval system for `DeepSeek` CLI.
//!
//! Hosts the [`ApprovalRequest`] / [`ApprovalView`] pair the engine asks
//! the TUI to present whenever a tool needs human approval, plus the
//! sandbox elevation flow ([`ElevationRequest`] / [`ElevationView`]) that
//! follows a sandbox denial.
//!
//! ## v0.6.7: Codex-style takeover with stakes-based variants (#129)
//!
//! The modal renders as a compact bottom-anchored approval card that preserves
//! transcript context and routes each request to one of two
//! stakes-based variants:
//!
//! - **Benign** (`RiskLevel::Benign`) — read-only ops, MCP discovery,
//!   query-only network. A single `Enter` / `1` / `y` approves once;
//!   `a` selects session approval for confirmation with `Enter`.
//! - **Destructive** (`RiskLevel::Destructive`) — file writes, shell
//!   commands that are not proven read-only, patches, MCP actions,
//!   unclassified tools, and any "fetch arbitrary content" surface.
//!   The approval card keeps the destructive badge and
//!   impact summary visible, then lets `Enter` commit the highlighted
//!   option or `y` / `a` / `d` commit directly.
//!
//! The decision events emitted upstream are unchanged
//! (`ViewEvent::ApprovalDecision`), so `ui.rs` and the engine handle
//! both variants without modification. Auto-approve / YOLO bypasses
//! happen *before* the view is constructed (see `tui/ui.rs`); this
//! module always assumes the user is being asked.

use codewhale_config::ToolAskRule;
use codewhale_engine::tools::approval_summary::{
    delegated_authority_fields, param_preview, truncate_string_value,
};
use codewhale_execpolicy::canonical_action::canonical_action_alias;
use codewhale_localization::{Locale, MessageId, tr};
#[cfg(test)]
use codewhale_runtime::config::ApprovalDefaultSelection;
use serde_json::Value;
use std::borrow::Cow;
use std::path::Path;
use std::path::PathBuf;

#[cfg(test)]
use crate::tui::views::{ModalView, ViewAction, ViewEvent};
#[cfg(test)]
use codewhale_sandbox::SandboxPolicy;
#[cfg(test)]
use crossterm::event::KeyEvent;

mod elevation;
mod goal;
pub mod policy;
mod view;

use codewhale_tui_support::approval::ask_rules;
use codewhale_tui_support::approval::previews;

pub use ask_rules::PermissionRuleSavePreview;
#[cfg(test)]
use ask_rules::build_save_preview as build_permission_rule_save_preview;
pub(crate) use ask_rules::format_allow_rules_pattern;
use ask_rules::{SAVE_PREVIEW_MAX_ENTRIES, build_save_preview};
pub use elevation::{ElevationOption, ElevationRequest, ElevationView};
#[cfg(test)]
use previews::apply_patch_preview_lines;
pub(crate) use previews::format_shell_command_for_approval;
use previews::{
    docked_prompt_parts, file_write_preview_lines, localize_detail_label,
    localize_preview_shell_line, param_text, receipt_subject,
};
// Keep the existing module path even though production callers only construct
// `ApprovalView`; approval characterization tests inspect its typed options.
#[allow(unused_imports)]
pub use view::ApprovalOption;
pub use view::ApprovalView;
pub(crate) use view::{ENTER_ARMING_DELAY, ENTER_QUIET_GAP};

pub use policy::{ApprovalStakes, ToolCategory, classify_stakes, get_tool_category_for_call};

use codewhale_engine::core::authority::{RiskLevel, classify_risk};

/// User's decision for a pending approval
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewDecision {
    /// Execute this tool once
    Approved,
    /// Approve and don't ask again for this tool type this session
    ApprovedForSession,
    /// Reject the tool execution
    Denied,
    /// Abort the entire turn
    Abort,
}

/// The agent a child approval card belongs to (approvals C1). `None` on the
/// parent's own cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalOwner {
    pub agent_id: String,
    /// Stable user-facing agent label (`App::ensure_agent_label`).
    pub label: String,
    /// Fleet role label, when the roster knows the agent yet.
    pub role: Option<String>,
}

impl ApprovalOwner {
    pub(crate) fn header(&self, locale: Locale) -> String {
        if self.agent_id.is_empty() {
            return self.label.clone();
        }
        let template = tr(locale, MessageId::ApprovalOwnerHeader);
        let with_agent = template.replace("{agent}", &self.label);
        match self.role.as_deref() {
            Some(role) => with_agent.replace("{role}", role),
            None => with_agent
                .replace(" · {role}", "")
                .replace("{role}", "")
                .trim_end()
                .to_string(),
        }
    }
}

/// Request for user approval of a tool execution
#[derive(Debug, Clone)]
pub struct ApprovalRequest {
    /// Unique ID for this tool use
    pub id: String,
    /// Tool being executed
    pub tool_name: String,
    /// Human-readable tool description from the engine
    pub description: String,
    /// One plain sentence naming what the call does ("Search the web for
    /// 'espresso'", "Write notes/espresso.md"), built from the tool name and
    /// its arguments only (E6). The card leads with it.
    pub summary: String,
    /// Workspace the call runs in; card paths are shown relative to it.
    pub workspace: PathBuf,
    /// Tool category
    pub category: ToolCategory,
    /// Stakes-based routing for the compact approval card
    pub risk: RiskLevel,
    /// Derived impact summary for the approval prompt
    pub impacts: Vec<String>,
    /// Tool parameters (for display)
    pub params: Value,
    /// Exact-argument fingerprint, used to scope *denials* (#1617).
    pub approval_key: String,
    /// Lossy / arity-aware fingerprint, used to scope *approvals* so an
    /// "approve for session" covers later flag variants (v0.8.37).
    pub approval_grouping_key: String,
    /// The model's explanation of intent before invoking write tools (#2381).
    /// Displayed in the approval view so users understand *why* the change
    /// is being made before reviewing *what* will change.
    pub intent_summary: Option<String>,
    /// Ask-only persistent rules that can be saved with the approval.
    pub persistent_ask_rules: Vec<ToolAskRule>,
    /// Exact repo-scoped allow rules available for safe approval requests.
    pub persistent_allow_rules: Vec<ToolAskRule>,
    /// The agent that raised this request, when it is a child's card.
    pub owner: Option<ApprovalOwner>,
    /// This file write asks only because the folder has no git repository;
    /// in one it would run without a card. The card says so in one line.
    pub asks_without_git: bool,
    summary_is_agent_title: bool,
    pub once_only: bool,
    stakes: ApprovalStakes,
}

/// Key approval details rendered prominently in the approval card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalDetail {
    pub label: String,
    pub value: String,
    /// Preformatted shell lines for commands that benefit from safe wrapping
    /// or a compact write-file preview. `value` remains the original command.
    pub shell_lines: Option<Vec<String>>,
    pub is_preview: bool,
}

impl ApprovalRequest {
    /// Mechanical repo-law asks are a distinct authority boundary, not an
    /// ordinary risk prompt. The engine stamps this stable prefix when a
    /// `.codewhale/constitution.json` ask rule forces review.
    #[must_use]
    pub fn is_repo_law_prompt(&self) -> bool {
        codewhale_engine::core::authority::persistent_rules::is_repo_law_prompt(&self.description)
    }

    /// Presentation stakes for this request (see [`ApprovalStakes`]).
    #[must_use]
    pub fn stakes(&self) -> ApprovalStakes {
        self.stakes
    }

    #[cfg(test)]
    pub fn new(
        id: &str,
        tool_name: &str,
        description: &str,
        params: &Value,
        approval_key: &str,
    ) -> Self {
        Self::new_with_intent(
            id,
            tool_name,
            description,
            params,
            approval_key,
            None,
            Path::new("/workspace"),
        )
    }

    pub fn new_with_intent(
        id: &str,
        tool_name: &str,
        description: &str,
        params: &Value,
        approval_key: &str,
        intent_summary: Option<&str>,
        workspace: &Path,
    ) -> Self {
        let semantic_tool_name = canonical_action_alias(tool_name, params);
        let category = get_tool_category_for_call(tool_name, params);
        let risk = classify_risk(tool_name, category, params);
        let approval_grouping_key =
            codewhale_engine::tools::approval_cache::build_approval_grouping_key(tool_name, params)
                .0;
        let stakes = classify_stakes(tool_name, category, risk, params);
        let goal = goal::is_goal(tool_name);
        let codewhale_engine::core::authority::persistent_rules::PersistentRuleCandidates {
            ask: persistent_ask_rules,
            allow: persistent_allow_rules,
        } = codewhale_engine::core::authority::persistent_rules::persistent_rule_candidates(
            tool_name,
            params,
            description,
            workspace,
        );

        Self {
            id: id.to_string(),
            tool_name: tool_name.to_string(),
            description: description.to_string(),
            summary: codewhale_engine::tools::approval_summary::approval_summary(
                display_tool_name(tool_name, params),
                &display_params(tool_name, params),
                Some(workspace),
            ),
            workspace: workspace.to_path_buf(),
            category,
            risk,
            impacts: build_impact_summary(Locale::En, semantic_tool_name, category, params),
            params: params.clone(),
            approval_key: approval_key.to_string(),
            approval_grouping_key,
            intent_summary: intent_summary.and_then(|summary| {
                let summary = summary.trim();
                if summary.is_empty() {
                    None
                } else {
                    Some(summary.to_string())
                }
            }),
            persistent_ask_rules: if goal {
                Vec::new()
            } else {
                persistent_ask_rules
            },
            persistent_allow_rules: if goal {
                Vec::new()
            } else {
                persistent_allow_rules
            },
            owner: None,
            asks_without_git: false,
            summary_is_agent_title: false,
            once_only: goal,
            stakes,
        }
    }

    #[must_use]
    pub(crate) fn answered_once_on(mut self, place: String) -> Self {
        self.persistent_ask_rules.clear();
        self.persistent_allow_rules.clear();
        self.owner = Some(ApprovalOwner {
            agent_id: String::new(),
            label: place,
            role: None,
        });
        self.once_only = true;
        self
    }

    /// Format parameters for display (truncated)
    pub fn params_display(&self) -> String {
        let truncated = truncate_params_value(&self.params, 200);
        serde_json::to_string(&truncated).unwrap_or_else(|_| truncated.to_string())
    }

    /// The plain summary in `locale` (E6, experience mark 4): the same
    /// sentence the English card leads with, translated around the verbatim
    /// command, path or query.
    #[must_use]
    pub fn summary_for_locale(&self, locale: Locale) -> String {
        if locale == Locale::En || self.summary_is_agent_title {
            return self.summary.clone();
        }
        codewhale_engine::tools::approval_summary::approval_summary_in(
            locale,
            display_tool_name(&self.tool_name, &self.params),
            &display_params(&self.tool_name, &self.params),
            Some(&self.workspace),
        )
    }

    pub(crate) fn lead_with_agent_title(&mut self, title: &str) {
        let shown_argument = param_text(
            &self.params,
            &["command", "cmd", "path", "url", "q", "query", "ref_id"],
        );
        if shown_argument.is_none() && !title.trim().is_empty() {
            self.summary = title.trim().to_string();
            self.summary_is_agent_title = true;
        }
    }

    pub(crate) fn review_failure(&self) -> Option<(&str, &str)> {
        self.description
            .strip_prefix("Auto-Review could not finish (")?
            .split_once("); please decide.")
    }

    fn localized_review_failure(locale: Locale, reason: &str) -> Cow<'_, str> {
        let id = match reason {
            "timed out" => MessageId::BackgroundOutcomeTimedOut,
            "transport error" => MessageId::ApprovalReviewTransport,
            "unparseable answer" => MessageId::ApprovalReviewUnparseable,
            "incomplete answer" => MessageId::ApprovalReviewIncomplete,
            "review context over budget" => MessageId::ApprovalReviewOverBudget,
            _ => return Cow::Borrowed(reason),
        };
        tr(locale, id)
    }

    pub fn description_for_locale(&self, locale: Locale) -> String {
        if let Some((reason, detail)) = self.review_failure() {
            let reason = Self::localized_review_failure(locale, reason);
            let mut description =
                tr(locale, MessageId::ApprovalReviewFallback).replace("{reason}", &reason);
            description.push_str(detail);
            return description;
        }
        if self.is_goal() {
            return self.goal_description(locale);
        }
        match locale {
            Locale::En if self.category == ToolCategory::Shell => {
                "Review the command before it runs.".to_string()
            }
            Locale::En => {
                let label = crate::tui::widgets::tool_card::tool_display_label(&self.tool_name);
                if let Cow::Owned(label) = label {
                    self.description.replacen(
                        &format!("MCP tool '{}'", self.tool_name),
                        &format!("MCP tool '{label}'"),
                        1,
                    )
                } else {
                    self.description.clone()
                }
            }
            _ => localized_description(self.category, locale),
        }
    }

    pub fn impacts_for_locale(&self, locale: Locale) -> Vec<String> {
        if locale == Locale::En {
            return self.impacts.clone();
        }
        let semantic_tool_name = canonical_action_alias(&self.tool_name, &self.params);
        build_impact_summary(locale, semantic_tool_name, self.category, &self.params)
    }

    #[must_use]
    pub fn can_save_ask_rule(&self) -> bool {
        !self.persistent_ask_rules.is_empty()
    }

    #[must_use]
    pub fn can_save_allow_rule(&self) -> bool {
        !self.persistent_allow_rules.is_empty()
            && self.stakes() != ApprovalStakes::Critical
            && !self.is_repo_law_prompt()
    }

    #[must_use]
    pub fn ask_rule_save_preview(&self) -> Option<PermissionRuleSavePreview> {
        build_save_preview(&self.persistent_ask_rules, SAVE_PREVIEW_MAX_ENTRIES)
    }

    #[must_use]
    pub fn allow_rule_save_preview(&self) -> Option<PermissionRuleSavePreview> {
        self.can_save_allow_rule().then(|| {
            build_save_preview(&self.persistent_allow_rules, SAVE_PREVIEW_MAX_ENTRIES)
                .expect("eligible allow rules are non-empty")
        })
    }

    pub(crate) fn docked_parts(&self, locale: Locale) -> (String, String, bool) {
        if self.is_goal() {
            return (self.goal_heading(locale), String::new(), false);
        }
        let parts = docked_prompt_parts(
            display_tool_name(&self.tool_name, &self.params),
            &display_params(&self.tool_name, &self.params),
            &self.workspace,
            &self.summary,
        );
        let verb = match self.review_failure() {
            Some((reason, _)) => format!(
                "{} ({}) · {}",
                tr(locale, MessageId::ConfigChoiceAutoReview),
                Self::localized_review_failure(locale, reason),
                parts.verb
            ),
            None => parts.verb,
        };
        (
            verb,
            self.display_subject(parts.subject),
            parts.outside_workspace,
        )
    }

    fn display_subject(&self, subject: String) -> String {
        let label = crate::tui::widgets::tool_card::tool_display_label(&self.tool_name);
        if let Cow::Owned(label) = label
            && subject
                .strip_prefix("mcp ")
                .unwrap_or(&subject)
                .starts_with(&self.tool_name)
        {
            return subject.replacen(&self.tool_name, &label, 1);
        }
        subject
    }

    #[must_use]
    pub(crate) fn receipt_subject(&self) -> String {
        self.display_subject(receipt_subject(
            display_tool_name(&self.tool_name, &self.params),
            &display_params(&self.tool_name, &self.params),
            &self.workspace,
            &self.summary,
        ))
    }

    #[must_use]
    #[cfg(test)]
    pub fn ask_rule_preview(&self) -> Option<String> {
        if self.persistent_ask_rules.is_empty() {
            return None;
        }
        let permissions = codewhale_config::PermissionsToml {
            rules: self.persistent_ask_rules.clone(),
        };
        toml::to_string_pretty(&permissions).ok()
    }

    /// Extract the most important params for the approval card.
    #[must_use]
    pub fn prominent_detail_items(&self, locale: Locale) -> Vec<ApprovalDetail> {
        let tool_name = display_tool_name(&self.tool_name, &self.params);
        let category = if tool_name == self.tool_name {
            self.category
        } else {
            ToolCategory::Shell
        };
        let semantic_tool_name = canonical_action_alias(tool_name, &self.params);
        let shown = display_params(&self.tool_name, &self.params);
        build_prominent_details(semantic_tool_name, category, &shown)
            .into_iter()
            .map(|mut detail| {
                if matches!(detail.label.as_str(), "File" | "Path" | "Dir") {
                    detail.value =
                        codewhale_util::utils::workspace_relative(&detail.value, &self.workspace);
                }
                detail.label = localize_detail_label(&detail.label, locale).to_string();
                if detail.is_preview
                    && let Some(lines) = detail.shell_lines.as_mut()
                {
                    for line in lines.iter_mut() {
                        *line = localize_preview_shell_line(semantic_tool_name, line, locale)
                            .to_string();
                    }
                    detail.value = lines.join("\n");
                }
                detail
            })
            .collect()
    }
}

pub fn connected_app_server(tool_name: &str) -> Option<&str> {
    use crate::tui::widgets::tool_card::{COMPUTER_USE, computer_use_operation};
    if computer_use_operation(tool_name).is_some() {
        Some(COMPUTER_USE)
    } else {
        codewhale_engine::mcp::connected_app_server(tool_name)
    }
}

fn display_tool_name<'a>(tool_name: &'a str, params: &Value) -> &'a str {
    if tool_name.ends_with(":execute") && param_text(params, &["command", "cmd"]).is_some() {
        "exec_shell"
    } else {
        tool_name
    }
}

pub(crate) fn command_with_args(params: &Value) -> Option<String> {
    let command = ["command", "cmd"]
        .iter()
        .find_map(|key| params.get(*key).filter(|value| !value.is_null()))?;
    let command = command
        .as_str()
        .map_or_else(|| command.to_string(), str::to_string);
    let args = match params.get("args")? {
        Value::Null => return None,
        Value::Array(args) if args.is_empty() => return None,
        Value::Array(args) => args,
        Value::String(args) if args.trim().is_empty() => return None,
        Value::String(args) => return Some(format!("{command} {args}")),
        other => return Some(format!("{command} {other}")),
    };
    let args = args
        .iter()
        .map(|arg| arg.as_str().map_or_else(|| arg.to_string(), str::to_string))
        .collect::<Vec<_>>();
    let args = shlex::Quoter::new()
        .allow_nul(true)
        .join(args.iter().map(String::as_str))
        .ok()?;
    Some(format!("{command} {args}"))
}

fn display_params<'a>(tool_name: &str, params: &'a Value) -> Cow<'a, Value> {
    if tool_name.ends_with(":execute")
        && let Some(command) = command_with_args(params).or_else(|| {
            let unnamed = params.get("command").is_some_and(Value::is_null);
            unnamed.then(|| param_text(params, &["cmd"])).flatten()
        })
    {
        let mut shown = params.clone();
        shown["command"] = Value::String(command);
        return Cow::Owned(shown);
    }
    Cow::Borrowed(params)
}

fn mcp_target_hint(tool_name: &str) -> Option<String> {
    let remainder = tool_name.strip_prefix("mcp_")?;
    let label = crate::tui::widgets::tool_card::tool_display_label(tool_name);
    (!remainder.is_empty()).then(|| label.strip_prefix("mcp_").unwrap_or(&label).to_owned())
}

fn impact_line(locale: Locale, id: MessageId, value: String) -> String {
    tr(locale, id).replace("{value}", &value)
}

fn build_impact_summary(
    locale: Locale,
    tool_name: &str,
    category: ToolCategory,
    params: &Value,
) -> Vec<String> {
    let mut impacts = match category {
        ToolCategory::Safe => {
            let mut impacts = vec![tr(locale, MessageId::ApprovalImpactSafe).into_owned()];
            if let Some(path) = param_preview(params, &["path", "ref_id", "uri"], 72) {
                impacts.push(impact_line(locale, MessageId::ApprovalImpactReads, path));
            }
            impacts
        }
        ToolCategory::FileWrite => {
            let mut impacts = vec![tr(locale, MessageId::ApprovalImpactFileWrite).into_owned()];
            if let Some(path) = param_preview(params, &["path", "target", "destination"], 72) {
                impacts.push(impact_line(locale, MessageId::ApprovalImpactWrites, path));
            }
            impacts
        }
        ToolCategory::Shell => {
            vec![tr(locale, MessageId::ApprovalImpactShell).into_owned()]
        }
        ToolCategory::Network => {
            let mut impacts = vec![tr(locale, MessageId::ApprovalImpactNetwork).into_owned()];
            if let Some(target) =
                param_preview(params, &["url", "q", "query", "location", "repo"], 96)
            {
                impacts.push(impact_line(locale, MessageId::ApprovalImpactTarget, target));
            }
            impacts
        }
        ToolCategory::McpRead => {
            let mut impacts = vec![tr(locale, MessageId::ApprovalImpactMcpRead).into_owned()];
            if let Some(target) = mcp_target_hint(tool_name) {
                impacts.push(impact_line(
                    locale,
                    MessageId::ApprovalImpactConnectedApp,
                    target,
                ));
            }
            impacts
        }
        ToolCategory::McpAction => {
            let mut impacts = vec![tr(locale, MessageId::ApprovalImpactMcpAction).into_owned()];
            if let Some(target) = mcp_target_hint(tool_name) {
                impacts.push(impact_line(
                    locale,
                    MessageId::ApprovalImpactConnectedApp,
                    target,
                ));
            }
            impacts
        }
        ToolCategory::Agent if tool_name == "workflow" && locale == Locale::En => {
            // #4126: elevated Workflow plan card — goal, children, capability flags, budget.
            codewhale_engine::tools::workflow_plan_approval::analyze_workflow_plan_approval(params)
                .approval_impacts()
        }
        ToolCategory::Agent => {
            let mut impacts = vec![tr(locale, MessageId::ApprovalImpactAgent).into_owned()];
            if let Some(kind) = param_preview(params, &["type"], 40) {
                impacts.push(impact_line(
                    locale,
                    MessageId::ApprovalImpactAgentType,
                    kind,
                ));
            }
            impacts
        }
        ToolCategory::Unknown => {
            let mut impacts = vec![tr(locale, MessageId::ApprovalImpactUnknown).into_owned()];
            if let Some(target) = param_preview(
                params,
                &["path", "cmd", "command", "url", "q", "query", "ref_id"],
                96,
            ) {
                impacts.push(impact_line(
                    locale,
                    MessageId::ApprovalImpactPrimaryInput,
                    target,
                ));
            }
            impacts
        }
    };
    impacts.extend(delegated_authority_impacts(
        tool_name,
        params,
        locale == Locale::ZhHans,
    ));
    impacts
}

fn localized_description(category: ToolCategory, locale: Locale) -> String {
    match category {
        ToolCategory::Safe => tr(locale, MessageId::ApprovalDescSafe).to_string(),
        ToolCategory::FileWrite => tr(locale, MessageId::ApprovalDescFileWrite).to_string(),
        ToolCategory::Shell => tr(locale, MessageId::ApprovalDescShell).to_string(),
        ToolCategory::Network => tr(locale, MessageId::ApprovalDescNetwork).to_string(),
        ToolCategory::McpRead => tr(locale, MessageId::ApprovalDescMcpRead).to_string(),
        ToolCategory::McpAction => tr(locale, MessageId::ApprovalDescMcpAction).to_string(),
        ToolCategory::Agent => tr(locale, MessageId::ApprovalDescAgent).to_string(),
        ToolCategory::Unknown => tr(locale, MessageId::ApprovalDescUnknown).to_string(),
    }
}

/// Tools that hand work to a later, unattended run (a durable task or a
/// scheduled automation) and can ask for authority of their own.
fn delegated_authority_impacts(tool_name: &str, params: &Value, zh: bool) -> Vec<String> {
    let separator = if zh { "：" } else { ": " };
    delegated_authority_fields(tool_name, params, zh)
        .into_iter()
        .map(|(label, value)| format!("{label}{separator}{value}"))
        .collect()
}

fn build_prominent_details(
    tool_name: &str,
    category: ToolCategory,
    params: &Value,
) -> Vec<ApprovalDetail> {
    let mut details: Vec<ApprovalDetail> = delegated_authority_fields(tool_name, params, false)
        .into_iter()
        .map(|(label, value)| ApprovalDetail {
            label,
            value,
            shell_lines: None,
            is_preview: false,
        })
        .collect();
    match category {
        ToolCategory::Shell => {
            if let Some(command) = param_text(params, &["command", "cmd"]) {
                details.push(ApprovalDetail {
                    label: "Command".to_string(),
                    shell_lines: Some(format_shell_command_for_approval(&command)),
                    value: command,
                    is_preview: false,
                });
            }
            if let Some(workdir) = param_preview(params, &["workdir", "cwd"], 96) {
                details.push(ApprovalDetail {
                    label: "Dir".to_string(),
                    value: workdir,
                    shell_lines: None,
                    is_preview: false,
                });
            }
        }
        ToolCategory::FileWrite => {
            if let Some(path) = param_preview(params, &["path", "target", "destination"], 200) {
                details.push(ApprovalDetail {
                    label: "File".to_string(),
                    value: path,
                    shell_lines: None,
                    is_preview: false,
                });
            }
            if let Some(preview_lines) = file_write_preview_lines(tool_name, params) {
                details.push(ApprovalDetail {
                    label: "Preview".to_string(),
                    value: preview_lines.join("\n"),
                    shell_lines: Some(preview_lines),
                    is_preview: true,
                });
            }
        }
        ToolCategory::Safe => {
            if let Some(path) = param_preview(params, &["path", "ref_id", "uri"], 200) {
                details.push(ApprovalDetail {
                    label: "Path".to_string(),
                    value: path,
                    shell_lines: None,
                    is_preview: false,
                });
            }
        }
        ToolCategory::Network => {
            if let Some(target) =
                param_preview(params, &["url", "q", "query", "location", "repo"], 200)
            {
                details.push(ApprovalDetail {
                    label: "Target".to_string(),
                    value: target,
                    shell_lines: None,
                    is_preview: false,
                });
            }
        }
        ToolCategory::Agent if tool_name == "workflow" => {
            // #4126: elevated Workflow plan card fields.
            let summary =
                codewhale_engine::tools::workflow_plan_approval::analyze_workflow_plan_approval(
                    params,
                );
            for (label, value) in summary.card_fields() {
                details.push(ApprovalDetail {
                    label: label.to_string(),
                    value,
                    shell_lines: None,
                    is_preview: false,
                });
            }
        }
        ToolCategory::Agent => {
            if let Some(action) = param_preview(params, &["action"], 40) {
                details.push(ApprovalDetail {
                    label: "Action".to_string(),
                    value: action,
                    shell_lines: None,
                    is_preview: false,
                });
            }
            if let Some(kind) = param_preview(params, &["type"], 40) {
                details.push(ApprovalDetail {
                    label: "Type".to_string(),
                    value: kind,
                    shell_lines: None,
                    is_preview: false,
                });
            }
            if let Some(prompt) = param_preview(params, &["prompt", "task", "message"], 200) {
                details.push(ApprovalDetail {
                    label: "Prompt".to_string(),
                    value: prompt,
                    shell_lines: None,
                    is_preview: false,
                });
            }
        }
        ToolCategory::McpRead | ToolCategory::McpAction | ToolCategory::Unknown => {
            if let Some(input) = param_preview(
                params,
                &["command", "cmd", "path", "url", "q", "query", "ref_id"],
                200,
            ) {
                details.push(ApprovalDetail {
                    label: "Input".to_string(),
                    value: input,
                    shell_lines: None,
                    is_preview: false,
                });
            }
        }
    }
    details
}

fn truncate_params_value(value: &Value, max_len: usize) -> Value {
    match value {
        Value::Object(map) => {
            let truncated = map
                .iter()
                .map(|(key, val)| (key.clone(), truncate_params_value(val, max_len)))
                .collect();
            Value::Object(truncated)
        }
        Value::Array(items) => {
            let truncated_items = items
                .iter()
                .map(|val| truncate_params_value(val, max_len))
                .collect();
            Value::Array(truncated_items)
        }
        Value::String(text) => Value::String(truncate_string_value(text, max_len)),
        other => {
            let rendered = other.to_string();
            if rendered.chars().count() > max_len {
                Value::String(truncate_string_value(&rendered, max_len))
            } else {
                other.clone()
            }
        }
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests;
