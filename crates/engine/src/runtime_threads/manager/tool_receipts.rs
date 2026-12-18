use super::*;

pub(in crate::runtime_threads) fn redact_runtime_tool_history(
    messages: &mut [Message],
    secrets: &[String],
) {
    let private_results: HashSet<_> = messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            ContentBlock::ToolUse {
                execution_id,
                id,
                name,
                ..
            } if name.eq_ignore_ascii_case(REQUEST_USER_INPUT_TOOL_NAME) => {
                Some((execution_id.clone(), id.clone()))
            }
            _ => None,
        })
        .collect();
    for message in messages {
        for block in &mut message.content {
            if let ContentBlock::ToolResult {
                execution_id,
                tool_use_id,
                content,
                content_blocks,
                execution,
                ..
            } = block
            {
                let native = execution
                    .as_ref()
                    .is_some_and(|record| record.native_user_input);
                if native || private_results.contains(&(execution_id.clone(), tool_use_id.clone()))
                {
                    *content = REDACTED_USER_INPUT_RECEIPT.to_string();
                    *content_blocks = None;
                }
                if let Some(record) = execution {
                    record.request = None;
                    record.answers = None;
                }
            }
        }
        crate::core::engine::redact_tool_blocks(message, |text| {
            crate::client::redact_model_bound_text(text, secrets)
        });
    }
}

pub fn tool_receipt_detail(name: &str, content: &str, secrets: &[String]) -> String {
    if name.eq_ignore_ascii_case(REQUEST_USER_INPUT_TOOL_NAME) {
        REDACTED_USER_INPUT_RECEIPT.to_string()
    } else {
        crate::client::redact_model_bound_text(content, secrets)
    }
}

pub async fn receipt_secret_values(config: Config) -> Result<Vec<String>> {
    #[cfg(any(test, feature = "test-support"))]
    let ticket = crate::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = crate::test_support::join_env_scope(ticket);
        crate::client::active_model_bound_secret_values(&config)
    })
    .await
    .context("Runtime receipt redaction setup failed")
}
