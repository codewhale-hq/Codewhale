# Prompt-cache stability (the pinned prefix)

> 阅读简体中文版：[zh_hans/CACHE.md](zh_hans/CACHE.md)。

Provider prompt caches (DeepSeek KV cache, Anthropic `cache_control`) only pay
off when the **byte prefix** of a request matches the previous one: the system
prompt, then the tool catalog, then `messages[0..n-1]`. Any change to those
bytes invalidates the cache for every token after the first difference.

## The invariant

**After session start, the system prompt and tool catalog are frozen bytes.
History only grows. A cache miss is allowed only when we can name why.**

Concretely:

- The **header** (system prompt + tools) is composed once at session start and
  re-composed **only** on an explicit, logged header-change op. The tool loop
  performs **no** mid-loop system-prompt refresh, so an agent writing a file
  (which changes the project-context pack, a directory listing, a skills scan)
  cannot move the pinned prefix under the model's feet mid-turn.
- **History only grows.** Volatile facts the model must see (LSP diagnostics,
  steer input, subagent completions) are appended to the message list, never
  spliced into the frozen prefix. Workspace drift is delivered the same way:
  at the start of each **new user turn** (never mid-tool-loop) the engine
  recomposes the volatile contributors and, if anything differs from what the
  model last saw, appends **one** `<context_update>` user-role message with a
  bounded `+`/`-` line delta (new files in the project pack, edited AGENTS.md
  lines, added skills, memory entries, goal text) *before* the user's message.
  The header bytes stay pinned; the update is a normal append, so the prefix
  still extends. The pinned system prompt tells the model once that updates
  arrive this way. Each delta is delivered exactly once (`/cache stats` shows
  `Context updates: N`).
- **Runtime tool guidance is history, not prefix.** The pinned base prompt stays
  model- and tool-neutral. Guidance naming the offered direct tools, deferred
  tools and their discovery path, and the available skill, scratch, goal,
  delegation and Fleet actions is derived from the effective role, mode,
  permissions and provider-visible tools. While delegation is available it also
  lists the selected Fleet's models with their tags. The engine appends one bounded
  `<codewhale:runtime_event kind="tool_guidance">` user-role snapshot when that
  computation changes (a tool-surface, mode, role, permission or Fleet model change) and
  sends nothing when it is unchanged. This is an ordinary append, so the prefix
  still extends; after compaction or resume drops the snapshot, the next model
  step records it again.
