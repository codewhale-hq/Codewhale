---
section: Added
---
`codewhale sessions import <archive>` restores a session exported with `codewhale sessions export`, including its saved files, goal, history branches and parent link. It checks the whole archive before writing and never overwrites a saved session. Use `--copy` to import it as a new session and `--json` for scripts. Exports now include checksums, the session goal and MCP media, and the export summary counts data files separately from the manifest.
