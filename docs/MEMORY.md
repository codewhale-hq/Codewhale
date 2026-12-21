# User Memory

> 阅读简体中文版：[zh_hans/MEMORY.md](zh_hans/MEMORY.md)。

User memory gives the model a small, persistent, local store of
preferences and conventions that should survive across sessions —
"I prefer pytest over unittest", "this codebase uses 4-space
indentation" — without repeating them in every conversation.

The **native memory store** is the only memory system.
It is a local SQLite database, fully offline, scoped by
a hash of the repo's git origin. The legacy single-file
(`~/.deepseek/memory.md`) push/inject path and the planned Moraine MCP
backend were both removed: no Moraine server ever shipped in-repo,
and the native store already provides the same architecture (durable
local database plus rebuildable search indexes).

Memory is **opt-in**. When disabled (the default), nothing is loaded,
nothing is intercepted, and the `remember` tool isn't surfaced to the
model.

## Enabling memory

Either set the env var:

```bash
export DEEPSEEK_MEMORY=on
```

Accepted truthy values are `1`, `on`, `true`, `yes`, `y`, and
`enabled`.

…or add to `~/.codewhale/config.toml`:

```toml
[memory]
enabled = true
```

Restart the TUI after toggling. Disabling is the same in reverse.

## Layout

The store lives under a `memory/` directory next to where the legacy
`memory_path` anchor points — by default `memory_path = "~/.codewhale/memory.md"`
re-roots to `~/.codewhale/memory/`:

```text
~/.codewhale/memory/
└── store.sqlite3           # authoritative structured database
```

The database is authoritative (`NativeMemoryStore::index_path` in
`crates/runtime/src/native_memory.rs`). Do not edit it as text or delete it
as a cache; `/memory reindex` rebuilds only its derived search indexes.
`global/MEMORY.md` and `workspace/<id>/MEMORY.md` appear as the source label
of an entry's scope; Codewhale does not write those files. A configured
`memory_path` is an **anchor only**: the filename is discarded and the store
lives in a `memory/` directory beside it. The shipped example keeps
`~/.codewhale/memory.md` so the store lands at
`~/.codewhale/memory/store.sqlite3`.

## What gets injected

When memory is enabled, the system prompt carries a bounded,
provenance-bearing block of memory entries (up to 32 entries /
12,000 chars, global plus current-workspace scope). The block is
wrapped to mark it as **untrusted user data**, not a second
instruction layer. For depth beyond the injected head, the model can
call the `memory_search` tool against the FTS5 index (`query` to search,
`id` to read one entry).

The initial memory snapshot belongs to the session's frozen prompt prefix.
Changes discovered during the session are appended as history, as described
in [CACHE.md](CACHE.md); neither a native note update nor an external recall
may rewrite the system prompt or tool catalog on every turn.

