# Writing a plugin tool or command

The experimental TypeScript plugin host runs reviewed plugin code in a
shared Node process (or, as an opt-in, Bun). Rust still owns sessions, tool admission, approval and
execution. Plugins currently contribute tools and slash commands; they
cannot provide an approval service, run a second agent loop or replace
built-in tools or commands.

## Quick start

Start with [hello-extension](examples/plugins/hello-extension/hello.mts) and its
[plugin.json](examples/plugins/hello-extension/plugin.json). The example is
executed unchanged by the host tests. It returns a greeting and does not read
files or use the network.

1. Explicitly enable `[features] extension_host = true` in your configuration,
   or start Codewhale with `codewhale --enable extension_host` (the flag goes
   before any subcommand).
2. Install the example's directory using `/plugin install <local-directory>`.
3. Run `/plugin validate hello-extension`, then `/plugin show hello-extension`.
4. Run `/plugin enable hello-extension` to open its content/capability review.
   Read the review and personally run its exact `/plugin trust <token>` command,
   then enable the plugin. Trust alone does not execute the code.
5. Ask Codewhale to use `hello_greet`. The tool follows the normal approval gate.
6. Run `/hello-greet Codewhale`. The command runs when you type it, and shows
   its answer in the transcript with its origin, `extension:hello-extension`.
7. In the shared browser client, open **Customize → Plugins → Hello Extension**.
   The detail panel shows the greeting command. Its [package manifest](examples/plugins/hello-extension/package.json)
   exports [client.js](examples/plugins/hello-extension/client.js), which registers
   `customize.plugins.detail` using the host’s React and needs no additional grants.

An authoring agent should stop after installation and validation and present
the review to the person, unless it runs in Full Access and the plugin is one
it wrote and installed from a folder in its project: then it may trust and
enable it for that project with `codewhale plugins trust` and `enable`. Those
shell commands go through the session's approval like any other: Ask asks the
person, Auto-Review's reviewer judges, and Full Access runs them.

## Locations, installation and trust

User bundles live under `~/.codewhale/plugins/`; workspace bundles live under
`<workspace>/.codewhale/plugins/`. New bundles use Agent Plugins v1.0.0
`plugin.json`. Declare `extensions["net.codewhale"].native.path` as one regular
`.mjs`, `.js` or `.mts` file inside the bundle. Directories and other extensions
fail validation when the host is enabled. With the flag off, native entries
remain inventory-only.

A plugin may split its code across several entries with `native.paths` (up to
64, alone or beside `path`). They are activated in the order declared, as the
fibers of one plugin: they share one owner, so one disable, review change or
crash tears all of them down together. Each entry is a separate module with its
own `apply`, and tool and command names must be unique across them. If an entry
fails to activate (throws, requires a service the host does not provide, or has
a registration refused), only that entry is withdrawn: entries that already
activated stay registered, later entries still activate, and the plugin fails
only when no entry activates. Listing the same file twice is one entry.

## Runtime

`[extension_host] runtime` selects what runs the host. Node is the default.
Bun is an opt-in: it is qualified on macOS only, and becomes the default only
after an explicit, recorded cutover.

```toml
[extension_host]
runtime = "node"   # default: Node only
# runtime = "bun"  # Bun only; fails rather than falling back to Node
# runtime = "auto" # Bun >= 1.4.0 if one is found and starts, otherwise Node
# bun = "~/.bun/bin/bun"          # the only Bun tried when set
# node = "/opt/homebrew/bin/node" # the only Node tried when set
# mcp_backend = "rust" # temporary opt-out; default is "host"
```

The default `mcp_backend = "host"` uses the pinned MCP SDK independently of
`[features] extension_host`, which controls optional Native plugins. Existing
stdio and HTTP servers use modern discovery when supported; explicitly configured
legacy SSE servers use their legacy handshake. Rust retains process and network
authority, credential resolution, catalog admission, tool approval and cancellation.
The SDK receives opaque session selectors and exact operation grants. Modern
requests carry Rust-approved protocol metadata and headers without a session id.

A typed discovery refusal can admit a legacy handshake. Only an explicit HTTP
transport refusal during that handshake can admit legacy SSE with a fresh exact
Rust grant. Legacy HTTP retains its GET preflight and bounded OAuth refresh;
modern HTTP does not inherit those session or resend behaviors. Incomplete result
flows are reported without automatically repeating the operation. Credentials,
configured URLs, OAuth browser/login operations and Computer Use decision keys
stay in Rust.

Both backends share recorded semantic MCP goldens and retain separate transport
goldens, including discovery, authentication and session evidence. The Host default
requires those fixtures and the actual broker acceptance checks, plus the platform
isolation and measured gates in Ops CURRENT_DECISIONS §26. An explicit
`mcp_backend = "rust"` remains available for one release after the qualified default
flip, before the native protocol adapters retire. Missing or unsupported Node uses
the existing doctor runtime diagnostic. Host failures never select Rust automatically.

The stock data and speech adapters have independent experimental flags:
`[features] data_host = true` and `speech_host = true`.
Each defaults to Rust. Speech preparation is shared by CLI `speech`/`tts` and
the model tools; clone samples, provider requests and output writes stay in Rust.
Selecting either uses the pinned Builtin harness and its existing operation
broker, even when Native plugins are disabled. Rust retains network/file
access, parsing diagnostics and permissions. A selected Host failure is reported;
it never silently switches to the Rust adapter.

