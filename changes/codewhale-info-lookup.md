---
section: Added
---
Ask Codewhale what it can do without it reading your config. The read-only
`codewhale_info` tool reports providers and whether each has a credential,
models with price, limits and routability, the routes `agent` accepts, and
stable documentation links with `https://codewhale.net/llms.txt` as the index.
It never returns a credential value. `codewhale serve --mcp` serves it by
default and the bundled `help` skill is now listed to the model.
`codewhale models --search <text>` searches every provider from the command
line, `codewhale auth list` and `codewhale_info` share one credential check,
and `agent` accepts any exact `provider/model` this install can route with a
credential present unless a Fleet is selected; selecting another credentialed
provider can start paid work on it.
