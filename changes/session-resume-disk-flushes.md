---
section: Fixed
issues: #8032
credit: @7jrxt42BxFZo4iAnN4CX
---
Opening a saved session for the first time, forking and undoing no longer wait for a separate disk flush per conversation item on macOS. Opening a session by ID skips unrelated modern session documents while still checking older filename formats. Resuming in place skips a second read immediately after verifying the saved session. Opening and closing an existing conversation no longer waits for older ones to be archived. New conversations and fresh launches still enforce the retention limit. The session list and picker keep large per-request cost histories out of the index. Full cost records stay in the saved session.
