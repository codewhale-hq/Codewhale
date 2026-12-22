---
section: Security
credit: @Zechariah-0703
---
**Approve worktree setup commands before they run.** The commands in `.codewhale/worktrees.toml` now run only in a trusted repository, after you approve the file. Open `/worktree`, press `s` to read it, then `a` to approve. A changed file needs approval again. Approved commands run in the sandbox unless the session has Full Access. In the sandbox they write only to the new worktree, its Git data and temporary folders, and use the network only when your session's commands can.
