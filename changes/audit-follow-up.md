---
section: Fixed
issues: #8061, #8062, #8065, #8066
---
Deleting a session keeps the picker on the next row. Damaged stash entries
move to `composer_stash.damaged.jsonl` when you next save or restore a draft,
so readable drafts keep working. File names that are not valid UTF-8 appear
with replacement characters instead of failing the listing. Content searches
count skipped binary files without calling the search incomplete.
