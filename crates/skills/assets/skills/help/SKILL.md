---
name: help
description: How to use Codewhale itself, including its providers, models, agent routes, commands, settings and docs.
---

# Help

This skill is a router. Look the answer up on the surface that owns it, and
quote what it says instead of answering from memory of this or another tool.

## Providers, models and agent routes
Call the read-only `codewhale_info` tool. It is deferred: load it by name with
`tools.load` or `tool_search`, or call it from an `execute_tools` program.

| Question | Call |
|---|---|
| Version, session route, Fleet, permissions, model list age | `action: "overview"` |
| Which providers exist, and which can I use? | `action: "providers"` |
| Who serves a model, at what price and limits, and can I route to it? | `action: "models"`, `query: "hy4.1 flash"` |
| Which `model` or `profile` will `agent` accept? | `action: "agent_routes"` |
| Which page documents this? | `action: "docs"`, `query: "<topic>"` |

From a shell, the same facts come from `codewhale auth list`,
`codewhale models --search "<text>" --json` and `codewhale doctor --json`.
The user can run `/fleet models` to see the selected Fleet's models.

With no Fleet selected, `agent` accepts the session model or an exact
`provider/model` this install can route with a credential present; selecting
another credentialed provider can start paid work on it. A saved profile
through `profile` (omit `type`) or `/fleet add <provider> <model>` also routes
a child.

Never read `config.toml`, the credentials folder or any other secret file to
find providers. They can hold plaintext keys, and the surfaces above report
which providers have a credential without showing it.

## Everything else
1. **Slash commands and keys**: `/help`, `/help <command>`, or the `tui_help`
   tool.
2. **Skills**: `/skills`, and `/skills inspect` for the searched folders.
3. **Settings**: `/config`. Keys are in the configuration page.
4. **Environment problems**: `codewhale doctor`, or `codewhale doctor --json`.
5. **Documentation**: `codewhale_info` with `action: "docs"`, or
   <https://codewhale.net/llms.txt> when you can fetch pages. In a Codewhale
   checkout, read the one relevant file under `docs/`.

## Bounds
- Use one surface per question, and stop when it answers.
- When a surface disagrees with what you remember, the surface is right.
- Do not guess a flag, key or command. If nothing above answers, say so.
