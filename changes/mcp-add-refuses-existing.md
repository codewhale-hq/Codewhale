---
section: Fixed
issues: #7917
---
`codewhale mcp add` and TUI `/mcp add` now refuse a server name that already exists in the global MCP config instead of replacing the entry and losing its env, headers, tool filters, timeouts and enabled state. Edit the entry in the config file to change it, or choose a different name.
