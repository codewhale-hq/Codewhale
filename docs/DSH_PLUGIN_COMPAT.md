# DeepSeek Harness Plugin Compatibility

Codewhale runs reviewed DeepSeek Harness (DSH) plugins in its experimental
Native plugin host ([EXTENSIONS.md](EXTENSIONS.md)). Install accepts bundles for
DSH **0.2.1-rc.5** and **0.2.2-rc.1..rc.5**, listed as `supported_dsh_versions`
in `crates/engine/extension-host/src/dsh/compatibility.json`. The host itself runs
Cordis **4.3.0** and also understands the DSH **0.4.0-rc.2** plugin API
([below](#dsh-04-plugins)).
The Rust Engine keeps turns, sessions, approvals, credentials and receipts; a
DSH service is offered only where it maps onto one of those existing owners.
Everything else is refused by name when the plugin activates, never faked.

This page is the equivalence checklist. "Verified" names the check that was
run against the commit that landed the behavior. It is not a release
qualification, and hosted CI, Linux and Windows runs are listed separately.

For the separate launcher that runs your own installed `dsh`, see
[DeepSeek Harness integration](INTEGRATIONS_DSH.md). Which published DSH
packages activate unmodified, and what each of the others is missing, is in
[DSH compatibility](DSH_COMPATIBILITY.md): most published packages do not
activate in this version.

## Packages, review and trust

| DSH behavior | In Codewhale | Status |
| --- | --- | --- |
| Install a bundle package (`dsh.bundle.patch`, Cordis patch YAML) | `/plugin import dsh`, `POST /v1/apps/plugins/import/dsh/preview`, then install with the previewed content hash | Verified on macOS over the Runtime API |
| A new plugin does nothing until reviewed | installed disabled and untrusted; trust needs the review token; enable is separate | Verified on macOS over the Runtime API |
| Trust covers the bytes and the compatibility table | changing either invalidates earlier trust | Verified by focused Engine tests |
| Bytes changed after review | install refused with a 409 conflict, nothing installed | Verified by focused Engine tests (`17ebeb5f61`) |
| Update and rollback walkthrough | existing update/revoke/remove paths | Not verified |
| Desktop app preview → install → trust → enable | App plugin settings | Built and verified for bundled Agent Teams |

## What a plugin may inject, and what it may never provide

Compatibility table version 3 separates injectable services by their source
and keeps the authority refusal list separate:

- `provided_services` groups what a plugin may **inject** under `dsh`,
  `cordis` and `codewhale`. `HostRoot` in
  `crates/engine/extension-host/src/root.ts` admits the union of those groups
  and fails activation for any other injected name.
- `refused_services` is what a plugin may **not provide** — the Codewhale core
  owns that authority. The root reflection wrapper refuses a plugin that
  calls `provide` for one of those names. The single exception is the host's own
  shim of that name, provided once by the root itself.

So `tools` is injectable and unprovidable: a plugin uses the Engine's tool
registry through the host shim and can never install a second one. `events`,
`logger`, `reflect` and `registry` are Cordis framework built-ins supplied by
the host root rather than Codewhale shims. `loader` maps to the reviewed loader
and is injectable inside reviewed compositions without being advertised as
a root service. `prompt`, `avatars`, `mcp` and `shellHooks` are Codewhale
compatibility services, not services declared by DSH. This reclassification
keeps the same injectable names. Its changed table digest requires fresh
Native review and trust for previously reviewed plugins.

The host reuses loader 1.3.0, include 1.3.0 and group 1.3.0 from
`dsh-v0.4.0-rc.2` while keeping reviewed module imports and non-writing
composition: tree mutations report through `commit(change)`, which a reviewed
composition ignores, and the vendored tree has no import path of its own. The
`dsh-tools` definition excerpt is taken from 0.4.0-rc.2. In
`compatibility.json` v3, grant-gated brokered host services add `remote` and
`workspace` under `codewhale` and `llm`, `credentials`, `settings`,
`pluginManager`, `deepseekAccount`, and `terminal` under `dsh`; `row_bridges`
include the 9 `"host-spine"` bridges (`@deepseek-ai/dsh-storage`,
`@deepseek-ai/dsh-storage-json`, `@deepseek-ai/dsh-storage-domain`,
`@deepseek-ai/dsh-workspace`, `@deepseek-ai/dsh-code-runtime-worker-thread`,
`@deepseek-ai/dsh-tool-subagent/model-selection-settings`,
`@deepseek-ai/dsh-agent-preset-registry`, `@deepseek-ai/dsh-cordis-host-runner`,
and `@deepseek-ai/dsh-host-webserver`). DSH package conversion uses a
`16,384`-file / `256 MiB` bundle budget, normalizes package metadata for
validation, treats `@deepseek-ai/dsh-agent-presets` rows as inert alongside
executable composition rows, and stages reviewed `registry.npmjs.org`
transitive server dependencies when network policy allows (`registry.npmjs.org`
in `allow` under `[network]` in `config.toml`, or `/network allow
registry.npmjs.org` in the terminal UI); the review lists every package it
fetched. The changed table
digest requires fresh Native review and trust. The legacy preset adapter remains
explicitly pinned to `0d1f5000`; its replacement upstream runtime packages
are not adopted. Node support remains `^22.19.0 || >=24.0.0`, and Bun remains
`>=1.4.0`. rc.1 is a prerelease. Earlier rc.5 receipts are not evidence for
this target, and local checks of this upgrade do not repeat the live
walkthroughs below.

## DSH 0.4 plugins

The host can run a DSH 0.2 plugin and a DSH 0.4 plugin in one session, but
install still refuses a bundle that supports only DSH 0.4. Focused plugin-host
tests cover the behavior in this table; no published 0.4 package has been run.

| DSH 0.4 API | In Codewhale |
| --- | --- |
| `ctx.root`, `ctx.on(name, fn, true)`, `Service.resolveConfig` from DSH 0.2 | still work beside the 0.4 forms |
| `timer` and `std:timer` | a timer that a composition provides under either name answers to both |
| `defineTool({ guidance })` | a prompt section for each section name; the Engine ignores `order` and `retirement` |
| `host`, `resolveHost` | tools run on this machine; a call whose `resolveHost` names another one is refused before the tool runs |
| `timeoutMs` | the call fails when the time is up, and `exec.signal` aborts |
| `startActivation` with the flat 0.4 request, and `name` | accepted beside the 0.2 `request` object; `cwd` and `agentPreset` are refused |
| `agents.create` | a child of the live calling agent that starts when it gets its first message and ends with the tool call; `meta` must match the caller |
| `workspace/session-stop` | fires for the plugin's own child agents, with `sessionIds` and the 0.2 `sessionId` |
| `workspaceRegistry.environments`, `defaultEnvironmentId` | read-only; `createdAt` and `updatedAt` are absent |
| `agent/request-finish` | accepted with a warning and never called, like `agent/request-error`; the Engine decides retries |
| route `auth` | enforced; see below |
| `webserver/authorize`, `webserver/request`, `webserver/upgrade` listeners | refused, because they would never run |

A route without `auth` is `'required'`. `'deny'`, an unknown value, and a
selector that throws or returns anything else answer 403 without calling the
handler. Every other route needs a loopback host and refuses cross-site
requests, including `'anonymous'` ones. The Runtime API already accepts plugin
route calls only from loopback and only with a current review revision. It does
not pass `Host`, `Origin` or `Sec-Fetch-Site` on to the plugin host, so there
the Runtime API does that part of the check. `connection.fetch.register` refuses
`requestBody: 'streaming'`, and `connection.rpc.handle` refuses options other
than `auth`.

For `@deepseek-ai/dsh-mcp-client` rows, `startupTimeoutMs` becomes the connect
timeout. `closeTimeoutMs`, `expandTemplates`, `reconnect` and `toolLoading` are
accepted only at their DSH defaults, and `maxInstructionBytes` only from 4096,
which is the Engine's own limit. `oauth` is refused; sign in to the server
through Codewhale.

## Headless services

| DSH service | In Codewhale | Status |
| --- | --- | --- |
| `tools.register` | Engine tool registry; input and output checked against the declared schema; every call goes through an approval card | Verified on macOS over the Runtime API |
| Plugin tools on the **first** turn | the first tool build waits up to 10 s for the plugin host to finish loading | Verified on macOS over the Runtime API (`25225ef051`); before the fix, `tool_search` could not find the tool on turn one |
| `commands.register` | thread-scoped Runtime commands with replay-safe operation keys; a command may submit one text prompt with plugin attribution. A collision with a built-in receives a plugin-specific name and does not replace the built-in. | Existing command path verified; namespaced collision fallback requires the focused current-source check |
| `sessions.flush(exec.agent.session)` | Engine captures the conversation so far and waits for the Runtime, terminal or `exec` store to confirm the save | Verified on macOS over the Runtime API, including reload after an Engine restart (`17ebeb5f61`); other `sessions` methods refused |
| `userQuestions.ask` | the Engine's own question flow; answers are typed (choice, your own text, or skipped) | Verified on macOS over the Runtime API (`fff5a476f9`); `wait` and timed asks refused |
| `storage`, `skills` | DSH-shaped adapters to Engine-owned services | Supported subset; full API inventory not qualified |
| `prompt`, `avatars`, `mcp`, `shellHooks` | Codewhale compatibility services | Not upstream DSH service declarations |
| `logger`, `events`, `reflect`, `registry` | Cordis framework built-ins | Supplied by the shared root |
| Tool definition `deferLoading` | boolean presentation hint accepted without changing Engine loading policy | `when` and execution/authority fields remain refused |
| `subagents.getProvider('spawn')`, `subagents.startActivation`, caller delivery, `result`, `dispose` | the existing sub-agent manager, through the same approval planning as the model's `agent` tool | Verified on Linux over the Runtime API: the child start raised its own approval card, the child's request carried the persona and lacked the denied tools, and the result came back to the plugin; see the mapping below |
| `subagents.start` (older DSH form) | refused | Not implemented |
| `tools.get(name, agent)` | read-only lookup in the calling tool's catalog | Verified with the child-agent probe |
| `tools.restrict` outside a child's `agent/created` handler | absent: the root `tools` service has no `restrict` method, so a call fails as not a function | Not implemented |
| `tools.guard` | deny-only tool guard on `tools/pre-execute`; accepts a non-empty string or `{ kind?: 'deny', reason }`, never auto-approves; `agent.ctx.tools.guard` remains refused | Verified by focused plugin-host tests (`dsh-compat-022.test.mjs`) |
| Other upstream `ToolsService` methods (`view`, `executable`, `resolve`, `definitions`, `schemas`, `setExecutor`, `selectExecutor`, `execute`, `checkGuards`) | absent, so plugins that test for them can carry on without them; a plugin that calls one fails activation as not a function | Not implemented |
| `subagents.getProvider('fork')` | supported (`inheritsParentContext: true`, `capabilities.depthLimit: true`); command `invocation.agent.session` remains not provided | Verified by focused plugin-host tests (`dsh-compat-022.test.mjs`) |
| `@deepseek-ai/dsh-error` | module singleton exporting the unified `HarnessError` shared with `@deepseek-ai/dsh-llm`, `@deepseek-ai/dsh-tools`, and `AttachmentError` | Verified by focused plugin-host tests (`dsh-compat-022.test.mjs`) |
| `agents`, `systemPrompt` | injectable so plugins that name them activate; `agents` offers `create` inside a root tool call and `systemPrompt` methods refuse outside a child's `agent/created` context | Verified with the child-agent probe |
| `llm`, `credentials` | grant-gated brokered host services in `compatibility.json` v3 | Grant-gated brokered |
| `sessionPersistence`, `storageDomain`, `invariants`, `permissionPresets` | read-only / owner-scoped `0.10.5` P1/P2 host services (bounded JSON-serializable `storageDomain` values at 64 KiB, 64-entry per-owner `invariants` cap, fail-closed on mutating/escalation paths; all 4 in `refused_services` so plugins cannot override them) | Verified by focused plugin-host tests (`e42ec6f09f0`, `e5571935a95`) |
| `@deepseek-ai/dsh-agent`, `@deepseek-ai/dsh-app-boot` | `0.10.5` P1/P2 module singletons (`assembleContextFor`, `installModelSelection`, `getDshRuntimeVersion`; fail-closed `loadProfileDirectory`, `resolveBundleDir`, `createRuntimeResolution`) | Verified by focused plugin-host tests (`e42ec6f09f0`) |
| `agentPresets`, `agentDefaultModel`, `sessionProjections`, `workspaceRegistry`, `typertGateway`, `web` | `0.10.5` read-only/scoped adapters plus pure-API module exports (`ReasoningEffortId`, `deriveEventMessage`, `KNOWN_SESSION_EVENT_TYPES`, `credentialRef`, `settingsNamespace`, `resolveDshHome`, `writeFileAtomic`, `Remote`, `TypertRemoteService`) | Verified by focused plugin-host tests and `0.10.5` 36-tarball cold-activate survey (15/36 pass) |
| `approval`, `fs`, `subprocess` | refused by design until each maps to Engine authority | Not implemented |
| Rich or media tool output | dropped | Not implemented |
| Git review scopes | Bounded `execFile` metadata requests use the Engine Git tool and its approval path; the Native host still cannot read the repository directly | Current-source qualification pending |

## Surfaces walked through live

The same DSH-format probe plugin (a tool that saves the session and asks one
question, plus two commands), run against a local fake model provider on
macOS with no account or spend, plus the `0.10.5` loopback `codewhale web`
dist check (`6f093967ae3`):

| Surface | What was seen | Status |
| --- | --- | --- |
| Runtime API | preview → exact-hash install → review → trust → enable; first-turn tool; approval; question answered through `POST /v1/user-input`; command result; plus `0.10.5` pinned 33-row lifecycle (`13` full local lifecycle pass, `3` pinned `BLOCKED`, `17` npm-approval gated) | Verified |
| `codewhale web` (`CODEWHALE_WEB_DIST`) | `GET /` HTTP 200 (byte-for-byte match with `codewhale-app/apps/web/dist/index.html`) and `GET /v1/apps/plugins` HTTP 200 on loopback (`6f093967ae3`) | Verified |
| `codewhale exec --auto` | first-turn tool runs and saves the session; the plugin's question is refused with `NO_PROVIDER` because no person is present to answer | Verified |
| Desktop app | the tool's approval card; the plugin's question rendered as a native card (option descriptions, your own answer, Skip, Send answers); the answer reaches the plugin; `/probe-count` in the command palette with plugin attribution | Verified (plugin installed through the Runtime API, not the app's own settings flow) |
| Terminal UI (interactive) | — | Not walked through; its question and approval code is covered by focused tests only |

## Child agents: mapping

DSH child agents are not a second agent system. Each DSH call below is a thin
adapter onto Codewhale's existing sub-agent manager and the one turn loop,
inside the parent's permission and budget envelope. The host `subagents` shim
calls three Engine methods (`subagent/start`, `subagent/result`,
`subagent/dispose`), each bound to the live tool invocation's ticket. The
start goes through the turn loop's nested-call gate as a typed `agent` start,
so it gets the same planning, hooks and approval as the model's own `agent`
call.

| DSH call | Codewhale owner | Boundary |
| --- | --- | --- |
| `subagents.getProvider('spawn')` | fixed descriptor for the manager's fresh-context spawn | reports `inheritsParentContext: false`; no other providers |
| `subagents.startActivation({ provider: 'spawn', childId, request: { parent, prompt, agentOptions }, signal, delivery })` | the sub-agent manager's prepare step, then commit, with the existing origin, depth, write-scope and route admission | `parent` must be the exact live invocation agent; a requested model must be a route the parent may already use |
| `subagents.start('spawn', { persona, toolFilter, prompt })` (older DSH) | not provided | refused |
| `ctx.on('agent/created')` | a view of the prepared child, raised between prepare and commit | not a source of truth; anything a handler does there only adds to the commit configuration |
| `agent.ctx.systemPrompt.section({ name: PERSONA_PREFIX_SECTION, … })` | the child's frozen activation persona, inserted once into its own system prompt and recorded in the child's launch manifest | added to the child's prompt, never replacing core policy or another agent's prompt; other section names refused; at most 32 KiB |
| `agent.ctx.tools.restrict({ deny })`, `toolFilter.deny` | denied tools merged into the child's inherited tool limit | can only narrow |
| `ctx.tools.get(name, parent)` | lookup in the parent's effective tool catalog | read-only |
| `activation.result` | the manager's settled result and the child's full transcript output, checked against its recorded hash | fails when the output cannot be captured; never reads a truncated checkpoint as complete |
| `activation.dispose()`, `signal` | the manager's exact-run disposal and cancellation, including the run's own descendants | waits for the child to stop; reports uncertainty instead of success |
| `delivery: 'caller'` | caller delivery: the result goes to the plugin, not into the parent model's inbox | completion events and usage are still recorded |

Known limits: only the `spawn` provider exists; the child always starts with a
fresh context; a requested model must be one the parent may already use; only
text output blocks reach the plugin (others are counted in a diagnostic); and
the `agent/created` hook fires only for children the same plugin starts.

## Plugin UI (`dsh.client`)

An imported DSH plugin's client UI is served, on the seats the Engine admits.
The importer retains the reviewed client closure; at serve time the Engine
re-verifies it byte for byte against the reviewed hashes, maps each declared
slot key to a seat, and loads one Engine-generated bootstrap built from those
bytes. A native client is admitted only on `customize.plugins.detail`. In `0.10.5`,
`DSH_FRAME_MODULES` admits `@deepseek-ai/dsh-settings`,
`@deepseek-ai/dsh-tools`, and `@deepseek-ai/dsh-credentials`, and
`DSH_SEAT_TABLE` is synced to 41 entries matching desktop `DSH_SLOT_ALIASES`
(`5cdf092bc77`). A slot key with no seat answers `plugin_ui_seat_unsupported`; several keys on one seat
need the caller to name one (`plugin_ui_dsh_slot_required`). A closure that needs
a host module the frame does not provide, uses ES module syntax or is not valid
JSON answers `plugin_ui_unsupported`. Code Review 1.0.8's client decorates
global command candidates through DSH services that the current detail-slot
renderer does not provide, so it is not qualified.
The route that forwards a client's requests to a plugin web server is served
by the Engine (`plugin_route_bridge` in
`crates/app-server/src/runtime_api/plugins.rs`, dispatching through
`dispatch_plugin_route`). It answers `plugin_route_not_found` when the plugin
registered no handler for the path. Bundled Agent Teams (`0.1.29`) serves its
panel routes and state endpoint (`200`) once activated.

The selected Electron host's reviewed asset transport and isolated frame do
not establish compatibility with those services. Its real network containment
and revocation still need qualification. An earlier macOS WebKit probe found
WebRTC traffic despite content rules, CSP, an opaque sandboxed frame and a
restrictive Permissions-Policy; that historical result does not qualify the
current Electron/Chromium host.

## Host services and grants

DSH services that need the core to act for a plugin (`llm`, `credentials`,
`settings`, `terminal`, `remote`, the plugin catalog, workspace files) are
brokered: the Rust core serves them, and only for a plugin whose review granted
them. See [Host services](EXTENSIONS.md#host-services).

| Behavior | Status |
| --- | --- |
| A service is granted only by a review that showed it, recorded with who approved | Verified by focused plugin and Engine tests on Linux |
| A review recorded before grants existed, or an altered or unreadable record | Grants nothing; verified by focused tests |
| Plugins share one process: a service is given only while every loaded plugin holds the same grant | Verified by focused Engine tests |
| Turned off, revoked or reviewed again | Grant withdrawn at once, including a call in flight; verified by focused Engine tests |
| Services offered by this build | Grant-gated host services (`workspace`, `llm`, `credentials`, `settings`, `pluginManager`, `deepseekAccount`, `terminal`, `remote`) and reviewed compatibility adapters |
| Reasoning-translation bridge (`cot-translation`, anonymous Bing/Google over network broker) | Bridge built and verified with mocked broker responses; not offered in this build (paid DeepSeek routes unavailable) |
| `attachments` (`validate`, `save`, `read`, `read_request`, `imageLimits`, single-image tool-result projection) | Built and verified by focused Engine, adapter, and consumer-shaped real-host fixture tests on Linux; listed in `provided_services` of `crates/plugins/assets/dsh-compatibility.json` |
| `settings.describe()` | outside a live tool call holding a settings grant it returns the read-only host `locale` descriptor (as a thenable array); inside one it returns a Promise of the plugin's own namespace alongside the read-only `locale` descriptor | Verified by focused plugin-host tests |
| A real plugin using a granted service end to end | Not verified |

## Containment

| Behavior | Status |
| --- | --- |
| Native tier runs only under an OS sandbox (Seatbelt, bubblewrap, LPAC) | Verified on macOS with the compiled host (`17ebeb5f61`) |
| Plugins in the Native tier are isolated from each other | No: they share one trusted host process |
| Detached descendants on macOS | Can outlive the host; they keep the sandbox |
| Windows, current source | Not verified |

## Published plugins

`@michengai/dsh-code-review` 1.0.3 injects `commands`, `subagents`, `agents`,
`tools`, `systemPrompt`, `sessions` and `userQuestions`. Its `review` command
collides with Codewhale's built-in command; the plugin command is registered
under a plugin-specific name shown in the command catalog. Base-branch and commit selection use a bounded `execFile('git', ...)` adapter.
It translates known metadata queries to `Git` action `review_scope` through a
live `core/call` ticket and the existing approval path. The Engine selects the
workspace, disables hooks, filters, paging and lazy fetch, caps output, and
contains the process under a deadline and cancellation. Other Git commands and
subprocess APIs retain the Native sandbox restrictions. Native v8 requires
re-review before this additional compatibility path is admitted. The
published plugin's end-to-end review flow is not yet qualified with a real
model. Version 1.0.9 activates unmodified in the terminal, and in one terminal
turn against a scripted local model its `dsh_code_review` tool started its
reviewer sub-agent and returned the report ([DSH compatibility](DSH_COMPATIBILITY.md)).

## Reviewed client module map

The CommonJS client bootstrap consumes the import edges recorded by the existing
conversion resolver in `CONVERSION.json`. That report and the source files remain
bound to the staged bundle hash; activation policy v9 invalidates prior native
review receipts. Missing maps require reconversion and review. Each edge names a
file in the reviewed closure or an exact declared host module. Runtime does not
probe paths, read arbitrary disk, or resolve npm dependencies. The existing
revision, file-hash and authority checks still guard bootstrap delivery.

The admitted subset includes root and nested client entries, relative path
normalization and extension/index probes, JSON, CommonJS cycles, and contained
package targets selected by the existing export-condition order. Client exports
select `import`, `default`, then `.`; dependency exports select `import`, `browser`,
`require`, then `default`. These are resolver priorities, not general Node export
semantics. The existing resolver's `main`/subpath fallback is unchanged.

Known limitations: ESM execution and dynamic `import()` are unsupported. Computed
module requests are rejected by the conservative source scan; any request absent
from the admitted map fails at runtime. The scan is not a general JavaScript
parser. Host module declarations do not grant broker/tool/UI permissions. Linked
dependency directories and ordinary symlinks are rejected; contained dependency
file links are skipped and are not loadable aliases. This is not general symlink
or arbitrary npm compatibility. Revocation prevents subsequent asset/host calls;
it does not erase JavaScript already delivered to a frame.

### Pending installed qualification

This Engine-only change does not establish installed compatibility.

- **Engine receipt:** record exact installed Engine SHA and activation policy; install a
  fixture, review and enable it, invoke its actual command/tool, then revoke and
  capture denied subsequent calls. Include root/nested imports, cycles, JSON,
  contained export conditions, boundary refusals, changed bundle digest and
  unsupported dynamic requests. Record each result and any skipped case.
- **App receipt:** additionally record exact installed App SHA; mount and use the
  fixture panel through the App, verify its imports and declared host modules,
  then capture post-revocation UI asset and bridge denials. A Node bootstrap test
  or a visible panel entry alone does not prove this journey.

No installed Engine/App run, provider inference, upload or publication is part of
this local fixture qualification.
