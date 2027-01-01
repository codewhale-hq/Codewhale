---
section: Fixed
issues: #8071
---
Persistent terminal sessions now reject waits outside 1 to 600 seconds before
starting a command. When a wait expires, the result explains that the command
is still running and how to wait again or cancel it.
