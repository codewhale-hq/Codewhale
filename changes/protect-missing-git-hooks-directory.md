---
section: Security
---
On Linux, a workspace whose Git repository has no hooks folder now gets an empty read-only hooks mount before a sandboxed command runs, so the command cannot plant Git hooks that execute outside the sandbox.
