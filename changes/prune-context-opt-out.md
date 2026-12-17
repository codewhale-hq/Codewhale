---
section: Fixed
issues: #7810
credit: @7jrxt42BxFZo4iAnN4CX
---
`[tools.overrides] "prune_context" = { type = "disabled" }` now removes the tool and its context notice. Codewhale no longer adds `prune_context` to the live tool list at half the context window, which reset the cached prefix even when nothing was pruned. The tool now reports how many later tokens a change would resend without cache reuse.
