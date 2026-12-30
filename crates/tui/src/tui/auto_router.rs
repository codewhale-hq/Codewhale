//! Auto-routing helpers: deciding when to consult the auto-route flash
//! model, and building the small context window it sees.
//!
//! `dispatch_user_message` calls `model_routing::resolve_auto_route_with_inventory_for_session`
//! directly once per user turn when `app.auto_model` is set. The remaining
//! helpers here build the compact recent-context summary the router sees.

use crate::tui::app::App;
use codewhale_models::{ContentBlock, Message};
use codewhale_runtime::config::{Config, ProviderIdentity};

/// Whether the next turn may treat `auto` as auto-routing.
///
/// Providers with `literal_auto` give the `auto` model name a
/// provider-specific meaning, so every spelling of `auto` must stay a fixed
/// model selection instead of starting a router request. Dispatch prepare
/// and preview inputs both converge here so the TUI turn path agrees with
/// the runtime-API path.
pub(super) fn effective_auto_model_selection(
    app: &App,
    route_config: &Config,
    identity: &ProviderIdentity,
) -> bool {
    !route_config.literal_auto_for(identity) && app.auto_model
}

/// Build a compact recent-context summary for the auto-route prompt.
///
/// Walks `api_messages` from the most recent turn back, collects up to six
/// non-empty rows, and reverses them so the prompt reads oldest-first. Each
/// row is `<role>: <truncated content>` and is capped at 900 characters.
///
/// Both callers build this context before the draft being classified is
/// appended to `api_messages`, so every message here is prior context; the
/// old `.skip(1)` dropped the newest of them, not the draft (U08-m3).
pub(super) fn recent_auto_router_context(messages: &[impl AsRef<Message>]) -> String {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    let mut rows = Vec::new();
    for message in messages.iter().rev() {
        if rows.len() >= 6 {
            break;
        }
        let text = content_blocks_text(&message.content);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        rows.push(format!(
            "{}: {}",
            message.role,
            truncate_for_auto_router(text, 900)
        ));
    }
    rows.reverse();
    if rows.is_empty() {
        "No prior context.".to_string()
    } else {
        rows.join("\n")
    }
}

fn content_blocks_text(blocks: &[ContentBlock]) -> String {
    let mut out = String::new();
    for block in blocks {
        match block {
            ContentBlock::Text { text, .. } => {
                append_router_text(&mut out, text);
            }
            ContentBlock::Thinking { .. } => {}
            ContentBlock::ToolUse { name, .. } => {
                append_router_text(&mut out, &format!("[tool call: {name}]"));
            }
            ContentBlock::ToolResult { content, .. } => {
                append_router_text(&mut out, &format!("[tool result] {content}"));
            }
            _ => {}
        }
    }
    out
}

fn append_router_text(out: &mut String, text: &str) {
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(text);
}

fn truncate_for_auto_router(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else {
        truncated
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_models::ContentBlock;
    use codewhale_models::Role;

    fn make_msg(role: &str, text: &str) -> Message {
        Message {
            role: Role::from(role),
            content: vec![ContentBlock::Text {
                text: text.to_string(),
                cache_control: None,
            }],
        }
    }

    #[test]
    fn truncate_for_auto_router_honors_char_budget() {
        let s = "abcdefghij";
        assert_eq!(truncate_for_auto_router(s, 4), "abcd...");
        assert_eq!(truncate_for_auto_router(s, 10), "abcdefghij");
        assert_eq!(truncate_for_auto_router(s, 100), "abcdefghij");
    }

    #[test]
    fn recent_auto_router_context_keeps_newest_prior_message_and_caps_rows() {
        // Eight prior messages (the draft is not in `api_messages` yet): the
        // newest one is context, and only the six most recent are kept.
        let msgs: Vec<Message> = (0..8)
            .map(|i| {
                make_msg(
                    if i % 2 == 0 { "user" } else { "assistant" },
                    &format!("turn {i}"),
                )
            })
            .collect();
        let context = recent_auto_router_context(&msgs);
        assert!(
            context.contains("turn 7"),
            "the newest prior message is context"
        );
        let row_count = context.lines().count();
        assert_eq!(row_count, 6);
        // Output is oldest-first.
        let first = context.lines().next().unwrap();
        assert!(first.contains("turn 2"), "got: {context}");
    }

    #[test]
    fn recent_auto_router_context_handles_empty_history() {
        assert_eq!(recent_auto_router_context(&[]), "No prior context.");
    }

    #[test]
    fn recent_auto_router_context_excludes_hidden_thinking() {
        let msgs = vec![Message {
            role: Role::Assistant,
            content: vec![
                ContentBlock::Thinking {
                    signature: None,
                    state: None,
                    redacted_data: None,
                    thinking: "The user seems to be asking me to classify myself.".to_string(),
                },
                ContentBlock::Text {
                    text: "Visible assistant answer.".to_string(),
                    cache_control: None,
                },
            ],
        }];

        let context = recent_auto_router_context(&msgs);

        assert!(context.contains("Visible assistant answer."));
        assert!(!context.contains("The user seems"));
    }
}