Node must satisfy `^22.19 || >=24`; Bun must be 1.4.0 or newer. Leaving
`runtime` unset means `node`, except that a table which sets only `bun` means
`bun`. A configured `node` or `bun` path is the only candidate for that
runtime: if it does not run or is below the floor, the host fails with that
reason instead of searching `PATH`. Without one, every `node` (or `bun`, then
`$BUN_INSTALL/bin`, default `~/.bun/bin`) on `PATH` is tried in order, and one
inside a `node_modules` directory or the working directory is skipped without
being run; set the path explicitly to use such a runtime. The working-directory
check does not apply when Codewhale starts in a directory that contains your
home directory, such as `~` or `/`.

Under `auto`, if the Bun it found fails to start the host, `/plugin` reports
why once and Node runs the host for the rest of the session. The runtime is
pinned once a host on it completes its handshake, and restarts reuse it. A
runtime binary replaced at that path mid-session is refused; restart Codewhale
to use it. `codewhale doctor --full` and `/plugin` show which runtime runs the host,
its version and path, how its memory cap is enforced, and, when `auto` used
Node, why Bun was not used.

When the host cannot take a call, `/plugin` and the failing plugin tool
call give the same reason: not started, starting, unresponsive, restarting
after a crash (with how it exited), failed to start or out of crash budget
(with the reason; change or reload a plugin to retry), or disabled by config.
Every call into the host has a deadline, 120 s for a tool call; past it
Codewhale cancels the call, reports a timeout, and the host keeps serving
other calls. A plugin that ignores cancellation keeps running inside the host
until the host is torn down.

