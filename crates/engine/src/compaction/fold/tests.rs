//! Regression tests for the opt-in fold layout (#7206).

use super::*;
use crate::llm_client::mock::MockLlmClient;
use codewhale_models::MessageResponse;
use serde_json::json;

fn text_msg(role: Role, text: &str) -> Message {
    Message {
        role,
        content: vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }],
    }
}

fn tool_use(id: &str, name: &str, input: serde_json::Value) -> Message {
    Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            execution_id: None,
            id: id.to_string(),
            name: name.to_string(),
            input,
            caller: None,
            thought_signature: None,
        }],
    }
}

fn tool_result(id: &str, content: &str) -> Message {
    Message {
        role: Role::User,
        content: vec![ContentBlock::ToolResult {
            execution: None,
            execution_id: None,
            tool_use_id: id.to_string(),
            content: content.to_string(),
            is_error: None,
            content_blocks: None,
        }],
    }
}

fn summary_reply(text: &str) -> MessageResponse {
    serde_json::from_value(json!({
        "id": "fold-summary",
        "type": "message",
        "role": "assistant",
        "model": "mock-model",
        "content": [{"type": "text", "text": text}],
        "usage": {
            "input_tokens": 1200,
            "output_tokens": 220,
            "prompt_cache_hit_tokens": 900,
            "prompt_cache_write_tokens": 100
        }
    }))
    .unwrap()
}

fn fold_config() -> CompactionConfig {
    CompactionConfig {
        model: "test-model".to_string(),
        effective_context_window: Some(1_000_000),
        cache_summary: false,
        strategy: CompactionStrategy::Fold,
        fold: FoldConfig {
            trigger_percent: 45,
            growth_tokens: 50_000,
            recent_workspace_tokens: 50_000,
            summary_block_budget: 8,
        },
        ..Default::default()
    }
}

fn block(id: &str, body: &str) -> Message {
    compaction_checkpoint_message(&SystemPrompt::Text(format!(
        "{}<!-- codewhale.fold-block: id={id}, tier=1, span_tokens=10, archive=a,b -->",
        build_compaction_summary_block_text(body, "")
    )))
}

/// 120 turns of realistic tool-heavy work, including the current user
/// instruction at the tail and a last-round tool pair.
fn long_session(turns: usize) -> Vec<Message> {
    let mut messages = vec![text_msg(
        Role::User,
        "CURRENT USER INSTRUCTION: finish the migration and run tests",
    )];
    for turn in 0..turns {
        let call = format!("call-{turn}");
        messages.push(text_msg(
            Role::User,
            &format!("Turn {turn}: inspect module {turn} and keep going"),
        ));
        messages.push(tool_use(
            &call,
            "read_file",
            json!({"path": format!("src/module_{turn}.rs")}),
        ));
        messages.push(tool_result(
            &call,
            &format!("module {turn} source\n{}", "x".repeat(4_000)),
        ));
        messages.push(text_msg(
            Role::Assistant,
            &format!("Turn {turn}: updated module {turn}; next is {}", turn + 1),
        ));
    }
    messages
}

#[test]
fn fold_trigger_requires_percent_and_growth_gate() {
    let config = fold_config();
    let history = long_session(120);
    assert!(fold_due(&history, &config, 100_000, Some(1_000_000)).is_none());
    let plan = fold_due(&history, &config, 500_000, Some(1_000_000))
        .expect("45% window and 50K growth both satisfied");
    assert!(!plan.increment.is_empty());
    assert!(plan.blocks.is_empty());
    assert!(plan.growth_tokens >= config.fold.growth_tokens);
    let mut high_growth = config.clone();
    high_growth.fold.growth_tokens = 500_000;
    assert!(fold_due(&history, &high_growth, 500_000, Some(1_000_000)).is_none());
    let mut legacy = config.clone();
    legacy.strategy = CompactionStrategy::Legacy;
    assert!(fold_due(&history, &legacy, 500_000, Some(1_000_000)).is_none());
}

