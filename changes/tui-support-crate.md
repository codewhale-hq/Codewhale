---
section: Changed
---
Twenty-six terminal-independent support modules (agent roster, approval previews and save-preview formatting, backtrack, color scaling, coordination detail, display refresh probing, file frecency, file tree, format helpers, frame rate limiter, gate receipts, git mention, history transcript constants, hot tail, hover hit-testing and hover layer, image preview, LaTeX math rendering, mention completion, motion policy and frame requester, pet simulation, route-save choice, settings-picker option and controller, setup persistence facts, thinking checkpoints and the transcript cache) moved out of `codewhale-tui` into the new `codewhale-tui-support` crate; the TUI keeps re-exporting them at their existing paths.
