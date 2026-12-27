use super::Usage;

pub(super) fn merge_stream_usage(total: &mut Usage, update: Usage) {
    fn max_optional(current: &mut Option<u32>, update: Option<u32>) {
        if let Some(update) = update {
            *current = Some(current.unwrap_or(0).max(update));
        }
    }

    total.input_tokens = total.input_tokens.max(update.input_tokens);
    total.output_tokens = total.output_tokens.max(update.output_tokens);
    max_optional(
        &mut total.prompt_cache_hit_tokens,
        update.prompt_cache_hit_tokens,
    );
    max_optional(
        &mut total.prompt_cache_miss_tokens,
        update.prompt_cache_miss_tokens,
    );
    max_optional(
        &mut total.prompt_cache_write_tokens,
        update.prompt_cache_write_tokens,
    );
    max_optional(&mut total.reasoning_tokens, update.reasoning_tokens);
    max_optional(
        &mut total.reasoning_replay_tokens,
        update.reasoning_replay_tokens,
    );
    max_optional(&mut total.safety_tokens, update.safety_tokens);
    if let Some(update) = update.server_tool_use {
        let current = total.server_tool_use.get_or_insert_default();
        max_optional(
            &mut current.code_execution_requests,
            update.code_execution_requests,
        );
        max_optional(
            &mut current.tool_search_requests,
            update.tool_search_requests,
        );
        max_optional(&mut current.web_search_requests, update.web_search_requests);
        max_optional(&mut current.web_fetch_requests, update.web_fetch_requests);
        max_optional(&mut current.tool_search, update.tool_search);
        max_optional(&mut current.tool_fetch, update.tool_fetch);
        max_optional(&mut current.tool_image_search, update.tool_image_search);
    }
}
