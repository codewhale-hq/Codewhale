---
section: Fixed
issues: #7914
prs: #7934
credit: @yunshu0909
---
When a command ends the persistent terminal shell, the terminal tools now return right away with the exit code, the output printed before the exit and advice to run `terminal_reset`, instead of waiting for the full timeout and saying the command is still running.
