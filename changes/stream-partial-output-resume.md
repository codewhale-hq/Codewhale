---
section: Fixed
---

A response that a dropped provider stream cut short is now continued in a fresh request, keeping the text that had already streamed as context. Set `[stream] partial_output_retries` (default 2, maximum 5, `0` disables) to change how many times this happens. The request body is never re-sent, so a prefix the provider already produced is not billed twice.

When `[stream] unknown_outcome_retries` stays at its default `0` and a request is refused because the provider may already have received it, the error now names that setting instead of reporting a bare refusal. The note covers both the refusal before dispatch and one that arrives after the stream started.
