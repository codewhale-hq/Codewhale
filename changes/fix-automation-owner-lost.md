---
section: Fixed
issues: #7916
prs: #8043
credit: @twohappy
---
Automations now identify unfinished runs from another runtime that are blocking the schedule. If the owner is gone, you can explicitly settle a run as failed to resume scheduling. Live runs stay untouched.
