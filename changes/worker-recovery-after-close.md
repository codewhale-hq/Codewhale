---
section: Fixed
---
When the parent session closes, running workers with a saved checkpoint can continue later. They keep their original write scope, receive unread parent messages in order and see which tool calls had no recorded result. Each Codewhale process leaves workers running in other processes alone. If a worker cannot confirm it has stopped, it keeps its write claim until its owner exits.
