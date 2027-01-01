---
section: Fixed
issues: #7916
---
If an automation is blocked by a run whose runtime store was moved or deleted, you can now use `/automation settle <id> <run-id>` to review and release it. If the original runtime is still active or a queued task can resume on restart, the schedule stays blocked to prevent duplicate runs.
