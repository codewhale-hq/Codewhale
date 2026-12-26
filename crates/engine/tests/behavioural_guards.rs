//! Behavioural guards: positive statements of promises a later commit must not
//! quietly remove.
//!
//! Each guard cites the issue that created it. The contrast is the failure mode
//! in #7433: an inline test was renamed and its assertion inverted in place
//! (`2282c33f0`, `system_prompt_merges_workspace_and_configured_skills_dir` →
//! `system_prompt_carries_no_skills_index`), so the suite stayed green while the
//! documented behaviour disappeared. A positive statement in this file fails
//! when the behaviour goes away; it can only be deleted or rewritten, and either
//! is a one-line diff a reviewer sees.
//!
//! Keep one promise per guard. This is not a general test suite: put ordinary
//! behaviour tests next to the code they cover.

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root from CARGO_MANIFEST_DIR")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|err| panic!("read {rel}: {err}"))
}

/// #7433 — an issue is not startable until a maintainer grants `agent-ready`.
///
/// The Agent task form may stay for maintainers, but it must not pre-authorise
/// an agent by applying the label at creation. The metadata contract test
/// (`.github/scripts/agent-task-metadata.test.sh`) and this guard fail together
/// if the line comes back.
#[test]
fn agent_task_form_does_not_self_apply_agent_ready() {
    let template = read(".github/ISSUE_TEMPLATE/agent-task.yml");
    assert!(
        template.contains("name: Agent task"),
        "the Agent task form moved or was deleted; update this guard deliberately (#7433)"
    );
    if let Some(line) = template
        .lines()
        .find(|line| line.trim_start().starts_with("labels:") && line.contains("agent-ready"))
    {
        panic!("the Agent task form self-applies agent-ready again (#7433): {line}");
    }
}

/// #7423 — synthesized tool-call ids never collide with literal ids.
///
/// `client/chat/tests/stream_decoder.rs` proves the behaviour for specific
/// streams. This guard keeps the allocation rule itself: literal ids seed the
/// assigned set, a fallback id is allocated against it, and a collision retries
/// with a suffix. A refactor that drops any half fails here even if the unit
/// tests move with it.
#[test]
fn chat_fallback_ids_are_allocated_against_literal_ids() {
    let source = read("crates/engine/src/client/chat.rs");
    assert!(
        source.contains("filter_map(|(_, id)| id.clone())"),
        "literal tool-call ids are no longer seeded into the assigned set (#7423)"
    );
    assert!(
        source.contains("synthesize_chat_call_id(ordinal, &mut assigned)"),
        "fallback ids are no longer allocated against the assigned set (#7423)"
    );
    assert!(
        source.contains("while !assigned.insert(id.clone())"),
        "fallback ids no longer retry on collision (#7423)"
    );
}

#[test]
fn metrics_stats_filters_before_retention_and_surfaces_partial_warnings() {
    let stats = read("crates/cli/src/metrics/stats.rs");
    assert!(
        stats.contains("!self.in_project(Some(&metadata.workspace))")
            && stats.contains("!self.in_window(metadata.updated_at)"),
        "Collector::session must short-circuit unmatched projects/windows before accounting (#7578)"
    );
    assert!(
        stats.contains("let turn_in_window = self.in_window(turn.created_at)"),
        "Collector::turn must pre-filter out-of-window turns before retention (#7578)"
    );
    assert!(
        stats.contains("fn format_human_header(") && stats.contains("\"Since: {}\""),
        "native metrics human output must print the resolved UTC Since header (#7578)"
    );
    let metrics = read("crates/cli/src/metrics.rs");
    assert!(
        metrics.contains("fn legacy_partial_report_warning("),
        "legacy metrics text output must surface receipt read gaps and 16 MiB cap exhaustion (#7578)"
    );
}

#[test]
fn subagent_lifecycle_audit_persists_across_session_switch_and_exec() {
    let event_loop = read("crates/tui/src/tui/ui/event_loop.rs");
    assert!(
        event_loop
            .contains("let active_agent_lifecycle_event = observe_terminal_agent_lifecycle_event("),
        "TUI event loop must persist terminal sub-agent audit events before active-session UI filtering (#6315)"
    );
    let exec_agent = read("crates/app-server/src/exec_agent.rs");
    assert!(
        exec_agent
            .contains("codewhale_engine::tools::subagent::log_subagent_lifecycle_audit(&event);"),
        "headless exec must persist sub-agent lifecycle audit events through the shared logger (#6315)"
    );
    let subagent = read("crates/engine/src/tools/subagent/mod.rs");
    assert!(
        subagent.contains("pub fn log_subagent_lifecycle_audit(")
            && subagent.contains("pub usage: Option<AgentRunUsage>,"),
        "subagent module must expose shared audit logging and persist measured usage (#6315)"
    );
}

