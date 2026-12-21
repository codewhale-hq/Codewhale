---
section: Fixed
prs: #7868
credit: @kwy404
---
Quoted values in skill and agent files are read as YAML. A description such as `"Run \"deploy\" first"` no longer keeps its backslashes, and a comment after a quoted value is ignored. Use single quotes to keep backslashes, as in `'C:\temp\new'`.
