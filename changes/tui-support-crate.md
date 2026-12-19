---
section: Changed
---
Nineteen terminal-independent support modules (agent roster, backtrack, color scaling, coordination detail, file frecency, file tree, format helpers, frame rate limiter, gate receipts, git mention, hot tail, hover hit-testing, image preview, mention completion, motion policy and frame requester, route-save choice, thinking checkpoints and the transcript cache) moved out of `codewhale-tui` into the new `codewhale-tui-support` crate; the TUI keeps re-exporting them at their existing paths.