#[test]
fn compaction_summary_preserves_provider_tool_choice_and_caps_full_history_images() {
    let compaction = read("crates/engine/src/compaction.rs");
    assert!(
        compaction.contains("crate::core::engine::tool_catalog::default_tool_choice(false)"),
        "compaction summary requests must preserve default_tool_choice(false) across providers (#7564)"
    );
    assert!(
        compaction.contains("if forbid_tools_on_retry && request.tool_choice.is_some()"),
        "compaction summary must switch to tool_choice='none' only on tool-call retry (#7564)"
    );
    assert!(
        compaction.contains("cap_request_images(&mut capped_messages, cap)"),
        "compaction must apply cap_request_images over full history before slicing the tail (#7564)"
    );
    let engine = read("crates/engine/src/core/engine.rs");
    assert!(
        engine
            .matches("self.session.last_request_tools = None;")
            .count()
            >= 2,
        "session restore and switch must clear last_request_tools (#7564)"
    );
}

#[test]
fn file_read_paths_verify_opened_handles_and_feed_pdf_ocr_from_bytes() {
    let file_rs = read("crates/engine/src/tools/file.rs");
    assert!(
        file_rs.contains("fn open_verified_read_handle(")
            && file_rs.contains("verify_opened_read_file(&file, &plan.boundary)?"),
        "read and read_file must open and verify a single handle before reading (#7576)"
    );
    assert!(
        file_rs.contains("extract_pdf_bytes_result(&bytes, pages, pdf_command)")
            && file_rs.contains("read_image_bytes_via_ocr(bytes,"),
        "PDF and OCR reads must consume verified bytes instead of reopening paths by name (#7576)"
    );
}

#[test]
fn unreachable_permission_rules_warn_on_load_and_in_permissions_command() {
    let execpolicy = read("crates/execpolicy/src/lib.rs");
    assert!(
        execpolicy
            .contains("pub fn unreachable_rule_warning(rule: &ToolAskRule) -> Option<String>"),
        "execpolicy must keep unreachable_rule_warning for dead permission rules (#7575, #7576)"
    );
    let perms_cfg = read("crates/config/src/permissions.rs");
    assert!(
        perms_cfg.contains("collect_unreachable_rule_warnings("),
        "permissions config loader must emit warnings for unreachable rules (#7575, #7576)"
    );
    let perms_cmd = read("crates/tui/src/commands/groups/config/permissions.rs");
    assert!(
        perms_cmd.contains("rule.warning.as_deref()"),
        "/permissions output must surface per-rule unreachable warnings (#7575, #7576)"
    );
}

#[test]
fn skills_config_and_loader_preserve_listing_budget_settings() {
    let skills = read("crates/skills/src/lib.rs");
    assert!(
        skills.contains("listing_max_description_chars")
            && skills.contains("listing_budget_fraction"),
        "skills loader must honour listing_max_description_chars and listing_budget_fraction (#7432)"
    );
}

#[test]
fn dsh_tools_guard_denies_reason_objects_without_requiring_kind_deny() {
    let root_ts = read("crates/engine/extension-host/src/root.ts");
    assert!(
        root_ts.contains("(kind === undefined || kind === 'deny')")
            && root_ts.contains("return { kind: 'deny', reason: reason.trim() }"),
        "ToolsShim.guard must not fail open on ToolGuardDenial objects without kind='deny'"
    );
}

#[test]
fn first_run_suite_keeps_its_five_cases() {
    let main = read("crates/tui/tests/cucumber/main.rs");
    assert!(
        main.contains("mod first_run_pty;"),
        "the first-run suite is no longer part of the cucumber test binary"
    );
    let suite = read("crates/tui/tests/cucumber/first_run_pty.rs");
    for case in [
        "a_new_profile_keeps_the_message_and_returns_to_the_first_screen",
        "a_running_ollama_is_never_used_on_its_own",
        "a_wrong_key_is_explained_and_a_second_paste_connects",
        "a_first_run_without_a_network_says_so_and_stays_usable",
        "a_first_run_fits_a_small_window",
    ] {
        assert!(
            suite.contains(&format!("#[test]\nfn {case}()")),
            "the first-run suite lost {case}; docs/RELEASE_CHECKLIST.md relies on it"
        );
    }
}
