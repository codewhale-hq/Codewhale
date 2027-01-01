---
section: Fixed
---

When a connection drops, Codewhale stops a recovery response that repeats the most recent write that may already have run or reuses its call ID for another write. Once a new mutating tool batch completes, an earlier action can run again, so a command like `cargo test` can rerun after an edit. Changing the description of a shell command no longer causes it to run again during recovery.