- **Tool steps end on the tool result.** The Engine adds no status text between a
  tool result and the next model step. The context meter and `/context` show
  occupancy to the user. The model receives no per-turn countdown. Request
  copies omit earlier versions' numeric occupancy notices. Saved messages
  retain their original content.
  Session token totals, estimated cost and active goal budgets describe the
  start of the turn. The cost uses prices recorded when requests ran and reads
  `unknown` if the receipts lack a common currency.
  A `[harness]` notice is an ordinary history append. One is sent when the
  active provider starts rate limiting. It states when it expires, and
  another follows only if the limits outlast that time. An advisory can
  appear at 90% of the automatic compaction trigger. With automatic
  compaction off, it requires an available prune tool and at least 95% of
  the usable input budget. One advisory is enough for the retained history.
  Chats without tools get neither notice.
  One exception is not saved: after a reply that holds only reasoning, a retry
  can carry a short nudge. It rides that request alone and is logged as a
  request receipt. Version 0.10.5 instead added a `[harness]` line to every
  request and left it out of history, so the model saw new user text at every
  step and each request stopped matching the previous one at that line (#7812).
- Every miss is **attributable**. `PrefixStabilityManager` (`prefix_cache.rs`)
  records each change with a reason and reports it through `/cache stats`.

## What counts as a declared header change

These re-pin the prefix under a logged `change:<what>` reason. A changed
tool header can invalidate the remaining conversation prefix, requiring a full
refill and, for some providers, cache-write charges. A named change does not
make that cost small or prove a provider cache miss:

| Op | Reason |
| --- | --- |
| `/model` (SetModel) | `change:model` |
| Mode change (Plan or Work) | `change:mode` |
| Goal set / pause / resume / clear / status | `change:goal` |
| Mid-turn tool-surface change (deferred-tool admission/eviction, tool-search activation, runtime MCP tool arrival) | `change:tool_surface` |
| Session sync / restore (SyncSession) | `resume` |
| Session construction | `initial` |

History resets that legitimately invalidate the tail (not the header) are
logged as `reset:<what>` — `reset:compaction`, `reset:clear`, `reset:prune`, and
`reset:image_window` when a provider's per-request image limit moves the
request image window (the oldest images go as fixed text notes).

Anything else that changes the header bytes with **no** declared reason is
**drift**: it is logged as `drift:<component>`, the original pin is **kept**
(so the same undeclared prefix keeps counting as a miss instead of quietly
becoming the new baseline), and `/cache stats` shows a `WARNING`. After the
mid-loop-refresh removal, drift should stay at zero in normal operation; a
non-zero drift count is a real bug to investigate.

## Cache markers

Every route that emits `cache_control` markers shares one limit of four per
request, counting prompt-prefix markers and deferred tool entries once they are
admitted:

- Native Anthropic routes (`*.anthropic.com`) mark the last system block, the
  last tool (including any deferred tool appended to the active catalog), and
  the last two user-turn boundaries. Caller-provided markers are preserved, and
  markers beyond four are dropped from the earliest in render order.
- On OpenRouter's exact `openrouter.ai` host, `anthropic/` models mark the
  system message and the last two user or tool boundaries. The markers are
  applied last, after every other body transform. Existing markers on tools
  count toward the same four-marker limit.
- Both routes require HTTPS on port 443 with no credentials in the URL.
  Marking an existing boundary preserves its cache lifetime.
- Other providers, custom OpenRouter hosts and custom Messages servers receive
  no additional markers. Custom Messages servers retain their existing tool
  and history markers and the system-block fallback when tools are absent.

`prompt_cache_key` is not sent: no authorized live measurement shows more
cached tokens, so its benefit is unknown. Live cache-read measurement for the
marker routes is likewise unverified here.

Forked sub-agents do not share the parent's provider cache: the child's system
prompt and tool catalog differ, so its request starts a new prefix. Only the
copied history after that header is the same.

`task_shell_wait` and `retrieve_tool_result` are eager from the first request on
Standard and Full surfaces, so a first command passing the foreground timeout
or a first shortened result does not add a tool and move the tool prefix.
Compact surfaces defer both by default. When a turn lists permitted tools,
its first request includes `retrieve_tool_result` only if that list allows
it. Neither `[tools].always_load` nor a previous turn's activation overrides
the list. A result that offers saved evidence can still activate retrieval
unless the turn explicitly denies it.

## Attribution vs. the old behavior

Two earlier behaviors are rejected, matching the DeepSeek Harness design:

- **Detect-and-report + re-pin on drift.** The manager used to re-pin to the
  new prefix on every change, so `/cache stats` looked "stable" again after one
  bad step while the provider cache was already dead. It now keeps the original
  pin on undeclared drift.
- **Recompose the system prompt from disk on every tool step.** The turn loop
  used to call `refresh_system_prompt()` before every model request, including
  mid-tool-loop. That is removed. Header refreshes happen only at the declared
  edges above.

Tool-result redaction (`prepare_model_bound_request`) is content-preserving
when no secret is configured (the common case), so it does not move the prefix.
When a configured secret appears in a tool result, redacting it is a security
requirement that correctly overrides cache stability for that one message.

## What `prune_context` costs

`prune_context` is the one tool that lets the model rewrite earlier history. An
`offload` or `remove` changes the message list at the earliest message it
touches, so the next request resends everything after that message without
provider cache reuse. On a route where cached input is much cheaper than fresh
input, pruning an early message can cost more than it saves unless many more
requests follow.

- `inspect` is free of that cost. It lists message sizes and estimates, for each
  suggested offload, the tokens freed and the later tokens that would be resent.
- `apply` reports the same resent estimate and is logged as `reset:prune`.
- The estimates are local. They do not prove a provider cache miss or a price.
- The Engine never loads the tool by itself. Version 0.10.5 added it to the live
  tool list when context passed half the window, which re-pinned the whole
  prefix even when nothing was pruned (#7810).
- The model can find the tool through discovery. When pruning is available,
  the context advisory also describes the cost of using it. The base prompt
  does not mention it.

To guarantee that the model cannot rewrite history, turn the tool off. This also
removes the pruning suggestion. The compaction warning can still appear.
See [Turn off `prune_context`](CONFIGURATION.md#turn-off-prune_context).

## Compaction summary requests

A compaction summary request is the turn's request plus one trailing
instruction: the same model, system prompt, tools and reasoning tier, then the
selected older history in order. A manual `/compact` sends the tools the last
turn sent (reconstructing active tools after `/resume` when no turn has run
yet); automatic and overflow-recovery passes send the tools the next request
will carry. Across all providers the summary also sends the turn's own
`tool_choice` (`auto`), because sending `none` when ordinary turns send `auto`
moves the cached prefix (#7564); a reply that calls a tool is rejected as an
unusable summary and retried once with `tool_choice: "none"`. Image capping
runs over the full conversation before slicing off the retained tail so the
prefix stays byte-identical to the turn before it.

## Opt-in fold and self-compact

`[compaction] strategy = "fold"` keeps earlier summary blocks byte-identical in
front of history and appends one new block plus a recent verbatim workspace.
Those blocks are ordinary append-only history: a fold extends the previous
prefix rather than rewriting it, so a provider prefix cache can still cover
the blocks the previous request already sent. Every compaction replacement,
fold included, is recorded as a `reset:compaction` history change. The
default `"legacy"` path is unchanged.

`[compaction] self_compact = true` adds a session-pinned `self_compact` tool
with no volatile thresholds in its description, so enabling it changes the
pinned tool catalog once at session start (`initial`) and leaves it stable
thereafter. When the option is off (default), the catalog is byte-identical to
today.

## Per-request receipts

`provider_request_receipt` in exec stream JSON and `turn.provider_request` in
Runtime events join the current preparation's logical prefix outcome with
provider-wire tool bytes and digest, route identity and endpoint fingerprint,
and that request's reported usage. A prepared wire observation does not prove
provider delivery. Missing usage or adapter measurements remain
unknown. Receipts bind physical send identities and typed transmission
confidence to the captured route. Automatic retries require an ordinary rate
limit or a proven transient connection failure before dispatch. Server
failures and interrupted streams remain uncertain and do not authorize
another inference request. A request that received no response headers is
sent again `stream.open_retries` times (default once); its first send stays
uncertain. Missing per-attempt usage is never presented as free
work; primary late cumulative contribution reconciliation remains separate work.

These are observations, not additional billing records. They do not establish
that eviction caused every cache miss. A cache refill can depend on provider
retention, routing, message changes and other conditions outside the local pin.

## Verifying the fix

`/cache stats` reports prefix stability, the pin reason, the last miss reason,
the undeclared-drift count, and the aggregate provider cache hit rate. In a
coding session, a stable eligible prefix can be reused within the provider's
retention window. Read reported usage to establish a hit; local stability alone
does not prove one.

### Live end-to-end check (manual, key-gated)

With a real `DEEPSEEK_API_KEY`, run a session that makes the agent take at
least three tool steps in one turn, then open `/cache inspect`. Keep the route
and tool surface fixed and compare `prompt_cache_hit_tokens`, reported input
usage and the per-request receipt. Stable prefix and tool-catalog hashes show
local continuity; provider cache counters establish reported reuse. A local
re-pin can explain a change, but its absence does not establish the cause of a
provider miss.

## KV-cache effect note (for contributors)

Any new contributor to the session context must state its **KV-cache effect**:
does it belong in the frozen prefix (system + tools) or in append-only history?
Never splice a volatile fact (time, an instruction edit, a skill-catalog
change, a project-file change) into the prefix — append it as a user-role
message instead. A later request must be `previous ⊕ suffix` unless a logged
header change or a history reset explains the difference.

## Deferred: full reconstructability (Layer 3)

DeepSeek Harness derives every request from an append-only session log via a
pure `deriveMessages()` projection, so prefix-extension is emergent rather than
managed. Codewhale now pins the header and delivers drift as `<context_update>`
appends; the remaining step is to make the session log the single source of
truth with a pure projection (and to persist the context-update baseline with
it). That is a follow-up lane, not part of this change.
