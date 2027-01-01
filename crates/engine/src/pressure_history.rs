use std::sync::LazyLock;

use codewhale_models::{ContentBlock, Message, Role};
use regex::Regex;

pub(crate) const AUTO_ADVICE: &str = " Automatic compaction may summarize earlier messages. Preserve key decisions and unfinished work.";
pub(crate) const PRUNE_ADVICE: &str = " The root session can offload stale tool output with `prune_context`; find it through tool discovery if it is not loaded. Applying it rewrites earlier history, so the next request resends everything after the earliest change without provider cache reuse. Prune only when much work remains, and prefer recent outputs.";

fn obsolete_notice(message: &Message) -> bool {
    let [
        ContentBlock::Text {
            cache_control: None,
            ..
        },
        ContentBlock::Text {
            text: stamp,
            cache_control: None,
        },
    ] = message.content.as_slice()
    else {
        return false;
    };
    if stamp != crate::runtime_handoff::RUNTIME_TURN_META {
        return false;
    }
    let Some(body) = crate::runtime_handoff::harness_notice_text(message)
        .and_then(|text| text.strip_suffix("\n</codewhale:runtime_event>"))
    else {
        return false;
    };
    let line = body.strip_suffix(PRUNE_ADVICE).unwrap_or(body);
    let count = line.strip_suffix(AUTO_ADVICE).unwrap_or(line);
    static COUNT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^Context is (?:0|[1-9][0-9]?|100)% full \((?:0|[1-9][0-9]*) / [1-9][0-9]* tokens\)\.$")
            .expect("legacy context count")
    });
    count.len() < body.len() && COUNT.is_match(count)
}

pub(crate) fn is_retained_advice(message: &Message) -> bool {
    crate::runtime_handoff::harness_notice_text(message)
        .is_some_and(|notice| notice.starts_with("Context is limited. Keep tool results focused."))
}

fn obsolete_line(line: &str) -> bool {
    static ESTIMATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^Estimated conversation input: [0-9]+ ",
            r"(?:tokens\. Context window, percentage and input budget unknown\.|",
            r"/ [0-9]+ context tokens \([0-9]+\.[0-9]%\)\. ",
            r"(?:Input budget: [0-9]+ tokens, [0-9]+ remaining\. )?",
            r"(?:Automatic compaction (?:threshold: [0-9]+ tokens|is enabled|is off)\.|",
            r"Making room automatically is off for this session\. /compact saves the original conversation and its model-written handoff before replacing context\.))$"
        )).expect("legacy context estimate")
    });
    let estimate = line
        .strip_prefix("Context pressure: warning — ESCALATED: prefer /compact, narrow scope, or finish the current task. ")
        .or_else(|| line.strip_prefix("Context pressure: critical — CRITICAL: stop expanding scope; run /compact immediately or finish the current task. "))
        .unwrap_or(line);
    estimate.starts_with("Estimated conversation input: ") && ESTIMATE.is_match(estimate)
}

fn estimate_range(meta: &str) -> Option<std::ops::Range<usize>> {
    let rest = meta.strip_prefix("<turn_meta>\nCurrent local date: ")?;
    let (date, workspace) = rest.split_once("\nCurrent workspace: ")?;
    if date.len() != 10 || date.contains('\n') {
        return None;
    }
    let permission_header = "\nCurrent permission posture: ";
    let (_, posture) = workspace.split_once(permission_header)?;
    let (permission, sandbox) = posture.split_once("\nCurrent sandbox posture: ")?;
    let (sandbox, mut slot) = sandbox.split_once('\n')?;
    if !matches!(
        permission,
        "Ask" | "Accept Edits" | "Auto-Review" | "Full Access" | "Never"
    ) || !sandbox.contains(" (")
        || !sandbox.contains(')')
        || posture.contains(permission_header)
    {
        return None;
    }
    for prefix in [
        "Approval prompts are disabled;",
        "Input provenance: ",
        "Authority narrowing: ",
        "Authority transition: ",
        "Authority narrowing status: ",
    ] {
        if slot.starts_with(prefix) {
            (_, slot) = slot.split_once('\n')?;
        }
    }
    let (line, tail) = slot.split_once('\n')?;
    obsolete_line(line).then_some(meta.len() - slot.len()..meta.len() - tail.len())
}

