---
section: Fixed
issues: #7906
prs: #7960
credit: @1RB
---
After a multi-file edit, a slow or silent language server now delays the next step by one diagnostics wait for the whole tool call, not one per file, and a very large edit no longer shuts the language server down.
