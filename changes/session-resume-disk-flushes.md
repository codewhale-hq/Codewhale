---
section: Fixed
issues: #8032
credit: @7jrxt42BxFZo4iAnN4CX
---
Opening a saved session for the first time, forking and undoing no longer wait for a separate disk flush per conversation item on macOS. Opening a session by ID skips unrelated modern session documents while still checking older filename formats. Resuming an existing conversation no longer waits for older conversations to be archived. Regular saves and fresh launches still apply the retention limit.
