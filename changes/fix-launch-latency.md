---
section: Changed
issues: #7907
---
The launch card no longer blocks the first frame on the saved-session scan, host display refresh query, or `exec` prompt input: recent sessions load in the background with a loading row and never replace a newer list or move the selection, the display refresh probe reads in the background while callers use the default until it lands, and `exec` overlaps read-only configuration preparation with its piped-input wait while keeping prompt errors and side effects after the prompt is known.
