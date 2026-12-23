---
section: Fixed
issues: #7919
---
Runtime Chat owner-lock contention on Windows is now recognized and retried like Unix contention, so a same-process reopen no longer fails spuriously.
