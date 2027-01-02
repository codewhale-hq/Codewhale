# DeepSeek Harness Plugin Compatibility

Codewhale runs reviewed DeepSeek Harness (DSH) plugins in its experimental
Native plugin host ([EXTENSIONS.md](EXTENSIONS.md)). The target is DSH
**0.4.0-rc.1** with Cordis **4.3.0**. Packages built for **0.2.1-rc.5** and
**0.2.2-rc.1..rc.5** are accepted too. `target_dsh_version` and
`supported_dsh_versions` in
`crates/engine/extension-host/src/dsh/compatibility.json` are the one place
both the importer and the host read.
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

The compatibility table separates injectable services by their source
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

### Shared modules

The host bundles the published DSH 0.4.0-rc.1 libraries listed in
`host_modules` of `compatibility.json`, together with Cordis 4.3.0,
schemastery 3.21.0, cosmokit 1.11.0 and loader, include and group 1.3.0. A
plugin that imports one of them gets the host's copy, whatever its own
`node_modules` holds. These calls are replaced rather than passed through:

- `dsh-home-paths` and `dsh-atomic-write` resolve inside the plugin's own data
  folder and refuse a path or link that leaves it.
- `dsh-app-boot` answers the DSH version and refuses profile loading.
- `dsh-user-approval`'s `setApprovalPolicy` is refused: Codewhale decides what
  needs approval.

