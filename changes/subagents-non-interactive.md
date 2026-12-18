---
section: Changed
---
Sub-agents, workflow workers and Fleet workers no longer get `request_user_input`
or `request_plugin_install` unless their tools list names them. A permission
prompt a sub-agent raises is withdrawn and denied after 60 seconds without an
answer. Messaging a sub-agent or Fleet worker directly keeps its own model,
provider and reasoning level, and a tool list sent with the message can only
narrow its tools.
