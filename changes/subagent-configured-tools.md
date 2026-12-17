---
section: Fixed
issues: #7795
---
Fleet workers leave out tools you turned off with `type = "disabled"` under
`[tools.overrides]`, including in a managed configuration, and sub-agents
follow `[search] native = false`.
