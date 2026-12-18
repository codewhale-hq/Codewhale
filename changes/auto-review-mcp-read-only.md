---
section: Changed
---
Auto-Review now approves an MCP tool without consulting the reviewer when the tool declares `readOnlyHint: true` and does not declare `destructiveHint: true`. Tools without annotations still go through review, explicit `deny` and `ask` rules still win, and Ask and Accept Edits keep prompting for these tools unless they come from a reviewed plugin.
