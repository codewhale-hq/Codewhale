---
section: Added
---
Ask Codewhale what it can do without it reading your config. The read-only
`codewhale_info` tool reports providers and whether each has a credential,
models with price, limits and routability, the routes `agent` accepts, and
documentation links. It never returns a credential value. `codewhale serve
--mcp` serves it by default, the bundled `help` skill is now listed to the
model, and `codewhale models --search <text>` searches every provider from the
command line. `agent` errors now say how to run a child on another provider.