#[test]
fn fold_budget_exceeded_is_detected_before_summarizing() {
    let mut config = fold_config();
    let mut history = vec![block("aaa", "prior block 1"), block("bbb", "prior block 2")];
    history.extend(long_session(40));
    config.fold.summary_block_budget = 3;
    assert!(matches!(
        fold_plan(&history, &config),
        FoldPlanResult::Plan(plan) if plan.blocks.len() == 2
    ));
    config.fold.summary_block_budget = 2;
    assert!(matches!(
        fold_plan(&history, &config),
        FoldPlanResult::BudgetExceeded
    ));
}

#[tokio::test]
async fn fold_long_session_preserves_prefix_survival_and_reports_cost_proxies() {
    let config = fold_config();
    let history = long_session(120);
    let original_tokens = estimate_request_input_tokens(&history, None, None);
    let client = MockLlmClient::new(vec![]);
    client.push_message_response(summary_reply(
        "## Goal and constraints\nFinish the migration.\n## Progress and evidence\nModules 0..100 complete.",
    ));
    client.push_message_response(summary_reply(
        "## Goal and constraints\nFinish the migration.\n## Progress and evidence\nModules 101..120 complete.",
    ));

    let mut prepared = PreparedCompactionEnvelope::new(config.clone());
    prepared.tools = None;
    let mut usage = Usage::default();
    let first = compact_fold(&client, &history, None, &prepared, &mut usage, "")
        .await
        .expect("first fold succeeds");
    assert!(estimate_request_input_tokens(&first.messages, None, None) < original_tokens);
    assert!(first.messages.len() < history.len());
    let first_block = first.messages[0].clone();
    let first_text = checkpoint_text(&first_block).unwrap().to_string();
    let first_id = fold_block_id(&first_text).expect("fold block id");
    assert!(first_text.contains(FOLD_BLOCK_PROVENANCE_PREFIX));
    assert!(first_text.contains("archive="));
    assert_eq!(first.fold_audit.as_ref().unwrap().summary_blocks, 1);
    assert!(first.fold_audit.as_ref().unwrap().summary_span_tokens > 50_000);
    last_round::validate_retained_coverage(&history, &first.messages, 20_000)
        .expect("tool pairs and current user instruction survive");
    assert!(first.messages.iter().any(|m| {
        m.content.iter().any(|b| match b {
            ContentBlock::Text { text, .. } => text.contains("CURRENT USER INSTRUCTION"),
            _ => false,
        })
    }));
    assert!(first.messages.iter().any(|m| m.content.iter().any(
        |b| matches!(b, ContentBlock::ToolResult { tool_use_id, .. } if tool_use_id == "call-119")
    )));

    let mut second_history = first.messages.clone();
    let round = long_session(40);
    second_history.extend(round[1..].iter().cloned());
    let second_tokens = estimate_request_input_tokens(&second_history, None, None);
    let second = compact_fold(&client, &second_history, None, &prepared, &mut usage, "")
        .await
        .expect("second fold succeeds");
    assert!(estimate_request_input_tokens(&second.messages, None, None) < second_tokens);
    assert!(second.messages.len() < second_history.len());
    assert_eq!(
        second.messages[0], first_block,
        "earlier block is byte-stable"
    );
    let second_text = checkpoint_text(&second.messages[1]).unwrap();
    assert_ne!(
        fold_block_id(second_text),
        Some(first_id),
        "no duplicate id"
    );
    assert_eq!(second.fold_audit.as_ref().unwrap().summary_blocks, 2);
    last_round::validate_retained_coverage(&second_history, &second.messages, 20_000)
        .expect("tool pairs survive second fold");
    assert_eq!(client.call_count(), 2, "one summary per fold");

    println!(
        "fold cost proxies: original={original_tokens}, after_first={}, before_second={second_tokens}, after_second={}, first_span={}, second_span={}, cached_prefix_preserved={}",
        estimate_request_input_tokens(&first.messages, None, None),
        estimate_request_input_tokens(&second.messages, None, None),
        first.fold_audit.as_ref().unwrap().summary_span_tokens,
        second.fold_audit.as_ref().unwrap().summary_span_tokens,
        estimate_request_input_tokens(&[first_block], None, None),
    );
}

