---
section: Changed
issues: #3068
---
On first normal startup, Codewhale now moves legacy `~/.deepseek/` state into
`~/.codewhale/` once and prints what moved, preserving existing `~/.codewhale/`
data and retrying incomplete moves on the next launch. Normal reads and writes
no longer fall back to `~/.deepseek/`: project-local config, notes, anchors,
handoff and commands migrate or are ignored on access, `mcp_server.toml` and
`execpolicy.toml` live under `~/.codewhale/`, and managed policy files read
`/etc/codewhale/` (`%ProgramData%\Codewhale` on Windows). Legacy secret and
private-path read guards stay in place, `~/.deepseek/skills` remains compatible
discovery, and read-only `doctor`/`setup --status` commands do not migrate.