Write plugins for both runtimes. Use Node's APIs (Bun implements them) and
only erasable TypeScript in `.mts`. Enums, decorators and syntax that needs
transformation require a separate author build to JavaScript. Bun would accept
more, but Node would not. Node never reads a `tsconfig.json` for the host. Bun
does: a `tsconfig.json` next to or above a plugin's files applies its
`paths`, `baseUrl` and JSX settings to that plugin's imports, so an import
that resolves under Bun can fail under Node. Do not rely on it. Known limit:
that includes a `tsconfig.json` in a directory above the reviewed bundle,
which is not part of what you reviewed. See
[Node's TypeScript rules](https://nodejs.org/docs/latest-v22.x/api/typescript.html).
Under Bun the host runs with `--no-install`: a missing package fails the import;
it is never downloaded.

Reviewed DSH compositions admit every local module against its recorded path
and SHA-256 before importing it. Node checks runtime resolution; Bun prepares
the reviewed JavaScript syntax and checks computed imports before they run.
Unreviewed files and ambient package imports are refused. Bun currently cannot
preserve query/fragment module identity, and computed CommonJS resolution also
requires Node. These cases stop with a diagnostic: select
`[extension_host] runtime = "node"` for that composition. Ordinary UTF-8 source
and reviewed computed file/JSON imports work on both runtimes.

Plugins cannot run native code inside the host. On both runtimes
`process.dlopen`, `process.execve` and Worker threads are unavailable (a Worker
is a new JavaScript realm that would start without these restrictions). Under
Bun, `bun:ffi`, `Bun.FFI`, `bun:sqlite`, `node:sqlite` and `ShadowRealm` are
unavailable too; under Node, `node:sqlite` and `node:ffi` are switched off
(SQLite extensions and FFI load native libraries). The host refuses to start
when one of these restrictions does not hold on the installed runtime. Known
limit: these are the native-code entry points found so far (Bun 1.4, Node 22
and 26); one a newer runtime adds is not covered until it is added. A
process a plugin starts is outside this policy; on macOS and Linux it runs
under the same sandbox as the host.
Include local imports in the bundle; trust stages reviewed content, and the
entry is rehashed before import. Changes to reviewed bytes or capabilities
require another review. See [bundle rules](PLUGIN_BUNDLES.md).

## Imports and services

Export a Cordis plugin function or an object with `apply`. The host supplies
one shared Cordis and the supported DSH compatibility services. The example's
`inject = ['tools', 'commands']` asks for the tool and command registries. The
supplied service names are `tools`, `commands`, `prompt`, `storage`, `skills`, `shellHooks`, `avatars`, `mcp`, `logger`,
`events`, `reflect` and `registry`. `ctx.avatars.registerPack({path})` registers a
reviewed bundle-relative avatar pack; see
[the whale-avatar example](examples/plugins/whale-avatar/README.md). Since
0.10.5 the terminal's whale view no longer draws registered packs; the
registration and the Runtime API that lists packs are unchanged. A tool can ask the core to run a core tool through
`exec.core` (see [Asking the core to run a tool](#asking-the-core-to-run-a-tool));
Reviewed Native entries can propose MCP definitions through `ctx.mcp` as
described below. Programmable pre-execute listeners use `ctx.on` as described below. A required
service that is unavailable fails activation with a diagnostic.

Package runtime dependencies and local imports within the reviewed bundle.
Do not install packages or fetch code during activation. Register cleanup
through `ctx.effect`; asynchronous disposers are awaited with a deadline.

`ctx.prompt.registerSection({ id, text })` contributes an attributed plain-text
section and returns its disposer. Rust delivers the complete current snapshot
as a user-role runtime message; changes replace earlier snapshots and an empty
snapshot explicitly withdraws earlier sections. Rust admits
sections only for the caller's live reviewed owners, sorts them by owner/id,
and withdraws them on unregister, disable, revoke or host exit. Each section
is limited to 4 KiB UTF-8 text, each owner to 32 KiB and 128 sections, and the
host to 128 KiB and 1,024 sections. The final attributed prompt has the same
128 KiB limit. IDs use lower-case letters, digits, `_` and `-`, start with a
letter, and contain at most 64 characters. Duplicate owner-local IDs require
disposing the earlier section first. The author cannot replace the core
system prompt or select another session's sections.

To interpolate Core's accepted turn facts, register
`{id, text, interpolate: 'model-cwd'}`. Only `{{model}}` and `{{cwd}}` are
supported; Rust expands them once when it captures the turn's prompt. Literal
sections retain braces unchanged. Both source and expanded text must fit the
section and snapshot limits. Scoped contributions keep their exact selected
entry identity through capture and withdrawal. The fixed DSH persona bridge
uses this path for additive prefix/suffix text; complete prompt replacement and
runtime-context suppression are refused.

Reviewed DSH compositions can register Claude Code and Codex command hooks
through `shellHooks`. Codewhale's sixteen firepoints use the same
pinned Builtin runner and Rust-owned process driver when the host feature is
enabled. Rust retains hook approval, process environment and final verdicts;
ShellEnv values remain in Rust. Forced continuation, observer steering,
noncommand hooks and asynchronous dialect commands are unsupported and
reported explicitly. A Native hook's `allow` cannot approve a tool.

`ctx.storage.get(key)`, `set(key, json)` and `delete(key)` persist owner-local
JSON under the `dataDir` Rust assigned. The API refuses access once owner
disposal begins, symlinked storage, corrupt data and writes that exceed its
bounded key/value/owner limits. It does not expose session history or secrets.
Tool and command invocations also expose frozen `sessionId`, `agentId` and
`originTurnId` strings when Rust supplies them for that particular call. Tool invocations
with an authoritative session and workspace also expose frozen `exec.agent.id`
and `exec.agent.session.header.cwd`; root identity uses the session id and a
child uses its supplied agent id. The projection has no methods and retaining it
grants no operations after the invocation ends.

An entry injecting `sessions` can call `ctx.sessions.flush(exec.agent.session)`
while its directly invoked root tool holds an Engine checkpoint ticket. The
argument must be that invocation's exact session object. The Engine captures
its committed prefix and waits for the owning Runtime, terminal, or exec store
to acknowledge persistence. Runtime retains its existing receipt-secret
redaction policy; success describes that persisted projection. It does not
include the running tool's future result or the plugin's separate journal.
Runtime recovery retains later tool results without replaying the tool.
Checkpoint-bearing Runtime turns require schema version 5; older readers
refuse them rather than silently reconstructing incomplete history.

`false` is reserved for a deliberately ephemeral host with no persistence
backend. Missing authority, foreign or expired handles, child checkpoints,
superseded writes, storage failure, cancellation and unavailable consumers
reject. Cancellation can race a disk write, so a rejected call does not prove
nothing was written. Other `sessions` methods remain unsupported.

An entry injecting `subagents` can start one independent child agent from its
directly invoked root tool. `ctx.subagents.getProvider('spawn')` describes the
only provider: a fresh child with no inherited conversation.
`ctx.subagents.startActivation({ provider: 'spawn', childId, request: { parent:
exec.agent, prompt, agentOptions: { model } }, signal, delivery })` runs the
entry's own `agent/created` listeners first. There the child's
`ctx.systemPrompt.section({ name: PERSONA_PREFIX_SECTION, ... })` sets a persona
of at most 32 KiB, appended to that child's own system prompt and recorded in
its launch manifest. `ctx.tools.restrict({ deny })` adds to the tools the child
may not use. Then the Engine starts the child as an ordinary `agent` start
through this turn's approval gate. The plugin's call needs its own approval and
never reuses the model's grants. The child runs in Codewhale's existing
sub-agent manager inside the parent's permission and budget limits. The
returned activation resolves once the child accepted its first message.
`result` waits for the child to finish and returns its text output and stop
reason. `dispose()` stops that exact child and its own descendants.
`delivery: 'caller'` hands the result only to the plugin, not to the parent
model. A child the plugin never disposes is stopped when the invocation ends.
`ctx.tools.get(name, exec.agent)` reports whether the calling agent has a tool.
Prompts are text only. Only the `model` agent option is accepted. The service
is unavailable inside a child agent's own tool calls. Non-text output and the
other DSH agent APIs are not supported, and
`agents` and root-level `systemPrompt` offer no methods.

## MCP definitions

`ctx.mcp.registerServer({ serverName, server })` returns an idempotent disposer
and proposes a literal MCP definition to the existing Rust catalog. Include
`mcp` in the entry's `inject` list. Rust owns transport connections, tool
admission, permissions and authentication; this service does not expose
credentials or grant plugins direct process or network access.

Definitions retain their exact reviewed, selected Native entry receipt.
The limits are 64 servers per owner, 256 per host and 64 KiB per definition.
Literal stdio, streamable HTTP and SSE definitions are supported by the bridge;
credential values, endpoint query data and unsupported startup/reconnect
controls are refused. Disposing an entry, changing its caller selection,
disabling its plugin or changing reviewed bytes withdraws its definitions and
cancels affected calls. An uncertain write is never replayed.

The raw DSH skill-filesystem bridge uses the same reviewed skill-root service
below. Its configuration must explicitly set `includeDefaultRoots: false` and
`watch: false`, and list bundle-relative `customSkillDirs`. Ambient filesystem
roots and independent watchers remain unsupported.

## Skill roots

`ctx.skills.registerRoot({ path: 'profiles/review-skills' })` returns an
idempotent disposer and contributes reviewed instructions to Rust's existing
skill catalog. Include `skills` in the entry's `inject` list. For example:

```js
export const inject = ['skills']
export function apply(ctx) {
  ctx.skills.registerRoot({ path: 'profiles/review-skills' })
}
```

Place each skill in a child package directory such as
`profiles/review-skills/quick-check/SKILL.md`. Paths are bundle-relative,
at most 512 UTF-8 bytes, with normal slash-separated components. Absolute
paths, links, empty components, `.` and `..` are refused. Rust parses only
files covered by the reviewed bundle inventory, through the existing
[frontmatter and invocation contract](SKILLS.md#invocation-and-alias-metadata).
The existing nesting rules apply: hidden child directories are skipped, and
a package containing `SKILL.md` claims its nested examples. An invalid skill
or an empty root refuses admission. Native review covers this registration;
the entry does not need a separate declarative Skills component.

Pending and admitted roots count toward the host shim's limits: 8 roots per
owner and 64 per host. Rust stops each root proposal at 128 candidate
`SKILL.md` files or 4 MiB of raw input. Retained instruction fields are also
limited to 128 skills / 4 MiB per owner and 1,024 skills / 32 MiB per host.
These are logical catalog limits. Duplicate owner-local root paths require
disposing the earlier root first.

Disposal, disable, revocation and host exit remove the root from later
discovery. Loading a selected skill rechecks the reviewed Native receipt and
the live registration. Queued selections also recheck it; selections saved
before a process or host restart require selecting the skill again. Completed
session history remains the record of instructions already used. Roots have
no watcher, companion-file access or tool permission grant; core approval and
sandbox policy continue to apply.

## Tool rules

Register a unique name with `ctx.tools.register`, a description, a JSON object
input schema and an `execute(input, exec)` function. Names start with a letter,
contain only letters, digits, `_` and `-`, and are at most 64 characters. Use a
plugin-specific prefix, such as `hello_greet`. Core names, core approval-name
families, and `mcp_`/`ext_` prefixes are reserved. Refusals explain the rule.

Every plugin tool is `Required` and never treated as read-only based on a
plugin's claim. Full Access, Bypass or an exact session grant for the reviewed
plugin receipt may satisfy that requirement without another prompt. Tools are
deferred by default; `[tools].always_load` can pin a tool through the normal
tool configuration. Registration never grants permission to execute it.

The core checks every call's input against that schema (JSON Schema, draft
2020-12 unless the schema names another) before it asks for approval and again
before anything is sent to the host, so `additionalProperties: false`,
`required`, types and bounds hold even when `execute` does not check them. A
call that fails is returned to the model as an invalid-input error naming what to
correct, and the host never sees it. A schema that cannot be compiled (an
invalid keyword value, or a `$ref` to anything outside the schema itself;
nothing is fetched) is refused at registration, which fails activation with the
reason. Declare the narrowest schema you can: it is both what the model sees
and what is enforced.

Return a JSON value or text; the host renders it into ordinary tool output.
Avoid secrets in descriptions, logs and results. An approval card's wording
and identity come from Rust, never from plugin-supplied labels.

For DSH definitions with `output`, declare both `output.schema` and
`output.render`. The host validates the canonical JSON result before rendering
it. This adapter currently accepts plain text blocks only; unsupported rich
content or extra block fields produce an explicit error instead of disappearing.
A boolean `deferLoading` is accepted as a presentation hint; the Engine
keeps its existing tool-loading policy. Non-boolean values are refused.
When `timeoutMs` runs out, the call fails and its signal aborts.
Nonempty registration options, `when`, `projectContent` and `finalizeContent`
remain unsupported and are refused. The shared
[`compatibility.json`](../crates/engine/extension-host/src/dsh/compatibility.json)
pins the definition API to DSH 0.4.0-rc.2 and records service, row-bridge and
module mappings. Its bytes participate in Native content and capability review,
so changing the compatibility contract invalidates prior trust.

Successful and soft-failure tool results carry Rust-stamped `extension`
metadata identifying the plugin, reviewed content, entry, generation, caller
selection, handle and process boot. Plugin-supplied output cannot choose this
identity.

## Command rules

Register a slash command with `ctx.commands.register`, which returns an
idempotent disposer (the registration is also removed when the plugin unloads):

```ts
ctx.commands.register({
  name: 'hello-greet',            // /hello-greet
  description: 'Greet someone.',  // one line, shown in the palette and /help
  argumentHint: '[name]',         // optional; a command with a hint waits in
                                  // the composer for arguments
  handler({ args, signal }) {
    return { kind: 'success', text: `Hello, ${args || 'world'}!` }
  },
})
```

Names are lower case, start with a letter and use only `a-z`, `0-9`, `_` and
`-` (at most 64 characters). A command can never take the name of a built-in
command (or one of its aliases) or of another plugin's command: the
registration is refused, activation fails, and the reason is in `/plugin`.
A user, workspace or plugin-manifest markdown command with the same name wins
the spelling and the plugin command is left out of the registry. Descriptions
(1 KiB) and hints (256 bytes) are single-line text.

A handler runs only when the **user** types the command; invoking it is the
user's own action and needs no approval. It can only return an answer:

- a string, or `{ kind: 'success', text? }`: shown in the transcript;
- `{ kind: 'error', text }` or a thrown error: shown as a failure;
- `{ kind: 'submit', prompt, text? }`: `prompt` enters the ordinary turn with
  Runtime provenance and visible plugin attribution. Every model tool call
  is gated as usual. `text` is shown beside the prompt.

The handler cannot call the model, a tool or approval. Output is stripped of
terminal escape sequences and cut at 64 KiB; a prompt over 128 KiB is refused,
not truncated. A command has 30 seconds: past it Codewhale cancels the call
(`signal` aborts) and reports a timeout. If the host is down, the command
fails at once with why.

`args` is what follows the command name, trimmed. The invocation also carries
`signal`, a `commandId` and an empty `attachments`. DSH plugins using
`ctx.commands.register({ name, description, input: { hint }, handler })` and
returning `{ kind: 'success' | 'error', text }` run unchanged, including
`import { CommandDefinitionId } from '@deepseek-ai/dsh-commands/brand'` (the
only `dsh-commands` import the host resolves; `definitionId` is accepted and
ignored). DSH's `rawInput` is provided (it keeps the leading separator,
`' name'`). When Rust supplies the caller session, `invocation.agent` exposes
its read-only id and `followup(message)`. A handler may capture exactly one
JSON user message with a bounded id, a source containing only `kind`, and one
plain text content block. Successful completion converts it to the same Submit
result; an error result, cancellation or exception never submits it. Explicit
Submit plus followup, multiple messages, attachments, empty text and text above
128 KiB are refused. The handle closes when the invocation settles. Core owns
the resulting turn identity and provenance; this is not a general agent service
or persistence of the supplied DSH message identity. Missing caller context
refuses access.

Not provided: attachments (`input.attachments: true` fails activation), a `list`/`find`/
`execute` surface, and DSH command lifecycle events. The Runtime API records
Codewhale command admission, completion and cancellation in its existing event
store.

Thread snapshots also include bounded `command_receipts` for the most recent
100 terminal commands that did not submit a turn. Each receipt has a stable
identity, completion time, status, text and plugin attribution. This is a
projection of the existing event log; reopening a native App conversation can
display the result without rerunning a command or adding it to model history.

### Runtime API and native App

Read `GET /v1/commands?thread_id=<id>` to discover commands for that thread's
workspace and plugin selection. Plugin entries have `kind` and `binding`
set to `extension`, an `origin` and an opaque `registration_id`. A listing
without a thread has no invocable registration identity.

Submit `name`, `args`, `registration_id`, `operation_key` and
`expected_workspace` to `POST /v1/threads/<id>/commands`. Reuse the same
operation key only for the exact same request. A completed retry returns the
stored outcome; a pending or uncertain invocation is never executed again.
`GET /v1/threads/<id>/commands/<operation_key>` reads the result. If a recorded
invocation has lost its worker, lookup settles an explicit uncertain outcome
and recovers any admitted turn without rerunning the callback. `DELETE`
requests cancellation, including cancellation before admission and interruption
of an associated active turn. A stale
registration or changed workspace requires discovering and selecting again.

The Engine admits a returned prompt through its ordinary turn lifecycle with
Runtime provenance. TUI and App present it as attributed plugin input and exclude
it from ordinary human recall, edit and retry. Clients must not resubmit that prompt. Results include the
accepted turn when present and the exact plugin receipt. The native App
uses these routes for its command palette and slash input, preserves edited
drafts and refreshes the catalog after plugin changes and reconnects.

## Execution context

A tool's `execute(input, exec)` gets, in `exec`:

- `signal`, the call's cancellation signal; check it and propagate it to
  asynchronous operations;
- `callId`, which identifies the call, and `args`, its input (also the first
  argument);
- `workspace`, the root path of the workspace of the session that made the
  call, and no other (it is absent only if that path is not valid UTF-8);
- `dataDir`, the plugin's own directory;
- `core`, only while the call runs under the turn's permission gate:
  [`exec.core.call`](#asking-the-core-to-run-a-tool).

A command's handler gets `workspace` (where the user ran it) and `dataDir` in
its invocation beside `args`, `signal` and `commandId`. All of these are
read-only strings (`exec` and the invocation are frozen). Nothing else about the
machine is passed: no home directory, no other workspace, no credential path.
A call id or plugin trust grants no new privileges.

The workspace is where the *call* comes from, so read it per call: one host
serves every session in the Codewhale process, and a tool called from another
workspace sees that one. The host process's working directory is its data
directory, not the caller's workspace; do not use `process.chdir` in this
shared process, and resolve relative paths against `exec.workspace` yourself.
Reading a workspace file is your code's own filesystem access, under the host's
sandbox, not something the core checks per file.

`dataDir` is `~/.codewhale/extension-host/data/plugins/<name>-<id>` for plugins you reviewed,
or `~/.codewhale/extension-host/data-agent/<digest>/plugins/<name>-<id>` for plugins the agent approved
(where `<digest>` is a 128-bit hex digest of the normalized project path), created by
Codewhale (mode 0700 on Unix) before the plugin activates, and the same
directory for every generation and every entry of that plugin, so it keeps
files across restarts and updates. It sits inside the host's one writable
root, which is where the sandbox allows writes. It is not a boundary between
plugins in the same host: they share a process, and one can write into another's directory.
Codewhale never deletes it, including on uninstall.

## Configuration

A user configures a plugin in their own `config.toml`, keyed by the plugin's
manifest name:

```toml
[plugins."hello-extension".config]
greeting = "Howdy"
```

That table is delivered as the second argument of `apply(ctx, config)`
(`{}` when there is none). If the entry module exports a `Config` schema
(`import Schema from '@deepseek-ai/schemastery'`; `export const Config =
Schema.object({ ... })`), the host validates the table against it before
`apply` runs, applies its defaults, and a mismatch fails activation with the
reason, so the plugin only ever sees a config its own schema accepts. Every
entry of a multi-entry plugin gets the same table and checks it against its own
`Config`. [hello.mts](examples/plugins/hello-extension/hello.mts) reads one
such setting.

- It is the user's data, not part of what was reviewed: the user can change
  it without a new trust review, which is why only the user's config can set it
  (a project's `.codewhale/config.toml` cannot).
- Plain TOML values only (a date-time is refused), at most 16 KiB serialized
  and 16 levels deep. A table over a limit fails that plugin's activation with
  the reason, in `/plugin show <name> details`; it is never delivered cut short.
- `/plugin show <name> details` lists the configured keys (not the values) and
  says why a config is refused. `/plugin show <name>` only counts a refused
  config as a problem. Do not put a secret in it: the plugin's code
  reads every value, and so does any other plugin in the shared process.
- Codewhale reads `[plugins]` at start, and again at `/plugin reload` (or any
  plugin command that changes plugins). A plugin whose table changed is revoked
  and activated again as a new generation, with the new values; one whose table
  did not change is left alone. A file that cannot be read keeps the previous
  settings.

## Programmable tool admission

A reviewed native mod may register `ctx.on('tools/pre-execute', async (exec, next) => ...)`. The frozen call view carries `name`, `callId`, `arguments`, `signal`, `workspace`, `mode`, and `model`. It has no session, agent, tool, or approval handle. `next()` returns an abstention; Rust evaluates the remaining listeners and gates.

Return `{kind:'deny', reason}`, `{kind:'ask', reason?}`, `{kind:'revise', input}` (a JSON object), `{kind:'annotate', text}`, or `{kind:'abstain'}`. `undefined` also abstains. DSH-shaped `allow` is an abstention and logs a warning once per owner. A malformed answer, thrown error, timeout, or withdrawn owner fails the call closed. The listener batch has a five-second deadline and observes cancellation through `exec.signal`.

Native hooks run first, then mod listeners in core registration order. Denial always wins; the last accepted input revision wins. Rust re-prepares revised arguments and reruns the existing authority, policy, and approval checks. Input revisions use the existing 32 KiB hook limit; context and reasons use the existing sanitizers. Unloading a fiber removes its listener, and disabling or revoking an owner retires its admitted handles before host teardown. Other workspaces do not receive the call.

This bridge runs on Engine sessions, including model tools, gated code-mode calls, and `exec.core` calls. Sessions an editor drives over ACP (`codewhale serve --acp`) get the same plugin host, under the same `[features]` flags (`extension_host`, `mcp`): reviewed plugin tools (TypeScript and DSH) and the MCP servers configured in Codewhale appear as ACP tool calls and ask through the session's permission setting; Plan stays read-only. When a plugin tool asks the core to run a tool that needs approval (`exec.core`), the editor's permission request is shown on the plugin tool's call and names the nested tool and its input. The ACP server's capabilities say so (`agentCapabilities._meta.codewhale`). Servers an ACP client passes in `mcpServers` and configured shell hooks are not attached. Prepend/global listener ordering, DSH runtime/agent handles, around-execution wrappers, and post-result rewriting are not provided. Native `tool_call_after` remains an observer contract.

## Asking the core to run a tool

A tool can ask the core to run one of the core's tools for it:

```ts
async execute({ path }, exec) {
  if (!exec.core) return { error: 'not run under the turn gate' }
  try {
    const { content, isError, structured } = await exec.core.call('read', { path })
    return { content, isError }
  } catch (error) {
    // error.name === 'CoreCallError'; error.code is 'refused' | 'denied' |
    // 'cancelled' | 'unavailable' | 'failed'
    return { error: error.code, message: error.message }
  }
}
```

The call is planned and approved exactly like a call the model makes: the
allow and deny lists, hooks, Auto-Review, repo law, the worker authority
envelope and the approval card all apply. **You never decide any of that.**
There is no way to approve, to supply a card's text, an argv, a URL or a
ticket. Rust composes the card ("Requested by `extension:<plugin>` from inside
its tool `<tool>`") and decides whether one is shown.

**When `exec.core` exists.** Only when the model called your tool directly and
the turn loop is serving its permission gate for that call. It is absent for a
command, a timer, activation code, and a tool run from inside
`execute_tools` (code mode gives nested tools no gate); the core refuses
a `core/call` from any of them. It also ends with the call: when your `execute`
returns, fails, times out or is cancelled, or your plugin is disabled, or the
host exits, pending core calls are cancelled and a waiting approval card is
withdrawn (recorded as cancelled; an answer given afterwards changes nothing).
Cancelling your `exec.signal` cancels them too, and `call(name, input, {signal})`
can cancel one.

**Refused outright** (`error.code === 'refused'`, nothing runs, no card): every
tool code mode refuses (`execute_tools`, the interpreters, `agent`, `workflow`,
`rlm`, `request_user_input`, interactive shells, sandbox escalation, Computer
Use consent and scripts, MCP sign-in); any plugin tool, yours included (no
recursion); tool search and tool-result retrieval; the memory writer
(`remember`) and tools that change what the session may do or schedule work
(`request_plugin_install`, goals, automations, `send_later`, starting MCP
servers); and **every MCP tool, Computer Use included** (not in v1). Names match
case-insensitively and after the core resolves aliases and after any hook
rewrites the call.

**What prompts.** Every call needs approval except a read-only, workspace-local
tool from a short list (`read`, `read_file`, `list_dir`, `file_search`,
`grep_files`) when nothing else asks for one. Your plugin's own approvals are separate: the user approved your
tool, not what it asks the core to do. Approval keys are scoped to your plugin
build: a grant the user gave the model for a tool never covers your call of it,
and a grant for your call never covers the model's. **Shell and network calls
force a prompt**: a session grant is not consulted. Ask and Full Access
both ask the user every time; explicit session denials still refuse the call.
Under Auto-Review, held plugin calls (whether from `core/call`, broker acts,
or plugin host tools) route to the Auto-Review reviewer with the plugin's
host-minted plugin identity and cannot bypass review via routine tiers,
`auto_review.allow` rules, or typed `allow` rules, while independent typed
`deny`/`ask` rules, hook holds, and safety-floor blocks still apply. Never
refuses them without opening a card. In Full Access every
other call a plugin makes is auto-approved, as it is for the model.
`error.code === 'denied'` is the user's "no": do not retry it.

**Limits**, per invocation: 50 core calls in all, 4 at once, and one approval
card at a time; per host, 256 requests in flight. A host that presents invalid
tickets in a burst is ended as a protocol violation. Your `tool/call` deadline
(120 s) stops while a core call waits on an approval card. The result is the
tool's text (`content`) and, when it was JSON, the parsed value
(`structured`); a long one is cut with a note, and images are dropped. What your
tool asked the core to run is recorded (bounded) in your tool result's
`core_calls` metadata, with each call's decision and outcome.

## Host services

A host service is something the core does for a plugin beyond running a
core tool: workspace files and commands, the model provider, network requests,
settings, the plugin catalog, terminal sessions and remote pairing. Each is
served by the core, never by the host process, and each is off until a review
grants it. This version of Codewhale offers every service except attachments.
The core serves one only during a live tool call by a plugin whose review
granted it, so no service is available while a plugin activates.

**Asking.** Name the services in the manifest. A name outside this list fails
validation.

```toml
[capabilities]
host_services = ["network"]
```

(In a `plugin.json` bundle: `extensions["net.codewhale"].capabilities.host_services`.)
For an imported DeepSeek Harness package the importer writes this list from the
package's own `inject` declarations. What a bundle asks for is part of its
capability hash, so changing the list needs a new review.

**Granting.** Only a review grants a service, and only when the review showed
it: the review lists each service in plain words, the reviewed plugins that
already hold it, and any plugin that is turned on without it. Approval is bound
to exactly that list. If it changed between showing and approving, the approval
is refused and nothing is recorded. A review that did not show the services
(`/plugin trust` today) records trust and grants none. A review recorded before
this feature holds no grant.

**Who approved.** Every review records its approver, and every place that shows
a plugin's trust shows it:

| Approver | How it happens | Reach |
| --- | --- | --- |
| You | the Plugins page, `/plugin trust`, an approval card, or the prompt of `codewhale plugins trust` in your terminal | every project |
| The agent, in Full Access or Auto-Review | the agent's plugin tool, bound to the token of the review composed for that call and to the thread, turn and tool call that made it | only the project named in the record |
| The agent, from a shell command | `codewhale plugins trust … --yes` run by a process that carries the agent's mark | only the project named in the record |
| The command line | `codewhale plugins trust … --yes` without the mark: no review was shown there, so it grants no service | every project |

The agent's mark is `CODEWHALE_AGENT_PROJECT`, which Codewhale sets to the
session's project on every command the agent runs (shell, persistent terminal,
verifier and test runs, the Python kernel, MCP servers it starts), whatever the sandbox or
permission mode; under Auto-Review, shell and verifier runs also set
`CODEWHALE_AGENT_POSTURE=auto_review` together with `CODEWHALE_AGENT_THREAD_ID`,
`CODEWHALE_AGENT_TURN_ID`, and `CODEWHALE_AGENT_TOOL_CALL_ID` so `plugins trust`
and `plugins enable` record the agent in Auto-Review rather than `CommandLine`.
Hooks, MCP servers from your configuration and the terminal
app's `/plugin trust` carry no mark. With it, the command records the agent, even for a prompt
answered through a terminal, and trusts only a plugin installed from a folder
inside that project (the bundle's `.installed-from` record). It is a label, not
a lock: in Full Access the agent could remove it, and the record then says "the
command line". The `--review-token` that the command
takes is the bundle review token (`<content-hash>.<capability-hash>`), not the
host-service review token: an unmarked trust passes no host-service token, and
a marked one passes the token of the review composed for the agent.
A plugin the agent approved is active only in the project its record names,
and runs in an agent host process of its own for that project, apart from the
plugins you reviewed. When you review it, it moves into the reviewed host process
and its data folder moves with it; if a data folder for it is already there, the
move is refused and the plugin stays off until you resolve it. Your own review
replaces the agent's record. Who
turned a plugin on is recorded the same way, separately from who approved it.
The agent never approves a built-in plugin, never replaces a review that holds
for every project (yours, the command line's, or one from an earlier version)
or one the agent of another project made, and never approves a project plugin
whose folder resolves outside the project.
It turns on only a plugin whose record it made for this project. Everything
else is left to you.

**One process, one rule.** Plugins in the same host process cannot be
isolated from each other inside it. Plugins you reviewed share one host process;
plugins the agent approved share a separate host process per project. A service
is therefore given to a tool call only while every plugin loaded in that cohort's
process holds the same grant. The rule, and the list of plugins a review says a
service is shared with, cover only plugins in the same cohort: the plugins you
reviewed are counted together, and plugins in an agent cohort are counted only
within their project's host. If one
does not, the service is off for all of them, and the host diagnostics name the
plugin without it. Code that was loaded cannot be unloaded, so after a
plugin is turned off, changed or fails, every service stays off until the
host process has restarted, which Codewhale does by itself once the host is
idle.

**Using a service.** A grant says a plugin may ask; the session's permission
mode decides each act, like any other action the agent takes. An act that
changes something or reaches outside the session is asked through the normal
approval card in Ask and Accept Edits, judged by the reviewer model in
Auto-Review, run in Full Access, denied in Never, and refused in Plan. In a
sub-agent such an act is never delegated with the sub-agent's file writes: it
needs that same decision, and the sub-agent's shell permission, plus write
permission for a change or network permission for a reach. A read runs without
a card. Acts a service makes through a core tool (a file read, a terminal
command) pass that tool's own gate instead. When the tool call ends, every act,
allowed or not, is recorded in the result's `core_calls` metadata under
`broker_acts` (the first 50, with the total). A tool call that fails after
making an act returns a failed result with the error text and that record. Acts
count toward the tool call's one limit of 50 nested calls, shared with its
`core/call`s, and at most four wait on the gate at once; a further act waits
for a slot. The `plugins` service is never granted by a review: only
Codewhale's own built-in creator module holds it, and only for the session's
own agent, not a sub-agent.

**What a refused call receives.** `REFUSED` with `data.dsh_refusal`:
`not_granted` (the same answer whether your own review lacks the service or
another plugin's does), `limit` (this tool call used up its calls to that
service), `ticket_refused`, `cancelled`, or the service's own typed refusal.
Turning a plugin off, revoking it or reviewing it again withdraws its grant
at once: a call already running is dropped and its answer withheld.

Known limits: a grant is all of what the review showed or none of it; there is
no per-service choice inside one review. The review record is protected by its
private directory, not by a signature: another program running as you, outside
the sandbox, can write it, as it can write trust itself. A change made by
another Codewhale process reaches a running call within about 50 ms; a side
effect a service completes inside that window is not undone.

## Lifecycle, diagnostics and restarts

Use `/plugin show <name> details` for that plugin's owner state with any failure
reason, live tool names and up to 20 recent retained diagnostic messages.
`/plugin show <name>` has the state and tool names only, and counts a failed or
faulted plugin as a problem. The host retains a bounded 64-entry
shared diagnostic ring; this view is not a persistent per-plugin log. Warnings,
errors, activation/refusal/fault messages and teardown outcomes are attributed
to the plugin when known. Display text is escaped. `/plugin list` includes
overall host health and bounded diagnostics.

Do not block the event loop. Heartbeats mark an unanswered host Unresponsive
after 3 seconds and kill it after 10 seconds. Unexpected exits restart with a
short backoff; the third crash within 5 minutes stops automatic recovery.
Opening another engine does not reset that budget. Explicit plugin changes or
reload retry deliberately. Launch failures also allow a newly attached engine
to retry after a one-minute cooldown.

Recovery verifies current attachments and persisted trust again, then creates
fresh owner tokens and tool handles. Outstanding calls fail and are never
replayed; failed/faulted receipts remain suppressed until explicit retry or
changed authority. Two dirty teardowns within 10 minutes request maintenance
when active calls finish. This restart preserves the unexpected-crash budget.
Dispose within 2 seconds and avoid leaving background work behind.

## Sandbox

Trust is not a complete security boundary. Native plugins reviewed by a person
share one process and data-access cohort, while agent-approved plugins run in their
own host process per project with data isolated under `data-agent/<digest>`.
Plugins within the same host process can interfere with each other; owner labels and
JavaScript method locks do not isolate mutually untrusted plugins in the same process.

Native hosts use a positive filesystem-read policy on macOS Seatbelt and
Linux bubblewrap (`/usr/bin/bwrap`). Grants cover the selected runtime and
required system files, the host bundle, Core-managed reviewed snapshot stores,
and the Native data/private temporary directories. Ordinary workspace files,
including project `.env` files, are outside those grants. Child processes
inherit the same boundary. Direct network access is denied; writes stay in
the Native data and private temporary directories. The general shell profile's
Cargo, npm and Darwin cache write grants do not apply to this Native profile.

Snapshot-store grants include other reviewed snapshots in the shared Native
cohort, not just the currently selected entry. They do not grant repository
access. A plugin that directly runs `git` over the user's project therefore
needs a separately scoped operation bridge before it can work in this profile.

Native plugins require a verified OS wrapper at each launch. On Linux,
missing bwrap or a failed namespace probe refuses Native activation and reports
the concrete error. Windows uses the existing LPAC filesystem/network wrapper
and refuses Native activation when that wrapper cannot be established. Source
support is not evidence of platform or bundled-artifact qualification. The pinned Builtin tier retains
an explicitly diagnosed unsandboxed exception; every effect still requires
Rust operation tickets. That exception does not qualify Native plugins or
the mandatory-host/default-runtime cutover. Planning creates the sibling
Builtin data directory before masking it for Native launch. Review the
[host limits](#limits) before enabling
third-party code.

## Limits

The host process has a 1 GiB memory cap. On Linux it is `RLIMIT_DATA` (or a
lower hard limit Codewhale itself inherited) and on Windows the Job Object's
per-process limit, so an allocation past it fails; both also apply to each
process a plugin starts. Those two have been tested with a Node host only.
On macOS the Bun host applies a jetsam limit to itself before any plugin
loads, and the kernel kills it past the cap; processes it starts are not
covered. A Node host on macOS has no kernel limit: Codewhale checks its
resident size at each 3-second heartbeat and kills it past the cap. Under Node
the JavaScript heap is also limited to 256 MiB. The host has a
32 MiB frame limit, 256 in-flight request
limit (plus a reserved heartbeat), 128 tools per owner and 1024 per host, and
64 commands per owner and 256 per host. One tool call may make 50 core tool
calls in all, counting those a host service makes for it, and 50 calls to each
host service. Eight invalid tickets in a minute end the host process for every
plugin in it; a ticket whose tool call ended in the last 10 seconds is
refused without counting. Tool
descriptions are at most 4 KiB and schemas 64 KiB. Tool calls have a 120-second
deadline and commands a 30-second one. The feature stays Experimental and off by default; local fixture
tests do not establish sandbox parity, provider behavior or release readiness.
