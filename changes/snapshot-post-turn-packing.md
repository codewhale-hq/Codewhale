---
section: Changed
issues: #7903
---
Commands and edits no longer wait for Git to pack the snapshot store during
routine cleanup. Packing runs at the end of a turn when the store is free,
or sooner if the store exceeds its size limit.
