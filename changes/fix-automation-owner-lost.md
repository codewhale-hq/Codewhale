---
section: Fixed
issues: #7916
prs: #8043
credit: @twohappy
---
If the original runtime is gone, use `/automation settle <id> <run-id>` to mark an abandoned run as failed and resume scheduling. Live runs stay untouched.