fn strip_turn_estimate(message: &mut Message) {
    if message.role == Role::User
        && matches!(message.content.first(), Some(ContentBlock::Text { .. }))
        && let Some((index, _)) = codewhale_models::turn_classify::turn_metadata_text(message)
        && index != 0
        && let ContentBlock::Text { text, .. } = &mut message.content[index]
        && let Some(range) = estimate_range(text)
    {
        text.replace_range(range, "");
    }
}

pub(crate) fn for_request(mut messages: Vec<Message>) -> Vec<Message> {
    let mut kept = 0usize;
    for index in 0..messages.len() {
        if obsolete_notice(&messages[index]) {
            let needs_separator = (kept == 0 || messages[kept - 1].role.is_assistant_like())
                && messages
                    .get(index + 1)
                    .is_some_and(|next| next.role.is_assistant_like());
            if !needs_separator {
                continue;
            }
            messages[index] = crate::runtime_handoff::harness_notice_runtime_message(
                "Earlier runtime notice omitted.",
            );
        } else {
            strip_turn_estimate(&mut messages[index]);
        }
        if kept != index {
            messages.swap(kept, index);
        }
        kept += 1;
    }
    messages.truncate(kept);
    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    const COUNTDOWN: &str = "Estimated conversation input: 319612 / 524288 context tokens (61.0%). Input budget: 457728 tokens, 138116 remaining. Automatic compaction is off.";
    const CRITICAL: &str = "Context pressure: critical — CRITICAL: stop expanding scope; run /compact immediately or finish the current task. Estimated conversation input: 347711 / 524288 context tokens (66.3%). Input budget: 457728 tokens, 110017 remaining. Making room automatically is off for this session. /compact saves the original conversation and its model-written handoff before replacing context.";

    fn block(text: &str) -> ContentBlock {
        ContentBlock::Text {
            text: text.into(),
            cache_control: None,
        }
    }

    fn meta(line: &str) -> String {
        format!(
            "<turn_meta>\nCurrent local date: 2026-12-31\nCurrent workspace: /work\nCurrent permission posture: Ask\nCurrent sandbox posture: workspace-write (writes inside the workspace; network blocked)\n{line}Goal token budget: 12000\n</turn_meta>"
        )
    }

    #[test]
    fn only_the_runtime_estimate_is_removed_from_a_request_copy() {
        for line in [
            COUNTDOWN,
            CRITICAL,
            "Context pressure: warning — ESCALATED: prefer /compact, narrow scope, or finish the current task. Estimated conversation input: 319612 / 524288 context tokens (61.0%). Input budget: 457728 tokens, 138116 remaining. Making room automatically is off for this session. /compact saves the original conversation and its model-written handoff before replacing context.",
            "Estimated conversation input: 3 / 300 context tokens (1.0%). Automatic compaction is enabled.",
            "Estimated conversation input: 3 / 300 context tokens (1.0%). Input budget: 220 tokens, 217 remaining. Automatic compaction threshold: 200 tokens.",
            "Estimated conversation input: 3 / 300 context tokens (1.0%). Automatic compaction threshold: 200 tokens.",
            "Estimated conversation input: 123 tokens. Context window, percentage and input budget unknown.",
        ] {
            let stamped = meta(&format!("{line}\n"));
            let literal = block(&stamped);
            let message = Message {
                role: Role::User,
                content: vec![literal.clone(), block(line), block(&stamped)],
            };
            let history = vec![message.clone()];
            let projected = for_request(history.clone());
            assert_eq!(history[0], message);
            assert_eq!(
                projected[0].content,
                [literal, block(line), block(&meta(""))]
            );
            assert_eq!(for_request(projected.clone()), projected);
        }
    }

    #[test]
    fn preserve_literal_examples_nonmatching_text_and_assistant_messages() {
        let literal = block(&meta(&format!("{CRITICAL}\n")));
        let copy = vec![
            Message {
                role: Role::User,
                content: vec![literal.clone()],
            },
            Message {
                role: Role::User,
                content: vec![literal.clone(), block("Explain this")],
            },
            Message {
                role: Role::Assistant,
                content: vec![block("Example"), literal],
            },
            Message {
                role: Role::User,
                content: vec![
                    block("A"),
                    block(&meta(&format!("{COUNTDOWN} Extra text\n"))),
                ],
            },
        ];
        assert_eq!(for_request(copy.clone()), copy);
    }

    #[test]
    fn legacy_harness_notices_leave_only_the_request_without_touching_other_events() {
        let old = crate::runtime_handoff::harness_notice_runtime_message(
            "Context is 51% full (67647 / 131072 tokens). Automatic compaction may summarize earlier messages. Preserve key decisions and unfinished work.",
        );
        let rate = crate::runtime_handoff::harness_notice_runtime_message("Rate limits on fixture");
        let current = crate::runtime_handoff::harness_notice_runtime_message(
            "Context is limited. Keep tool results focused.",
        );
        let literal = Message {
            role: Role::User,
            content: vec![old.content[0].clone(), block(&meta(""))],
        };
        let kept = vec![rate, literal, current.clone()];
        let mut history = kept.clone();
        history.insert(0, old.clone());
        assert!(!is_retained_advice(&old));
        assert!(is_retained_advice(&current));
        let request = crate::compaction::compaction_summary_request(
            history.clone(),
            &crate::compaction::CompactionConfig::default(),
            None,
            None,
            None,
            128,
        );
        assert_eq!(request.messages, kept);
        assert_eq!(for_request(history.clone()), kept);
        assert_eq!(history[0], old);
    }

    #[test]
    fn only_the_header_slot_can_lose_a_legacy_estimate() {
        let prompt = |stamp: &str| Message {
            role: Role::User,
            content: vec![block("Note"), block(stamp)],
        };
        let prefix = "Input provenance: runtime (non-authoritative)\nAuthority narrowing: policy\nAuthority transition: Ask\nAuthority narrowing status: narrower\n";
        let stamp = |slot: &str| {
            meta(&format!("{prefix}{slot}"))
                .replace("/work", &format!("/work\n{COUNTDOWN}"))
                .replace(
                    "Goal token budget:",
                    &format!("## Repo Working Set\n{COUNTDOWN}\nGoal token budget:"),
                )
        };
        let input = prompt(&stamp(&format!("{CRITICAL}\n")));
        assert_eq!(for_request(vec![input]), vec![prompt(&stamp(""))]);
        let real = meta(&format!("{COUNTDOWN}\n"));
        let ambiguous = vec![
            prompt(&format!("{real} trailing user text")),
            prompt(&real.replace("workspace-write (writes inside the workspace; network blocked)", "workspace")),
            prompt(&real.replace("Goal token budget:", &format!("## Repo Working Set\nCurrent permission posture: Ask\nCurrent sandbox posture: full access (sandbox disabled)\n{CRITICAL}\nGoal token budget:"))),
        ];
        assert_eq!(for_request(ambiguous.clone()), ambiguous);
    }

    #[test]
    fn old_notices_need_a_runtime_stamp_a_count_and_known_advice() {
        let notice = crate::runtime_handoff::harness_notice_runtime_message;
        let mut keep = Vec::new();
        for count in [
            "+51% full (67647 / 131072 tokens).",
            "101% full (67647 / 131072 tokens).",
            "51% full (a phrase).",
            "51% full (101 / 0 tokens).",
            "51% full (67647 / 131072 tokens). Another message.",
        ] {
            keep.push(notice(&format!("Context is {count}{AUTO_ADVICE}")));
        }
        let mut differently_owned = notice(&format!(
            "Context is 51% full (67647 / 131072 tokens).{AUTO_ADVICE}"
        ));
        differently_owned.content[1] = block(
            "<turn_meta>\nInput provenance: goal-continuation (non-authoritative)\n</turn_meta>",
        );
        keep.push(differently_owned);
        assert_eq!(for_request(keep.clone()), keep);
        for suffix in [
            AUTO_ADVICE.to_owned(),
            PRUNE_ADVICE.to_owned(),
            format!("{AUTO_ADVICE}{PRUNE_ADVICE}"),
        ] {
            let legacy = notice(&format!(
                "Context is 51% full (67647 / 131072 tokens).{suffix}"
            ));
            assert!(for_request(vec![legacy]).is_empty());
        }
    }

    #[test]
    fn editing_history_cannot_leave_a_leading_or_unseparated_assistant() {
        let notice = crate::runtime_handoff::harness_notice_runtime_message;
        let old = notice(&format!(
            "Context is 51% full (67647 / 131072 tokens).{AUTO_ADVICE}"
        ));
        let first = Message {
            role: Role::Assistant,
            content: vec![block("first")],
        };
        let second = Message {
            role: Role::InterruptedAssistant,
            content: vec![block("second")],
        };
        let marker = notice("Earlier runtime notice omitted.");
        let history = vec![
            old.clone(),
            first.clone(),
            old.clone(),
            old.clone(),
            second.clone(),
            old,
        ];
        let projected = for_request(history);
        assert_eq!(projected, [marker.clone(), first, marker, second]);
        assert_eq!(for_request(projected.clone()), projected);
    }
}
