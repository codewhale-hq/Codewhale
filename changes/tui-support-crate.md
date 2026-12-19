---
section: Changed
---
Thirteen terminal-independent support modules (agent roster, backtrack, coordination detail, file frecency, file tree, format helpers, frame rate limiter, gate receipts, git mention, image preview, mention completion, thinking checkpoints and the transcript cache) moved out of `codewhale-tui` into the new `codewhale-tui-support` crate; the TUI keeps re-exporting them at their existing paths.