#[tokio::test]
async fn failed_fold_preserves_original_history() {
    let config = fold_config();
    let history = long_session(60);
    let client = MockLlmClient::new(vec![]);
    client.push_error("summarizer unavailable");
    let prepared = PreparedCompactionEnvelope::new(config);
    let mut usage = Usage::default();
    assert!(
        compact_fold(&client, &history, None, &prepared, &mut usage, "")
            .await
            .is_err()
    );
    assert_eq!(client.call_count(), 1);
    assert!(estimate_request_input_tokens(&history, None, None) > 50_000);
}

#[test]
fn fold_growth_is_restart_safe_from_transcript_only() {
    let config = fold_config();
    let seed = block("seed", "prior handoff");
    let mut history = vec![seed.clone()];
    history.extend(long_session(120));
    let restored: Vec<Message> = serde_json::from_str(&serde_json::to_string(&history).unwrap())
        .expect("transcript roundtrip");
    let plan = fold_due(&restored, &config, 500_000, Some(1_000_000))
        .expect("growth derived from restored transcript");
    assert_eq!(plan.blocks.len(), 1);
    assert_eq!(plan.blocks[0], seed);
    assert!(!plan.increment.is_empty());
    assert!(plan.growth_tokens >= config.fold.growth_tokens);
}

#[test]
fn fold_validation_enforces_prefix_pinned_text_and_single_checkpoint() {
    let anchor = "PINNED ANCHOR: never drop this line";
    let history = vec![
        text_msg(Role::User, anchor),
        text_msg(Role::Assistant, "acknowledged"),
        text_msg(Role::User, "continue"),
    ];
    let first = block("aaa", "handover one");
    let replacement = vec![
        first.clone(),
        history[0].clone(),
        history[1].clone(),
        history[2].clone(),
    ];
    validate_fold_history(&history, &replacement, &[], Some(anchor), 20_000)
        .expect("anchored history validates");
    let error = validate_fold_history(&history, &replacement, &[], Some("ANCHOR MISSING"), 20_000)
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("pinned /anchor text was dropped"),
        "{error}"
    );
    let stable_prefix = std::slice::from_ref(&first);
    let mut changed = replacement.clone();
    changed[0] = block("bbb", "rewritten earlier block");
    let error = validate_fold_history(&history, &changed, stable_prefix, None, 20_000).unwrap_err();
    assert!(
        error.to_string().contains("earlier summary blocks changed"),
        "{error}"
    );
    let mut duplicated = replacement.clone();
    duplicated.push(first.clone());
    let error =
        validate_fold_history(&history, &duplicated, stable_prefix, None, 20_000).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("prior summaries were duplicated"),
        "{error}"
    );
    let error = validate_fold_history(&history, &history, &[], None, 20_000).unwrap_err();
    assert!(
        error.to_string().contains("checkpoint receipt was dropped"),
        "{error}"
    );
}

#[test]
fn fold_blocks_survive_session_restore_and_keep_order() {
    let first = block("aaa", "handover one");
    let second = block("bbb", "handover two");
    let tail = text_msg(Role::User, "continue from here");
    let history = vec![first.clone(), second.clone(), tail.clone()];
    let checkpoint = crate::core::engine::compaction_checkpoint_for_restore(&history, None)
        .expect("latest fold block is the restore checkpoint");
    let restored =
        crate::core::engine::project_history_for_restore(history.clone(), Some(&checkpoint));
    assert_eq!(restored, history);
    let duplicated = vec![first.clone(), first, second.clone(), tail.clone()];
    let deduped = crate::core::engine::project_history_for_restore(duplicated, Some(&checkpoint));
    assert_eq!(deduped, vec![history[0].clone(), second, tail]);
}

