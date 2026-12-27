---
section: Changed
issues: #7912, #7913
---
`task_shell_wait` and `retrieve_tool_result` now ship from the first request on Standard and Full routes (Compact routes still defer them), so a command passing the foreground timeout or a first shortened result no longer adds a tool and shifts the cached tool prefix. Claude models through OpenRouter's `openrouter.ai` host and native Anthropic now receive prompt-cache markers within one shared four-marker limit; other providers, custom hosts and custom Messages servers keep byte-identical payloads. Forked sub-agents start a new cache prefix, and Fleet workers no longer put their name in the system prompt.
