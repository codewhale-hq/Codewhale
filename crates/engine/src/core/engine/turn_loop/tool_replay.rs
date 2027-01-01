use super::{ContentBlock, Message, Role, ToolUseState};
use crate::tools::ToolRegistry;
use std::collections::HashSet;

pub(super) fn repeats_completed_action(
    messages: &[std::sync::Arc<Message>],
    calls: &[ToolUseState],
    registry: &ToolRegistry,
) -> bool {
    let writes: Vec<_> = calls
        .iter()
        .filter(|call| {
            !registry
                .get(&call.name)
                .is_some_and(|tool| tool.is_read_only_for(&call.input))
        })
        .collect();
    if writes.is_empty() {
        return false;
    }

    let mut completed = HashSet::new();
    for message in messages.iter().rev() {
        if message.role == Role::User {
            let mut results = false;
            for block in &message.content {
                if let ContentBlock::ToolResult {
                    execution_id,
                    is_error,
                    ..
                } = block
                {
                    results = true;
                    if let Some(key) = execution_id
                        && *is_error == Some(false)
                    {
                        completed.insert(key);
                    }
                }
            }
            if !results {
                break;
            }
        } else if message.role == Role::Assistant {
            for block in &message.content {
                if let ContentBlock::ToolUse {
                    execution_id: Some(key),
                    id,
                    name,
                    input,
                    ..
                } = block
                    && completed.contains(key)
                    && writes.iter().any(|call| {
                        (call.name == *name && call.input == *input)
                            || (!id.is_empty()
                                && !id.starts_with("call_missing_")
                                && call.id == *id)
                    })
                {
                    return true;
                }
            }
        }
    }
    false
}
