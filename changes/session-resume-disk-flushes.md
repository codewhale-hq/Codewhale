---
section: Fixed
issues: #8032
credit: @7jrxt42BxFZo4iAnN4CX
---
Opening a saved session for the first time, forking and undoing no longer wait for a separate disk flush per conversation item on macOS. Opening a session by ID skips unrelated modern session documents while still checking older filename formats. Opening and closing an existing conversation no longer waits for older ones to be archived. New conversations and fresh launches still enforce the retention limit.

Background repair checks one document at a time for references to old attachments. It no longer keeps the full text of every conversation in memory.
