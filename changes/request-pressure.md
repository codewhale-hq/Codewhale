---
section: Changed
issues: #7904
---
Codewhale reuses the conversation token estimate when preparing the same
request. When compaction replaces the conversation, Codewhale counts the
new history before checking the request budget.
