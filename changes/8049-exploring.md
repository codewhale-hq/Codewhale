---
section: Fixed
issues: #8049
---
The work line clears a failed file read, search or directory listing when
the same call succeeds on retry. A different call with the same label
leaves the failure visible.
