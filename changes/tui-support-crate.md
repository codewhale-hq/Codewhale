---
section: Changed
---
Eight terminal-independent support modules (backtrack, file frecency, file tree, frame rate limiter, git mention, image preview, thinking checkpoints and the transcript cache) moved out of `codewhale-tui` into the new `codewhale-tui-support` crate; the TUI keeps re-exporting them at their existing paths.
