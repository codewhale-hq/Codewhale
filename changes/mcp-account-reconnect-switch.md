---
section: Added
---
Reconnect an MCP server to a different account with `/mcp reconnect <name>` or `/mcp switch-account <name>`. Codewhale clears that server's stored grant, asks the provider to revoke it when supported, starts a fresh sign-in that prompts for an account choice, and reconnects so the new account's tools replace the old ones. Cancelling leaves the server clearly signed out or the old connection intact, and the connected account or workspace is shown when the provider reports it. Desktop and the Runtime API expose the same action.
