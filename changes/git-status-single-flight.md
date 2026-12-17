---
section: Fixed
issues: #7809
prs: #7814
credit: @SparkofSpike
---
Codewhale now runs one Git status check at a time for each repository and shares the result. On Windows, a slow repository could previously stack up hundreds of `git.exe` processes and saturate the CPU. A failed status check now reports its error instead of starting four more Git commands.
