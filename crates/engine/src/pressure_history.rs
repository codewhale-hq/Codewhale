use std::sync::LazyLock;

use codewhale_models::{ContentBlock, Message, Role};
use regex::Regex;

fn obsolete_notice(message: &Message) -> bool {
    if message.content.len() != 2 {
        return false;
    }
    crate::runtime_handoff::harness_notice_text(message)
        .and_then(|text| text.strip_prefix(crate::runtime_handoff::HIGH_CONTEXT_NOTICE_PREFIX))
        .and_then(|text| text.split_once("% full ("))
        .is_some_and(|(percent, tail)| {
            percent.parse::<u8>().is_ok() && tail.ends_with("\n</codewhale:runtime_event>")
        })
}

pub(crate) fn is_retained_advice(message: &Message) -> bool {
    crate::runtime_handoff::is_high_context_notice(message) && !obsolete_notice(message)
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

pub(crate) fn for_request(mut messages: Vec<Message>) -> Vec<Message> {
    messages.retain_mut(|message| {
        if message.role != Role::User {
            return true;
        }
        if obsolete_notice(message) {
            return false;
        }
        let Some((index, meta)) = codewhale_models::turn_classify::turn_metadata_text(message)
        else {
            return true;
        };
        if index == 0
            || !meta.starts_with("<turn_meta>\nCurrent local date: ")
            || !meta.contains("\nCurrent workspace: ")
            || !meta.contains("\nCurrent permission posture: ")
            || !meta.contains("\nCurrent sandbox posture: ")
        {
            return true;
        }
        if let ContentBlock::Text { text, .. } = &mut message.content[index] {
            let mut start = 0;
            for line in text.split_inclusive('\n') {
                let end = start + line.len();
                if obsolete_line(line.trim_end_matches('\n')) {
                    text.replace_range(start..end, "");
                    break;
                }
                start = end;
            }
        }
        true
    });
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
            "<turn_meta>\nCurrent local date: 2026-12-31\nCurrent workspace: /work\nCurrent permission posture: Ask\nCurrent sandbox posture: workspace\n{line}Goal token budget: 12000\n</turn_meta>"
        )
    }

    #[test]
    fn only_the_runtime_estimate_is_removed_from_a_request_copy() {
        for line in [
            COUNTDOWN,
            CRITICAL,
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
            "Context is 51% full (67647 / 131072 tokens). Automatic compaction may summarize earlier messages.",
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
}