#[test]
fn first_fold_after_legacy_compaction_preserves_both_checkpoints_on_restore() {
    let prior = compaction_checkpoint_message(&SystemPrompt::Text(
        build_compaction_summary_block_text("earlier progress", ""),
    ));
    let first = block("new", "quoted <!-- codewhale.fold-block: id=old -->");
    let tail = text_msg(Role::User, "keep going");
    let history = vec![prior.clone(), first.clone(), tail.clone()];
    let checkpoint =
        crate::core::engine::compaction_checkpoint_for_restore(&history, None).unwrap();
    assert_eq!(
        fold_block_id(&summary_prompt_text(&checkpoint)),
        Some("new")
    );
    for saved in [
        history.clone(),
        vec![prior.clone(), first.clone(), first, tail.clone()],
        vec![prior.clone(), tail.clone()],
        vec![prior, block("new", "stale copy"), tail],
    ] {
        assert_eq!(
            crate::core::engine::project_history_for_restore(saved, Some(&checkpoint)),
            history
        );
    }
}

#[test]
fn long_open_turn_has_no_gap_between_the_increment_and_verbatim_workspace() {
    let mut config = fold_config();
    config.fold.recent_workspace_tokens = 10_000;
    let mut history = vec![text_msg(Role::User, "inspect the workspace")];
    for i in 0..10 {
        let id = format!("read-{i}");
        history.push(tool_use(
            &id,
            "read_file",
            json!({"path": format!("{i}.rs")}),
        ));
        history.push(tool_result(&id, &"z".repeat(12_000)));
    }
    let FoldPlanResult::Plan(plan) = fold_plan(&history, &config) else {
        panic!("first pass fits the block budget");
    };
    assert!(plan.increment.len() > 1);
    assert_eq!(plan.workspace.first(), history.first());
    assert_eq!(plan.workspace.last(), history.last());
    let (pairs, remainder) = history[1..].as_chunks::<2>();
    assert!(remainder.is_empty());
    for pair in pairs {
        let consumed = plan.increment.array_windows::<2>().any(|w| w == pair);
        let retained = plan.workspace.array_windows::<2>().any(|w| w == pair);
        assert_ne!(consumed, retained);
    }
}

#[tokio::test]
async fn fold_validates_the_configured_recent_workspace() {
    let mut config = fold_config();
    config.fold.recent_workspace_tokens = 10_000;
    let history = long_session(120);
    let client = MockLlmClient::new(vec![]);
    client.push_message_response(summary_reply(
        "## Goal and constraints\nFinish the migration.\n## Progress and evidence\nInspected sources.",
    ));
    let prepared = PreparedCompactionEnvelope::new(config);
    let result = compact_fold(
        &client,
        &history,
        None,
        &prepared,
        &mut Usage::default(),
        "",
    )
    .await
    .unwrap();
    last_round::validate_retained_coverage(&history, &result.messages, 10_000).unwrap();
    last_round::validate_retained_coverage(&history, &result.messages, 20_000).unwrap();
}

#[test]
fn a_retained_instruction_cannot_trigger_another_fold_by_itself() {
    let config = fold_config();
    let history = vec![
        block("last", "older work"),
        text_msg(Role::User, &"keep going ".repeat(50_000)),
        tool_use("current", "read_file", json!({"path":"big.txt"})),
        tool_result("current", &"x".repeat(300_000)),
    ];
    let FoldPlanResult::Plan(plan) = fold_plan(&history, &config) else {
        panic!("one earlier summary fits");
    };
    assert_eq!(plan.workspace, history[1..]);
    assert!(plan.increment.is_empty());
    assert_eq!(plan.growth_tokens, 0);
    assert!(fold_due(&history, &config, 500_000, Some(1_000_000)).is_none());
}

#[test]
fn a_quoted_fold_receipt_does_not_turn_a_consolidated_summary_into_a_fold() {
    let quoted = checkpoint_text(&block("older", "older work"))
        .unwrap()
        .to_owned();
    let saved = SystemPrompt::Text(build_compaction_summary_block_text(
        &format!("From the archive: {quoted}\nThe task is complete."),
        "",
    ));
    assert!(fold_block_id(&summary_prompt_text(&saved)).is_none());
    let old = block("different", "prior work");
    assert_eq!(
        restore_compaction_checkpoint(vec![old], Some(&saved)),
        vec![compaction_checkpoint_message(&saved)]
    );
}
