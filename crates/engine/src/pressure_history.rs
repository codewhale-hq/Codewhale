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
