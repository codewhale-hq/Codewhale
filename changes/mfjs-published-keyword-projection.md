---
section: Changed
issues: #7721
---
Moonshot/Kimi tool schemas now stay within the published MFJS keyword set: `title`, `$id`, and length/item/numeric bounds are projected into supported descriptions instead of shipping off-contract keywords, and schemas that cannot be projected still omit the affected tool with the existing projection warning.
