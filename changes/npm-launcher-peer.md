---
section: Fixed
---
The npm commands `codewhale` and `codew` can each start offline when their
own verified binary is intact and the other is missing. If the requested
binary cannot start, `--version` and `-V` now exit with an error.
