# Tool surface

> 阅读简体中文版：[zh_hans/TOOL_SURFACE.md](zh_hans/TOOL_SURFACE.md)。

This page describes the **source candidate**. For the published release,
follow the tag in [the release record](public-surface-facts.json) and read
this file at that tag. The v0.9.1
cutover that produced it is recorded in `docs/RUNTIME_SIMPLIFICATION_DESIGN.md`;
read the workspace version from `Cargo.toml`, not from this line. The registry
remains larger than the first-turn catalog so
saved transcripts can replay and uncommon capabilities can be loaded on demand.
The model should learn one canonical name for each common operation.

The `web_search` flag in `[features]` is on by default. It makes `Web` and
`web.run` available when policy permits. You can open search references
with `web.run` in the same session.

Rust prepares search queries and parses results by default. To try the
experimental bundled host for supported providers, keep `web_search = true`
and set `web_search_host = true` in `[features]`. The Engine still handles
credentials, network requests and approvals.

The host requires a supported runtime. It uses Node.js (`^22.19 || >=24`)
by default. To use Bun 1.4.0 or later, set `runtime = "bun"` in
`[extension_host]`. The separate `extension_host` and `web_extract_host`
flags can stay off.

Implementation sources:

- `crates/engine/src/core/engine/tool_catalog.rs` owns the eager/deferred catalog.
- `crates/engine/src/tools/registry.rs` registers canonical tools and hidden aliases.
- `crates/engine/src/tools/{file,file_tool,shell}.rs` own the file and shell
  primitive behavior and schemas; the other native tools remain searchable.
- `docs/RUNTIME_SIMPLIFICATION_DESIGN.md` records the v0.9.1 cutover and receipt.

The `speech` tool can synthesize audio on the standard MiniMax route. Set
`[features].speech_host = true` to run its option and format preparation in
the bundled host. The engine sends the request and writes the audio file.

Two other tools have independent, opt-in host settings under `[features]`.

- With `data_host = true`, `validate_data` accepts up to 1 MiB of input.
  Rust parses the data and reports errors. The host selects the format and
  prepares the summary.
- With `ocr_host = true`, `image_ocr` asks the host to interpret the OCR
  process status. Rust keeps the file checks, image bytes and recognized
  text outside the host.

## Default-active contract