These replacements steer well-behaved packages. The boundary for a hostile one
is the operating system sandbox described under [Containment](#containment);
the plugin tier does not start without it.

Any other `@deepseek-ai/dsh-*` package loads only from the plugin's own
reviewed files. A package fails with the name of a library that neither has.

For packages built for 0.2.x the host keeps `ctx.root`, the boolean third
argument of `ctx.on`, the `/brand` and `dsh-session/surface` subpaths, and the
exports that later versions dropped where they are plain helpers. No longer
available from the earlier line: `entryListSchema` of
`cordis-plugin-include`, which belonged to a YAML parser the include package
has replaced. The session store classes and the profile functions of
`dsh-app-boot` were not available before either.

### npm dependencies

The importer fetches the npm packages a bundle declares and imports, when the
network policy allows `registry.npmjs.org` (`allow` under `[network]` in
`config.toml`, or `/network allow registry.npmjs.org` in the terminal UI). It
checks each tarball against the registry's sha512 digest, runs no install
script, drops native addons, and stores the files in the reviewed snapshot.
The review names up to 40 of them, and `CONVERSION.json` records every one with
its version and digest. Nothing is fetched when the plugin runs. `CODEWHALE_PLUGIN_NPM_CACHE`
may name a folder of earlier registry answers for a machine without registry
access. The tarball digest is checked there too, but the digest itself comes
from the folder, so name only a folder that you control.

### Plugins that run in part

A composition row that cannot start is stopped, named with its reason in the
plugin's detail, and left out; the other rows keep running. A plugin fails when
no row runs, or when any row tries to provide a service the core owns.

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
| `agents`, `systemPrompt` | injectable so plugins that name them activate; `agents` offers nothing and `systemPrompt` methods refuse outside a child's `agent/created` context | Verified with the child-agent probe |
| `llm`, `credentials` | grant-gated brokered host services in `compatibility.json` | Grant-gated brokered |
| `sessionPersistence`, `storageDomain`, `invariants`, `permissionPresets` | read-only / owner-scoped `0.10.5` P1/P2 host services (bounded JSON-serializable `storageDomain` values at 64 KiB, 64-entry per-owner `invariants` cap, fail-closed on mutating/escalation paths; all 4 in `refused_services` so plugins cannot override them) | Verified by focused plugin-host tests (`e42ec6f09f0`, `e5571935a95`) |
| `@deepseek-ai/dsh-agent`, `@deepseek-ai/dsh-app-boot` | `0.10.5` P1/P2 module singletons (`assembleContextFor`, `installModelSelection`, `getDshRuntimeVersion`; fail-closed `loadProfileDirectory`, `resolveBundleDir`, `createRuntimeResolution`) | Verified by focused plugin-host tests (`e42ec6f09f0`) |
| `agentPresets`, `agentDefaultModel`, `sessionProjections`, `workspaceRegistry`, `typertGateway`, `web` | `0.10.5` read-only/scoped adapters plus pure-API module exports (`ReasoningEffortId`, `deriveEventMessage`, `KNOWN_SESSION_EVENT_TYPES`, `credentialRef`, `settingsNamespace`, `resolveDshHome`, `writeFileAtomic`, `Remote`, `TypertRemoteService`) | Verified by focused plugin-host tests and `0.10.5` 36-tarball cold-activate survey (15/36 pass) |
| `workingDirectory.get`, `host`, `ensure` | Current local session and agent only. Directory changes and remote hosts are refused. | Host fixture |
| `sandboxPolicy.resolve` | Reports the conservative read-only policy. This grants no authority. | Host fixture |
| `fs.resolve`, `fs.readText` | Separate `fs` grant for complete small text files through the Engine read tool. Targets expire with the invocation. No watches or writes. | Host fixture |
| `subprocess.spawn` | Separate `subprocess` grant for bounded read-only Git metadata queries at the workspace root. Only collected output, no environment overrides or interactive terminal. | Host fixture |
| `mcpManager.register` | An explicit `mcp_manager` grant admits one exact reviewed HTTPS destination for Linear, Notion or Tencent Docs. The Engine handles authentication. `systemPrompt` can add an attributed MCP guidance section. | Host registration fixtures only. No account or connection qualified. |
| `skills.registerProvider` | `/skills-<provider>` lists user-invocable skills. Supply a name to preview the text. The preview never runs a model turn. | Host fixture |
| `approval` | A plugin cannot answer approval requests | Unavailable |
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
`crates/plugins/assets/dsh-slots.json` decides each of the 161 slots DSH
0.4.0-rc.1 publishes. Five earlier aliases still map to seats. One extra
marketplace key, `sidebar.schedule`, needs its own task controls. Of those
167 names, 40 map to seats, 60 are planned and 67 have a reason to decline.
A slot key with no seat answers `plugin_ui_seat_unsupported`. Several keys on one seat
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
| Each service is a separate grant, and a grant given to one plugin reaches no other | Current-source qualification is pending. |
| Turned off, revoked or reviewed again | Grant withdrawn at once, including a call in flight; verified by focused Engine tests |
| Services offered by this build | Grant-gated host services include `workspace`, `llm`, `credentials`, `settings`, `pluginManager`, `deepseekAccount`, `terminal`, `remote`, `attachments`, `fs`, `subprocess` and `mcpManager`. |
| Reasoning-translation bridge (`cot-translation`, anonymous Bing/Google over network broker) | Bridge built and verified with mocked broker responses; not offered in this build (paid DeepSeek routes unavailable) |
| `attachments` (`validate`, `save`, `read`, `read_request`, `imageLimits`, single-image tool-result projection) | Built and verified by focused Engine, adapter, and consumer-shaped real-host fixture tests on Linux; listed in `provided_services` of `crates/plugins/assets/dsh-compatibility.json` |
| `settings.describe()` | outside a live tool call holding a settings grant it returns the read-only host `locale` descriptor (as a thenable array); inside one it returns a Promise of the plugin's own namespace alongside the read-only `locale` descriptor | Verified by focused plugin-host tests |
| A real plugin using a granted service end to end | Not verified |

## Client seat coverage

The [seat catalog](../crates/plugins/assets/dsh-slots.json) records upstream
cardinality, scope, replacement risk and the number of entries in the shipped
composition. Its `renderers` section points to the six mounts in the shared
desktop and web renderer. The `seats` section specifies placement, props,
hooks and cardinality for the five proposed mounts. The client inspection
method `Slots.listSubTree` reports renderer surfaces and only marks seats drawn
when a connected client reports them.

The [package scan](../scripts/dsh-plugin-acceptance/dsh-client-seats.json) counts
literal `slots.register` calls once per bundle. At 0.4.0-rc.1 the 44 survey
packages included 33 client entry files across 29 bundles. Of 50 distinct
registration keys, 25 map to a renderer, 17 need new seats and 8 are declined.
The most requested missing seats were `conversation.hero.options`,
`conversation.input.left` and `conversation.session.panel.environment.row`
(two bundles each). Eleven calls used dynamic arguments. The scan records
those calls and injection requests separately. Static evidence cannot confirm
a registration ran or a panel rendered.

Run these offline checks from the Engine root after preparing the survey
inputs and installing the locked extension host dependencies. The first
command checks the pinned catalog and App mappings. The second inspects
published JavaScript as syntax, including declared first-party patch rows.
Remove `--check` to regenerate after reviewing new keys.

```sh
node crates/engine/extension-host/scripts/gen-dsh-slots.mjs --check --app "$APP"
python3 -BI scripts/dsh-plugin-acceptance/dsh_client_seats.py --check \
  --upstream "$DSH" --app "$APP" --inputs "$INPUTS"
```

## Containment

| Behavior | Status |
| --- | --- |
| Native tier runs only under an OS sandbox (Seatbelt, bubblewrap, LPAC) | Verified on macOS with the compiled host (`17ebeb5f61`) |
| Plugins in the Native tier are isolated from each other | Each runs in its own process and data directory. Current-source qualification is pending. |
| Detached descendants on macOS | Can outlive the host; they keep the sandbox |
| Windows, current source | Not verified |

## Activation at upstream head

Run `python3 -I scripts/dsh-plugin-acceptance/dsh_survey.py head --upstream /path/to/dsh --engine codewhale --engine-kind installed --out /path/to/dsh-activation.json`.
Point `--engine` at the exact binary under test. Use `--engine-kind source-build`
for a local build. The survey reads the mirror's `origin/master` and requires
the matching DSH release tag, published bundle list, and pinned marketplace
packages. Dependency preparation uses the npm registry. Activation runs
offline, one disposable home per package. A trusted local `fetch` directory
can be replayed with `--inputs` if its revision, package list and hashes match.
Older Engines that do not report mandatory per-plugin sandboxing cannot
enable plugins in this run. Client probes require Seatbelt or bubblewrap.

The receipt records the measured binary version and SHA-256, the DSH commit,
release-family upgrade guides and a result for each package. A skipped native
row counts as partial. Client rendering is a separate measurement. This suite
does not change the supported window or qualify third-party accounts.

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