Sub-agents inherit the same packet: a child's system prompt carries the
parent session's block plus the `## Memory Hygiene` guidance, so pinned rules
reach the agent that actually edits files. The child re-composes the packet
from the inherited `memory_path` (no separate flag, no empty envelope) and
records no context receipt of its own. See
[SUBAGENTS.md](SUBAGENTS.md#memory-and-the-remember-tool-489).

## Three ways to add to memory

### 1. The `# ` composer prefix (#492)

Type a single line that starts with `#` (but not `##` or `#!`) in
the composer:

```
# remember to use 4-space indentation in this repo
```

The TUI intercepts the input and saves the note as a **global**
candidate via the same `NativeMemoryStore::remember` path the model's
tool uses; it stays a candidate until you review it in Context Lens.
**No turn fires** — your input is consumed, the status line confirms
the capture (it names the global scope's `global/MEMORY.md` source
label, not a file on disk), and you can keep typing your real question.

Multi-`#` prefixes deliberately fall through to normal turn
submission so you can paste Markdown headings without surprise.

### 2. The `/memory` slash command

Inspect and maintain the native store. `/memory native …` is a
compatibility alias for the same subcommands
(`crates/tui/src/commands/groups/memory/memory.rs`).

| Subcommand                                   | Effect                                               |
|----------------------------------------------|------------------------------------------------------|
| `/memory`, `/memory show`, `/memory status` | Store root and the authoritative database path       |
| `/memory path`                               | Store root                                           |
| `/memory search <query>`                     | Search reviewed, current entries in this scope       |
| `/memory get <numeric-id>`                   | Read one entry                                       |
| `/memory remember [global\|workspace] <note>` | Save a note to that scope (`global` by default)     |
| `/memory import`                             | Import the legacy single file as candidates; the file is kept |
| `/memory export`                             | Dump entries as non-authoritative Markdown           |
| `/memory reindex`                            | Rebuild the derived search indexes                   |
| `/memory clear <global\|workspace\|all> --confirm` | Delete that scope's entries (`delete` is an alias) |
| `/memory edit`                               | Points to Context Lens; the database is not edited as Markdown |
| `/memory help`                               | Show command-specific help                           |

Anything else prints the help. There is no `/memory add`; use `/memory remember`.

### 3. The `remember` tool (auto-capture, #489)

When memory is enabled the model gets a `remember` tool:

```json
{
  "name": "remember",
  "input_schema": {
    "type": "object",
    "additionalProperties": false,
    "properties": {
      "action":   { "type": "string", "enum": ["append", "revise", "list"], "default": "append" },
      "note":     { "type": "string", "minLength": 1, "maxLength": 8192 },
      "scope":    { "type": "string", "enum": ["global", "workspace"] },
      "replaces": { "type": "string" },
      "evidence": { "type": "string" },
      "limit":    { "type": "integer", "minimum": 1, "maximum": 20, "default": 8 }
    }
  }
}
```

The model uses this when it notices a durable preference, convention,
or fact worth keeping across sessions. `append` (the default) proposes
a new note; `revise` proposes a correction and needs the exact current
note in `replaces` plus `evidence`; `list` returns up to `limit`
current notes. Every capture is a candidate for review in Context Lens,
not active context, and the tool never replaces or deletes existing
memory. The tool is auto-approved: it can only propose candidates, and
approval, correction and forgetting stay with Context Lens. For
`append` and `revise`, scope defaults to `workspace`.

## What stays out of memory

Memory is for **durable** signal. Things that should NOT live there:

- **Secrets** — no API keys, tokens, passwords. The database is not
  encrypted at rest and entries are injected into the system prompt.
- **Transient task state** — "I'm currently working on the parser"
  changes every session; it doesn't belong in cross-session memory.
- **Conversation snippets** — quote-style notes belong in `/note`
  (`.codewhale/notes.md`), not memory.
- **Long instructions** — anything over a few sentences should live
  in `AGENTS.md` (project-level) or in a skill.

## Privacy and scope

The native store lives on your machine and does not synchronize itself to
a cloud memory service. Recalled entries are sent to the selected model
provider as prompt context when memory is enabled. Keep secrets out of it.
Workspace-scoped memory is keyed by a hash of the repo's git
origin, so notes from one repo never leak into another repo's prompt.

## External memory services

Persistent memory already works through the native store. First-class backend
selection currently accepts only `native` and `off`; there is no supported
`external`, `mem0`, or `memcode` backend setting.

A third-party memory service can expose tools through the existing
[MCP](MCP.md) or [plugin](PLUGINS.md) integration. Those are the service's own
tools: they do not replace `remember`, `memory_search`, `/memory native`, or
the `#` quick-add path. Review the plugin's permissions and the service's data
destination before enabling it. An unavailable external service must report
its failure rather than silently send notes to another backend.

A future first-class backend must cover capture, search, correction, deletion,
scope and error reporting across every memory entry point. It must also keep
volatile recall in append-only history under the cache contract above. That
complete migration is tracked in [#6050](https://github.com/codewhale-hq/Codewhale/issues/6050);
Codewhale does not claim that migration or a commercial memory integration.

## Configuration reference

```toml
# ~/.codewhale/config.toml
[memory]
enabled = true                    # default false; or set DEEPSEEK_MEMORY=on
# Optional explicit backend selection:
# backend = "native"              # "native" or "off" (default: off)
```

| Setting               | Default                       | Override                              |
|-----------------------|-------------------------------|---------------------------------------|
| Memory enabled        | `false`                       | `[memory] enabled = true` or `DEEPSEEK_MEMORY=on` |
| Backend               | `off`                         | `[memory] backend = "native"`         |
| Store root            | `~/.codewhale/memory/`        | derived from `memory_path`            |

## Reusing a checkpoint name

When a session checkpoint expires, `resume` can no longer recover it.
To save a new checkpoint with the same name, omit the expected revision.
The new revision continues the previous sequence. A save that supplies the
expired receipt returns `RevisionConflict`.

If another writer saved first, read the current checkpoint before deciding
whether to replace it. An active checkpoint still requires its current revision.

## Related

- `docs/SUBAGENTS.md` — sub-agents inherit memory and can use the
  `remember` tool too.
- `docs/CONFIGURATION.md` — full config reference.
- Issue [#489](https://github.com/codewhale-hq/Codewhale/issues/489)
  — phase-1 EPIC tracking the work.
