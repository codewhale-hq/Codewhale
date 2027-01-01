---
section: Fixed
---
Closing Codewhale while workers are running now leaves them ready to continue instead of marking them cancelled. A continued worker keeps the write scope it was started with, receives messages it had not read before it stopped, and is told which tool calls have no recorded result. One Codewhale process can no longer stop, interrupt or message a worker that is running in another. If a worker did not stop cleanly, stopping it again releases the files it held once its task has ended.
