---
section: Security
credit: @7jrxt42BxFZo4iAnN4CX
---
`/workflow confirm` now starts only what was reviewed. A reply to a later, unrelated message no longer counts as the review, and a saved workflow file that changed after `/workflow run` is refused until you review it again. `/workflow run` also reports a missing or invalid file right away. To change a proposal, run `/workflow <new objective>`: changes discussed in later messages are not part of what `/workflow confirm` starts.
