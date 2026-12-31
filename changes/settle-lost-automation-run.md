---
section: Fixed
issues: #7916
---
If an automation is blocked by a run whose runtime store was moved or deleted, you can now use `/automation settle <id> <run-id>` to review and release it. A run whose runtime is still working is always refused.
