---
section: Fixed
issues: #7895
credit: @catompiler
---
`codewhale resume` no longer times out while it reads a very large session for the first time. It indexes the saved history before the time limit starts, tells you when that takes more than a moment, and keeps the index so later launches skip the work.
