---
section: Fixed
prs: #7888
credit: @NieZhuZhu
---
Two workspaces whose folder names differ only in bytes that are not valid Unicode no longer share the same undo snapshots and workspace lock. Snapshots already saved for such a folder stay on disk under the old name.
