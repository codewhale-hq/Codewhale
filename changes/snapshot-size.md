---
section: Fixed
prs: #7975
credit: @Cowboy9110
---
Snapshot storage checks reuse sizes for unchanged object directories and periodically measure the entire store. Windows checks the current directory timestamp before reusing a size.
