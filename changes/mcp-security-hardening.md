---
section: Security
---
Credential files for Grok CLI, DeepSeek Harness and user-consented external provider logins stay unreachable from agent tools. MCP OAuth endpoints must be HTTPS or loopback HTTP, browser sign-in URLs are validated clean, unsafe MCP server and tool names are rejected, and reserved MCP metadata is stripped from tool responses.
