---
section: Changed
issues: #7903
prs: #8047
credit: @10n6z
---
Commands and edits no longer wait for Git to pack the snapshot store during
routine cleanup. Packing runs at the end of a turn, or sooner if the store
exceeds its size limit.
