---
section: Fixed
---
Starting Codewhale when its runtime is already running no longer ends in "Runtime host admission deadline expired" because the two launches looked for it in different places. It now finds the running Codewhale that owns the same conversations and attaches to it. When it cannot attach, the error says why (still starting or unreachable, a different `--config`, a different version, or no answer in time) and what to do next, in your language. It never starts a second runtime on the same store or resends a request whose outcome is unknown.
