---
section: Fixed
---

When a connection drops, Codewhale stops a recovery response that repeats a write that may already have run or reuses its call ID for another write. A command can change files before failing or timing out. Changing the description of a shell command no longer causes it to run again during recovery.
