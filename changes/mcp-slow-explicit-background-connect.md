---
section: Fixed
issues: #7909
prs: #7942
credit: @Walternater
---
Explicitly selected MCP servers that take longer than the 5-second turn startup wait now finish connecting in the background instead of being cancelled and restarted on every turn, while cancelling cleanly on config reloads, policy tightening, auth changes, or shutdown.