Current `main` starts new turns with fourteen eager native names plus one
discovery tool: synthetic `tool_search` by default, which loads deferred MCP,
plugin and native schemas so they can be called directly, or `execute_tools`
when code mode is enabled (`code_mode = true`, including Plan where every
nested call still passes Plan's read-only gates). Surfaces without an eager
`execute_tools` include read-only evidence children, child scopes that leave
it out, and workers under an authority envelope. The engine decides this once
per turn on the final, narrowed catalog.

1. `read`
2. `write`
3. `edit`
4. `list_dir`
5. `file_search`
6. `grep_files`
7. `bash`
8. `agent`
9. `todo_write`
10. `task_shell_wait`
11. `retrieve_tool_result`
12. `create_goal`
13. `present`
14. `load_skill`
15. `tool_search` (default) or `execute_tools` (code mode)

The fourteen native names are `DEFAULT_ACTIVE_NATIVE_TOOLS` in
`crates/engine/src/core/engine/tool_catalog.rs`. An authority boundary may
remove `agent` at the maximum child depth, and Plan hides shell tools.
`get_goal` and `update_goal`
activate on demand once a goal exists. `task_shell_wait` and
`retrieve_tool_result` start eager on Standard and Full surfaces where the mode
registers them, so a first
backgrounded command or shortened result does not add a tool mid-session and
move the cached tool prefix. Compact surfaces defer both by default.
An explicit tool allowlist takes precedence over `[tools].always_load` and
cached activations on the first request. Retrieval can still activate when
a result offers saved evidence unless explicitly denied. Route size alone must not
change this core vocabulary. `workflow` and `context_archive_search` remain
reachable when policy permits (a program calls them, `tools.load` adds
`workflow`'s schema, or `tool_search` finds them where it is offered); they are
no longer eager names.

The table lists top-level inputs from the default Work catalog, its alternative
discovery tool and the deferred goal tools. A `?` means the field is optional at
the top level. An action can still require it. Values after `=` are explicit
JSON Schema defaults. Runtime behavior can supply other defaults.

| Tool | Input | Purpose |
|---|---|---|
| `read` | `path`, `column?`, `expected_hash?`, `limit?`, `max_bytes?`, `offset?`, `pages?` | Read a bounded file window with explicit continuation or truncation notices. |
| `write` | `content`, `path`, `dry_run?`, `expected_hash?`, `line_ending?` | Create or replace a file. |
| `edit` | `edits`, `path`, `dry_run?`, `expected_hash?` | Apply one or more unambiguous text replacements against one original snapshot. |
| `list_dir` | `cursor?`, `path?` | List a workspace directory. Above 500 entries, pass `next_cursor` as `cursor` with the same path. `name_not_utf8` marks a name shown with replacement characters. |
| `file_search` | `query`, `cursor?`, `exclude?`, `extensions?`, `limit?`, `path?`, `replace_default_excludes?` | Find files by name, path fragment or glob and return bounded, ranked matches. Pass `next_cursor` as `cursor` with the same query and options to continue. Exclusions extend the defaults unless `replace_default_excludes` is true. |
| `bash` | `command`, `background?`, `cwd?`, `description?`, `justification?`, `read_only?`, `sandbox_permissions?`, `skill_script?`, `timeout?`, `timeout_s?` | Run a command in the foreground or start a background task. The description is display-only. |
| `agent` | `action`, `agent_id?`, `agent_ids?`, `all_parked?`, `allowed_tools?`, `body?`, `channel?`, `coordination_contracts?`, `count?`, `cwd?`, `deliverables?`, `detached?`, `detail?`, `exact_files?`, `expected_artifact?`, `fork?`, `fork_context?`, `goal?`, `include_status?`, `limit?`, `mentions?`, `mentions_only?`, `message?`, `model?`, `model_strength?`, `name?`, `offset?`, `profile?`, `prompt?`, `reason?`, `resume_from?`, `shards?`, `since?`, `thinking?`, `threads?`, `timeout_secs?`, `title?`, `type?`, `until?`, `verbose?`, `worker_tasks?`, `worktree?`, `write_authority?`, `write_roots?` | Start or inspect focused child work. |
| `grep_files` | `pattern`, `case_insensitive?`, `context_lines?`, `exclude?`, `include?`, `max_results?`, `mode?`, `path?`, `replace_default_excludes?` | Find matching content in workspace files. |
| `todo_write` | `todos` | Keep optional, agent-owned progress notes for genuinely multi-step work. |
| `create_goal` | `objective`, `token_budget?` | Propose a persistent objective and budget for confirmation. |
| `get_goal` | none | Read the active goal and its progress. |
| `update_goal` | `status`, `advisory?`, `blocker?`, `evidence?`, `progress?`, `verification?` | Mark the goal complete or blocked. |
| `task_shell_wait` | `cancel?`, `command?`, `gate?`, `task_id?`, `task_ids?`, `timeout_ms?`, `until?`, `wait? = false` | Poll or stop a background shell task. Completion still arrives as a runtime event, so use it for early output, true barriers, or gate evidence. |
| `retrieve_tool_result` | `ref`, `context_lines?`, `end_line?`, `expected_sha256?`, `generation?`, `jsonpath?`, `length?`, `line_count?`, `lines?`, `max_bytes?`, `max_matches?`, `mode?`, `offset?`, `query?`, `start_line?` | Inspect retained tool evidence with strict session ownership and bounds. Accepts an artifact id, validated session-relative path, or an ownership-proven legacy call/SHA reference. Unowned legacy-global evidence fails closed. Modes: metadata, summary, head, tail, lines, query, json, bytes. Lines longer than 2 KiB are split into numbered segments. json parses the evidence (JSON text inside it, such as an MCP text block, included) and returns the `jsonpath` selection, cut to max_bytes as valid JSON. bytes returns a bounded base64 slice for exact text or binary recovery. |
| `present` | `files`, `note?` | Declare 1–32 existing workspace files as final deliverables with a read-only SHA-256 handoff receipt; nothing is copied or moved. |
| `load_skill` | `include_external?`, `name?`, `query?` | Load a skill by name for its full description, `SKILL.md` body and companion file list. A `query` searches names, aliases and full descriptions, including global compatible skills. Omit `name` or use `name="list"` for compact project and Codewhale previews. Add `include_external=true` to list global skills too. |
| `execute_tools` | `code` | Run a Python program that discovers, loads and calls tools through one gate (code mode). |
| `tool_search` | `query`, `match? = "bm25"`, `max_results? = 4` | Discover policy-allowed deferred tools and add selected schemas to this conversation's toolbox. Offered only where `execute_tools` is not eager. |

For lowercase `read`, `max_bytes` accepts integers from 64 through 2,097,152.
It can narrow the existing window. Omit it or pass `null` to use the existing
cap of 51,200 bytes or the operator's `[workshop] read_result_max_bytes`.
The cap covers numbered text, line breaks and truncation markers. The header
and continuation footer are outside the cap. It applies to plain text and
extracted PDF text.
Inline images use their existing media limits.

Continue with the footer's 1-based `offset` for the first omitted line. If
the first line of a window cannot fit, `read` displays a marked UTF-8 prefix
of that line and continues at the following line. Increase `max_bytes`
within the operator's cap to see more of the same line. The existing
2,000-character limit still applies to each line.

A footer that offers a continuation also gives the file's `expected_hash`.
Pass it with the next `offset` and `read` refuses the window if any byte of
the file has changed since, even when the size is the same, instead of
returning lines from two versions. Omit it for an ordinary read, for example
to follow a log that is still being written. `write` and `edit` accept the
same value. When the byte cap stops a window that had a `limit`, the footer
gives the remaining `limit`, so following it stays inside the requested range.

If `apply_patch` cannot locate a hunk or finds several matches, use `read`
to inspect the reported lines and regenerate the patch with unique context.
For a shell working directory error, check the path in the message. Correct
an explicitly requested directory directly. If the saved session workspace
is gone, restore it or switch with `/workspace <path>`.

Tools keep their names across modes. Plan omits shell tools such as `bash` from
model requests, tool search and `execute_tools` discovery, and refuses shell calls and file mutations.
Work routes those calls through approval, sandbox, trusted-path,
repository-law, and managed-policy gates. Full Access changes
ordinary approval behavior but does not bypass hard safety or repository law.

`tasks`, `Git`, `Run`, `Web`, `remember`, and other specialized capabilities
are searchable rather than first-turn ceremony.

### Looking up this install (`codewhale_info`)

`codewhale_info` is a deferred, read-only tool for questions about Codewhale
itself. It works in every mode, Plan and read-only children included, and its
calls are recorded like any other tool call. Use it instead of reading
`config.toml` or engine source.

| `action` | Answer |
|---|---|
| `overview` | Version and build, session provider, model, mode and permissions, the selected Fleet, where the model list came from and when, and counts. |
| `providers` | Every provider this build knows, whether it is configured, whether a credential is present and where it was found. |
| `models` | Rows of the merged model list that match `query`, `provider` or both: exact `provider/model` id, name, price, context, output limit, tool support, and whether this session can route to it. `served_by` names every provider with a match. Page with `limit` (default 25, at most 100) and `offset`. |
| `agent_routes` | The session route, selected Fleet routes, usable providers, role pins and saved profiles that `agent` accepts. |
| `docs` | Stable documentation links for a topic, with `https://codewhale.net/` links; the full index is `https://codewhale.net/llms.txt`. |

It never returns a credential value, a base URL or a file's contents.
`codewhale auth list` and `codewhale_info` use the same credential check.
"Routable" means that the provider is configured, a credential is present and
the route resolves. No request is sent to prove that the key works. A custom
provider that is absent from the model list appears with its configured models.

With no Fleet selected, `agent` accepts the session model or any exact
`provider/model` this install can route with a credential present; a bare model
uses the session provider, and selecting another credentialed provider can
start paid work on that provider. A selected Fleet keeps its route choices,
and saved profile and manual role pins remain exact.

Documentation links are curated stable URLs; the tool ships no bundled
documentation excerpts or index. Follow `https://codewhale.net/llms.txt` for
the full published index.

When no downloaded model list has been saved yet, the first lookup runs the
same public list check that Codewhale runs at startup, under the same
[opt-outs](CATALOG_REFRESH.md), and otherwise uses the bundled list.

By default the TUI keeps a turn's steps to one line. Opened, each step is a row
with the Bash description and the command beside it, and opening a row shows the
command and its output. A command that pushes, publishes or could do lasting
damage keeps its own row in the conversation.

On the TUI's calm shell card, which `tool_collapse_mode = "expanded"` keeps in
the conversation, the Bash description is the headline,
shown as written apart from stripped terminal escapes, collapsed whitespace and
a length bound, and the command sits on its own `$` row directly under it in
every state and at every width, including automatic runs. A card without a
description leads with the `$` command instead. The labeled card
(`show_tool_details = true` with `calm_mode = false`) keeps the command in its
header and the description as a muted `note:` row. The description never
replaces the command and is excluded from execution, exact approval keys and
Auto-Review input. The original description remains in the recorded tool input
and exports. Approval prompts, `/jobs`, the activity inspector, ACP and other
Runtime clients keep showing the command; this change adds no description row
to those surfaces.

## Session notes

When the turn metadata names `scratch://`, the model can use `write` and
`read` with a path such as `scratch://investigation.md`. Use `list_dir`
with `scratch://` to find notes. The usual tool permissions still apply.
This virtual directory lives in local session storage, separate from the
working folder, whether the conversation has an attached project or uses
a temporary working folder. Shell commands and patch tools cannot address it.

Each note holds up to 64 KiB of text. Use a flat filename of up to 96 ASCII
characters, beginning with a letter or digit, with letters, digits, hyphens
or underscores before the `.md` or `.txt` extension. Names for credentials,
secrets, auth, agents, skills (`SKILL.md`) and memory are reserved. A session
holds up to 32 notes and 512 KiB of encoded storage. Overwrite a note to
reuse space. Pass the hash from `read` as `expected_hash` for a checked write.

Compaction and history restoration leave notes alone. Archiving keeps them.
Resuming the same local session ID restores access. Deleting the saved
session removes its notes. A new session ID starts with its own directory.
An exported transcript or archive does not carry the note store, though
the transcript can contain tool arguments and results. Keep secrets out.
Credential detection is best effort.

Notes are untrusted data. The engine never loads them as project instructions,
skills or durable memory. Child agents, isolated chat and ACP turns have no
access via this interface. Share selected findings explicitly with a child
when needed. The scratch directory provides no protection from processes
that already have independent access to local session storage.

## Local code execution

`code_execution` (Python) uses the same
permission-aware local launcher as workspace task gates and test runs. Ordinary
approval retains the effective session policy. To retry a denied exact call
with wider permissions, supply `sandbox_permissions` (`workspace-write` or
`danger-full-access`) and a nonempty `justification`; Ask mode requires explicit
one-shot user approval. The approved policy affects only that call.

It reads source from stdin, returns stdout/stderr/return_code, and keeps
the existing timeout and process-tree cleanup. It is not a persistent REPL;
tracebacks refer to stdin rather than a temporary script path. The persistent
Python kernels behind `rlm` start through the same launcher, so they run under
the same effective policy.

Platform/backend limits of the shared launcher still apply: no available local
wrapper means workspace-write remains unenforced, while read-only is refused.
An external sandbox session cannot use these local interpreter tools and must
use its shell execution path. See [sandbox limits](SANDBOX.md).

## Deferred and dynamic tools

`Web` is conditional and deferred. It is discoverable (`tools.search` in a
program, or `tool_search`) only when the active policy and runtime backend
permit it. Read-only
children retain its read-only search/fetch evidence path; read-only authority
does not mean "unable to research."

A search that would go to a third-party search service follows
`[search] third_party` (see [Third-party search
consent](CONFIGURATION.md#web-search-provider)): with `"ask"` an interactive
turn shows the **Third-party web search** card first, and with `"off"` the
search returns a short "web search is off" result without contacting the
service. That result comes before the call's own approval, so a search that
cannot run never asks for one. Fetching a URL is not a search and is not gated
by this setting.

`third_party_search` is a reserved input name. The Engine removes it from every
tool call's input, including MCP, extension and nested `execute_tools` calls,
before the approval or the tool sees it, so a tool cannot declare an argument
with that name.

Native `apply_patch`, `write` and `edit` operations coordinate across sessions
that share the same local state and Git checkout. Shell commands, staging
and external editors do not take this lock. Check Git status and reread the
affected files after a conflict.

The `github` tool reads issue links and PR status. With `github_host` enabled,
the bundled host presents results while Rust checks permissions and keeps
credentials. [Agent auto-merge](GITHUB_APP.md#agent-auto-merge) requires an
explicit repository policy. The first request defaults to a preview.

The durable `github`, `automation`, and `rlm` action families are also deferred
by default. `rlm` owns `open`, `eval`, `configure`, and `close` actions for a
persistent local Python session. A ```` ```repl ```` fence in an ordinary reply is
text and never runs; only a recursive `rlm` turn executes its fenced code, and
only when `code_execution` is on that turn's surface (never in Plan mode) and
after `code_execution`'s approval under the session posture. These kernels start
through the launcher `code_execution` uses, with the sanitized child
environment, so the session's sandbox policy and wrapper apply to them: a
read-only policy without an enforcing wrapper refuses to start one, and a
session running commands in an external sandbox backend starts no local kernel.
The long input reaches the kernel over stdin, never through a file. A kernel is
dropped whenever the sandbox policy it started under changes, and an `rlm`
context opened under one policy is closed by a call under another. Where the
platform has no enforcing wrapper (Linux without bubblewrap, Windows) a
workspace-write policy stays unenforced, as for `exec_shell` and
`code_execution`. Feature-gated native tools may be added to
the active or deferred catalog only when their implementation and host
dependencies are available.

MCP tools are dynamic. Successfully connected servers register names such as
`mcp_<server>_<tool>` from `~/.codewhale/mcp.json`; a failed or disabled server
must not be presented as available. MCP and plugin tools are normally deferred. When the composition VM is eager and the turn admits exactly one compact named batch schema, `execute_tools` also accepts the data-only `{batch:{tool,arguments}}` form. The VM forwards the data through the same nested gate, bounds and receipts; the server tool stays deferred unless explicitly requested. The current server routes and turn permissions narrow the shortcut’s member names; its nested dispatch checks the offered members after hooks. The server supplies a bounded guide to their arguments. Other tools stay searchable; `[tools].always_load` still makes individual schemas eager.

For an unstarted configured server, an MCP-focused search (`tools.search` or
`tools.list` in a program, or `tool_search`) first performs bounded discovery
under the current turn's server/tool ceiling.
It searches real server-provided schemas after connection, rather than
inventing `mcp_*` definitions. A search inside `execute_tools` describes
those schemas without activating them; a direct search uses the existing
activation cache. Each conversation targets 16 names and 32 KiB of added tool
schemas. Tools used in the current or previous turn stay available. The
admission ceiling for pinned tools is twice those targets. Ordinary unrelated
searches leave optional servers unstarted. The CLI's standalone MCP inspection
commands own a separate pool.

### Code mode (`execute_tools`)

Write a Python function body. Use top-level `await` and `return` directly.
Start with discovery when you are unsure of a tool name or its parameters.

```python
matches = await tools.search("prune_context")
return await tools.describe(["prune_context"]) if matches else []
```

Tracebacks count from the first line of the submitted program. A multiline
string keeps its original indentation, including whitespace sent to a file
tool. Check the value before writing it.

For a known sequence, prefer a tool’s own batch operation. Use `execute_tools` when the next call depends on an intermediate result, and return the verified outcome. Search unknown names and schemas before acting. An unexpected state, refusal, uncertain delivery or direct-only decision ends that sequence.

`execute_tools` is engine-injected, alongside the synthetic interpreter tools.
It runs a Python program that accesses tools through the `tools` object:
`await tools.call(name, args)`, `await tools.<namespace>.<op>(args)`, the
discovery calls `tools.list`, `tools.search` and `tools.describe`, and
`tools.load`. A program can combine several calls and return just the
selected results. Plan mode applies its read-only checks to each nested
call. Workers under an authority envelope use `tool_search` for discovery.

- **One gate.** In a session turn every nested call is sent back to the turn
  loop and planned exactly like a direct call: deny/allow lists, preparation
  (MCP `readOnlyHint`/`destructiveHint`), `tool_call_before` hooks, ask-rules,
  Auto-Review, repository law, and the Computer Use consent refusal. MCP calls
  run through the session MCP pool. Approving the program grants nothing, so
  `execute_tools` itself is auto-approved. If the permission posture changes
  while a program runs, its remaining nested calls are refused (an approved
  call survives only an equal or broader posture, as for a direct call) and
  the model retries them under the new posture.
- **Approvals suspend the program.** A nested call that needs approval raises
  the normal approval card (named `execute_tools program call: ...`) and the
  program waits; allow resumes it, deny fails only that nested call as an
  exception the program can catch. Time spent waiting on a decision does not
  count against the program's run deadline, which is the turn's remaining
  wall clock.
- **Receipts.** The result lists every nested call with its decision (`auto`,
  `approved`, `denied`, `refused`) and status (`ok`, `failed`, `refused`,
  `in_flight`). A program that hits its deadline still returns the receipt;
  `in_flight` calls were cancelled and may have partially run. Each nested
  result is `{content, metadata, truncated}`; an oversized result keeps that
  shape, and `truncated` names the original size and the spillover file with
  the full output.
- **Discovery without re-pinning.** Discovery inside a program never activates
  a tool, so the request's tool array and the session-pinned prefix do not
  change. `await tools.list()` accepts optional `namespace` and `limit`
  keyword arguments and returns names, namespaces and summaries. The default
  limit is 200 and the maximum is 500. A cut list also
  carries `total` and `truncated: true`.
  `await tools.search(query)` returns ranked matches with signatures and
  accepts the same optional keyword arguments.
  `tools.describe(names)` adds the full description for each name; a name that
  does not exist comes back as a `missing` entry with `suggestions`. An entry
  marked `direct_only` exists but cannot be called from a program.
- **Explicit loading.** `tools.load(names)` (1 to 8 names) is the one nested
  call that changes the request: it adds deferred schemas, typically of
  `direct_only` tools, to the next step through the conversation toolbox
  cache, under a declared `tool_surface` change. It answers which names
  loaded, which were already available and which are unavailable (unknown,
  denied or outside the allow-list) with a reason. Discovery and refused
  calls never load anything.
- **Namespace calls.** `tools.<namespace>.<op>(args)` is resolved once, on the
  host, to exactly one tool in the current catalog, and then takes the same gate
  as `tools.call`. A spelling that names no tool, or more than one, is an error
  and nothing runs.
- **Stays direct:** `agent`, `workflow`, `rlm`, `request_user_input`,
  `show_data`, `present`, `request_plugin_install`, the interpreters, nested
  `execute_tools`, interactive shells, sandbox escalation, Computer Use
  consent and scripts, and MCP sign-in (`mcp_<server>_authenticate`). The
  refusal names `tools.load` for a deferred one.

By default, `tool_search` loads deferred schemas for direct calls. Use the
exact function name from the loaded schema. Direct calls preserve normal
approvals, structured results and server state. Set `code_mode = true` under
`[features]` to offer `execute_tools` in place of `tool_search` on the first
request. The flag stays fixed for the session.

For an image, prefer a direct call. Inside `execute_tools`, return the whole
result of one call, for example `return await tools.call(name, args)`. Each
image result carries a temporary `image_ref` identifying that call. A program
can keep this field alongside selected text. Codewhale retains the four most
recent image results for that program. Returning several distinct images or
an expired reference produces an omission notice. Returning text alone sends
only that text. A text-only model can still use browser snapshots or
accessibility information. After changing the provider, model or signed-in
account, take a fresh capture.

In the root session, direct calls and Python programs can use
`prune_context` to inspect older messages. Plan mode allows inspection only.
In a mode that allows changes, combine all edits in one `apply` call per
tool batch. Message numbers can change after an edit, so inspect again
before the next batch of edits. The current turn stays protected, including
any follow-up instructions sent while it runs. Applying an edit loses provider
cache reuse from the earliest changed message on, and `[tools.overrides]` can
[turn the tool off](CONFIGURATION.md#turn-off-prune_context).

Sub-agents get `execute_tools` on the same terms, unless their role is limited
to the read-only evidence tools or an explicit tool list leaves it out. A
child's nested call is planned by the child's own gate, so its grant and its
approval path apply as for its direct calls, and it is admitted at execution
against the child's write-scope claim and live peers. A child's program also
stops at the child's tool timeout (time waiting on approvals is not counted)
or its work deadline, and still returns the receipt. A program in which no
nested call ran does not count as progress for the child's permission-denial
guard, but the guard does not yet count a refused nested call as a denial
either; only the child's step and time budgets end a loop of denied calls
retried inside programs. Without an engine turn
(a direct unit call), a program keeps the conservative profile: read-only,
auto-approved native calls only, no MCP.

### Conversation toolbox cache

A successful search activation is remembered by name for the current
conversation. Its soft targets are sixteen deferred names and 32 KiB of added
provider-wire schemas, measured after the route's production transformations
against the eager-tool baseline. An adapter that cannot measure the wire reports
unknown bytes; internal `Tool` serialization is not substituted. To make room it
evicts MCP tools before first-party tools, and within each group evicts tools
that were never called first (oldest activation first), then the least recently
called; a tool called or admitted by a search in the current or previous turn is
never evicted, so a later search cannot evict an earlier search's results. When such
tools already fill the
cache, a search still admits its fresh matches over the soft targets, up to a
hard ceiling of twice the targets. Past the ceiling it admits its best match and
holds the rest; a later activation restores the targets once those tools go
unused. One search's own matches never exceed the soft targets; its overflow is
held even when the cache is empty. Every entry is revalidated against the
current catalog and policy before it is advertised again. A session sync clears
it. The cache cannot resurrect a removed, denied, or newly-eager tool.

When a search's activation pushes a previously activated tool out of the
cache, that search's result lists it under `evicted_tool_references`, so the
model is told the tool is no longer callable rather than finding it missing
from the next request. A held match is listed under
`unavailable_tool_references`. Both carry `tool_search_input`, an exact regex
query for that one name that loads it again; a `tools.load` result names
`tools.load` instead. Only tools that actually left the
active set are listed; a tool that became eager stays callable and is not
reported. Each search also returns the current `active_deferred_tools` snapshot
and wire-byte measurement in `toolbox`; a new admission explicitly supersedes
older eviction or unavailable notices for the same name. Other declared toolbox
changes, including revalidation and direct first-use activation, append one
current deferred-toolbox snapshot before the next model request. That snapshot
supersedes old availability notices without rewriting earlier history.

Each subagent gets its own policy-filtered deferred catalog, one discovery
surface (`execute_tools` when its grant admits it, otherwise `tool_search`
unless its tool scope is empty), and bounded activation cache. Forked messages and instructions
remain in context, but the child cache starts empty and discovers tools locally;
neither forked context nor a cache can become a discovery allowlist. A child can
still search every tool its own authority permits, including Web search/fetch
for read-only research roles.

## Independent session coordination

In a signed-in, top-level Runtime Work conversation, the deferred
`session_coordination` tool can start independent conversations in the same
workspace. Every call needs the user's approval, including in Full Access.
Call it directly. Plan, children, isolated chat and nested programs cannot
use it. It only addresses conversations this source created under the same
account and profile. It cannot open arbitrary old threads or read an entire
transcript. `session_search` remains a separate tool for prior-session recall.

Pick a stable `session` key and a `message_id` per handoff. Each uses 1–40
letters, digits, underscores or hyphens. A new session starts locally on the
source thread's saved model route, without tools or shell access. It receives
a short Agent Mail summary, with paths and likely credentials filtered.
Starting a turn can use provider tokens.

| Action | Result |
|---|---|
| `list` | Up to 32 eligible sessions with thread IDs and archive state. Pins sort first within that list. |
| `start`, `message` | Provide both keys, a `summary` up to 2,048 bytes and an explicit `placement`. Only `start` creates a session. |
| `queue` | Save a summary without waking the session. Use `message` with the same keys and summary to deliver it later. |
| `read`, `wait` | Give both keys for delivery status and up to 4,000 characters of the completed answer. |
| `rename`, `archive`, `restore` | Update an idle session. Use `title` for a rename. |
| `pin` | Set `pinned` to true or false for the coordination list. |

For `placement`, choose `queued` to save only, `detached` for an immediate
receipt or `attached` to wait for the answer. `wait` and attached delivery
listen to Runtime events for up to 30 seconds. After a detached start or
a timeout, use `wait` with the original keys. A busy destination keeps
the message queued until another delivery request. Reuse both keys and
the original summary on retries. The same handoff cannot start a second
turn. A separate user turn or steering input in the destination ends this
tool's access to it.

## Inspect the model-client request tool payload

Run `/tools` after a model turn to inspect a bounded projection of the exact
tool field in the latest prepared model-client request. `/tools json` emits the
same evidence as bounded machine-readable JSON. Both formats open in a pager;
they are not copied into transcript history. `/tool-studio` remains a human-
command compatibility alias; it is not a model tool.

The snapshot distinguishes an absent tool field from a present empty array. It
reports the exact model-client tool JSON byte count and SHA-256 digest only when
measurement fits the one-MiB inspection bound; larger payloads stay unavailable.
Provider adapters may transform, sanitize, or omit those fields while building
a provider-specific wire body, so `/tools` marks provider delivery and the wire
payload unavailable. The separate per-request receipt described in [CACHE.md](CACHE.md)
measures the production wire schema and joins it with reported provider usage. Capture and rendering are bounded: retained schemas,
descriptions, caller lists, catalog rows, turn IDs, and payload measurement all
carry explicit truncation, omission, or unavailable receipts. The snapshot stays
in memory only for the current session and is replaced on each prepared request.

Provider, model, approval, registry provenance, and runtime capability metadata
are not fields in the request tool schema. `/tools` therefore reports them as
unavailable instead of joining against mutable state or inferring values. Use
the separate route and permission receipts for those facts.

## Modes and permission postures

Modes and permission postures are separate controls:

- **Plan** hides shell tools and refuses shell execution and file mutation.
- **Work** is ordinary interactive execution.
- **Ask**, **Auto-Review**, and **Full Access** control approval behavior within
  an action-capable mode. They never widen Plan into write or shell access.

See `docs/MODES.md` for the full mode and posture contract.

## Compatibility names

The model-facing contract is the lowercase core above. The retired `File` and
`Bash` hidden action handlers are no longer registered: display, history
rendering, reserved-name protection, and saved policy/deny rules still recognize
them, while a live `File` call fails as an unknown tool and a live `Bash` call
resolves case-insensitively to `bash` (refusing legacy `action`, `persist`,
`tty`, or `interact` parameters).

Protocol clients (MCP server, plugin workspace broker, and extension `core/call`)
may still call the hidden single-operation file names `read_file`, `write_file`,
and `edit_file` directly. Those names never enter a new model catalog or
discovery result. Unknown or retired names fail closed instead of guessing a
destination.

`tts`, `terminal/*`, `agents/*` and the `work_update`, `TodoWrite`, `todo`,
`checklist_write` and `checklist_update` spellings of `todo_write` are not
registered. Nothing re-executes a saved tool call, so those names keep only
their display mappings, their policy alias rows (a saved deny rule on
`terminal/*` still matches `terminal_run`) and their place in
`RESERVED_TOOL_NAMES`. A live call to one gets the unknown-tool error.

Specialized native families such as `Git`, `Run`, and `Web` are not aliases for
the lowercase core. They remain real, policy-filtered deferred tools, called
from a program or loaded on demand (`tools.load`, `tool_search`, or a direct
call by name).

The `shell_tool` feature exposes `bash`. With `skill_script`, an approved local foreground command can record a companion script launch. See the [skills guide](SKILLS.md) for supported interpreters and path requirements.

## Long-running work

By default, `bash` waits up to 30 seconds for a foreground command. Set
`timeout` (or `timeout_s`) in seconds to change the wait. A command still
running at that point moves to the background. Set `background: true` to
start there immediately. Use the returned `task_id` with `task_shell_wait`
to get output, wait or cancel. With `wait: true`, the terminal shows the
current wait time and any explicit `timeout_ms` limit. For example,
`waiting · cargo check 31s / 5m 00s` means 31 seconds of a five-minute
wait have passed. The command can finish sooner or continue after the
wait ends. Open `/jobs` to inspect it. Interactive terminal control is separate.

Use `cwd` for a workspace-relative working directory. A `read_only: true`
command requires native read-only isolation and cannot run in the background
or request a wider sandbox. After a sandbox denial, a one-command retry can
request `sandbox_permissions` with a `justification`. Approval rules still apply.

Use `tasks` when the work itself needs a durable lifecycle, structured gates,
artifacts, replayable timelines, or a stable task id. Large tool results should
remain behind bounded handles or artifacts instead of being copied wholesale
into the parent transcript.

## Parallel fan-out

The sub-agent capacity source of truth is
`crates/runtime/src/config/subagent_limits.rs`:

- default configured concurrency: **64**;
- maximum configured concurrency: **128**;
- maximum admitted running-plus-queued work: **1024**.

These are capacity ceilings, not advice to dispatch every available slot. A
manager should use the smallest useful fan-out, preserve a single owner for
fan-in, and verify worker receipts before reporting combined completion.

RLM child-query batching is a different, cheaper cost class. Its
`sub_query_batch` helper accepts 1–16 one-shot children inside a live `rlm`
session; it is not a substitute for tool-carrying `agent` workers.

## Human inspection: `/tools` (`/tool-studio`)

`/tools` renders a **read-only, bounded human projection** of the tool field of
the request that was prepared for one `(turn, step)`. It is not a second
registry and not an execution surface.

**The seam.** The snapshot is built in `crates/engine/src/core/engine/turn_loop.rs`
immediately after `MessageRequest` is constructed, from `request.tools` — the
same value the model client is handed. The engine resolves the surrounding
per-turn data once in `engine.rs` (`ToolSurfaceContext`: flattened registry
facts, the MCP pool's own server attribution, the engine-injected catalog names,
and the resolved model client's receipt) and passes it as plain data, so the
per-step seam never re-locks the MCP pool or holds a tool object.

**Turn and step identity.** The tool set can differ between steps of a turn, so
each snapshot is stamped with turn id and step and each seam emits its own. The
TUI keeps only the latest (`SessionState.last_tool_request_snapshot`). Before
the first seam there is no snapshot and `/tools` says so rather than rebuilding
a registry in the UI.

Two kinds of fact are kept apart:

- **Wire facts** come from the prepared request: name, description, schema,
  `defer_loading` / `strict` / `allowed_callers` / `cache_control`, byte
  accounting, and the catalog digest.
- **Surface facts** come from the `ToolSurfaceContext`: provenance
  (`builtin` / `plugin` / `mcp` / `synthetic` / `unknown`), MCP server identity,
  declared capabilities, declared approval requirement, and model visibility.

Contract:

- **One digest.** `active_tool_catalog_sha256`
  (`crates/engine/src/core/engine/preview.rs`) is the single definition of the
  active-tool-catalog hash. The request manifest publishes it as
  `ToolSurfaceFacts::active_tool_catalog_sha256` and `/tools` reports the same
  value for the same prepared request; neither surface keeps a hash of its own.
- **Nothing is guessed.** MCP server identity is shown only when the real pool
  attributed that exact model tool name. `McpPool::mcp_model_tool_name` is the
  single definition shared by the model catalog and the human attribution, and
  an ambiguous name (two servers colliding on one model name) resolves to no
  server. Synthetic provenance comes from
  `default_synthetic_catalog_tool_names`, which is asserted against the engine's
  own `is_synthetic_catalog_tool` predicate. A transmitted tool with no registry
  entry reports `capabilities: unknown`, never "none".
- **Provider availability follows the resolved client.** It comes from
  `Engine::tool_surface_provider_receipt`, never from "a tool registry exists".
  With no client the receipt is `unavailable` even when the registry is full.
- **Unknown shrinks, it does not vanish.** `unavailable_for_this_request` always
  contains `provider_wire_payload`: nothing on this path observes what the
  provider adapter finally transmits. It additionally contains `provider` and
  `model` without a resolved client, and `provenance` / `capabilities` /
  `approval` when no surface context was captured.
- **Absent stays distinct from empty.** A request with no tools field is not a
  request with an empty tools array; an unresolved field is `unknown` with a
  reason, not a default.
- **Bounded.** Rendering is capped by tool count (32), name, description, schema
  bytes, allowed-caller count, and a payload measurement bound, each with an
  explicit truncation or omission receipt. Registered tools that this request
  does *not* carry are reported as a bounded name list plus an exact count
  rather than expanding the projection.
- **Inert.** The snapshot lives beside the transcript, never in
  `session.messages`, so it cannot enter a model request or perturb the
  provider's prefix cache. It never executes a tool, never reads credentials,
  never reorders the catalog, and is never registered as a model-callable tool.
- **Delivery is never claimed.** The capture happens before connection setup, so
  `delivery_status` stays `unknown`.

## Release verification

Do not infer the public surface from handler function names. Verify the model
catalog and alias visibility at the exact candidate SHA. Run
`python3 scripts/measure-runtime-contract.py --write-tool-facts` to refresh
the input table, public facts and website data after a schema change.
This leaves the published release snapshot untouched.

```bash
python3 scripts/measure-runtime-contract.py
cargo test -p codewhale-engine --lib --locked core::engine::tests::public_tool_inputs_match_executable_catalog -- --exact
cargo test -p codewhale-engine --lib --locked core::engine::tests::default_active_contract_keeps_discovery_and_core_tools_eager -- --exact
cargo test -p codewhale-engine --lib --locked tools::file_tool::tests::primitive_schemas_are_separate_and_small_contract_shaped -- --exact
cargo test -p codewhale-engine --lib --locked tools::shell::tests::lowercase_bash_schema_is_small_contract -- --exact
cargo test --locked -p codewhale-engine --lib core::engine::tests::print_mode_tool_catalog_metrics -- --ignored --exact --nocapture
```

Check the test names against the source before trusting a green run: `cargo test`
exits 0 with "0 passed; N filtered out" when a filter matches nothing, so a
misspelled filter is indistinguishable from a pass. Each `--exact` command
above must report `1 passed` (the ignored metrics test reports `1 passed`
only because `--ignored` selects it); `0 passed` means the filter matched
nothing and the check did not run.

The provider-free receipt must report the thirteen default-active names listed
above. A separate repository-wide tool count may include deferred, dynamic,
feature-gated, and compatibility-only registrations; it is not the number of
tools placed in the first-turn model catalog.
