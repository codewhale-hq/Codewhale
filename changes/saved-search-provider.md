---
section: Fixed
issues: #7795
---
A web search provider you save, on the search card or with `/config search.provider … --save`, now applies to every running session and its sub-agents from their next search, and to sessions opened later. Before, a search could be allowed by that choice but still go to the previous provider. Sub-agents at any depth also follow the main session's current answer. Enabling search keeps the active provider when a profile, environment setting or session choice takes precedence.
