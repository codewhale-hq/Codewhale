# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `codewhale metrics --roles` shows each Fleet role's token usage and USD/CNY cost when its tasks' receipts link a saved worker session, as `usage from N of M tasks`. A session linked by several tasks counts once, for the first task read, and a currency with an unpriced source stays `unknown`. Thanks [@ruanchaves](https://github.com/ruanchaves) ([#7678](https://github.com/codewhale-hq/Codewhale/pull/7678)).
- `codewhale metrics` text reports now show per-model cache read, cache write, cache hit rate over the reported subset, and reasoning tokens (reporting `unknown` when no source reports a figure). Thanks [@ruanchaves](https://github.com/ruanchaves) ([#7650](https://github.com/codewhale-hq/Codewhale/pull/7650)).
- Codewhale can now encode requests in Gemini's native Generate Content format and decode its streamed replies, including tool calls, thought signatures, usage and stop reasons. This is groundwork: Google routes switch to it in a following change.
- Codewhale now dispatches direct `google` routes and OpenCode Go/Zen `generate-content` models over Gemini's native Generate Content API (`:streamGenerateContent?alt=sse`), including streamed text and thinking, function calling, `thoughtSignature` replay, `x-goog-api-key` / Bearer auth, usage, and error mapping.
- Bundle `@nanmicoder/dsh-agent-teams` 0.1.29 (MIT) as a first-party default plugin enabled by default with an off switch, add owner-scoped `subagent/prompt` delivery, continuable child setup, `agent/pre-step` admission, root `systemPrompt.section` for bundled first-party plugins, and failure `reason` on `/v1/apps/plugins/{selector}/service`.
- Native Fleet workers now support checkpoint revival via `POST /v1/fleet/workers/{worker_id}/revive` (preserving `worker_id` and `runtime_thread_id`, restoring live ledger state, and refusing retired/unprovable workers with `409 Conflict`) and live model/provider hot-switching via `PATCH /v1/fleet/workers/{worker_id}` (`fleet_worker_model_hotswitch`, validating `WorkerModelPool` and route preflight before save, deferring mid-turn switches, and emitting `thread.model_changed`).

### Fixed

- Sending wake-at-safe-boundary Agent Mail over HTTP now always reports the turn it started. Before, the background wake sweeper could claim the same message first, and the sender got `delivering` with no turn. Reviving a Fleet worker right after its turn ends no longer fails with `409 Thread already has an active turn` while the finished turn is still releasing the thread. The browser Runtime client now also accepts `thread.model_changed` events.

## [0.10.5] - 2026-11-30

Codewhale v0.10.5 introduces the unified Agent Board (`/dashboard`), saved Plan Mode artifacts (`/view-plan`), `.codewhale/worktrees.toml` and `/worktree` lifecycle management, Fleet project context and task boards, named OS sandbox profiles with `.codewhale/sandbox.toml`, the `PreCompact` hook, and `codewhale review init`. It also upgrades the TUI with `codewhale-ratatui` 0.2.2 and `codewhale-design` 5.5.0 Obsidian/Porcelain Whale Dark/Light palettes, ships `StepFun step-5` as StepFun's default alongside live `models.dev` catalog updates and `/model` context overrides, expands DeepSeek Harness `0.2.2-rc.5` compatibility, adds external ACP multi-agent selection in `/model`, introduces `codewhale docs-manifest`, streamlines first-run onboarding and `/config` search parity across all 15 TUI locales, serves the shared `codewhale-app` build from `codewhale web`, aligns telemetry disclosures to first-party-only collection, and lands community security and reliability hardening PRs.

### Added

- The `speech` tool can generate audio on the active MiniMax connection's standard `/v1` route. It defaults to `speech-2.8-hd` and WAV, accepts a MiniMax voice ID, and also writes MP3, FLAC or PCM. A provider error shows MiniMax's own message and leaves an existing output file untouched. Text whose WAV, PCM or FLAC audio could pass the 128 MiB response limit (about 3,500 Chinese, Japanese or Korean characters) is refused before it is sent; MP3 allows about four times as much. Thanks [@octo-patch](https://github.com/octo-patch) ([#7675](https://github.com/codewhale-hq/Codewhale/pull/7675)).
- Before the first web search that would go to a third-party search service, an interactive session asks once: choose the provider agents use, or turn search off. The choice is saved as `[search] third_party` (`ask`, `on` or `off`); existing search setups count as on, and unattended runs never ask.
- `agent action=message` now reaches a running worker: the note is applied at the worker's next step without interrupting it, and the receipt says `delivered: "next_step"`. Previously the note sat queued until a later follow-up. A worker whose input channel has closed still gets the note queued.
- `agent action=peek` on one worker now shows its real recent work: the last 12 tool calls with input and result previews and error flags, its latest assistant text, and a work summary with per-tool counts, edit calls and last activity time. Oldest calls are dropped first to fit the peek budget, and a missing or unreadable transcript is reported without failing the peek.
- Inline code paths, directories, and URLs in settled TUI transcript messages link to their workspace-verified targets on hover, plain left-click, double/triple-click selection, and target-aware right-click context menus.
- Added the complete Runtime thread graph (`GET /v1/threads/{id}/graph`, capability `thread_graph`) with recorded `fork`, `spawned`, `coordinates`, and `resumed_from` edges, `child_count` on `/v1/threads/summary`, and honest `"unknown"` reporting for legacy records without recorded edges.
- Local native (`this_computer`) Managed Fleet workers and spawned sub-agents now run as in-process Runtime threads (`NativeFleetExecutor`, capability `fleet_worker_thread_executor`), with `parent_thread_id` linked to the coordinator/parent thread, `"thread"` availability in `GET /v1/fleet/runs/{id}/membership`, and SSH/external ACP/CLI workers preserved on the subprocess path.
- Managed Fleet worker preparation now resolves route, model pool admission, write scope, and tool authority into a typed worker runtime contract behind a launcher seam, keeping existing subprocess execution unchanged.
- Idle worker threads automatically wake on `wake_at_safe_boundary` Agent Mail with bounded delivery retries, and `POST /v1/agent-runs/{id}/followup` and `POST /v1/fleet/workers/{id}/revive` revive stopped or completed workers from checkpoint while keeping their IDs and recording `"continued from checkpoint"` as the turn-input source.
- Live Runtime threads and the terminal `/provider` switch now hot-switch providers and models without restarting the engine or losing conversation history. Invalid targets are refused before saving, mid-turn requests defer cleanly to the next turn boundary, and thread switches emit a `thread.model_changed` status item and event.
- The `speech` tool can generate audio on the active MiniMax connection's standard `/v1` route. It defaults to `speech-2.8-hd` and WAV, accepts a MiniMax voice ID, and also writes MP3, FLAC or PCM. A provider error shows MiniMax's own message and leaves an existing output file untouched. Text whose WAV, PCM or FLAC audio could pass the 128 MiB response limit (about 10 KB of UTF-8, roughly 3,500 Chinese characters) is refused before it is sent; MP3 allows about four times as much. Thanks [@octo-patch](https://github.com/octo-patch) ([#7675](https://github.com/codewhale-hq/Codewhale/pull/7675)).
- Configure All, Selected, or None for a named connection’s worker models. Fleet and session children check the same saved pool before dispatching. Fleet pins the admitted provider and model when starting or restoring a governed worker.

- A credential rejection observed by the Runtime blocks later Fleet and child dispatch on that connection. A successful model-list probe keeps an independently confirmed chat and tool route eligible.
- OpenCode Go exec keeps newly discovered model IDs through config loading and checks the authenticated connection before sending the first request.

- Fleet missions can replay addressed Agent Mail and its delivery state on a run-scoped board backed by SQLite. Reconnect using the last seen event sequence.

- Start a Fleet mission from Home with its own coordinator thread. Fleet reports a missing write scope before queueing a write-capable worker.

- Open `/fleet` in the terminal to choose a mission and inspect its task and receipt states. `/fleet members` still opens the saved roster.

- Gateway model listings accept nested capability flags, and Fleet board cursors above SQLite’s sequence range return an empty page.

- Named provider connections can combine declared chat and tool capabilities with live catalog evidence for the exact model. Known decision and embedding models stay out of Fleet routing.

- Mention a skill by name in a user message or link its discovered Markdown file when multiple skills share a name. Explicit-only skills stay available to users. Approving an assistant-authored plan does not activate its skill mentions.
- Model reads of active native skill documents record an implicit invocation based on the canonical file path, including workspace aliases and separate files on case-sensitive volumes.

- Skills can declare tool and MCP dependencies in `agents/openai.yaml`. A user mention can start an already approved lazy MCP server for the turn.

- Fleet run membership distinguishes a coordinator thread, addressable worker threads, saved transcripts, and unavailable workers. Open conversations can look up their related run IDs.

- Runtime Agent Mail stores envelopes in SQLite and imports existing envelopes in one transaction. Inbox reads and replay require the original task or session identity.

- Use `/agents` or `/whales` to inspect saved profiles and edit exact model routes. `/subagents` opens the live child list. The CLI offers the same saved-profile commands.

- Saved whales expose an exact Fleet selector that survives a rename and distinguishes a recreated profile. Queued missions retain the profile snapshot used at creation. Saved whales stay private to the whale API and the terminal profile library.
- Fleet model selection reports distinct revision and connection conflicts so clients can recover without silently changing a saved model choice.
- Fleet run details keep internal member instructions private, including when reopening a mission created on an older Runtime.
- The command palette lists `/subagents` for live child sessions, and Go model selection retains the configured ID until the authenticated route can be verified.
- Creator sessions can read the installed plugin guide when Windows reports its canonical path.
- The release smoke check verifies the complete stdio capability response, including longer responses from newer runtimes.
- The terminal Fleet picker opens the selected mission’s recent Agent Mail events from the same Runtime store used by Desktop.
- Fleet boards show only mail addressed within the current Runtime’s ownership, including after a store owner is replaced.

- Fresh profiles on macOS, Linux and Windows install six starter skills in `skills/.system/`. Upgrades verify SHA-256 fingerprints of original shipped files and preserve edited and user-installed skills, including edits saved during an interrupted upgrade. [#7670](https://github.com/codewhale-hq/Codewhale/issues/7670)

- Switching worktrees reuses unchanged shared skill directories. Workspace trust, bundled skill preferences and local override order still apply on each lookup.

- The Engine recognizes 12 retired starter skills by their historical content hashes. Skill inspection identifies managed installs and edited local copies that remain available. Contributor onboarding and feedback remain available in the repository. The release checklist and contribution guide now own maintainer procedures.
- Reopening imported conversations skips synthetic completion events for their historical turns. Older stores recover missing completion receipts in batches while retaining their original turn IDs.

- Large saved-session imports publish historical turns in one directory batch and bind the saved session in the same thread commit. Retrying an interrupted HTTP request can reuse the completed restore.

- Desktop plugin panels can start their reviewed backend on the first state request, before a conversation opens. Desktop can check the native service state for its exact UI revision without starting the plugin.

- OpenCode Go reads each connection’s authenticated model list and uses the advertised chat endpoint for native calls. A custom Go gateway uses the credential explicitly bound to its connection. The provider inventory exposes model type and tool support to Desktop. A concrete model-only CLI request checks the active Go account before choosing among providers with the same model ID. Automatic routing keeps its configured provider policy. CLI exec and Fleet preflight refresh the active Go inventory before validating a newly advertised model. Fleet tasks can bind a concrete model to an exact configured provider without a saved member. Provider discovery and launch use the same saved-member assignments, even when a matching profile is added while a mission is queued.

- The first-party marketplace at `bfaf2a1c8c53ab0f83eb24b9ec1e2eebcb1a2532` keeps the optional workflows and includes Codewhale host guidance in its Cordis skills.

- OpenCode Go and Zen reuse a gateway session header across turns and model switches in the same conversation. Concurrent threads and child agents receive distinct session IDs.

- Opening the interactive TUI with an explicit OpenCode Go model refreshes the authenticated model list before resolving the route.

- Local Web can display sandboxed widgets from a paired App build. The Engine serves the widget bootstrap with its build-time script hash and blocks network access from the frame.
- The local Runtime API can save specialist whales as personal agent profiles and start a fresh home thread with their saved instructions and model. Retrying a recycle action recovers the same local home across restarts. Recreating a specialist under its former name starts a new identity. If a reserved home disappears, the next recycle can start a fresh one. A saved child permission limit follows its workers when the parent changes mode. On Windows, recycling the default whale's home before its voice was saved keeps the whale folder private, so the voice stays readable afterwards.

- **Prime Intellect provider (`prime`, aliases `prime-intellect`, `pinference`):** added Prime Intellect Inference (`https://api.pinference.ai/api/v1`, `PRIME_API_KEY`, default `thinkingmachines/inkling-2-small`) as a bundled OpenAI-compatible provider with public `/api/v1/models` discovery that filters out non-chat embedding, rerank, audio transcription, and decision endpoints and ingests live per-million USD rates, context/output limits, modalities, and reasoning capabilities.
- Runtime API plugin details list available client UI slots and explain when a declared plugin UI is unavailable.

- **Workspace customization estimates:** the Runtime API reports standing rules, skill listing budgets and saved agent definition sizes for known or trusted workspaces. For a thread's latest settled turn, it reports MCP tool counts and estimated definition tokens by server when a prepared request was recorded.

- Pickers, settings, Fleet and workflow views share Home’s water. Their reading surfaces stay opaque, and keyboard actions use the active theme’s body text color. Destructive and repository-rule approvals mark the pending decision with an exclamation point and emphasize its existing risk label.

- Keyboard help opens on the relevant scroll, jump, or send binding from the composer. Selecting a shortcut shows its keys together, with a brief highlight when motion is enabled.

- Skill discovery runs off the async turn loop, and preloaded skill bodies preserve multilingual markup.
- **Tool discovery inside `execute_tools`:** each turn now offers one discovery surface decided on the final narrowed catalog — `execute_tools` in code mode (including Plan mode, where every nested call passes Plan's read-only gates and requires the session tool gate, so Plan and Act share one tool head without `tool_search` on the wire, with the `cache_control` breakpoint placed after `ensure_advanced_tooling` so `execute_tools` stays inside the cached static prefix) or `tool_search` on surfaces without eager `execute_tools` (`code_mode = false`, Evidence children, scoped children without `execute_tools`, and authority-enveloped workers). Programs can call `tools.list(namespace?, {limit})`, `tools.search(query, {namespace, limit})`, and `tools.describe(names)` for compact signatures and one-line summaries without changing the request's tool list, call `tools.load(names)` (1 to 8 names) to admit direct-only deferred schemas (`workflow`, `rlm`, `show_data`, `request_plugin_install`, `mcp_<server>_authenticate`, etc.) for the next step, and invoke `tools.<namespace>.<op>(args)` resolved once on the host. Nested calls now propagate their engine effects (child usage batches, MCP catalog refreshes, background-shell and retrieval tool activation, goal sidebar updates, and post-edit LSP diagnostics) even on program timeout or error. An unknown name returns the closest signatures, a tool that must be called directly is marked `direct_only`, runtime notes and skills no longer teach `tool_search` when code mode is active, and an MCP server that is not running starts only when a call names it. The MCP status note also lists, for each server the turn can use, its tool count, capabilities, a short description and a few tool names, within 4 KiB and marked as third-party text.
- **`codewhale workflow run` resolves `.codewhale/workflows/` in trusted workspaces:** bare workflow names now fall back to `<workspace>/.codewhale/workflows/<name>.workflow.js` after `workflows/` when the workspace is trusted, matching the TUI `/<name>` store.
- **`codewhale exec --json-schema <JSON|@file>`:** compiles the JSON Schema before any provider call (refused with `--agent`), appends the schema instruction to the user message without altering the system prompt or tool catalog, and validates the final answer fail-closed at `TurnComplete` (printing validated JSON in text mode, setting `structured_output` in `--json` and `stream-json` `metadata`, and failing with `termination_reason: "unresolved"` and exit code `1` on parse or schema validation failure).
- **Exact allow-list and child-scope tools load eagerly:** non-wildcard names in `allowed_tools` or a child's explicit tool scope are now marked eager automatically (wildcards remain deferred), and a scoped child with only exact names no longer carries `tool_search`.
- Add `POST /v1/network/allow` and `error.host` metadata on `network_approval_required` / `network_denied` responses so GUI clients can approve download hosts in-app with the same config persistence as `/network allow`, preserve non-placeholder saved session titles in `POST /v1/sessions/{id}/resume-thread`, and expose `session_id` on `GET /v1/threads/summary`.

- **Direct-CLI fallback transport, `[[external_agents]]`, external-agent Fleet workers, and `stream-json` receipts:** Codewhale now supports direct headless CLI execution (`cli`) for installed agents (`antigravity`, `claude`, `codex`, `grok`, and `[[external_agents]]` entries in `config.toml`) when no ACP adapter is installed; exposes `transport` and `transports` in `/v1/agents/external`; accepts `--agent-transport <acp|cli>` directly on CLI/exec; and lets Fleet profiles, task specs, and Runtime API worker inspections run external agents with read-only `--permission-mode plan` enforcement and structured `codewhale exec --agent --output-format stream-json` progress (`content`, `tool_use`, `tool_result`, `turn_usage`, `error`), terminal `metadata` receipts, `done` events, and `--parent-death-watch`.
- External agent sessions now discover Muse Code natively over `muse acp`, map approval postures across Muse, Codex, Devin, OpenCode, Qwen Code, Kimi Code and GitHub Copilot CLI session modes, report their active model and thinking level (`thought_level`, matched across `category: "thought_level"` and `reasoning_effort` config options) in `GET /v1/threads`, `GET /v1/threads/summary` and `GET /v1/threads/{id}` (including the agent's own offered defaults on session start), and accept idle mid-session model and thinking-level changes via `PATCH /v1/threads/{id}` (`{"model": "<agent-model-id>"}`, `{"thought_level": "<level>"}`).
- New `codewhale docs-manifest` prints one sorted JSON document built from this binary: its CLI commands and flags, settings with their types and defaults, slash commands, shell keybindings, hook events, permission tool families, bundled providers, feature flags and telemetry schema. Documentation and the website can generate reference pages from it.
- External agent sessions now report their active model in `GET /v1/threads`, `GET /v1/threads/summary` and `GET /v1/threads/{id}` (including the agent's own offered default model on session start) and accept idle mid-session model changes via `PATCH /v1/threads/{id}` (`{"model": "<agent-model-id>"}`), validated immediately against the live Agent Client Protocol session when running or on the next session start when stopped.
- **StepFun `step-5` GA default, live `models.dev` updates, and `/model` Context editor:** `step-5` (1M context, 65,536 max output, `low`/`medium`/`high` reasoning effort) is now curated as StepFun's default model; live `models.dev` catalog refreshes drive StepFun reasoning effort resolution and filter non-chat StepFun media models; `/model` adds an interactive **Context** section (`Tab` cycles Model → Thinking → Context) with `auto`, preset (`128K`–`2M`), and custom (`4,096`–`10,000,000`) context-window overrides plus an explicit warning, paired with `/context limit <tokens|reset>`. Edits persist to the active profile and the selected provider’s model table on regional and migrated routes. Existing custom sizes remain usable when changing only the model or reasoning settings.
- **Z.ai `GLM-5.4` and China Coding Plan endpoint (`bigmodel.cn`):** added `GLM-5.4` support and the Z.ai China Coding Plan route while keeping `GLM-5.3` as default, and scrubbed stale cached credentials on `persist_scope` changes. Thanks [@gaord](https://github.com/gaord) ([#7574](https://github.com/codewhale-hq/Codewhale/pull/7574)).
- **Optical TUI craft and `codewhale-ratatui` `0.2.2` packaging:** upgraded the vendored `codewhale-ratatui` crate to `0.2.2` with perceptual OKLab lighting, volumetric underwater caustic ambience, sculpted translucent modal drop shadows, eighth-cell `SegmentedMeter`, area-fill Braille charts, and dual-harmonic border shimmer, wired into the live terminal UI.
- The Hello Extension authoring sample now shows its greeting command in the shared browser client’s plugin detail panel. (#7236)
- **First-party marketplace snapshot:** the built-in catalog now pins marketplace revision `3c9a67f9`, with 31 entries including 17 SHA-256-pinned DeepSeek Harness packages and Computer Use `0.16.4` for macOS.
- **`codewhale doctor` prints a short verdict; `--full` prints everything:** plain `codewhale doctor` now lists what works, what needs attention and the next step. `codewhale doctor --full` prints every check, as plain `doctor` did before; `--json`, `--installs --brief` and the probe flags are unchanged.
- **Saved sessions in the browser client:** a Resume button with a one-line read-only notice, "Show earlier messages" and plain tool rows. A session peek still returns 12 entries by default and up to 100 when `&entries=N` asks for them.
- **`[auto.router] shadow_gate = true`** (decision routers only) runs the shadow Decision Gate on the router's own request, with the router's timeout. Saving a preset from `/router` keeps the setting. Concept and reference implementation by Andrea Bruno (@Andrea-Bruno), CC BY 4.0. (#6603)
- **One whale name and colour for the terminal and the desktop app:** they are saved once, as `whale_name` and `whale_color` in `settings.toml`, and served and written through the Runtime API's existing settings routes (`GET /v1/settings/schema`, `POST /v1/config`). `/whale name`, `/whale color`, the Appearance tab in `/config` and the desktop's About page all write them, and an open terminal showing the whale follows a change within two seconds. Names are up to 32 characters with no control or invisible formatting characters; colours are `scout`, `patch`, `harbor`, `echo`, `keel`, `lantern`, `violet`, `amber` or `#rrggbb`. (CW-8417)
- **Interrupting a turn leaves a record:** the transcript gets a "Turn interrupted after N of work." line, and the footer's worked time no longer drops when a turn is cancelled.
- **Unified Agent Board (`/dashboard`, `Ctrl+\`):** opens a fullscreen live board uniting local and recovery sessions, active sub-agents, durable Fleet runs, and workflow runs grouped by state (`Needs you`, `Working`, `Completed`, `Failed`, `Idle`), with `SegmentedMeter` / `StatusMark` preview panes, `w`/`Ctrl+W` isolated-worktree launch toggles, `p` pins, `/` filtering with paste support, and `c` Markdown catch-up digest copy. (`/links` keeps `/api` and `/lianjie`.)
- **Saved session plan artifacts (`/mode plan [view|save|edit|build]`, `/view-plan`):** plans generated in Plan Mode persist atomically to `$CODEWHALE_HOME/sessions/<id>/plan.md` + `plan.notes.json` across `/resume`, `/undo`, and `/restore`, with Steps/Raw Markdown views, per-step inline annotations, `$EDITOR` launch with reload, and explicit Work-mode build handoff confirmation.
- **Worktree lifecycle loop (`.codewhale/worktrees.toml` and `/worktree`):** trusted workspaces can declare top-level `setup`, `setup_unix`, and `setup_windows` commands for sub-agent and `/worktree` creation, paired with live dirty/branch status badges, diff inspection, safe fast-forward/clean bring-back into clean parent checkouts, `gh pr create` command copy, and safe removal.
- **Local-first Fleet Project Coordinator (`.codewhale/context/` and `board.json`):** `ProjectContextStore` persists confined shared project context notes and structured task-board state across runs (`/fleet context`, `/fleet board`) and frames peer handoffs safely inside `<untrusted_agent_message>` boundaries with secret isolation.
- **Named OS sandbox profiles, kernel-enforced `.codewhale/sandbox.toml`, `PreCompact` hook (`16` events), and `codewhale review init`:** adds `workspace` (default-on), `read-only`, `strict`, and `off` sandbox profiles, monotonically tightening repo-level `.codewhale/sandbox.toml` `read_only`, confined `read_write`, and `deny` globs enforced in macOS Seatbelt and Linux Bubblewrap alongside default-blocked `~/.ssh`, `~/.aws`, `.env`, and `.env.*`, live `pre_compact` observer hook firing, and turnkey `codewhale review init [--provider] [--model] [--print] [--with-guidelines]` generating the two-job `COMMENT`-only GitHub Actions workflow and optional `.codewhale/REVIEW.md`.
- **`codewhale config get|list --json` and expanded `docs-manifest`:** exposes typed configuration inspection on the CLI (`effective_value`, `configured_value`, `source`, `file`, `default`, `modified`, `type`, `allowed_values`, `tab`, `group`) and lossless `docs-manifest` config/CLI field coverage.
- All built-in slash commands now declare their host capabilities. Workflow confirmation, lane cancellation and workspace hook approval use the same controls as before. (#6145)
- **Serve the shared web app build from `codewhale web`:** `codewhale web` now serves a built `codewhale-app/apps/web/dist` directory when `CODEWHALE_WEB_DIST` points to a valid directory containing `index.html`, including `/plugin-host.html` (served with its own CSP: `sandbox allow-scripts`, `connect-src 'none'`, `frame-ancestors 'self'`), immutable `/static/*` hashed assets, bounded SPA route fallback, path-traversal/symlink refusal, and preserved auth-bootstrap cookie sessions; uses the embedded web client when unset and refuses to start when the directory is invalid. (#7237)
- **DSH P1/P2 host shims, client frame allowlist, and seat table lockstep:** added `@deepseek-ai/dsh-agent` and `@deepseek-ai/dsh-app-boot` module singletons plus read-only/owner-scoped `sessionPersistence`, `storageDomain`, `invariants`, and `permissionPresets` services in the extension host (keeping all mutating/escalation paths fail-closed); admitted `@deepseek-ai/dsh-settings`, `@deepseek-ai/dsh-tools`, and `@deepseek-ai/dsh-credentials` in `DSH_FRAME_MODULES`, synced `DSH_SEAT_TABLE` (41 entries) with desktop DSH slot aliases, and listed `npm:`/`git:`/`dsh:` sources in the plugin install error hint (§280).
- **Expanded DeepSeek Harness 0.2.2 host compatibility:** switched on the brokered `attachments` service, added pure-API exports (`ReasoningEffortId`, `KNOWN_SESSION_EVENT_TYPES`, `deriveEventMessage`, and streaming/message helpers) and plugin-scoped module shims (`@deepseek-ai/dsh-credentials`, `@deepseek-ai/dsh-settings` with read-only host `locale`, `@deepseek-ai/dsh-home-paths` and `@deepseek-ai/dsh-atomic-write` confined to the plugin `dataDir`, `@deepseek-ai/dsh-skill`, and `@deepseek-ai/dsh-typert-protocol`), and added `ctx.tools.guard` (deny-only), `subagents.getProvider('fork')`, command `invocation.agent.session`, `agentPresets`, `agentDefaultModel`, `sessionProjections`, `workspaceRegistry`, `typertGateway`, policy-guarded `web`, and read-only `tools/result` projection.
- **Engine-brokered plugin web server and DSH client asset/route runtime:** added the sandboxed `plugin_route/dispatch` extension-host RPC, owner-isolated `webServer` / `connection` / `sessionTitle` / `profileContext` adapters (`DSH_WEBSERVER_ADAPTERS`), bounded Runtime API route forwarding (`/v1/apps/plugins/{selector}/route/{*path}` and `/routes/{*path}` returning `404 plugin_route_not_found` or `503 plugin_host_unavailable` instead of `501`), strict single `If-Match` header revision binding, sanitized/bounded response headers with sandbox CSP, and expanded reviewed DSH static UI assets (`gif`, `ico`, non-manifest `json`).
- **Persisted per-plugin settings API for DSH plugins:** added `GET` and `PUT /v1/apps/plugins/{selector}/settings` backed by the same `[plugins.<name>.config]` store, 64 KiB/key/depth bounds, and optimistic `expected_revision` checks used by server-side `dsh_settings`, gated to trusted, enabled plugins granted the `settings` host service.
- **Choose an external ACP agent in the terminal:** `/model` now lists installed external ACP agents (`antigravity`, `opencode`, `copilot`, `dsh`, and others) alongside Codewhale models, showing why non-runnable agents are blocked and what to run, and `codewhale --agent <id>` / `codewhale exec --agent <id>` starts an interactive or headless session through the Engine ACP executor. (CW-8361)
- **Verified candidate evaluator for experimental search workflows:** `workflows/operate_best_of_n.workflow.js` now supports an optional host-owned `args.evaluator` (`task.verifyCandidate`) that freezes a clean Git baseline, seals candidate diffs, and replays public and held-out gates inside Linux bubblewrap with `proposal_only` receipts. Thanks [@axobase001](https://github.com/axobase001). (#7294)
- **Bundled TrustedRouter provider and inclusion bar:** added `TrustedRouter` (`trustedrouter`, `TRUSTEDROUTER_API_KEY`) as a bundled OpenAI-compatible provider descriptor and documented the bundled-provider inclusion bar (established operators with reliable APIs and clear community demand; custom OpenAI/Anthropic-compatible endpoints work via `[providers.<name>]`). Thanks [@jperla](https://github.com/jperla). (#7350)
- **Simplified Chinese Auto-Review documentation:** added `docs/zh_hans/AUTO_REVIEW.md` covering Auto-Review posture, approval flow, and configuration. Thanks [@Goldloli](https://github.com/Goldloli). (#7521)
- **Runtime API token is cleared from the server environment after startup:** `codewhale serve` reads its runtime token once at startup and removes it from the process environment so child processes do not inherit it.
- **Sub-agents inherit `[tools]` configuration and `[tools.overrides]`:** child agents now apply the parent configuration's tool overrides and plugin tool directory instead of falling back to defaults.

### Changed

- Personal and trusted workspace agent directories now discover Markdown profiles with YAML frontmatter alongside TOML. Model assignments preserve the Markdown body, and README files can sit beside profile definitions.
- Individual external-agent sessions and Fleet workers now share the Engine’s external-agent transport module. Existing Fleet transport imports remain available.

- New session opens the composer immediately. As Home fades, the sunlit surface recedes into deep blue water so conversations, tool output and bottom status rows share a continuous, readable reading surface, including the still view with reduced motion. In the quiet transcript, consecutive permission changes share a line and retain their order.
- The terminal footer marks permissions with a small colored dot on the normal background, keeping active work and pending decisions distinct from model, reasoning, context and session metrics. Framed workbar strips and side rails share top-border panel tabs, a sculpted top edge, and muted secondary row details.

- Terminal pickers put common model providers near the top and show Codex and Antigravity under External agents. OpenAI API, ChatGPT, and Gemini API are model connections.

- The live thinking preview keeps slower passages readable and shows source excerpts when fast output repeatedly fills its three visible rows. Expand the trace to read the full text.
- During fast reasoning streams, the live Thinking card keeps excerpts from the two latest completed passages above the current passage. Expand the card to read the full trace. Slow streams keep their usual preview.
- Interactive tabs in the Terminal dock now render cursor movements, in-place progress, terminal colors and alternate screens. PageUp and PageDown review shell scrollback.
- Home actions show a navigation cue at rest, underline the row under the pointer, and show Enter on the keyboard selection. The 256-color ocean uses five dithered dark tones behind the colored whale and actions.
- The launch whale glides into place as light travels around its silhouette. Reduced motion shows its resting pose immediately. The Underwater theme lights the full viewport around the workspace, build version and keyboard- and mouse-selectable actions.
- The composer uses a tonal surface, shows Send for actionable input, and keeps the permission mode visible. A recent interruption in this workspace offers `/resume`. Older snapshots are available in the session picker, and `codewhale doctor --full` shows session inspection errors and recovery paths. Home keeps those paths out of the launch notice.
- The project README links to Ratatui through its official Built With Ratatui badge in all 19 languages.

- **Contributing: one form for code, docs, translations, website and provider work.** The new Contribution issue form takes a design, a reproduction, or a link to a branch or patch. Contribution Issues are exempt from automatic spam and stale closures. A maintainer brings accepted work onto `main`, runs the Linux, macOS and Windows checks, and credits you as author or co-author. Pull requests are still read and credited, and no longer run the test suite. See `CONTRIBUTING.md`, "How Your Contribution Lands".
- **Declarative workflow `reduce` nodes now count toward `max_children`:** fleet-shape estimation counts each `reduce` node as one agent alongside leaf nodes.
- **Removed `commands` from `Run` (`action = "verifiers"`):** `Run` verifiers now run only built-in project gates; arbitrary programs go through `bash`, and passing `commands` is refused with an unexpected-parameter error.
- **Removed the `verify` tool and retired `[features] verify_tool`:** use `review` (`target = "diff"`) for a model-callable second opinion; `GoalGate` now runs a read-only verifier sub-agent instead of a separate critic, `"verify"` stays reserved, and existing configs setting `[features] verify_tool` continue to load cleanly with the retired key ignored.
- **Removed the `harness` tool and `<continual_harness>` prompt injection:** deleted the unreviewed project-local harness ledger tool and its runtime module (`remember` with workspace scope is the reviewed durable store). Existing `.codewhale/harness/state.json` files are left untouched on disk and are no longer read; copy anything worth keeping into workspace memory with `remember`.
- **Retired hidden `File` and `Bash` tool handlers:** removed the hidden `File` and `Bash` compatibility registrations and their duplicate security/routing branches while keeping reserved-name protection, saved policy/deny-rule matching, and transcript display intact; protocol clients keep `read_file`, `write_file`, and `edit_file`, interactive PTY guidance points to `terminal_run`/`terminal_send`, and live `Bash` calls resolve to `bash` (refusing legacy `action`/`persist`/`tty`/`interact` fields).
- **Merged `memory_get`, `session_get`, and `context_archive_get` into their search tools:** `memory_search` now takes `id`, `session_search` takes `session_id`, and `context_archive_search` takes `id` with `offset`/`max_chars` paging; Plan mode with memory enabled now registers `memory_search` alongside `remember`. Saved transcripts with `*_get` calls still render and replay.
- External agent thread snapshots now show completion together with its event cursor. A client can submit the next turn as soon as it sees completion in a snapshot or live event. The Runtime retries an interrupted journal write when the session is read again.
- The plugin index labels skills in the selected workspace as project skills, including when its active skills directory is inside the project.
- Explore agents can continue past 24 model turns when the owner has set no step limit. Configured and inherited limits still apply. Runtime completion events identify whether a known step or time limit ended the run.
- Plugin and skill installs refused by the network policy now answer HTTP 403 with `error.code` set to `network_approval_required` (host needs approval) or `network_denied` (host refused), so clients can show a clear message without matching the sentence. The policy and message text are unchanged.
- Provider retries are more precise. A Cloudflare HTTP 525 (the gateway's TLS handshake with the provider failed before the request reached it) is retried as a pre-dispatch failure. A "request rate increased too quickly" refusal is treated as a rate limit on HTTP 400, 429, or 499–599. `x-should-retry: false` stops an automatic retry only on an HTTP error status. `MALFORMED_RESPONSE` and "upstream SSE stream failed" errors are reported as network failures rather than parse or internal errors, and are still not retried automatically because the request's outcome is unknown.
- **Trimmed default starter skills (generation 24):** moved optional consumer/lifestyle skills (`flights`, `image-search`, `money`, `photos`, `podcast`, `shopping`, `spotify`, `tts`) out of Core's default bundled starter pack so new sessions start with a leaner system prompt; existing unmodified copies stay in place cleanly across upgrades, and they remain available via the `everyday-skills` marketplace plugin.
- **Effortless ChatGPT account switching:** `codewhale auth chatgpt-revoke` clears cached dynamic OAuth client registrations in `chatgpt-host.json`, interactive ChatGPT login starts fresh without pinning a previous `login_hint`, and `--reauth` forces a clean re-authentication flow.
- **The plugin runtime is now called the plugin host:** `/plugin` status, tool, command and hook messages, approval cards, `codewhale doctor`, the docs, the feature table, the translations in 14 languages and the bundled plugin-creator skill say "plugin host" and "plugin" where they said "extension host" and "extension" (an untouched copy of the skill updates; an edited one stays as it is). The bundled first-party catalog (marketplace revision `2138f8b`) says plugin in its own description and in the Hello Extension sample's. The `[extension_host]` setting, `--enable extension_host`, the `/extensions` alias, `extension:<id>` origins and the sample's name are unchanged, and an error raised by a plugin still ends "(extension error N)".
- An automation saved earlier with Full Access, the trust setting or shell is now paused the first time the scheduler reads it, with the reason shown in the automation list (`paused_reason` in the Runtime API and the terminal listing), instead of staying marked active while each run is refused. It can be resumed once those settings are removed. A run that had already started before the update is not stopped.
- **Language servers start only where you approved them:** the `lsp` tool and post-edit diagnostics now start a language server only in a folder you trusted permanently and approved for that server, because a server can run the project's own build scripts and plugins outside the sandbox. If your config has an `[lsp]` table, you are asked once per folder: run `/lsp approve <name>` in the terminal app (`/lsp status` shows where each server stands, `/lsp revoke <name>` withdraws one). A language server now runs in the folder it was approved for. An approval covers one exact command line, so changing a server in your config needs a new approval, and nobody keeps a previous setup automatically. `/lsp on` and `/lsp off` are gone. A command file in the project folder cannot take the place of `/lsp`. The desktop app has no approval step yet, so language servers do not start there until it does, and headless or container runs need the approval made once in the terminal app in that folder. Without an `[lsp]` table nothing starts, and the Runtime API's `/v1/lsp` now reports `enabled: false` instead of enabling language servers on its own; an unapproved server answers with the reason `not_approved`. `config.example.toml` no longer says language servers are on by default.
- Command hosts can now reuse the terminal’s `/model`, `/provider` and `/setup` handlers. Each command exposes its own actions, and hosts can opt into model selection or provider lookup independently. (#6145)
- **Contributing: the Agent task issue form no longer marks its own issue `agent-ready`.** A maintainer adds the label during triage, and an issue without it is not startable by an agent. Commits that change behaviour are asked for a `Behaviour: <old> -> <new>` or `No-behaviour-change: <why>` line; `scripts/preflight.sh` lists the ones without it and feature rows whose docs drifted, as warnings, and the release candidate's Regression report job lists them over the whole release range. Proposed by @7jrxt42BxFZo4iAnN4CX and built by @donglovejava. (#7433, #7445)
- On narrow terminals, Home gives action names room before adding keyboard hints. “Back to conversation” stays readable at 40 columns.
- The website tool reference describes how protocol clients call file tools and how saved transcripts display their original names. The source facts report 81 registered tools.
- **The website offers the Linux desktop app:** `codewhale.net/app` now has Desktop 0.10.4 for Linux x64: an apt repository signed with Codewhale's key (install lines and key fingerprint on the page; updates arrive through `apt`), and an AppImage download with its SHA-256 checksum. The AppImage does not update itself yet.
- **Enter now allows on the terminal approval bar:** a new approval bar highlights Allow, so Enter allows the one action shown, once; `n` denies and Esc denies and stops the turn (on a sub-agent's card Esc only hides the card, and with the scope menu open it only closes the menu). The bar shows its keys and tags the highlighted control `[Enter]`, and at 80 columns it shortens its controls so the command stays readable. An Enter that would allow is ignored, with a notice saying so, for the first 750 ms after the bar comes to the front (again each time it comes back after another prompt covered it) and right after another Enter or typed characters, so a held, in-flight or pasted Enter does not approve; the letter keys are not delayed. Set `[approval] default_selection = "deny"` to make Enter refuse instead; external-agent approval cards follow the same setting. The sandbox elevation card shown after a sandbox denial, which includes the Full Access option, still starts on Abort, while a model's explicit sandbox escalation request uses the ordinary approval bar in Ask and Accept Edits and is refused in the other postures. (#5293)
- **Account sign-in is closed until accounts open:** first run goes straight to connecting a model on this computer. `codewhale login`, `/login` and `/connect account` without a saved session say accounts are not open yet and point to `/provider`, in your UI language, without opening a browser; `/login` is no longer listed in the command menu. A profile that is already signed in, and a machine key in `CODEWHALE_API_KEY`, keep every `codewhale account` command, `/connect account` and `/logout`.
- **`codewhale auth get`, `auth list`, `auth status` and `auth print-api-key` report the key a run would send:** they use the runtime's resolver, so `[providers.<name>] api_key_env` ranks as the runtime ranks it; for ordinary providers a stored key that would not be sent to the current base URL (for example one chosen by an environment variable or `--base-url`) is shown as "not sent on this route" instead of as active, while xAI and ChatGPT keep their own route wording. `auth print-api-key` prints the effective key (only to a pipe) or fails with "unavailable credential", and `auth status` labels the saved-key column `secret store` and names the backend. (#6559, #7486)
- **`/update` and `/init` run in the background:** they return at once, show a working notice while they run, refuse a second run, and stop with `/update cancel`, `/init cancel`, Esc or Ctrl+C. Their result appears in the transcript when they finish, and `/init` then sends its prompt as before. (#7468)
- **`/pet` became `/whale`:** `/whale` toggles the whale view, `/whale still` holds it still for this terminal, and `/whale name <text>` and `/whale color <name|#rrggbb|default>` set the whale's one name and colour. `/pet` still works as an unlisted alias. Sound, replay export and the browser appearance studio are removed (see Removed).
- **`codewhale update` and `codewhale uninstall` on a package-managed copy** print the one working command and end with "Not updated: use the command above." or "Not removed: use the command above." and exit 1. `codewhale uninstall --purge-data` still previews the data removal, and plain `uninstall` still says user data was not touched.
- **`codewhale web` start-up:** the one-time sign-in link is printed first, on its own line, and the misleading "enabled at http://..." line is gone. When `CODEWHALE_WEB_DIST` is set, start-up names the directory being served, including when `codewhale web` attaches to a Codewhale that is already running. (#7237)
- **The shadow Decision Gate is an option of the decision router:** it runs only when the router runs and uses the router's timeout. (#6603)
- **MCP tool calls no longer hold the shared pool lock during the server round-trip:** calls to one server take turns, a finished call returns without waiting for other servers, and replacing or shutting down a connection cancels its in-flight call visibly. (Refs #7461)
- **`codewhale review --pr` runs its `gh` calls off the async runtime workers.** (#7474)
- **Resume picker preview shows what you said and what the agent answered;** tool calls show only the tool name.
- **Install page and docs:** the installer runs `codewhale doctor --installs --brief`; the install page adds Linux steps, bash and zsh PATH lines and an npm allowScripts note; bug reports and support docs ask for `codewhale doctor --full`; `docs/WEB.md` documents `CODEWHALE_WEB_DIST`.
- **Releases are signed, and Codewhale checks the signature before installing one:** this build carries the release public key, so `codewhale update` and automatic updates refuse a release whose signature is missing or does not verify. Updating to this version through the background auto-update from v0.10.3 or v0.10.4 asks once before installing, and does nothing when there is no terminal. It does not ask for `codewhale update` on those builds, for any update from v0.10.2 or older, or for the release after this one, provided it is signed. See "Release signing" in `docs/INSTALL.md`.
- **Runtime API rejects `dynamic_tools` that reuse a built-in tool name:** a thread or turn request whose dynamic tools take the name of a built-in tool (including the sub-agent, workflow and coordination tools), or repeat a name across namespaces, now fails with an error naming the tool instead of the tool being dropped silently. (#6559)
- **Provider receipts list at most 8 omitted tool names:** a per-request receipt now carries a short sample of the tool names left out of the request plus an `omitted_tool_count`, not every name.
- **`load_skill` list honours `listing_max_description_chars`:** the list keeps a skill's trigger clause when it shortens a description, and the companion file list keeps shallow files when it is cut off and says how many files it left out. (#7432)
- **Streamlined CLI & TUI first-run onboarding, provider setup, and Settings overlay:**
  - Auto-detect ambient cloud API keys (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, `DEEPSEEK_API_KEY`, `OPENROUTER_API_KEY`) when no explicit provider or base URL is configured, promote `Connect a model` into a selectable top Launch Card row when no model is connected, enforce consistent workspace trust on fresh starts, skip the redundant `Ready` screen when a draft is waiting, tighten missing-key CLI errors, document `-p/--prompt` vs `exec`, and surface `models` in `codewhale --help` (`login` stays hidden while account sign-in is closed).
  - Upgraded the TUI Provider Picker (`/connect` / `/provider`) with Desktop-parity `Suggested` providers + collapsible `Show all N providers`, immediate type-to-filter in onboarding mode without single-letter shortcut hijacking, a 2-step Key → Model BYOK flow with honest secret-store persistence copy, humanized capability badges, a calmer 6-action `ModelPicker` footer, and runnable-first `RouterSetup` ordering.
  - Upgraded the TUI Settings overlay (`/config`) with Desktop Wave 10 search parity (per-tab match counts, dimmed zero-match tabs, inline `Esc clear` cue, `Tab`/`Shift+Tab` jump across matching tabs, and structured empty-search reset), `Space` boolean quick-toggle, `Ctrl+R` reset-to-default (respecting managed policy locks), prose-first detail pane without `available: not observed` noise, modified/session/locked-only row badges (removing `SAVED` spam), hidden single-group rail & empty tabs, gated footer previews, folded `Motion` rows into `Appearance`, hid legacy notification sound rows from the UI, replaced `docs/TELEMETRY.md` with `codewhale config telemetry`, fixed duplicate `Enter` action verbs across all 15 shipped locales, and added plain-English labels for all 9 previously blank-label settings.
  - Synced vendored `codewhale-ratatui` to `1ee06f76` (Design `5.5.0` Obsidian/Porcelain Whale palettes, charter `MINUS`, full `State` set + `StatusMark::detail`, 6 v5.5.0 ADE icons, `Depth::Tonal` / `Panel::tonal()`, Wave 9 `Toast` presets, `Notice`/`Skeleton`/`Count`/`ChecksMark` primitives, docked `CodeBlock` headers, `ToolCard` diff/path formatting, `TurnSummary`, `ArtifactChipRow`, `ApprovalCard` diff preview, `NeedsAttentionPill`, `TaskProgressHeader`, `DiffReviewHeader`, `SettingsRail`, `PickerTabs::counts`, and `SessionGroupHeader`).
- **Unified `codewhale-design` 5.5.0 Obsidian/Porcelain tokens and Whale Dark/Light palette:** synced vendored `codewhale-design` 5.5.0 and `codewhale-ratatui` (`f268539`/`fdf993c`), retired the upstreamed `posture.rs`, `native_composer.rs`, `motion.rs`, `native_chrome.rs`, and `workbar` adaptations from `UPSTREAM.json`, and unified Whale Dark/Light inks across TUI surfaces.
- **Aligned TUI permission dial, 15-locale status labels, and truthful diff folds:** standardized Title Case posture labels (`Accept Edits`, `Ask`, `Plan`, `Full Access`) and status strings across all 15 TUI locales, and wired ASCII-safe `turn_fold` summaries for truthful diff folding.
- **Full Access is selected through `Shift+Tab` instead of the legacy yolo-compat funnel:** removed `Alt+Y`, `Alt+Shift+Y`, and the `/mode yolo|bypass|4` permission shortcut; `/mode yolo` now points to `Shift+Tab` (or `/auto`), and `/zidong` is now an alias for `/auto` (Auto-Review). Launch flags (`--yolo`, `--full-access`, `CODEWHALE_YOLO`, `default_mode = "yolo"`) keep their startup behavior.
- **Updated `0.10.5` DSH compatibility documentation:** refreshed `docs/DSH_COMPATIBILITY.md` and `docs/DSH_PLUGIN_COMPAT.md` with verified `0.10.5` pinned 33-row Engine lifecycle receipts (13 full local lifecycle, 3 pinned blocked, 17 npm-approval gated, 0 scan-limit failures), 15/36 direct extension-host cold-activate results, and `codewhale web` loopback dist verification (§280).
- **Cross-process item index cache and lighter item indexing:** cached the item index across processes, and item indexing now deserializes only each record's `turn_id` field instead of the whole record. Thanks [@gaord](https://github.com/gaord). (#7446, #7522)
- **One paste path in the terminal and off-thread clipboard reads:** simplified Ctrl+V handling to a single press/release edge rule and moved clipboard file reads off the UI thread. (#7516)
- **`/model` splits use-now from saving the default:** pressing `Enter` switches the current session's model immediately while `Shift+D` saves it as the default route. (#7517)
- **Standalone `/pet` dot whale:** every terminal draws the dot whale directly from its own session activity without depending on the companion source session. (#7514)
- **Removed confirmed dead-code candidates:** deleted unused TUI, Fleet, and skills items identified in the dead-code sweep. Thanks [@luochen211](https://github.com/luochen211). (#7491, Refs #7270)
- **Single owned `TaskManager` slot:** routed TUI `TaskManager` consumers through `App`'s single slot ahead of session-switch store adoption. Thanks [@Serendo](https://github.com/Serendo). (#7507)
- **Website and docs refresh:** updated real desktop screenshots, contributor wall, and `/settings` + slash-command documentation. (#7511)
- **Website navigation, search, mobile install, and Simplified Chinese docs parity:** kept narrow/mobile install commands on a single non-wrapping scrollable line, added `Ctrl+K` / `/` docs search shortcuts and "Copy Markdown" on guide pages, added Changelog to primary navigation, added `/security` and `/trust` -> `/docs/trust` and `/zh-CN`/`/zh-Hans` -> `/zh` redirects, added a lazy Terminal/Desktop hero preview switcher and 5-item `/features` capability overview with `en`/`zh`/`x-default` `hreflang` metadata, retired stale mode wording across web docs and FAQ, and updated eight Simplified Chinese guides (`docs/zh_hans/`) to match 0.10.5 features.
- **Test-only Fleet methods gated behind `#[cfg(test)]`:** gated the five remaining test-only `pub` methods in `crates/engine/src/fleet/` (`FleetLedger::{claim_next,record_alert,mark_task_terminal_status_if_unchanged}`, `FleetScheduler::cancel_run`, `FleetExecutor::all_terminal`) under `#[cfg(test)]` so production builds expose no unused Fleet helpers. Thanks [@luochen211](https://github.com/luochen211). (Refs #7270)
- **`codewhale exec --help`, `codewhale sandbox run`, `codewhale doctor --json`, and completions:** `codewhale exec --help` now renders all forwarded `ExecArgs` options and documents plain `exec`'s default tool surface (`--no-tools` for an answer-only run), and `-p` help says the prompt is submitted; `codewhale sandbox run` is now exposed directly as a passthrough command; `codewhale doctor --json` reports `memory.enabled` from `config.memory_enabled()` and `plugins.bundles` from the `PluginRegistry` (replacing `plugins.count`); shell completions omit hidden top-level commands (`workflow-tool`, `lane-log-proxy`, closed `login`) and `codewhale --help` omits `eval` (`codewhale eval` still parses).
- **The website offers the macOS desktop app:** `codewhale.net/app` now has signed, notarized Desktop 0.10.4 downloads for Apple silicon and Intel Macs, each with its size and SHA-256 checksum, and `/download` goes to that page.
- The release website drops unused images and its unfinished session-media preview. The terminal no longer embeds superseded skill text and still recognizes those versions during upgrades. CI now runs landing checks directly and exercises five additional release helper suites.

### Fixed

- A still-pending row in `GET /v1/approvals` now carries the Runtime `approval_id` that answers it, plus its `thread_id`, and `approval_kind` for a web search consent. It used to carry the Engine call ID, so answering from that row returned 404.
- With third-party web search off or not yet allowed, a search now gets the short "search is off" or "not enabled yet" result without first asking for its own approval, including inside `execute_tools` and in sub-agents. Sub-agents of an interactive session keep waiting for the person's choice when a background turn starts on the parent. A provider picked on the search card is still applied when the answering client disconnects. A choice that could not be saved also overrides a hand-written `third_party = "ask"` for the rest of the session.
- The keybindings guide now says a legacy `~/.codewhale/tui.toml` is folded into `settings.toml` and moved aside on load. Only its `theme` carries over; `[keybinds]` and `font_size` are kept in the backup and not applied. Thanks [@kevinWangSheng](https://github.com/kevinWangSheng) ([#7674](https://github.com/codewhale-hq/Codewhale/pull/7674)).
- The memory guide now describes `~/.codewhale/memory/store.sqlite3` as the authoritative store, lists the bare `/memory` subcommands (`native` is an alias), and says `#` quick-add and the `remember` tool save candidates for review in Context Lens. Thanks [@kevinWangSheng](https://github.com/kevinWangSheng) ([#7677](https://github.com/codewhale-hq/Codewhale/pull/7677)).
- Plan no longer offers shell tools such as `bash` to the model. They are left out of Plan requests, `tool_search` results and `execute_tools` discovery (`tools.list`, `tools.search`, `tools.describe`, `tools.load`), and a shell call that still arrives is refused as before. Switching back to Work offers the same tools again. Thanks [@zhuowp](https://github.com/zhuowp) ([#7652](https://github.com/codewhale-hq/Codewhale/pull/7652)).
- Unified voice-cloning sample loading, image OCR, presentation asset hashing, workspace text/file search, and non-strict file write/edit/patch pre-reads onto verified-handle reads with upfront `$CODEWHALE_HOME` credential-path protection and anchored workspace traversal, while preserving brand-new `.env` creation flows.
- Fixed TUI session window re-root attribution, context-pressure parity, and settled usage revision schemas: `session.window.rerooted` now attributes engine projections, empty-path transitions, and rollbacks cleanly; context-pressure meters and warnings no longer treat cumulative turn input totals as active context or fabricate `window/window` 100% critical toasts, resetting stale sticky pressure warnings across shrinks, rollbacks, and model/profile switches; and settled `UsageSourceRevision` records omit `reason` for reported/non-missing outcomes while normalizing legacy JSON records cleanly without metrics conflicts ([#7142](https://github.com/codewhale-hq/Codewhale/issues/7142)).
- Unified non-strict `list_dir` and the remaining single-file readers (`validate_data`, `rlm`, `fim_edit`, `pandoc_convert`, and `review`) onto the verified-handle read path (with confined directory/handle verification and extension-preserving staged input for `pandoc_convert`), and enabled zero-boilerplate `provider = "<id>"` resolution across CLI and runtime config loaders for bundled OpenAI-compatible descriptors (`prime`, `tinker`, `trustedrouter`, and siblings) without requiring a manual `[providers.<id>]` boilerplate table.
- Bounded usage replay fingerprints (`OrderedFingerprintSet`, 4,096 unpinned cap across `SessionCostSnapshot`, `cost_status`, and the TUI) while pinning live `.late-usage/` records, `accounted_usage_sources`, and synthetic gap sentinels (failing closed when a ledger is unreadable) so saved sessions cannot grow without bound or double-count spend on reload. Journal archives (`.journal-archive/`) now stream line-by-line with a 16 MiB per-line safety bound, rotate and deduplicate losslessly into owner-only `.jsonl.xz` segments at 4 MiB without deleting history, report read-only usage and orphans in `codewhale doctor` (`--full` and `--json`), and add `codewhale sessions archive [list|compact|prune]` (dry-run by default, `--apply` gated by live-session locks) ([#6842](https://github.com/codewhale-hq/Codewhale/issues/6842)).
- Strict JSON Schema sanitization now traverses schema-position keywords only, keeping tool parameters named after schema keywords (`properties`, `dependentRequired`, `dependentSchemas`, `oneOf`, `allOf`) and literal values inside `default`, `const`, `enum`, and `examples` intact without falsely downgrading strict mode ([#7660](https://github.com/codewhale-hq/Codewhale/issues/7660)).
- `[skills] always_load` now resolves user-defined skills before checking `[skills.bundled]` policies (allowing custom overrides of disabled or unselected bundled skill names without startup rejection), reports accurate disabled vs. unselected diagnostics, and invalidates cached session skills context immediately when skills are toggled in-process or on disk ([#7666](https://github.com/codewhale-hq/Codewhale/issues/7666)).
- Canceling an edited held queued draft in the TUI restores it to the held prefix instead of the live auto-dispatch tail, promotes open drafts to held on non-completed turns or workspace changes, and shifts pending steer recovery indices to match ([#7664](https://github.com/codewhale-hq/Codewhale/issues/7664)).
- Feishu bridge startup reattachment now replays the saved `activeTurnId` from its persisted sequence cursor, pins delivery to the original reply target/thread, guards cursor updates by `(chatId, threadId, turnId)`, prevents concurrent prompts from overwriting pending delivery, and clears terminal cursors only after delivery succeeds ([#7663](https://github.com/codewhale-hq/Codewhale/issues/7663)).
- `/import-claude` now distinguishes absent files from present empty or invalid JSON configs (surfacing source diagnostics instead of claiming nothing was found, including when `--apply` cannot write the markdown report) ([#7662](https://github.com/codewhale-hq/Codewhale/issues/7662)).
- `codewhale metrics --since` now filters sub-agent state records by timestamp before charging the 16 MiB receipt inspection cap so old entries do not hide recent runs ([#7661](https://github.com/codewhale-hq/Codewhale/issues/7661)).
- Release inventory verification with `--asset-dir` checks local staged `compiled-hosts.json` and checksum signature files when computing expected remote assets ([#7658](https://github.com/codewhale-hq/Codewhale/issues/7658)), and the catalog refresh workflow enforces `set -euo pipefail` so discovery failures fail the job ([#7659](https://github.com/codewhale-hq/Codewhale/issues/7659)).
- Hardened local dev test locking and background thread spawn handling: `scripts/build-lock.py` and `scripts/dev-cache.sh` isolate child process groups for clean signal forwarding, fix `nextest` `--config` placement and unlocked `CARGOWHALE=off`, and split `nextest run` compilation from execution via `--cargo-metadata`/`--binaries-metadata`; image preview decoding, Wayland clipboard helpers, ACP task spawns, control socket accept threads, and account revoke threads now clean up or log spawn failures cleanly (ratcheting `scripts/swallowed-errors-budget.json` from 14 to 7).
- Sub-agent durable state (`subagents.v3.json`) now serializes non-empty stores compactly, strips inline `checkpoint.messages` when non-continuable or backed by `subagent-transcripts/` (hydrating resume on demand), clears ephemeral `delivery_evidence.baseline` snapshots after verification and cancel preservation, ages out abandoned `WaitingForUser` and prior-session records by wall-clock timestamp, compacts automatically in four tiers before failing a terminal receipt write (syncing evictions back into live memory), and classifies unprunable store-limit errors as deterministic `ErrorCategory::State` (`subagent_store_limit_exceeded`) instead of retrying as transient. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) ([#7641](https://github.com/codewhale-hq/Codewhale/issues/7641)).
- Tightened `codewhale metrics` 16 MiB inspection cap handling: session metadata and `--since` filters now admit atomically before reading session bodies or tools, `RuntimeThreadStore` walks short-circuit immediately on cap hit, partial Fleet replay tasks are preserved and flagged, JSON and human headers report `retained_bytes`, `retention_limit_bytes`, `skipped_after_cap`, and legacy `receipt_inspection_exhausted`, and undated compaction audit rows no longer leak under `--since`. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) ([#7578](https://github.com/codewhale-hq/Codewhale/issues/7578)).
- Hardened verified file reads and permission diagnostics across platforms: Windows `\\?\` verbatim drive and UNC paths now match read deny-lists and opened-handle boundaries consistently, unlinked credential files behind symlinked `$CODEWHALE_HOME` directories stay blocked, `read_file` refuses outside-workspace hardlinks and reports workspace directories as execution errors, `read_media` reads through a single verified file handle, PDF byte staging runs off the async runtime and closes its write handle before `pdftotext` reads it, `permissions.toml` warnings now flag unreachable action-family rules (`rlm`, `tasks`, `automation`, `github`, `File`, `Git`, `Run`, `Web`) and surface through Runtime API listings, and `/permissions` and Simplified Chinese docs align `never` posture and root-only hook scope. Thanks [@Android-Login-Analysis](https://github.com/Android-Login-Analysis) ([#7576](https://github.com/codewhale-hq/Codewhale/issues/7576)).
- Waiting on a `request_user_input` form or tool-approval prompt pauses the engine's 30-minute Tools-phase stall watchdog until the prompt is answered, withdrawn, or timed out, then restores a fresh phase budget for post-answer work. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) ([#7654](https://github.com/codewhale-hq/Codewhale/issues/7654)).
- Oversized linear-session refusals now name `codewhale sessions export <id>` and `codewhale sessions trim <id> --apply`. New `codewhale sessions trim <id> [--keep-mib <MIB>] [--apply]` previews or applies an archive-backed trim that moves the oldest entries into `.journal-archive/<id>.jsonl` without splitting tool call/result pairs and refuses open sessions. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) ([#7653](https://github.com/codewhale-hq/Codewhale/issues/7653)).
- Slash completion, `/help`, and `codewhale docs-manifest` now list `/fleet context`, `/fleet board`, `/context limit`, and `/view-plan`. The documented `/worktree` command opens the same Git worktree manager as `/workspace worktrees`.
- `config unset` removes saved terminal preferences. CLI config commands and interactive settings now follow the same `--config` selection, including separate settings for adjacent custom config files.
- `execute_tools` suppresses unrelated suggestions for unknown tool names and guides independent batches toward `Promise.allSettled`.

- The terminal composer keeps an ocean-lit edge between turns. Brighter prompt text, a small permission marker and a clearer division between session state and measurements make the lower rows easier to read. At narrow widths, long custom model names yield to the model picker so the context percentage and the /compact warning stay visible.
- Workspace file edits stay tied to the admitted directory when a workspace path changes.
- Runtime API file writes can target a thread’s workspace. Check `thread_scoped_file_writes` before sending a write with `thread_id`.
- Runtime API thread summaries include the last recorded user prompt or accepted steer time when available.
- Runtime API thread summaries identify threads created by an automation.
- Opening an external agent list checks installed CLI versions. Codewhale starts ACP verification when you select or run an agent.

- Request previews account for first-turn skill context. A profile can set `[skills] always_load = []` to clear inherited preloads.
- Compact Home rows keep the full action name and shortcut, and tighten spacing to show the keyboard navigation hint when it fits.
- `/cache warm` now includes the provider’s warning in the warmup result when it omits incompatible tools. (#5633)

- Adaptive evidence receipts now link completed Bash output to its originating tool call, including failed commands. Headless stream events carry the saved artifact details for both outcomes.

- **Cache-safe Turn-1 available-skills context and `[skills] always_load` preloading:** installed skills (trusted project roots, `~/.codewhale/skills`, enabled plugins with descriptions, and compatible roots excluding Cursor/Claude vendor defaults under `/.cursor/` and `/.claude/`) are now surfaced once per parent session in a bounded 3-tier `<codewhale:runtime_event kind="skills_context">` history message—keeping the static system prompt cache-stable and automatically re-injecting after `/compact`—while sub-agents continue loading skills on demand via `load_skill`; `[skills] always_load` preloads named skills' full bodies at session start (64 KiB/skill, 128 KiB total, failing loud if a configured skill is missing or disabled). Thanks [@SparkofSpike](https://github.com/SparkofSpike) ([#7648](https://github.com/codewhale-hq/Codewhale/issues/7648)).
- **Windows junction delegated-store cutover regression coverage:** added Windows junction cutover regression tests verifying that `ensure_subagent_store_cutover` admits legacy delegated sub-agent stores when `.codewhale` is relocated behind a junction. Thanks [@SparkofSpike](https://github.com/SparkofSpike) ([#7617](https://github.com/codewhale-hq/Codewhale/pull/7617)).
- **Fail-closed `codewhale exec` receipts (`--json` and `stream-json`):** every `codewhale exec --json` run (including failures before the model is called) now emits one summary object carrying `success`, `status`, `termination_reason`, `stop_reason`, `usage` (`null` when unreported instead of synthetic zeros), `usage_status` (`complete`, `partial`, or `unreported`), and `agents`; terminal `stream-json` `metadata` events (including `--agent` runs) carry `usage_status`, token counts when reported, and `stop_reason` when observed.
- **Action-family telemetry reports canonical per-action names:** `tool_usage` now reports `Git`, `Run`, `Web`, `tasks`, `automation`, and `github` calls under their canonical per-action name (such as `git_status` or `task_gate_run`) instead of the family name.
- **Bridge message splitting preserves wide Markdown code fences:** `splitMessage` in `bridge-core` now tracks each open fence's backtick width and info string, closes only on an empty-info fence at least as wide (keeping shorter inner fences literal across CRLF/LF line endings), and falls back to sending the original text unsplit when reopening and closing a wide fence would exceed the character or UTF-8 byte budget. Thanks [@NieZhuZhu](https://github.com/NieZhuZhu) ([#7640](https://github.com/codewhale-hq/Codewhale/pull/7640)).
- **A slow verifier no longer holds the turn:** with `background` omitted, `Run` `action: verifiers` (`check` family card label) starts the built-in gates as background jobs, returns the ones that finish within 30 s and leaves the rest running under their task ids, instead of blocking for up to 10 minutes. Calls with an explicit `timeout_ms` still run in the foreground. `level: quick` no longer runs `cargo check --workspace --all-targets` (workflow completion gates still compile Rust), and cancelling a gate kills its process group at once.
- **Steering while tools run:** a steer sent during a tool batch skips the calls that have not started and refunds their per-turn budget, and a running read-only call is cancelled and reported as interrupted instead of as never run. Pressing Esc after a steer still drops the steer. Several `tool_search` calls in one response now run alongside the rest of their batch instead of after it.
- **Tool lifecycle truth and mid-turn steering:** tool items in the Runtime store and TUI tool cells stay `queued` (neutral dim glyph, no spinner motion) until real dispatch (`tool.execution_started`), `exec --output-format stream-json` and TUI session/shell clocks measure execution time excluding queue and approval waits, and unrun skipped/cancelled calls show as `Stopped` in the TUI instead of `Failed`. Steers from any client (TUI, Desktop, mobile, HTTP) now stop running parallel read-only calls, release foreground shell waits, refuse further `execute_tools` / `rlm` nested calls, skip remaining hook/guardian gates, and withdraw unanswered approval cards on owner steer (cancelled receipt, never denied). Dropped unbounded auxiliary review/refutation model calls also record missing-usage rows.
- **TUI input, queue, and help-table polish:** removed the bare `r` Auto-Review retry approval shortcut (use `/permissions blocked approve`); held queued follow-ups (including control-socket `message` entries) after `Esc`, a stop word, or a failed turn until you press `Enter` on an empty prompt or `/queue send` (each `Enter` sends the oldest waiting message); removed the 500 ms double-tap `Enter` steer window; grounded the posture bar's `"Esc to interrupt"` hint in the real Esc dispatch rules and made multiline `Alt+Enter` hints truthful; removed the expired `F7` OrcaRouter partner offer; aligned `/help` keybinding rows (`Ctrl+Alt+0` toggles the workbar, `Alt+!`–`Alt+$` focus its panels, `Ctrl+Home`/`Ctrl+End`/`Alt+G`/`Alt+Shift+G` share one row) while removing stale qualifiers; gave `execute_tools` cards live inner-call progress, compact final call summaries, and readable failure lines (preserving raw JSON in Source mode and the `Alt+V` pager); and removed inline screen mode (`/inline`, `/fullscreen`, and `tui.alternate_screen`, while existing config files carrying `tui.alternate_screen` continue to load; use `--no-mouse-capture` or `tui.mouse_capture = false` for native terminal selection).
- **Goal loop & read-only verifier gate (`[goal]`):** `[goal] complete_judge` and `[goal] blocked_judge` now apply in Plan mode as well as Agent mode, keep concrete judge findings instead of discarding them, refuse judged claims on non-active goals, and spawn one read-only `verifier` sub-agent (inspecting `git status`/`git diff HEAD`/files with bounded checks and prior-gap anti-ratchet tracking) instead of the old text-only critic call; unverifiable or unavailable checks yield cleanly with a notice naming the verifier `agent_id`. Removed unused `goal_loop` budget helpers (`DEFAULT_GOAL_MAX_STEPS`, `is_success`, unused `GoalBudget` constructors, and `time_budget_seconds` from `GoalBudget`), the unread `contract_fingerprint` field on `GoalSnapshot`, and the removed time-budget wording from goal budget notices.
- `Git` status reports the HEAD commit and staged, modified, untracked and conflicted counts, and says when it was limited to a path. `codewhale doctor --brief` works without `--installs`, `codewhale models` prints fetch times as dates, sub-agent rosters call usage complete only after every worker has finished (and configured Fleet routes avoid false `unverified` labels), the `forget` skill now updates installed copies that were never edited and names both ways to turn memory on, `build-lock.py` prints waiting status after 2s contention, and a sub-agent's copy of the MCP status note never includes a server the sub-agent cannot use.
- On Windows, verifier commands start inside a Job Object so Stop can also end the helper processes they launch.
- Native stdio submissions recover a lost acknowledgement through the Runtime’s saved operation receipt. Disconnecting during admission cleans up the matching turn without resubmitting the prompt.
- External agent discovery and launches use the first compatible installed CLI when an older copy comes first on the executable search path.
- Compaction checkpoints list the sub-agent IDs from the condensed turns with the last status seen for each, so the parent can still check on, wait for or stop its sub-agents after `/compact`.
- **TOCTOU-hardened `read` / `read_file` and PDF/OCR opens, unreachable `permissions.toml` warnings, and `exec --hooks` scope help:** workspace reads open component-by-component without following symlinks (`WorkspaceFile::open_shared`), outside-workspace reads verify the opened file descriptor's kernel-resolved canonical path against credential/denylist/root boundaries before reading, and PDF/OCR extraction consumes verified bytes instead of reopening target paths by name (#7576); unreachable `permissions.toml` rules (`tool = "*"` deny, non-canonical aliases like `write`/`edit`/`read`, or `path` filters on non-file tools) warn on load and in `/permissions` (#7575, #7576); and `codewhale exec --hooks` help states that operator hooks gate the root agent and do not run for in-process sub-agents or Fleet workers (#7576).
- **Filter-first `codewhale metrics` / `stats`, resolved `--since` UTC header, legacy partial warnings, and durable sub-agent lifecycle/usage accounting:** unmatched sessions no longer leak `accounted_usage_sources` into `--project`/`--since` stats reports, out-of-window Runtime turns are pre-filtered before retention while preserving cutoff-straddling turns, native human output prints the resolved UTC `Since:` cutoff, and legacy text output warns on receipt read gaps or 16 MiB cap exhaustion (#7578); terminal sub-agent `agent.spawned`/`agent.completed` audit events persist before active-session UI filtering, headless `codewhale exec` persists the same sub-agent audit events, and `subagents.v3.json` persists and reads measured `agents[]` usage while keeping unmeasured usage unknown (#6315).
- **Cross-provider compaction prompt-cache reuse:** compaction summary requests now send the turn's default `tool_choice` (`auto`) across all providers (switching to `"none"` only on retry after a tool-call reply), apply per-request image capping over the full history before tail slicing, clear `last_request_tools` and stale per-turn `allowed_tools` on session restore/switch, and reconstruct active tools for manual `/compact` right after `/resume` (#7564).
- **DSH `0.2.2-rc.2..rc.5` plugin compatibility, `ToolGuardDenial` security fix, Linux `bwrap` sealing, SQLite `LIMIT +?`, and OSC 8 URL cap:** `ToolsShim.guard()` now denies `{ reason }` objects without requiring `kind: 'deny'` (never failing open while remaining deny-only), the DSH importer accepts `0.2.2-rc.2..rc.5` and `'wsl'` platform entries, `@deepseek-ai/dsh-error` exports the single unified `HarnessError` shared with `@deepseek-ai/dsh-llm`, `@deepseek-ai/dsh-tools`, and `AttachmentError`, `BundleInfo` includes the optional `update` field, `WITHHELD_ACCOUNT_METHODS` covers `0.2.2-rc.2+` account methods, and `docs/DSH_PLUGIN_COMPAT.md` matches live behavior; read-restricted Linux `bwrap` seals synthetic `/dev` and `/` with non-recursive `--remount-ro` and emits physical policy/exception mounts parent-before-child; 5 hot SQLite queries use `LIMIT +?N` to avoid per-execution statement recompiles; and OSC 8 hyperlinks cap sanitized targets at 8,192 bytes with balanced open/close emission.
- **Update notices, `/init cancel`, unreadable slash commands, and dead legacy undo cleanup:** `UpdateNotice` names `pnpm`/`bun`/`yarn`/`volta`/`mise` and prints prose guidance for read-only/system installs without broken backticks, narrow What's New wraps cleanly, auto-update staging spawn/exit failures are recorded, `/init` honours `BackgroundCancel` before `.gitignore` mutation and scan phases, unreadable or >1 MiB command files surface load errors instead of vanishing silently, non-refusal parent-dir `sync_all` errors propagate in session export, and the dead legacy undo outcome path plus 28 unused `CmdUndo*` localization keys were removed (CW-8377, #7464, #7465, #7468, #7469, #6145, #6970).
- **Community hardening PRs:** translated partial metrics report docs in Simplified Chinese (Thanks [@Lanqiao-Luca](https://github.com/Lanqiao-Luca), [#7596](https://github.com/codewhale-hq/Codewhale/pull/7596)), aligned the Feishu and WeCom bridge group prefix documentation with the live `/ds` command prefix (Thanks [@divya0795](https://github.com/divya0795), [#7636](https://github.com/codewhale-hq/Codewhale/pull/7636)), and fixed reliability, TUI, SDK, bridge, provider, website, and runtime issues across `#7582`, `#7584`–`#7595`, `#7597`–`#7599`, `#7601`–`#7602`, `#7604`–`#7616`, `#7618`–`#7625`, `#7627`–`#7635`, and `#7637`–`#7639` (Thanks [@NieZhuZhu](https://github.com/NieZhuZhu)).
- **Opt-in unknown-outcome stream retries, sibling bridge/SDK/TUI/web hardening, and relocated-root / execpolicy gates:** added opt-in `[stream].unknown_outcome_retries` (default `0`, maximum `3`; `#7579`) with matching Simplified Chinese config docs (`docs/zh_hans/CONFIGURATION.md`), documented alongside sibling fixes for bridge multi-select/UTF-8 splitting/table inline code/SDK query cancellation, TUI modal `handle_paste` parity & short-terminal scroll clamping, web search highlighting/copy/i18n route state, symlink-safe relocated `.codewhale` admission, and nix clustered-flag execpolicy coverage.
- **Terminal picker, UX, redaction, runtime, and packaging fixes:** wired `SegmentedMeter` into `/context`, live search counts into `/config`, `c` Markdown catch-up digest into `/subagents`, browse-then-trust cues into `/extensions`, provider search aliases + live `(N of M)` counts + collision-safe date labels + ACP capability summaries into `/provider`/`/model`, quick-launch ACP agents and priority attention items into `Ctrl+K`, multi-field + `Ctrl+R` recovery filter + `◆ Recovery` badges into `/resume`, universal `handle_paste` parity across modal pickers/pager/fleet setup, SIMD regex prefilters for secret redaction (#7347), CNB checksum-manifest warning fallback (#7583), Feishu `CODEWHALE_*` env/reply clamping (#7477), ACP rollback/delta UTF-8/stopping-turn `409` fixes (#7524), R5 web-scrape/verifier/tombstone fixes (#7461), LSP `ProcessTree` cleanup and bounded atomic `state`/`snapshot`/`net` hardening (#6557–#6560), and TUI UTF-8/scroll/freeform-input fixes (#7469, #7474).
- **Live ChatGPT `/v1/models` context windows, reasoning efforts, and `/context` provenance:** `openai-codex` now parses provider-reported `context_window` limits (for example `500,000` on `gpt-6.2-sol`/`gpt-6.1-terra`/`gpt-6.1-sol` and `272,000` on `gpt-6.2-astra`/`gpt-6-*`/`gpt-5.6-*`) and supported reasoning levels (`low`..`ultra`), auto-refreshes pre-0.10.5 cached rosters missing context windows, and surfaces `ContextWindowSource` provenance in `/context` with warning styling for unverified fallbacks.
- **Systemic provider metadata, Ollama context preservation, and reasoning effort controls across 52 providers:** preserved Ollama `/api/show` and `/api/tags` `context_length` beyond the 60s `/api/ps` window; added 3-tier `provider_lake` limit precedence (`Live`/`CloudFacts`/`ConfigOverride` > curated `reviewed.intrinsic` > live `models.dev` > bundled catalog); unified `/v1/models` limit and capability extraction across gateways and OpenAI-compatible providers (`Telecomjs`, `Edenai`, `Zenmux`, `Concentrate`, `OpenRouter`, `Codewhale`, `Anthropic`, `Google`, `Mistral`, `Groq`, `Fireworks`, `Novita`, `Together`, `vLLM`, `SGLang`, `Custom`); fixed `api_url` version-segment handling for `Google`, `DeepInfra`, and `Opper`; enabled `vLLM` and `SGLang` live catalog ownership; classified official alternate endpoints (StepFun `/step_plan/v1`, Z.ai BigModel coding, Kimi Code) as `"official"` in `codewhale doctor`; enabled `MiniMax-M3.1-Flash` reasoning controls; clamped OpenRouter/OrcaRouter/Together/Novita efforts against published `reasoning_options`; and wired live Codex efforts into the model and provider pickers.
- **`codewhale metrics` counts terminal-only sub-agents, compactions, tool outcomes, and partial reports:** terminal sessions now record sub-agent spawn/completion audit events and `codewhale metrics` reads saved `subagents.v3.json`/`v1.json` state read-only without double counting (#6315); native `stats.compaction` ingests `compaction.completed`/`context.compaction` audit receipts and prints summarizer token totals (#6368); terminal sessions save explicit tool outcomes, metrics keep missing or invalid legacy flags unknown unless a matching Runtime receipt establishes the outcome, and anchor failure classification to the failure line including `"exited with code"` as `CommandExit` (#6011); session/thread/turn filters now run before full body parsing and budget admission, and hitting the 16 MiB inspection cap returns a partial report with a warning instead of exiting with an error (#7578). Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX).
- **MCP resource/prompt/auth I/O releases the pool lock, lifecycle outbox flush reports failed local writes, and process trees disarm after clean waits:** `read_mcp_resource`, `mcp_read_resource`, `mcp_get_prompt`, and `authenticate_tool_target` release the MCP pool lock during async I/O while enforcing approval checks and keeping local skill verification outside live-call failure accounting (#7461); `LifecycleOutbox::flush` returns an error when an earlier local append failed (#7466); snapshot delta and dependency git helpers disarm their `ProcessTree` after a completed wait (#6558); and unused `PetLiveTape` telemetry code was removed (#6557). Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX).
- **Terminal onboarding, saved-team views, and route pickers finish remaining audit fixes:** session-save failures surface cleanly across session transitions (#7464); fleet detail, list, and setup views localize their remaining labels and prompts across all 15 language packs (#7469); and provider-route picker state stays aligned across routes (#7474). Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX).
- **Sub-agent docs/sentinels, native clipboard limits, and Xiaomi `api_key_env` endpoint selection:** sub-agent docs now state the default spawn depth of 3 and `read_only` shell clamping / deny-rule behaviour, and cancelled/interrupted sub-agent sentinels report `"cancelled"`, `"interrupted"`, or `"truncated"` rather than `"complete"` (#7434); native clipboard text reads are capped at 16 MiB and image pastes enforce dimension, 128 MiB RGBA, and 20 MiB PNG bounds failing closed (#6561); and Xiaomi endpoint auto-selection now checks route-bound `api_key_env` between config keys and `MIMO_API_KEY` while preserving explicit `base_url` overrides and both `[skills]` settings (#6559). Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX).
- **External ACP agent process cleanup, sign-in state, and typed control refusals:** stopping an external ACP worker now reaps escaped descendant processes after verifying their start time, external agent listings report sign-in status, and unsupported external-agent controls return a typed `unsupported_control` error. (#7524)
- **A config file that fails to load now says which setting is wrong:** an unknown key reads `unknown setting "listing_max_chars" in [skills]`, a wrong type reads `invalid value for skills.listing_budget_fraction`, and a TOML syntax error gives the line and column. The same applies to the permissions file, `codewhale model list` and route-preference edits, and `codewhale config doctor` (which now fails with that diagnosis instead of reporting an unloadable file clean). File contents and values are still never printed, and a key or table name that does not look like a setting name is left out. This matters now that `[skills]`, the bundled skills table and `[catalog]` reject unknown keys.
- **The permission and sandbox docs say which control covers which surface:** the configuration, modes, hooks, MCP, sandbox and authorization-order pages claimed more than the code enforces in several places. They now say that a path rule covers only the one tool it names and that rules must use `read_file`, `write_file` and `edit_file` (a rule written with `write` or `edit` matches nothing); that the workspace boundary confines file tools and not shell reads; that `sandbox_denied_read_paths` reaches a shell only when it is sandboxed, so not in Full Access; that repository law covers `write_file`, `edit_file`, `apply_patch` and `fim_edit` and not shell commands or MCP tools; that operator `tool_call_before` hooks gate the root agent and not sub-agents; that a matching `allow` rule clears approval in `never` too; and that local MCP servers run without a sandbox wrapper. The authorization-order page gains a table of controls against surfaces, read from the code. No behaviour changed. Reported by @Android-Login-Analysis. (#7575, #7576)
- The Git tool's history, diff and merge-preview commands, and the other review helpers built on the shared Git setup, no longer start a program named by a repository's signature or merge-driver settings. A merge preview reports a conflict for a file whose repository merge driver would otherwise have run.
- Codewhale's own Rust toolchain probes (the post-edit `rustfmt` pass and the version line in `codewhale doctor`) no longer let a repository's `rust-toolchain` file choose the program that runs. A plain channel name in that file is used only when that toolchain is already installed; a pin that names a path is ignored, and these probes tell rustup not to download a toolchain. These probes run from the Codewhale home (or your home directory when it does not exist yet), and Codewhale no longer creates a directory for them. A toolchain file in that directory or above it (possible when the Codewhale home sits inside a project) makes the probe skip unless a plain installed channel from the project or `RUSTUP_TOOLCHAIN` is already set. The probes also search only absolute `PATH` entries and skip when `RUSTUP_HOME`, `CARGO_HOME` or the home directory variable is a relative path. The doctor line now reports the default toolchain on this computer.
- Quick Open and the Files filter find nested files in the active conversation’s workspace.
- In the Engine's sandbox-run helper on Unix, the command's process group is ended before the command is reaped, so its exit code is collected and reported in the "Command failed with exit code N" error while the process itself exits 1.
- Explicit Runtime shutdown stops the background shell jobs it owns, including jobs started before a thread's first turn. Their final status remains available to clients. Session store switches are refused while owned jobs are still active.
- Terminal notifications now report queued sends only after acceptance and clear an earlier hotbar or permission-save failure when its retry succeeds. (#7464)
- The terminal saved-team picker now shows its selection, team scopes, migration prompt, delete confirmation and keyboard hints in the chosen UI language. (#7469)
- Reopening an older session preserves user messages that begin with a summary heading, including a paste identical to its saved summary. (#6557, #7562)
- Non-streaming model responses report which incompatible tools the provider route omitted, with the same bounded names and total count as streaming requests. (#5633)
- Workflow simulations reject a generated node that would reuse the ID of a later step, including a step in a nested group. (#6559)
- The terminal stays responsive while a new message resolves file and Git mentions. Cancel still restores the unsent message. (#6561)
- **Making room keeps a message that starts with a summary header:** a user message that begins with an old compaction summary header (for example a pasted transcript) is no longer mistaken for a checkpoint and dropped on the next compaction. Thanks [@NieZhuZhu](https://github.com/NieZhuZhu) ([#7565](https://github.com/codewhale-hq/Codewhale/pull/7565)).
- **Inline skill completion after Chinese or Japanese text:** typing `/` or `$` straight after CJK text or full-width punctuation, as in `请用$my`, now opens the skill completion list, as `@` file mentions already do. Thanks [@chuenchen309](https://github.com/chuenchen309) ([#7563](https://github.com/codewhale-hq/Codewhale/pull/7563)).
- **Angle-bracketed Markdown hyperlinks keep their OSC 8 targets:** links written as `[label](<https://...>)` now keep their clickable terminal target, and streamed link cells repaint when the closing chunk supplies the URL. Thanks [@ZainnQureshii](https://github.com/ZainnQureshii) ([#7577](https://github.com/codewhale-hq/Codewhale/pull/7577)).
- **Brazilian Portuguese cache hit/miss labels in `/tokens`:** translated the `pt-BR` cache count summaries (`acertos` / `falhas`). Thanks [@jepharaujo](https://github.com/jepharaujo) ([#7580](https://github.com/codewhale-hq/Codewhale/pull/7580)).
- **`/compact` and automatic compaction send the turn's tools and, on DeepSeek, its `tool_choice`:** a manual `/compact` now carries the tools the last turn sent, and on DeepSeek the summary request sends the same `tool_choice` an ordinary turn sends instead of `none` (except in strict tool mode with thinking off, where a turn sends `required` and the summary keeps `auto`), so the summary request can start with the same bytes as the turn before it. A summary reply that calls a tool is treated as unusable and retried once with the stricter prompt; if that also fails, the conversation is kept unchanged. Thanks [@LmeSzinc](https://github.com/LmeSzinc) for the audit-log numbers that pinned this down. (#7564)
- **Contained processes are killed when Codewhale exits on a signal:** process groups started for `sandbox run`, verifier gates, hooks, MCP servers and other contained helpers are now killed on SIGINT, SIGTERM or SIGHUP, a crashed MCP server's leftover processes are killed as soon as its exit is seen, and a timed-out or stopped verifier gate kills its whole process tree on Windows. (#6558)
- **A failed or timed-out Python REPL round no longer leaves child processes behind:** the round, and REPL shutdown, now kill every process the interpreter started, not only the interpreter. (#6559)
- **A lane start that fails after creating its worktree no longer orphans it:** the failed lane records the worktree and branch, and the worktree TTL applies. (#6558)
- **Workflow `expand` nodes are checked before they run:** an unknown `source`, a duplicate generated id, or a generated node that refers to an unknown or unfinished node is now rejected. (#6559)
- **`/undo` works on a turn made by `codewhale exec --auto`:** exec turns now record restore points, so they can be undone after you resume the session in the terminal. (#6970)
- **`/undo` right after interrupting a turn no longer refuses:** it waits for the interrupted turn's closing restore points to be written. (#6970)
- **`tool_search` results no longer evict each other:** tools found by a search are protected from eviction for the current and next turn, so alternating searches keep their tools. (#6969)
- **Anthropic requests no longer send `tool_choice` without tools:** when every tool is left out of a request, the tool choice is left out too.
- **Stale approval receipts say what happened:** a stale or foreign approval is recorded as resolved only when the engine accepted the denial, and as a failed resolution otherwise. (#7464)
- **A failed reset or recovery snapshot is shown:** the transcript gets an error cell and a sticky toast instead of a passing status line. (#7464)
- **`/load` and `/resume <file>` refuse session files over 256 MiB** before reading them. (#7464)
- **`/skills` changes refuse to run when the config cannot be loaded:** install, update, remove, trust, sync and registry commands no longer fall back to the default network policy, size cap and registry URL. (#7464)
- **More of the terminal follows your UI language:** Fleet setup role and model rows, Fleet rename, copy and select notices, the Fleet list summary, the worktree manager and the command palette are now translated. (#7469)
- **A failed Fleet list scan says so** instead of showing "No saved teams yet". (#7469)
- **Middle-click paste goes through the shared paste path:** a PRIMARY selection pasted with the middle button now follows the same rules as any other paste.
- **The model picker keeps model IDs that differ only in case.**
- **`codewhale web` refuses an unusable `CODEWHALE_WEB_DIST`:** a set value that is not a directory, is a symlink or has no `index.html` stops start-up with the reason. When `CODEWHALE_WEB_DIST` is set and `codewhale web` attaches to a Codewhale that is already running and serving a different client, it stops and says so instead of opening the other one; with the variable unset it attaches to what the running Codewhale serves and names the build directory if the running instance serves one. (#7237)
- **With `CODEWHALE_WEB_DIST`, every asset served from `/static/` carries `Access-Control-Allow-Origin: *`** (hashed or not) so the sandboxed plugin host frame can load it, and `/plugin-host.html` is sandboxed by its own Content-Security-Policy (`sandbox allow-scripts`). (#7235, #7236, #7237)
- **A project config with an invalid `approval_policy`, `sandbox_mode` or `allow_shell` stops the launch** instead of the value being skipped; `--no-project-config` ignores the file.
- **Windows: `codewhale sandbox run` starts the command suspended inside its Job Object,** so it cannot escape containment before it is assigned. (#6558)
- **Windows: `codewhale exec` no longer leaves a thread holding stdin** when no piped input arrives within the grace period. (#7474)
- **`shadow_gate = true` on a chat router,** or an `[auto.router]` table holding only `shadow_gate`, is shown as a failing router instead of being ignored. (#6603)
- **Browser client:** the saved-session view hides internal turn metadata; the approval card leads with the request and shows Allow and Deny first; "No matching threads" and "Choose a thread" no longer appear over real content.
- **The installer's `.codewhale-install.sha256` receipt** is no longer reported as an unknown recently changed file.
- **A plain `codewhale doctor` after `doctor --fix`** notes the recovery folder instead of listing it as needing attention.
- **Removed the unlabelled left and right arrow hint from the Help footer.**
- **`codewhale update` and the install inventory agree on Cargo installs:** both use one rule to decide whether a file in `~/.cargo/bin` is Cargo's, and the update-check cache is written with fsync and a unique temporary file.
- **Cheaper workflow progress, visible disk-sync failures, review diffs that stop when cancelled:** workflow progress and event lines no longer force a full disk flush each; the next run snapshot flushes them, a newly created journal still syncs its directory, and a recovery snapshot written after a crash-torn last line is no longer lost. Directory syncs after a new journal, approval log or state file now log a warning on real failures (for example EIO, ENOSPC, or a directory that cannot be opened) and stay silent only when the filesystem cannot sync directories. A cancelled or dropped review now stops its local `git` diff instead of letting it run to completion. Thanks [@NieZhuZhu](https://github.com/NieZhuZhu) for the durability and directory-sync groundwork in #7561. (Refs #7461, #6561)
- **Ask asks before every command, read-only ones included:** in Ask, a shell command the Engine classes as read-only (such as `ls` or `git status -s`) ran without a card, while its description promises it asks before every edit and command. It now opens the card like any other command, and a code-mode program with no session permission gate refuses shell calls in Ask because it cannot ask. Sub-agents still run their bounded read-only commands without a card, so read-only scouts keep working when no one can answer. Accept Edits, Auto-Review, Full Access and Plan are unchanged.
- **A slow Codewhale account service no longer holds up the start of a turn or Stop:** a signed-in turn waited up to 10 seconds for the account profile read before it started, and Stop did nothing until that read ended. Each turn still reads the account profile, but waits at most one second for it and never past Stop; a slower read (5 second limit) finishes in the background and the next turn uses it. Until then the turn uses the last profile loaded for that account, or the local constitution with a one-time notice that account preferences are still loading. A signed-out local constitution is read fresh every turn. A hosted turn stopped during admission records the interrupted turn and skips loading tools it cannot use. Why the account service is slow for the Engine in production is still being investigated.
- **Plugin, project and global commands such as `/ship` now run in the Desktop:** a turn sent over the Runtime API as `/name args` is expanded with the same command registry and template the terminal uses, so the model gets the command's instructions instead of the bare text. The command's tool list can only narrow the turn's tools, a plugin command whose plugin is no longer trusted is refused, a retry with the same `operation_key` still replays the turn it already started, the turn's response names the command that ran, and the command catalog marks these commands `runtime_expands` so clients stop showing them as terminal only.
- A blocked submit or mid-turn steer keeps the hook’s reason with the restored input. Deferred startup hints clear when their draft clears. (#7464)
- Onboarding keeps the provider and trust results visible in their own screens while temporary footer notices expire. A new action cannot append an unrelated message to a route-save result. (#7464)
- Composer, file-mention and context-menu hints keep their normal priority even when a filename contains words like “error” or “failed”. Copying a transcript cell shows the clipboard receipt after a turn finishes.
- `/clear` keeps the current conversation and queued input if it cannot prepare the new session for saving.
- `/effort` and `/thinking` report a failed Work receipt and keep the previous reasoning preference when a change cannot be recorded.
- The saved-team editor shows model choices, reasoning settings and edit controls in the selected terminal language. (#7469)
- Saved-team deletion receipts, legacy file details and migration results use the selected terminal language. (#7469)
- The terminal stays responsive while steering a running turn or previewing a request that includes file and Git mentions. Queued steers are prepared in order.
- Managed background commands on Unix finish process-group cleanup before reaping the leader, including when cancellation is requested. (#6558)
- Foreground shell commands use one timeout for writing stdin and waiting for completion, and return captured output when that timeout expires. (#6558)
- Foreground shell commands now clean up their child processes when writing input fails. (#6558)
- Context estimates count Chinese, Japanese and Korean text by character, including in mixed-language prompts and tool output. Compaction uses the same estimate when fitting older user messages within the retention budget. (Refs #6561)
- The terminal records an error when the Engine cannot dismiss an inactive approval or question. Compaction notices use their assigned severity and leave other status messages intact. (#7464)
- **Session switch adopts a populated Runtime store:** switching to a conversation whose Runtime store already holds a thread record no longer refuses the switch; the check tests the store being left, not the target, and the host keeps its own store until the switch explicitly releases it. Thanks [@Serendo](https://github.com/Serendo). (#6225, #6418, #7451)
- **Treat `find -delete` as a destructive action in execution policy:** `execpolicy` now treats `find ... -delete` like `find ... -exec rm`, so a deny rule for `rm` blocks it and it no longer matches a narrow allow rule (Ask already asked before `find -delete`, and Auto-Review already asked for critical paths), alongside Windows CI linker and test ceiling tuning (#7512). Thanks [@WTFitsmemyself](https://github.com/WTFitsmemyself). (#7496)
- **Telemetry disclosure accuracy, first-party-only PostHog removal, `TOOL_NAMES` parity, `models.dev` gating, and Runtime API toggle:** removed the optional PostHog forwarding sink, tests, docs, legal copy, and locale mentions so usage counts are 100% first-party (`telemetry.codewhale.net` -> Cloudflare Analytics Engine); aligned telemetry descriptions across `README.md` (+ 18 translations), `config.example.toml`, `docs/TELEMETRY.md`, `docs/zh_hans/TELEMETRY.md`, website trust docs, and `/settings` hints with Schema v4 (built-in providers, bundled public-catalog model IDs with custom/local models mapped to `other`, aggregate token totals, and built-in tool counts); synced the 7 missing built-in tools (`context_archive_*`, `terminal_*`) into `telemetry-ingest/src/schema.ts` and `docs/TELEMETRY.md`; disclosed and gated the 24h `models.dev` background catalog refresh behind `[catalog] auto_refresh` plus automatic CI/`DO_NOT_TRACK` suppression; widened `DO_NOT_TRACK` parsing to the Console Do Not Track spec; and made `telemetry` editable through `POST /v1/config`.
- **Engine, app-server, extension host, fleet, subagent, RLM, config, hooks, MCP, TUI, and VS Code/bridge hardening:** addressed public audit findings across engine core, runtime threads, subagents, app-server lease rollback, extension host, fleet work graph, RLM batch guards, config, skills/plugins/secrets, MCP setup/registry, TUI sessions/pickers/clipboard, bridges, and component hardening. Thanks [@NieZhuZhu](https://github.com/NieZhuZhu) (#7481, #7483, #7484, #7489, #7492, #7493, #7495, #7501, #7532, #7533, #7534, #7535). (#7498, #7499, #7503, #7515)
- **Security hardening across read-only shell git, automations, remote runtime probes, hooks, grant persistence, and URL/log redaction:** hardened read-only and auto-approved git commands against repository config helper hooks; rejected elevated `allow_shell`, `trust_mode` and `auto_approve` on Runtime API automation create/update (HTTP 400) and refused to dispatch unattended automation runs carrying them or a bypass posture; removed the runtime token from the command line of the Tencent Lighthouse runtime unit and of the unit `codewhale remote-setup` writes, from generated runbooks, and from the production deployment guides (see the upgrade note under Security); enforced HTTPS and disabled redirect following on non-loopback lifecycle-outbox webhooks (Fleet alert webhooks are unchanged and still follow redirects); when revoking a single grant cannot be written, returned the error, and after any failed revocation write stopped honouring standing allow grants for the running process, and surfaced posture-save failures; made the shared URL display redactor mask the user and password and the values of sensitive query keys in a `://` URL that does not parse, when the user and password come before the first `/`, `?` or `#`, and removed credentials, query strings and fragments from the git remote `/init` shows; made verbose logs show a tool call's name, call id and argument size instead of its arguments; and blocked loopback, link-local, metadata, unspecified and multicast targets, including IPv4 addresses embedded in IPv6 forms, in remote runtime probes (private LAN ranges stay allowed).
- **ACP posture modes and discovery hardening:** before each prompt, an external ACP agent is put in a mode it offers that asks before edits or cannot edit when the posture is Ask, Auto-Review, Never or plan; agents with no such mode still run and the turn records `posture_not_enforced`. Discovery probes allow 30s, run at most 4 at a time, and an agent with a minimum version whose version cannot be read and whose handshake fails now reports `version_unknown` instead of `no_acp`. (#7504)
- **Responses cache-miss usage fidelity and conformance fixtures:** kept missing `input_tokens` cache-miss counts unknown (`None`) instead of fabricating zero and added Responses stream usage normalization fixtures. Thanks [@SamhandsomeLee](https://github.com/SamhandsomeLee). (#7527, #7528)
- **Windows desktop-shell exclusion (`ShellExperienceHost.exe`):** matched `ShellExperienceHost.exe` case-insensitively in the Windows desktop-shell filter. Thanks [@deosiree](https://github.com/deosiree). (#7513, Refs #7474)
- **Background shell ambient scene and idle CPU:** fixed ambient scene polling when background shells are active. (#7518, Refs #6728)
- **DSH importer scan cap and named group closures:** raised the npm dependency scanner's per-file limit from 2 MiB to 8 MiB so bundled client JS assets in `dsh-pet`, `dsh-univer-office` and `dsh-genui` no longer fail the scan-limit check (`dsh-pet` and `dsh-univer-office` still need npm network approval at import review), and included named `group: true` modules such as `dsh-mnemon/bundle` in the reviewed module closure.
- **`/effort` and the reasoning-effort picker now accept `low` and `medium` on Ollama Cloud:** removed the picker's duplicate catalog effort parser in favor of `ReasoningEffort::catalog_effort_values_for_offering` and `from_catalog_token`, and aligned Ollama Cloud's picker ladder (`auto`, `off`, `low`, `medium`, `high`, `max`) with the engine. (CW-8360)
- **`/rlm` now reaches the discoverable `rlm` tool:** `/rlm` no longer tells the model to emit ```` ```repl ```` fences or forbid `rlm` actions, and the canonical `rlm` tool (`open`, `eval`, `configure`, `close`, `session_objects`) is admitted via `tools.load(["rlm"])` inside `execute_tools` (or `tool_search` when `execute_tools` is absent) while legacy `rlm_*` aliases stay hidden. (CW-8360)
- **Removed duplicate TUI `login` and `logout` subcommands reachable through `codewhale run`:** `codewhale run logout` no longer clears saved provider API keys and `codewhale run login` is removed; use `codewhale login`, `codewhale logout`, and `codewhale auth ...` instead. (CW-8360)
- **`codewhale model resolve` agrees with turns:** removed the reviewed-selection admission gate (`admit_reviewed_selection`) so `codewhale model resolve` no longer refuses model IDs that `/model` lists and turns accept; live-catalog refusals (`fetched_at > 0`) and Ollama's placeholder default refusal stay in place. (CW-8360)
- **User config is now the single source of workspace trust:** removed repository self-trust markers (`.deepseek/trusted` and `.deepseek/trust.json`) from trust checks and project context loading so a repository cannot hide the trust prompt or make `doctor`/`setup` report it as trusted while hooks, MCP, and skills remain off. Workspaces that relied only on those markers will prompt for trust once. (CW-8360)
- **No false session-save error banner while a prompt is waiting for dispatch admission:** background pending-work checkpoints, late usage snapshots, and mid-dispatch sync checkpoints now wait for native dispatch admission before persisting instead of surfacing a red `Session ... could not be saved (session publication is waiting for native dispatch admission)` error.
- **Structured failure `cause` on provider request receipts and saved turn outcomes:** failed provider request receipts (`open_failed`, `incomplete`, `review_failed`) and persisted `turn_outcomes` now carry a backwards-compatible structured `cause` object (`code`, `category`, `transmission`, optional `http_status`, `timeout_ms`, and `phase`) alongside the typed error `code` already rendered on TUI error cards. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX). (Closes #7328)
- **Faster stop settlement and damaged thread record recovery:** cancelling a stalled provider stream now drops the stream immediately and skips post-stream tool finalization, and follow-up turns sent while a stop is settling wait briefly for turn completion instead of failing as busy; damaged `threads/thr_*.json` records are now rebuilt from their intact `events/thr_*.jsonl` log (with strict thread-id and schema-version checks) and repaired atomically on disk instead of disappearing from the session list. (CW-8391)
- **MCP server and external sandbox backend hardening:** `codewhale serve --mcp` now applies the configured sandbox mode, bubblewrap settings, read deny-list, and external sandbox backend to its tool context and refuses all shell and terminal tool aliases when `tool_launcher` is set; failed external sandbox backend initialization in the engine now fails closed instead of falling back to local execution.
- **Composer vim mode no longer swallows typing after pressing `v`:** removed the unfinished `VimMode::Visual` state that absorbed all keys until `Esc` with no on-screen indicator or operators.
- **Lone non-ASCII keys now reach normal key routing on untrusted terminals:** single IME/non-ASCII commits in paste-burst detection keep their Enter-suppression window while falling through to the main key match (vim Normal mode, Esc-Esc backtrack reset, and ordinary insertion) instead of bypassing it.
- **Launch-card resume always opens confirmation from mouse and keyboard:** unified mouse and keyboard launch-action dispatchers into one `apply_launch_action` path and removed the unreachable direct-resume mouse arm.
- **Environment overrides and `approval_policy` consistency:** `CODEWHALE_ALLOW_SHELL` (along with `CODEWHALE_YOLO`, `CODEWHALE_SANDBOX_NETWORK_ACCESS`, and `CODEWHALE_PREFER_BWRAP`) now accepts `yes` and `on` in addition to `1` and `true`; an unknown `CODEWHALE_PROVIDER` now warns and skips only provider-scoped overrides instead of dropping every subsequent environment override; `CODEWHALE_MAX_SUBAGENTS` and project/overlay `max_subagents` now take precedence over a file's `[subagents] max_concurrent`; and `approval_policy` now accepts `ask` and `auto-review` in `codewhale config set`, `config.toml` validation, and project-config tightening.
- **Skills discovery, triggers, and config validation:** `load_skill` companion file lists now include files inside subdirectories (bounded depth/count, skipping hidden files and symlinks), `split_trigger` recognizes localized trigger clauses (such as Russian `Триггеры:` and Chinese `触发条件：`), the names-only skill index tier preserves skill paths whenever budget allows, and unknown keys under `[skills]` are rejected during config parsing instead of silently ignored. (#7432)
- **Sub-agent terminal status, budget recovery, mailbox fidelity, and default spawn depth:** interrupted and cancelled sub-agents now emit distinct `subagent.interrupted` and `subagent.cancelled` sentinel events instead of plain `subagent.done`; `repair_stopped_tool_calls` now runs in production budget-stop finalization before checkpointing and transcript persistence so unanswered final tool calls record explicit budget-stop tool results; `MailboxMessage::BudgetExhausted` preserves budget-exhausted status across the mailbox and TUI projections instead of collapsing to `Failed`; and `DEFAULT_SPAWN_DEPTH` is now bounded to `3` instead of `u32::MAX` (still configurable via `[subagents] max_depth`). Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX). (Closes #7434)
- **Avoid holding the MCP pool lock across desktop-browser admission checks:** `McpToolAdapter::execute_rich` now runs `admit_desktop_browser_call` before acquiring the shared MCP pool mutex. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX). (Refs #7461)
- **Stale pet telemetry and corrupt history lines no longer drop state:** `PetLiveTape` now ignores non-zero out-of-order telemetry sequence regressions without lowering its high-water mark (preserving sequence `0` as an in-place producer restart baseline), and composer history loading skips invalid UTF-8 lines instead of discarding all remaining history entries. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX). (Refs #6557, #6559)
- **MCP stdio shutdown kills the process group before reaping a timed-out leader:** when a stdio MCP server ignores `SIGTERM` past the shutdown grace period, `process_broker` now signals its `ProcessTree` before reaping the leader child so descendants are terminated while the process group ID is still pinned. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX). (Refs #6558)
- **Settings schema `allow_shell` matches interactive threads and reports `persisted`:** `/v1/settings/schema` now resolves `allow_shell` using the interactive default (`interactive_allow_shell()` gated by shell-access policy, matching new interactive threads) instead of the headless `false` default, and populates `persisted` for config.toml-owned `RUNTIME_CONFIG_KEYS` rows so Desktop Settings › Trust can distinguish an unset default from an explicit `allow_shell = false`. (CW-8386)
- **`/config` Pet mode row shows the value you just set:** toggling Pet mode now updates the row at once, and one `Ctrl+R` resets it; the view waits for the queued startup-default save before reading saved settings.
- **`Space` on a non-boolean `/config` row no longer starts a blank search:** a Settings search can no longer begin with, or consist only of, whitespace.
- **`/connect` filter no longer matches hidden fields:** typing `open` lists OpenAI, OpenRouter and other providers named that way, not every provider whose base URL or protocol contains the text. A model name still finds the provider that serves it when you type its beginning.
- **A background job finishing no longer leaves a failed record on the session:** when a background shell job or sub-agent woke an idle session, that turn's usage was filed as a separate "Turn was not accepted" record, so the session showed a red stopped-early line and a Failed state after it was reopened. The usage now stays on the wake turn.

### Removed

- **Inert workflow token budget and refused declarative workflow node kinds:** removed `codewhale workflow run --token-budget`, `[workflow] default_token_budget`, the `[subagents] token_budget` documentation, the `/workflow settings` shared admission cap line, the Workflow panel budget fields, and the `teacher_review`, `loop_until`, `cond`, and `expand` declarative node kinds (plus `promotion_policy` and the unused `WorkflowConfig`/`WorkflowPlan`/`model_policy` library). Old config files, journals, and saved run records still load; saved JS workflows reading `budget` receive a frozen constant `{ total: null, metered: false, spent: () => null, remaining: () => null }`, and declarative workflows using a removed node kind fail at compile time naming the removed kind.
- **The `note` tool and `notes_path` plumbing:** removed the `note` tool and its config/CLI plumbing while leaving existing `notes.txt` files untouched on disk; `codewhale serve --mcp` `expose_tools = ["shell"]` now exposes `bash`.
- **The `finance` tool, its host adapter, and the `finance_host` feature flag:** removed the bundled `finance` tool and its TypeScript adapter (`finance_host` remains accepted as a retired config key).
- **The hidden `update_plan` tool handler:** removed the unregistered/hidden `update_plan` `ToolSpec` handler while keeping `PlanState` and saved plan artifact loading and rendering intact.
- **The shared pet companion (`codewhale pet serve`)** and, in the terminal, sound, replay export, the browser appearance studio, source selection, the pixel, particle, cove, braille and whale-girl views, view cycling and avatar packs; `/pet inspect|status|appearance|style|source|export|sound|avatar|action|view` and the F6 and F8 keys. F5 still opens replies and agents. Files left in `~/.codewhale/pet-shared` are neither read nor deleted. Plugins can still register avatar packs; the terminal no longer draws them.
- **The `SUPERFAST_ENABLED`, `SUPERFAST_PROVIDER`, `SUPERFAST_BASE_URL`, `SUPERFAST_MODEL` and `SUPERFAST_TIMEOUT_MS` variables** and the gate's separate 150 ms call. Setting any of them logs one warning naming `[auto.router] shadow_gate`. (#6603)
- **Retired CLI commands (`run`, `pr`, `sandbox check`, `apply`, `scorecard`, `session-diagnostics`):** bare leading `run`, `pr`, `apply`, `scorecard`, and `session-diagnostics` arguments are refused with one line naming the replacement (`codewhale exec`/`codewhale sandbox run`, `codewhale review --pr`, `git apply`, `codewhale metrics`, `codewhale receipts <ID>`); pass `--` before a prompt that starts with one of those words.
- **Removed `integrations/verifiers-codewhale`:** the unused Python `verifiers` adapter package has been removed from the repository.
- **The `js_execution` tool and its `resolve_node` / `Node` dependency probe:** JavaScript composition continues through `execute_tools`, and `node` scripts run through `bash` under the same launcher. Saved deny rules naming `js_execution` remain valid, and recorded `js_execution` calls in saved transcripts still render.
- **The `diagnostics` and `project_map` tools:** `/init` continues using the shared `project_tree` and `summarize_project` helpers, `lsp operation=diagnostics` is unchanged, and `[tools.overrides]` entries for `diagnostics` or `project_map` become no-ops.

### Security

- **Refuse unwrapped `workspace-write` commands when an installed Linux `bwrap` launcher fails its probe:** on Linux hosts where `/usr/bin/bwrap` is present but cannot confine a child (such as restricted unprivileged user namespaces), `workspace-write` now refuses the command with the probe diagnostic instead of silently falling back to unwrapped execution, while a missing launcher or explicit `prefer_bwrap = false` keeps the documented fallback and `read-only` keeps its existing engine rule. Thanks [@EddieMurphy89](https://github.com/EddieMurphy89) ([#7649](https://github.com/codewhale-hq/Codewhale/pull/7649)).
- **Reinstall the runtime unit and rotate the runtime token if you installed one with an earlier release:** the Tencent Lighthouse runtime unit now reads `CODEWHALE_RUNTIME_TOKEN` from `/etc/codewhale/runtime.env`, as the unit `codewhale remote-setup` writes, instead of passing it as `--auth-token`, and the WeCom and Weixin bridge guides, the remote-setup design notes, the Runtime API quickstart and the smoke scripts start the runtime with the token in its environment and send it to curl through a header read from standard input or a file descriptor. A command-line argument is visible in process listings, and upgrading the binary does not change a unit that is already installed. On each host, reinstall the unit and run `systemctl daemon-reload`, set a new `CODEWHALE_RUNTIME_TOKEN` in the runtime and bridge env files, restart both services, and delete any older `codewhale remote-setup` output directory. The steps are in `scripts/tencent-lighthouse/README.md`. `--auth-token` is still accepted and still prints a warning.
- **Verbose logs no longer print tool arguments:** the lines that logged a tool call's parsed arguments when it was planned or when its block started now log the tool name, call id and argument size, like the streaming and error lines before them.
- Hardened shell execution-policy deny matching: payloads of `ssh -o ProxyCommand` (and `LocalCommand` when `PermitLocalCommand=yes` is on the same line, including under `-N`), `screen -X`/`-Q`, `kubectl exec`/`run`/`debug`, `docker` `container`/`compose` and `podman container` `run`/`exec`/`create`, `--health-cmd`, `parallel --compress-program`/`--decompress-program`, more `-c` shells (`oil`, `ysh`, `pdksh`, `loksh`, `rksh`, `ion`, `ngs`) and separated `nix -c` are matched against deny rules. When a deny rule is configured, `bwrap --args`, `buildx bake --call`, `pwsh` stdin, `gawk -i`/`-l` of stdin or dynamic files, and quoted dynamic words are treated as unresolved (forbidden under `never`/`on-failure`, prompted under `on-request`/`unless-trusted`). (Refs #7397)
- Updated the npm packages behind published advisories, so every committed lockfile audits with no findings: `ws` 8.23.1 (DingTalk, Feishu and WeCom bridges, both telemetry Workers and the website), `cross-spawn` 7.1.2 (extension host and website build tools), `minimatch` 11.0.9 (VS Code extension packager and website build tools), and `glob` 14.0.7 and `terser` 5.51.4 (website build tools). Only the `ws` copies in the three bridges run in an installed integration.

### Contributors

Thanks to [@laozidabo](https://github.com/laozidabo) for seven release, schema, metrics, import, Feishu and queued-input fixes, [@SparkofSpike](https://github.com/SparkofSpike) for the skill override report, and [@vanderberghenry-oss](https://github.com/vanderberghenry-oss) for the session window investigation. Their reports and fixes are recorded in the [0.10.5 contributor guide](https://github.com/codewhale-hq/Codewhale/blob/main/docs/CONTRIBUTORS.md).

Thanks to [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX), [@axobase001](https://github.com/axobase001), [@chuenchen309](https://github.com/chuenchen309), [@deosiree](https://github.com/deosiree), [@divya0795](https://github.com/divya0795), [@donglovejava](https://github.com/donglovejava), [@EddieMurphy89](https://github.com/EddieMurphy89), [@gaord](https://github.com/gaord), [@Goldloli](https://github.com/Goldloli), [@jepharaujo](https://github.com/jepharaujo), [@jperla](https://github.com/jperla), [@kevinWangSheng](https://github.com/kevinWangSheng), [@Lanqiao-Luca](https://github.com/Lanqiao-Luca), [@luochen211](https://github.com/luochen211), [@NieZhuZhu](https://github.com/NieZhuZhu), [@octo-patch](https://github.com/octo-patch), [@ruanchaves](https://github.com/ruanchaves), [@SamhandsomeLee](https://github.com/SamhandsomeLee), [@Serendo](https://github.com/Serendo), [@SparkofSpike](https://github.com/SparkofSpike), [@WTFitsmemyself](https://github.com/WTFitsmemyself), and [@ZainnQureshii](https://github.com/ZainnQureshii) for their contributions to this release.
Thanks to [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX), [@axobase001](https://github.com/axobase001), [@chuenchen309](https://github.com/chuenchen309), [@deosiree](https://github.com/deosiree), [@divya0795](https://github.com/divya0795), [@donglovejava](https://github.com/donglovejava), [@EddieMurphy89](https://github.com/EddieMurphy89), [@gaord](https://github.com/gaord), [@Goldloli](https://github.com/Goldloli), [@jepharaujo](https://github.com/jepharaujo), [@jperla](https://github.com/jperla), [@kevinWangSheng](https://github.com/kevinWangSheng), [@Lanqiao-Luca](https://github.com/Lanqiao-Luca), [@luochen211](https://github.com/luochen211), [@NieZhuZhu](https://github.com/NieZhuZhu), [@octo-patch](https://github.com/octo-patch), [@SamhandsomeLee](https://github.com/SamhandsomeLee), [@Serendo](https://github.com/Serendo), [@SparkofSpike](https://github.com/SparkofSpike), [@WTFitsmemyself](https://github.com/WTFitsmemyself), [@ZainnQureshii](https://github.com/ZainnQureshii), and [@zhuowp](https://github.com/zhuowp) for their contributions to this release.

## [0.10.4] - 2026-11-23

Codewhale v0.10.4 is a hotfix release. Ctrl+V no longer pastes text twice in Windows Terminal, which also doubled API keys pasted into `/provider`; the fix was checked on a real Windows Terminal. `codewhale update` no longer refuses a release binary because an unrelated `cargo install` left a Cargo record beside it. The refusal happens inside the installed 0.10.3, so an install it affects cannot update itself to 0.10.4: rerun the installer once (`curl -fsSL https://codewhale.net/install.sh | sh` on macOS and Linux, or `install.bat` from the 0.10.4 Windows archive), and later updates work. `/provider` now works for projects on a second Windows drive such as D:, Computer Use installs from the Marketplace, and every terminal draws the dot whale in `/pet`. `url` is updated to 2.5.9 for RUSTSEC-2026-0592. DeepSeek Harness compatibility is limited: of 32 published packages tried unmodified, 2 activate in the terminal; [DSH compatibility](docs/DSH_COMPATIBILITY.md) lists each one.

### Added

- Added WorldRouter, an OpenAI-compatible gateway, as a bundled provider (`WORLDROUTER_API_KEY`, base URL `https://inference-api.worldrouter.ai/v1`). Thanks [@Opgeek-1](https://github.com/Opgeek-1). (#7488)

### Changed

- **Minified imports count at DSH import review:** imports written without spaces (`import{x}from"zod"`, `import"pkg"`) are now found when the importer looks for npm dependencies to fetch. A minified package that imported offline before may now ask for npm network approval; without it the plugin would have failed when it loaded. (CW-8369)

### Fixed

- **Computer Use installs from the Marketplace:** in 0.10.3, adding Computer Use from `/plugins` fetched the pinned 0.16.3 archive, passed its checksum, and then stopped with "archive must contain exactly one plugin bundle root … found 2", because the DeepSeek Harness `package.json` that Computer Use ships in `integrations/dsh/` was counted as a second plugin. A Harness `package.json` inside a plugin's folder is now part of that plugin: Computer Use installs as one plugin, disabled and untrusted, with the same skills, commands and MCP server in its review as a directory install of that release, and the nested Harness bundle is neither converted nor enabled. Two plugins side by side in one archive are still refused, and the message now says a Harness `package.json` counts as a plugin.
- **Ctrl+V pasted text twice on Windows Terminal:** the terminal pastes text itself and also forwards the key release, which read the clipboard a second time. A release with no key press now only attaches a clipboard image, which is the case the terminal cannot deliver, and a held Ctrl+V no longer pastes again on release. Thanks [@diegovskytl](https://github.com/diegovskytl) for the report. (Refs #7485)
- **`/provider` failed for projects on a second drive on Windows:** on a drive such as D: or E:, where Windows gives your account Modify but not Full control by default, Codewhale could not make the project's `.codewhale\state` folder private, so `/provider` and starting a session showed "The Engine session acknowledgement does not match this UI". Codewhale created that folder and you own it, so it now applies the owner-only permissions without asking Windows for the right to change the folder's owner. A folder owned by another account is still refused, now with a message that names it and says how to fix it.
- **`codewhale update` refused a release binary in `~/.local/bin`:** any `.crates.toml` beside the `bin` directory, left by an unrelated `cargo install --root`, made the updater treat the binary as Cargo-managed. It now checks that Cargo's record lists this executable, as `codewhale doctor` already did.
- **The installers accept a directory with an unrelated Cargo record beside it:** `install.sh` from the website and the release archives refused any directory with a `.crates.toml` or `.crates2.json` beside it, so rerunning the installer failed for exactly the installs the `codewhale update` refusal affected. They now refuse only when that record lists `codewhale` or `codew`, or cannot be read, and the message says to use `cargo install` or `cargo uninstall` or a fresh directory.
- **Every terminal draws the dot whale in `/pet`:** terminals whose session is not the shared pet companion's source no longer show the old whale with `whale needs /pet source · showing cove`. Each draws the dot whale and its activity forms (editing, reading, waiting, done and so on) from its own session. The source still decides what the companion records and plays sound for. (CW-8359)
- **Resumed reasoning opens a card below tools:** when a gateway continues sending `thinking_delta` chunks after a tool card has already appeared beneath the active thinking card, Codewhale finalizes that earlier card (preserving any unrevealed thinking text and clearing stalled translation placeholders) and opens a fresh thinking card below the tool instead of growing the card above it. Thanks [@SparkofSpike](https://github.com/SparkofSpike). (#7455, Refs #7454)
- **A model request that gets no response is retried once:** when a provider sends no response headers within `stream.open_timeout_secs` (180 seconds by default), Codewhale sends the request again instead of ending the turn, and the transcript says so (`Retry attempt: stream-open-timeout 1/1; provider sent no response headers in 180s; sending the request again`). If the retry also times out, the turn fails with the same error, which now says a retry was already attempted, as soon as the retry times out rather than up to 30 seconds later while a background connection check waits on the provider's model list. `stream.open_retries` sets the count (default `1`, `0` turns it off, at most `3`). The provider may have processed and billed the first request, so its usage stays recorded as unknown. Agents a session starts follow the configured `[stream]` retry counts too. In the turn log, `bound_secs` for "waiting for the model's first response" is now the timeout that request is under, and the watchdog ceiling is logged separately as `stall_after_secs`. (CW-8323)
- **Reasoning stays in the thinking card:** when a gateway opens a text block in the middle of a thinking stream and keeps sending thinking deltas, the reasoning no longer spills into the assistant's answer. Each streamed delta now goes to the cell its own kind owns. Thanks [@SparkofSpike](https://github.com/SparkofSpike). (#7452)
- **A refused Telegram reply no longer stalls the bridge:** when Telegram permanently refuses a reply (the user blocked the bot, a group removed it or took away its right to post, or the chat no longer exists), the Telegram bridge logs it once and moves on to the next message. It used to retry the same update thousands of times a second while every later message, including the owner's, waited behind it. Temporary failures (rate limits, Telegram server or network errors, the Runtime being down) still deliver the same update again, now after Telegram's `retry_after` or 3 seconds instead of immediately. Thanks [@thejesh23](https://github.com/thejesh23). (#7479)
- **Long WeCom replies keep their code blocks:** when a reply is split to fit WeCom's byte limit, which happens to almost every long Chinese reply, each part now ends at a line break and closes and reopens any code block it cuts, so the rest of the message no longer renders as code. Bridges that split only by characters (Telegram, Feishu, Weixin, DingTalk) send the same messages as before. Thanks [@thejesh23](https://github.com/thejesh23). (#7480)
- **Clearer import errors, notification sounds that recover, sturdier telemetry files:** `/import-claude` now says where a Claude settings file stops being valid JSON (line and column) instead of only "invalid JSON". A notification sound player that hangs is stopped after 15 seconds, so later notifications play again. The local telemetry buffer is written to disk before it replaces the old file, so a crash or power loss cannot leave it empty or half-written, and an oversized telemetry ID or state file is ignored instead of read whole. The telemetry service now rate-limits each endpoint as a whole, so changing install IDs cannot get around the limit. Thanks [@NieZhuZhu](https://github.com/NieZhuZhu). (#7482, Refs #7476)
- **Narrow terminals keep the working clock:** at 80 and 60 columns the status row under the composer keeps `working 3s` / `using tool 12s` while a turn runs. The `Shift+Tab to change` hint, then `Esc to interrupt`, stand down first, and a connector notice shortens (`MCP · 1 failed · /mcp`) instead of taking the clock's place. (CW-8264)
- **The Underwater ocean moves while the model works, not while you type:** sea life keeps swimming through a running turn even when the terminal window is not focused, and about six seconds after the session goes idle it holds still, so typing a draft no longer nudges it along and an idle session stops redrawing for it. Reduce motion and Hold still keep the ocean still as before. (CW-8264)
- The Resume confirmation no longer draws its border over the composer on a 60x20 terminal, and the Plugins panel footer always keeps `Esc close`, dropping the per-row hints first at 80 columns.
- **The website no longer calls shipped 0.10.3 features unreleased:** Automatic updates, Installation cleanup, Receipt-owned uninstall and the other features 0.10.3 shipped now show `v0.10.3` (or the release that first shipped them) instead of "In source, not yet released", and the install guide shows `codewhale uninstall` for 0.10.3. Suggested tasks (Desktop only) and the merch interest list stay marked unreleased. The release checklist now has a step to stamp the feature registry, and `prepare-release.sh` lists rows still unstamped.
- **One more DeepSeek Harness plugin activates, and failed ones say what they are missing:** a plugin that reads `settings.describe()` while it loads, outside a tool call, now gets the refusal at once and can fall back, instead of an unhandled rejection that unloaded it. `@michengai/dsh-code-review` 1.0.9 now activates in the extension host with its `dsh_code_review` tool and its `/review-status` and `/review-cancel` commands; its `/review` command is listed as `/plugin-dsh-code-review-review` because Codewhale has a built-in `/review`, and its text is Chinese because Codewhale exposes no host language setting. Against a scripted local model its tool ran end to end in a terminal turn and returned its report; review quality with a real model has not been tested. Plugins that still cannot activate now name the real cause: the services a waiting plugin lacks (only those, with a reason for `webServer`, `connection` and `agentPresets`), the import error behind a composition row that failed, and the services a composition row requires. (CW-8369)
- **npm approval for imported DSH plugins says how to give it:** the message now names the command for the terminal UI and the `[network]` `allow` entry in `config.toml` for the command line, the import review lists every npm package it fetched (`name@version`, sha512-verified, install scripts not run), and `CONVERSION.md` no longer says no network request ran when one did. (CW-8369)
- **The 0.10.3 notes overstated DeepSeek Harness compatibility:** of 32 published DSH packages tried unmodified, 2 activate in the terminal with the default network policy and the rest fail at activation or stop at import review. [DSH compatibility](docs/DSH_COMPATIBILITY.md) lists each package, what it is missing and where it belongs. (CW-8369)
- **Ctrl+V on Windows no longer attaches an image behind onboarding, the redaction gate or a focused panel:** the release-only Ctrl+V that Windows Terminal, conhost and the VS Code terminal forward now attaches a clipboard image only when the composer owns the keyboard. Before, a screenshot on the clipboard could be attached to a composer hidden behind the welcome, language or trust screens, the redaction gate or a focused work panel, and sent with the first prompt.
- **Typing `∫` or `√` no longer switches voice on:** these characters were taken as a voice hotkey, so the character never appeared, voice turned on and the status line said `Recording` while nothing was recorded. They now type as text. `Alt+V` (and `⌥V` on macOS) keeps opening tool details, which already took that chord; start voice input with `/voice` or the hotbar voice button.
- **The OrcaRouter top-up offer ends with its campaign:** the `/provider` and `/model` pickers no longer recommend the Codewhale × OrcaRouter offer, and F7 no longer opens it, after the campaign ended at 2026-11-21 12:29:57 UTC, the same moment the website stopped showing it. The README promo is removed and the providers guide says the offer has ended.
- **The README describes the permission dial that shipped in 0.10.3:** it said `Tab` switched between Plan, Work and Operate and that Ask, the default, applied edits without asking, with the dial described as "coming in 0.10.3". It now describes the `Shift+Tab` dial, Accept Edits as the default, Ask asking before every edit and command, and links the current modes guide; the Simplified Chinese README matches.
- **The roadmap lists only unreleased milestones:** the website's `/contribute` milestones and `docs/ROADMAP.md` no longer show released versions (0.10.3 was still marked in progress) and show 0.10.5, the release that simplifies the whole product, as the one in progress. The release checklist now has a step to drop the shipped release from both lists before tagging.

### Security

- Updated `url` to 2.5.9 for RUSTSEC-2026-0592: a deeply nested `blob:` URL could overflow the stack in `Url::origin()` and end the process. Codewhale computes origins for redirect targets, OAuth endpoints and MCP servers.

### Contributors

- **[@thejesh23](https://github.com/thejesh23)** — first contribution: stopped one permanently refused Telegram reply from wedging the bridge's poll loop, with a mock Bot API repro that counted 27,520 redeliveries in 15 seconds ([#7479](https://github.com/codewhale-hq/Codewhale/pull/7479)), and kept code fences balanced when the bridges split a long reply by UTF-8 bytes for WeCom ([#7480](https://github.com/codewhale-hq/Codewhale/pull/7480)).
- **[@NieZhuZhu](https://github.com/NieZhuZhu)** — fixed eight audit findings: JSON error detail in `/import-claude`, a timeout on hung notification sound players, durable and size-bounded telemetry files, server-keyed telemetry ingest rate limiting, and release-doc gates that fail closed without the published tag ([#7482](https://github.com/codewhale-hq/Codewhale/pull/7482), [issue 7476](https://github.com/codewhale-hq/Codewhale/issues/7476)).
- **[Sh1Zuku / @SparkofSpike](https://github.com/SparkofSpike)** — kept streamed reasoning in the thinking card when a gateway opens a text block mid-stream ([#7452](https://github.com/codewhale-hq/Codewhale/pull/7452)) and opened a fresh thinking card below tools when reasoning resumes ([#7455](https://github.com/codewhale-hq/Codewhale/pull/7455)).
- **[@Opgeek-1](https://github.com/Opgeek-1)** — first contribution: added WorldRouter as a bundled OpenAI-compatible provider descriptor with its docs, pricing coverage and model-resolution rows ([#7488](https://github.com/codewhale-hq/Codewhale/pull/7488)).
- **[@diegovskytl](https://github.com/diegovskytl)** — reported Ctrl+V pasting text twice in Windows Terminal ([#7485](https://github.com/codewhale-hq/Codewhale/issues/7485)).

## [0.10.3] - 2026-11-21

Codewhale v0.10.3 brings a unified Plugins surface with Creator mode (`[features] plugin_creator`) and unmodified DeepSeek Harness (`@deepseek-ai/dsh-*`) plugin compatibility, an upgraded Auto-Review guardian with workspace boundaries, soft rules, sub-agent return review, and one-use retry approvals, and a single `Shift+Tab` permission dial defaulting to Accept Edits (`Ask → Accept Edits → Plan → Auto-Review → Full Access`). It moves the ACP server and external-agent sessions (including Qwen Code and GitHub Copilot CLI) onto the official Agent Client Protocol SDK, publishes native signed HarmonyOS ARM64 release assets, adds a verified signed model-and-provider registry channel alongside unified model-ID resolution and managed `/v1/models` pricing, updates design tokens to `5.4.0` with a docked single-line approval strip, folded turn activity, live working-row light sweeps and 13 hex-lattice dot-whale forms, adds `claude-org` billing auth, `show_data` transcript charts, `codewhale sessions migrate`, DeepSeek Chatbot web search and speech tools, receipted self-updates and `codewhale uninstall`, and lands reliability, CJK/Unicode, Windows, and sandbox security fixes.

### Added

- Added LLMTR as an OpenAI-compatible provider with live model discovery.
- External-agent sessions can discover 25 installed agent CLIs. Set `CODEWHALE_CUSTOM_ACP_AGENTS` to include your own ACP-compatible command in the same picker. (CW-7942)

- **Read-only deferred tools:** Auto-Review recognizes local inspection tools and task or automation reads without prompting for routine lookups. Thanks [@NieZhuZhu](https://github.com/NieZhuZhu). (#7431)
- **A quieter terminal launch:** a compact Desktop-inspired whale shares the composer accent. Recent sessions open on demand, and MCP sign-in details stay in the connection manager. (CW-8318)

- **Exact route inventory:** model lists separate metadata, observed roster evidence and readiness; optional session selections reject changed account or endpoint bindings, and the terminal shows the catalog status from that same route inventory, including on bundled fallback rows. A new Runtime thread can commit an exact selection before it becomes visible. Empty discovery no longer masquerades as a failed refresh. (CW-8311)

- **DSH reviewed client module map:** CommonJS client activation uses the installer’s admitted import edges for relative modules, JSON, cycles and contained package exports. Undeclared requests fail closed, and prior compatibility receipts require review again. Installed Engine/App qualification remains pending (CW-8288, CW-8014, CW-8019).
- An explicitly scoped child can request a read from an operator-declared static HTTP connector with a matching account binding, schema and approved arguments. Connector refreshes preserve the child’s authorized tool catalog.
- **SearchApi web search provider:** `web_search` now supports SearchApi (`[search] provider = "searchapi"`, `SEARCHAPI_API_KEY` or `[search] api_key`) for Google organic results with `hl`, `gl`, and `time_period` filtering. Thanks [@gabsferreira](https://github.com/gabsferreira) (#7410).
- **Crisper 980-dot whale and activity forms in `/pet`:** the terminal pet's 980 dots now compile from perimeter-anchored hexagonal-lattice silhouettes with rorqual throat illumination at rest and cleaner edges across all thirteen running, waiting and done forms, while keeping zero motion under Hold still and Reduce motion. (CW-6453)
- **Terminal and website design tokens updated to 5.4.0:** vendored `codewhale-design` `5.4.0` and `codewhale-ratatui` `5.4.0` roles (`Subagent` and `LivePeak`), exported the updated `5.4.0` CSS custom properties to the website (`web/app/tokens.css`), fixed `adapt_fg_for_depth` ANSI-16 appearance awareness (bright 9–14 on dark, dark 1–6 on light) so warnings and status lines stay legible on light 16-color terminals, and preserved green/red hues (`22`/`52` dark, `158`/`224` light) on 256-color diff line backgrounds. (CW-8264)
- **CNY pricing for custom models:** `[[custom_models]]` entries accept `cost_currency = "cny"` (default `usd`, case-insensitive; unknown values fail at load) so `/cost`, `/tokens` and the status line estimate a CNY-priced custom model in yuan instead of labelling the rates USD. The picker excludes these yuan prices from its USD ranking (CW-8037).
- **DSH plugin parity gaps closed:** `codewhale plugins import dsh <PATH>` reviews a DeepSeek Harness package and `codewhale plugins import dsh approve <PATH> <HASH>` installs exactly that reviewed content, disabled and untrusted; DSH plugins may now listen on `tools/post-execute` as read-only observers that see the tool name and call id, whether the call failed and how long it took, plus the session's workspace, mode and model — never the call's arguments or output; the `plugins.item`, `plugins.detail.actions` and `plugins.detail.badge` client slots render on the plugin detail seat; reviewed CSS, SVG, image and font files in a DSH client are served (SVG under a sandboxing content security policy); and pnpm-style confined `node_modules` directory symlinks are materialized into a symlink-free staged copy at install.
- **CNY pricing for custom models:** `[[custom_models]]` entries accept `cost_currency = "cny"` (default `usd`, case-insensitive; unknown values fail at load) so `/cost`, `/tokens` and the status line estimate a CNY-priced custom model in yuan instead of labelling the rates USD (CW-8037).
- **Muse Code as an external agent:** Codewhale now discovers an installed Meta Muse Code CLI (`muse`) and drives it over ACP through `@bex-co/muse-code-acp` (`muse-code-acp`, with `MUSE_CODE_EXECUTABLE` and `muse login`), listing it in `GET /v1/agents/external` alongside Claude, Codex, Antigravity, and other installed agents.
- **Single-line docked TUI approval strip:** approval prompts now dock as one line directly above the composer with a leading amber edge glyph (`⛯`), concise verb and truncated command summary, `Allow` (`y`/`1`, or `Enter` when selected), `Deny` (`n`, or `Enter` by default; `Esc` cancels the turn or closes an open menu), `m` to open an upward scope menu (`Allow once`, `Allow in this conversation`, and `Always allow in this repo` with its `.codewhale/permissions.toml` rule pattern shown only there), and `d` or `Tab` to expand diff/command details upward on demand; after a decision, a one-line settled receipt (`Allowed once · <command>`, `Denied · <command>`, or `Always allowed in this repo · <pattern>`) is appended to the transcript. (CURRENT_DECISIONS §225)
- **Connect your Claude organization from the desktop:** the app server's browser-connect routes (`POST`/`GET`/`DELETE /v1/providers/anthropic/connect`) now link a Claude Platform organization the same way they connect OrcaRouter, and select `auth_mode = "claude-org"` once the link finishes; the provider row offers it with `browserConnect` only while the account reports Claude organization billing as available. A link declined in the browser ends the attempt as `declined`, and saving or clearing an Anthropic API key stops a waiting attempt; saving one switches back to that key. (CW-8258)
- **Claude organization billing (`auth_mode = "claude-org"`):** link a Claude Platform organization to your Codewhale account with `codewhale account claude-org link` (`status` and `unlink` too), set `auth_mode = "claude-org"` under `[providers.anthropic]`, and Anthropic bills that organization directly. Each request sends a short-lived connection token from the Codewhale control plane as `Authorization: Bearer` with the version the control plane names, never an `x-api-key`; the token is refreshed two minutes before expiry and once after a 401. When the control plane names a Claude user profile, requests also carry its profile header, the user-profiles billing beta and a `billing_policy` that bills that profile. Not signed in, not linked, a link that ended, an organization that cannot be billed, and a spend cap or credit stop each get their own message and next step, and billing stops are never retried. A session provider key still takes precedence. API-key users are unchanged; the control-plane routes are not deployed yet. (CW-8258)
- **Owner-held client jobs and progress on running work:** a `POST /v1/threads/{id}/jobs` body may set `owner_keepalive_seconds` and `deadline_at`; the Engine stops the job with its whole process group when the owner stops calling the new `POST /v1/threads/{id}/jobs/{job_id}/keepalive` or the deadline passes, and the job and its keyed operation record say why (`stop_reason: owner_lost` or `deadline`). `GET /v1/threads/running` now lists each thread's running jobs and a `last_progress_at`, and counts a thread whose only work is an owner-held job, so a remote computer is not slept under a live job and an orphaned one cannot run forever (CW-8260).
- **Models and providers guide:** `docs/MODELS_AND_PROVIDERS.md` now explains in one place how Codewhale knows providers and models — how model ids, short names, prefixes and custom endpoints resolve, how context windows, output limits, capabilities and prices follow that choice, how to add a model or an OpenAI-compatible provider without code changes, and how signed `registry.json` updates are checked — with the provider, configuration, catalog-refresh and cloud-facts pages linking to it instead of repeating separate lists. (CW-8247)
- **Gemini 4 Hydrogen:** Google's `gemini-4-hydrogen` is in the catalog and the Google model list, with a 1,048,576-token context window and 65,536 output tokens. The shut-down `gemini-3-pro-preview` leaves the Google list.
- **Gemini 4 Neon:** `gemini-4-neon` is in the catalog and the Google model list with its real limits — a 1,048,576-token context window, 65,536 output tokens, reasoning with `low`/`medium`/`high`/`xhigh` thinking levels, and reference pricing ($3 input / $15 output / $0.15 cache-read per 1M tokens). Provider roster rows previously showed a guessed 128K window, no reasoning, and no price for it.
- **Hybrid Claude bundles:** the Claude plugin compatibility page now shows a worked example, deja-vu's Codewhale bundle, that installs its manifest, `.mcp.json`, skills and commands with `/plugin install` and wires lifecycle hooks separately in `~/.codewhale/config.toml`, since the importer rejects `hooks`; hooks there are your own shell commands and run outside plugin review. Thanks [@vshulcz](https://github.com/vshulcz) (#7346).
- **Plugins Command filter and bundle details:** the terminal Plugins screen adds a Command filter listing your hand-written slash commands (`~/.codewhale/commands/` and trusted project commands, excluding commands contributed by plugins), `/plugin show` lists the commands and profiles a plugin adds, and the README and its 18 translations rename the Extensions section to Plugins.
- **Allow rules in Auto-Review:** a narrow allow rule (an exact command) now skips the Auto-Review reviewer; broad rules such as any shell command, any python, npm run or starting agents are paused while Auto-Review is on and come back when you leave it; auto_review.review_all_shell sends every shell command to the reviewer. (CW-8175)
- **Auto-Review reviewer:** the reviewer now judges each action against what you typed and the project's instructions (never against tool output), so a specific request clears it and a stated limit such as "don't push" blocks; choose its model with auto_review.reviewer_model.
- **Multi-task background shell waiting (`task_shell_wait`):** `task_shell_wait` now accepts `task_ids` and `until` (`any` or `all`) to poll or wait on multiple background shell commands together while keeping `task_id` for single-task waits, `cancel=true`, and `gate` evidence.
- **Auto-Review test and build runs:** Common workspace test and build commands (for example `python3 -m unittest`, `pytest`, `npm test`, `go test`, and `cargo clippy`), including forms ending in `2>&1` or `>/dev/null` and a trailing `head`, `tail`, or literal `grep` filter, now run in Auto-Review without escalation, and Auto-Review block messages explain how to take a safer route or switch Permissions to Ask. (CW-8148)
- **`/plugin create [idea]`:** `/plugin create [idea]` starts a new conversation in Creator mode with your idea typed in the message box, and sends nothing. A plugin named `create` is shown with `/plugin show create`.
- **Creator mode inspection tools:** wire DeepSeek Harness's unmodified `tool-cordis` in the built-in creator module (`cordis_inspect_list` and `cordis_inspect_query`), serving live host services, events, plugin config schemas, caller-accessible tools, and plugin seats as approval-free Auto inspection tools in Creator mode. (CW-8077)
- **Plugin creator:** a new built-in row on the Plugins page and a `[features] plugin_creator` key, on by default. It hosts DeepSeek Harness's own `plugin_manager` tool, unmodified, in Codewhale's built-in host process, which runs with the extension-host switch off, and makes Creator mode available whenever `[features] plugin_creator` is on and a Node.js or Bun runtime is found. (CW-8091)
- **Plugin audit and attribution:** `/plugin list`, `/plugin show`, the Plugins screen and `GET /v1/apps/plugins` now show who approved and enabled each plugin, when it was reviewed with its review history, its reach outside the project, and its host services; a session-start notice lists active agent-approved plugins, and thread receipts count plugin changes. (CW-8084)
- **Required plugin connectors checked at install:** installing or enabling a plugin whose MCP connector is required (DSH `failOnStartupError: true`) commits `enabled = true` on disk and connects the connector on an isolated pool fork, returning `application: "failed"` at `stage: "enable"` with the connector diagnostic while keeping the plugin enabled and defined on disk when the connection fails or is cancelled. (CW-8075)
- **Creator loop acceptance tests:** scripted end-to-end tests now cover the full Creator loop across the runtime API, Engine, `codewhale exec` and the terminal, in Ask, Full Access, policy, mode-switch and restart cases. (CW-8078)
- **Plugin manager mutations (`plugin_manager`):** Creator's built-in `plugins` broker arm now supports `install`, `remove`, `enable`, and `disable` with atomic review-and-enable transitions, agent/person provenance tracking, resolved-reach gating for remote and npm sources, and synchronous revocation across open sessions on disable or removal. (CW-8080)
- **Auto-Review critical paths:** deleting the home folder, the project folder, a parent of it or a .git folder in Auto-Review always asks you, and is refused when nobody is there to ask. On Windows this holds whichever way the slashes in the path lean.
- **DSH package + sibling plugin.json import (`OF-01`):** DSH packages across local directories, `dsh:`, `npm:`, Git, and HTTPS tarballs now merge sibling `plugin.json` `commands`, `agents`, and `hooks` with symlink/hardlink containment checks, surface those component counts and shell-authority hook warnings in `/plugin import dsh` review previews, and propagate read errors during local DSH detection. (CW-8076)
- **Auto-Review unattended runs:** tasks, automations, delayed messages and exec runs in Auto-Review follow the unattended rules: they never wait for an approval card.
- **Agent `cwd` in sibling worktrees:** spawning an agent with `cwd` pointing to an existing linked worktree (or a subdirectory inside it) under the repository's `.codewhale-worktrees/<repo>/` root is now accepted when both share the same repository common git directory; outside directories and foreign or plain directories under `.codewhale-worktrees/` stay refused. (CW-8215)
- **Runtime thread completion wakes:** idle non-ACP runtime threads automatically coalesce finished background shell jobs and completed child sub-agents into a bounded runtime continuation turn without dropping completions during busy turns or triggering wakes on cancelled, archived, or already-drained work. (CW-8215)
- **Plugin install summary builder (crate API):** `codewhale-plugins` adds `install::build_summary`, a pure one-line install and update summary builder with stable message IDs for plugins and DSH packages; no CLI, TUI or desktop caller uses it yet. (CW-8182)
- **Live reload for external plugin and MCP changes:** when another process installs, enables or disables a plugin or updates the configured MCP file, an idle TUI session now applies the change automatically and records any added or removed skills in the transcript (provider plugin changes still note they apply in a new session); while a turn is running, a toast notifies you and applies the change once idle. (CW-8183)
- **First-party plugin catalog updates:** saved `codewhale` marketplace catalogs that came from an earlier embedded snapshot revision now update to the shipped snapshot on load while leaving custom, moving-branch, desktop-bundled, and removed catalogs untouched; release-candidate checks also verify that the embedded snapshot matches the marketplace files it installs from. (CW-8185)
- **First-party marketplace snapshot:** pins the built-in marketplace catalog to revision `455e78b5` with Computer Use `0.16.3`.
- **Sub-minute delayed messages and plan replanning triggers:** `send_later` now accepts `delay_seconds` alongside `delay_minutes` and `fire_at` (requiring exactly one of the three), and the automation scheduler wakes immediately on trigger creation or cancellation so sub-minute continuations fire promptly. Plans also support `replan_if` conditions across updates, snapshots, plan cards, and session relay handoff output.
- **Creator mode loadout (Engine):** skills status labels the four Creator skills "Creator mode only" instead of "disabled by config", and the Engine derives Creator mode's per-conversation skills, read-only bundled skill roots, always-load tool names, and first-turn role notice from the session mode.
- **Chrome attachment:** an explicit attach-only native Runtime capability connects to a selected authenticated owner without starting another Runtime; thread operations, approvals and journal observations stay bound to that folder.
- **Qwen Code as an external agent:** Codewhale now finds an installed Qwen Code CLI (`qwen`, 0.6.1 or newer) and can run it as a session over ACP with `qwen --acp`. `GET /v1/agents/external` lists it, an older install is reported as needing `npm i -g @qwen-code/qwen-code@latest`, and sign-in stays inside Qwen Code (`/auth`). Thanks [@MannXo](https://github.com/MannXo) (#7293).
- **GitHub Copilot CLI as an external agent:** Codewhale now finds an installed GitHub Copilot CLI (`copilot`) and can run it as a session over ACP with `copilot --acp --stdio`. `GET /v1/agents/external` lists it, and sign-in stays inside Copilot CLI (`copilot login`). Thanks [@Aboysky](https://github.com/Aboysky) (#7326, #7279).
- **Plugin index (Runtime API):** a new `GET /v1/apps/plugin-index` route lists plugins, skills, connectors, hooks and hand-written commands with kind, source and state, and `/v1/commands` rows say which plugin (`plugin_id`) added a command and whether a command came from the project (`workspace_sourced`) (CW-8092).
- **Model catalog:** Claude Fable 5.2 (`claude-fable-5-2`) and Gemini 4 Carbon (`gemini-4-carbon`) are in the bundled catalog, and a daily catalog-refresh workflow proposes new first-party models from models.dev as a pull request. The workflow has not run in GitHub Actions yet.
- **Public model list:** The public model list gains GPT-6.1 Terra, Kimi K3.1 Pro (and its high-speed variant), MiniMax M3.1 Flash and Mistral Large 4, each marked unreviewed.
- **DSH plugin client review:** the DSH importer now reviews a plugin's client (`dsh.client`) files: the review lists every file the client loads with its SHA-256 and which modules the host must provide, and says exactly why a client stays disabled (for example an npm package that is not in the bundle, or a module loaded by a computed specifier). Plugin UI is still not shown; that needs the Engine client bootstrap.
- **Website languages:** the Roadmap and Contribute pages now show their titles, introductions and actions in all 18 site languages instead of English outside English and Chinese. The translations have had no native review yet.
- **Automations:** a run missed while Codewhale was closed now waits on reopen for Run now or Skip instead of catching up silently; each automation can choose "If missed: ask" (default), "run once" or "skip". Tested in the engine only; no HTTP route tests, no desktop client yet, and a Mac asleep longer than the grace window counts as closed.
- **External agent quota:** The Runtime API route `GET /v1/agents/external/quota` reports each external agent's quota as unknown with a reason (flag off, consent missing, not implemented). The new `agents.quota.<agent>` and `agents.quota.<agent>.consent` settings, saved through `POST /v1/config`, record the opt-in and consent (at most 32 agent entries). No agent credential is read. (CW-7993)
- **Signed `registry` channel on the cloud-facts relay and publisher:** `GET` and `HEAD /api/facts/v1/registry`, `web/scripts/facts-publish.mjs`, and the Supabase `facts_release` migration (`20261117000114_registry_channel_publication.sql`) now verify and serve `codewhale.registry.v1` envelopes up to 8 MiB, binding `facts_version` to `revision`, `published_at` to `generated_at`, and `not_after` inside the signed bytes, requiring a founder signature when any provider carries an admission record, and bounding automation-signed model/offering updates to a seven-day `not_after` window while keeping all non-`registry` channels at 512 KiB. Source only: channel creation, signing and deployment remain founder actions. (CW-8253)
- **Managed model prices from `/v1/models` on the Codewhale account route:** when signed in to the Codewhale provider, refreshing `/v1/models` now reads a row's USD `codewhale.pricing` rate card (`input`, `cachedInput`, `output`, and optional `cacheWrite`) so turn cost receipts and estimates reflect the account's published per-token price instead of staying unpriced. Quotes that are expired, not in USD, or malformed are ignored without dropping the model from the picker, and bring-your-own-key rows without a rate card stay unpriced as before. (CW-8254)
- **Standing-instruction receipt over the Runtime API:** `GET /v1/threads/{id}/context/standing` (capability `thread_standing_context`) returns the receipt the Engine already computes for a live thread: per-item estimated tokens kept and dropped, the action taken (kept, trimmed, skipped, refused) and the limit that caused it, scope budgets and totals, relative paths only, the 65,536-byte delivery cap with whether the delivered message was truncated, and a `not_measured` list (skills, agents, MCP tool schemas, memory) so a client does not show zero. Read-only; prompts and the cached prefix are unchanged.
- **Signed model and provider registry wired into resolution and discovery (off by default):** when `[cloud_facts]` is enabled (`CODEWHALE_CLOUD_FACTS=1` or `enabled = true`), Codewhale fetches the signed models-and-providers list (`registry.json`, `codewhale.registry.v1`) from `https://codewhale.net/api/facts/v1/registry` by default (or `CODEWHALE_REGISTRY_URL` / `CODEWHALE_REGISTRY_PATH`, or `CODEWHALE_CLOUD_FACTS_URL` when it contains `{channel}`), verifies it against the pinned keys, caches the last good copy at `$CODEWHALE_HOME/facts/registry-cache.json`, and applies verified models, offerings, aliases and admitted providers across `resolve_model`, `RouteResolver`, catalog lookups and `/provider` discovery. Model requests to a custom provider whose host a verified registry admitted resolve that host on every connection, without an ambient proxy, and are refused when it answers with a private, loopback, link-local or cloud-metadata address; built-in providers (including local Ollama, vLLM and SGLang) and custom endpoints on any other host are unchanged. Scheduled `automation` signatures with a non-expired `not_after` within seven days of `generated_at` may update only models, offerings and built-in providers' `aliases` and `wire_slugs`; widening `accept`, changing `strip_prefixes` or `ids`, a route or descriptor default model (including an offering's default flag), catalog `api`/`npm` headers, `pricing_withheld` or corrections needs a `founder` signature. Adding a new OpenAI-compatible HTTPS provider also requires a `founder` signature, and such a provider can never change a built-in provider's address, key or protocol or reuse another product or provider `*_API_KEY` variable. Disabling cloud facts, expiry past `not_after`, `CODEWHALE_DISABLE_CLOUD_FACTS=1`, or a failed/rejected pull leaves or restores the copy already in use (or the bundled seed) without delaying startup; CI suppresses network pulls. Source only: cloud facts remain off by default and publication is separate. See `docs/CLOUD_FACTS.md`. (CW-8246)
- **Migrate saved sessions when a workspace directory moves:** renaming or moving a project folder no longer strands its sessions. Run `codewhale sessions migrate --old-path <old> --new-path <new>` (`--dry-run` to preview, `--session <id>` for one session) to update saved sessions, recovery checkpoints, and Runtime thread bindings together. A dry run creates and changes no files, sessions in use are skipped, Runtime stores reached through a symlink are refused, one unreadable session is reported without stopping the rest, and overlapping old/new paths are refused. Workspace-mismatch errors print the scoped `--session <id> --dry-run` command, and symlinked workspace paths resolve consistently on resume and fork. (CW-8256)
- **Sub-agents follow your pinned memory:** when memory is on, a sub-agent's system prompt now carries the session's reviewed memory packet and its `## Memory Hygiene` guidance, the same block the main session gets, so a rule you pinned in Context Lens also binds the agent that edits the files. The packet is rebuilt for each launch, so a memory edited mid-session reaches later sub-agents; nothing is added when memory is off, empty or every entry is reviewed off, and memory keeps its standing as evidence, not instructions ([#7359](https://github.com/codewhale-hq/Codewhale/pull/7359)). Verified by the engine child-prompt and memory-guidance tests. Thanks [@gaord](https://github.com/gaord).
- **Permission rules and "always allow in this repo" in the Runtime API (CW-8234):** `GET /v1/permissions/rules` lists the user `permissions.toml` rules with removal tokens, `POST /v1/permissions/rules/remove` removes one for an owner caller and refuses a stale token, `GET /v1/approval-grants` lists grants across threads, and `POST /v1/approvals/{id}` accepts `remember_scope: "workspace"` to save the same exact, repo-scoped allow rule the terminal writes; `approval.required` shows that rule in advance, and sub-agent approvals are not eligible. Running threads of the same Runtime use an added or removed rule on their next matching call; a running terminal or another Runtime keeps its rules until it reloads, and `POST /v1/config/reload` now applies hand edits to running threads.
- **Private telemetry stats page:** a new separate Cloudflare Worker, `telemetry-stats/`, reads the Analytics Engine dataset in place and serves aggregate charts (active installs by version, surface and OS, sessions, turns, tool calls, model usage by provider and catalog model, and the website funnel, with event counts weighted by sample interval, and never showing an install id) behind Cloudflare Access, and a daily rollup keeps whole-population per-day totals with no install ids beyond the three-month window; the write-only ingest Worker is unchanged. Deploying it is the owner's step. (CW-8192)
- **Auto-Review workspace boundaries, protected paths, and outside-workspace shell read confirmation:** Under Auto-Review, file and shell writes targeting protected configuration and repository paths (`.git`, `.codewhale/`, `.vscode/`, `.claude/`, `.mcp.json`, `.claude.json`, `.github/workflows/`, `.gitconfig`, `.config/gh/hosts.yml`, shell rc/profile files, `Library/LaunchAgents/`, `.config/autostart/`, `.cargo/config.toml`, `.config/fish/`, `.config/systemd/user/`, `Start Menu/Programs/Startup/`, plus credential/env/key names and symlink/alias/case variants) now route to guardian review ahead of narrow typed allow rules and routine checks while leaving instruction-file holds and non-Auto modes (`Accept Edits`, `Ask`, `Plan`, `Full Access`) unchanged; ordinary writes in non-git folders run automatically in Auto-Review only when local snapshots are enabled and the workspace root is safe (non-`/` / non-`$HOME` / non-top-level user directory, with file deletions and full-file empties still reviewed); shell reads of `.claude.json` and `.config/gh/hosts.yml` trigger `print-credentials`; and the first shell read resolving outside the workspace (ignoring standard pseudo-devices) requests one-time interactive confirmation per Auto-Review session (or routes to guardian review when non-interactive) while resetting on mode exit or session rewind/reset. (CW-8176)
- **Sub-agent return review under Auto-Review:** Returning sub-agents that executed tool calls in Auto-Review now run one calls-only guardian review (tool names and compacted/redacted inputs only, excluding tool outputs and child report prose) against root owner intent and pinned instructions, prepend a sanitized `[Auto-Review warning: ...]` banner when the reviewer flags a concern or cannot run, and surface child and return-review Auto-Review blocks in the parent's blocked-actions list without minting retry grants while keeping child prompting disabled and non-Auto modes unchanged. (CW-8177)
- **Plugin calls under Auto-Review:** Held plugin tool calls and nested extension `core/call` actions in Auto-Review now go through the Auto-Review reviewer with their host-minted plugin identity (without routine-tier, allow-rule, typed-allow, or cross-origin session-grant bypasses, while typed `deny`/`ask`, hook, and safety-floor holds still apply), and shell commands run in Auto-Review propagate agent posture provenance for `plugins trust` and `plugins enable`. (CW-8173)
- **Auto-Review soft rules, in-context push review, and user `auto_review.environment`:** Interactive Auto-Review sessions (`owner_present`) now route repository-remote `git push` calls to the Auto-Review reviewer instead of a blanket safety-floor block while keeping unattended pushes hard-blocked and package/release publishing (`npm publish`, `cargo publish`, `gh release`) on the built-in safety floor; added nine named soft rules (`force-push`, `git-tag`, `deploy-branch`, `git-discard`, `infra-destroy`, `ci-or-pr-bypass`, `print-credentials`, `secret-commit`, `deploy-wrapper`, holding ahead of `auto_review.allow` and naming the rule in blocks and receipts while excluding `cargo run`, non-routine `make` targets, `git add`, and `git commit` from automatic routine allowance); kept outbound web requests with the reviewer; and added user/managed-only `auto_review.environment` context entries (ignored in project `.codewhale/config.toml` overlays) while keeping Ask and Accept Edits unchanged. (CW-8174)
- **Auto-Review recovery, approve-and-retry, and Ask fallback:** Auto-Review block messages now name the rule and reason and invite either another route or one-use owner approval of the exact blocked call (without suggesting Full Access on unavailable checks). Interactive owners can approve one exact call from the block receipt (`r` with an empty composer), `/permissions blocked [approve <id|latest>]`, or Runtime HTTP (`GET /v1/threads/{id}/auto-review/blocks` and owner-only `POST /v1/threads/{id}/auto-review/approve`); the retried call consumes its one-use `(tool_name, call_digest)` grant, still passes every non-Auto-Review gate, and cannot be created or consumed by child agents or extensions. Interactive runs fall back to Ask after 3 blocks in a row, 20 blocks in the conversation, or 3 unavailable reviews in a row (continuing the batch under Ask, and resetting counters when switched back to Auto-Review), while unattended runs continue past isolated and consecutive blocks until 20 total blocks or 10 consecutive unavailable checks. (CW-8169)
- **One approval card for Creator plugin changes:** in Creator mode, `plugin_manager` reads run without prompts, and installs, removals and switches are previewed with no network fetch and shown on one approval card; changes outside the project, remote or npm sources, bundles that spawn commands when shell execution is disabled, person-approved plugins and built-in switches always ask you, even in Auto-Review and Full Access, and plugin changes are refused in Plan, read-only sandboxes, background runs, sub-agents and `execute_tools`. (CW-8085)
- **Plugins usable in the same turn:** after Creator installs, enables, disables or removes a plugin, its native tools are added or removed and disabled or removed MCP connectors are dropped before the next model request in the same turn while newly enabled MCP connectors start connecting in the background for the next message, the terminal shows a notice and runtime threads emit `thread.plugin_changed`; enabling a native-only plugin with the extension host off says so. (CW-8086)
- **Unmodified DSH plugin compatibility (`CW-8020`):** Admitted unmodified `@deepseek-ai/dsh-*` plugins end-to-end with grant-gated host-service bridges (`workspace`, `llm`, `credentials`, `settings`, `pluginManager`, `deepseekAccount`, `terminal`, `remote`), 9 `host-spine` row bridges, inert/mixed `@deepseek-ai/dsh-agent-presets` handling alongside executable composition rows, duplicate-key `package.json` parsing, sanitized manifest descriptions, a `16,384`-file / `256 MiB` bundle budget, and reviewed `registry.npmjs.org` transitive dependency staging during conversion.
- **Conversation mode in the terminal:** In the terminal, `/new creator` starts a conversation in Creator mode, and the `/mode` picker lists Standard mode and Creator mode first. A conversation's mode is fixed after its first message and shown on screen when it is not Standard. `codewhale` and `codewhale exec` take `--conversation-mode`. When `[features] plugin_creator` is off or no Node.js or Bun runtime is found, Creator mode stays unavailable with the reason.
- **`--permission-mode` and managed `auto_review.disabled`:** `codewhale` and `codewhale exec` accept `--permission-mode <ask|accept-edits|plan|auto-review|full-access>` (while `codewhale exec --auto` keeps selecting Full Access). Setting `[auto_review] disabled = true` in managed configuration replaces the user `[auto_review]` table, omits Auto-Review from the `Shift+Tab` cycle and permission dial, ignores a saved Auto-Review posture, and refuses `--permission-mode auto-review`, `/auto`, `/config approval_mode`, and `approval_policy = "auto"`. (CW-8168)
- **Auto-Review forced prompts:** interactive sessions and owner-attached runtime threads in Auto-Review now show the normal approval card for forced holds (typed `permissions.toml` `ask` rules, `tool_call_before` hook `ask`, Computer Use consent and script cards, repository-law holds that require a person, and forced extension prompts) instead of blocking or consulting the guardian, with runtime thread cards answerable only by the owner's surface while hard blocks still deny and unattended `Background`/`Headless` turns still refuse without registering a pending approval. (CW-8170)
- **Shell parity and background task legibility:** `bash` now accepts optional `cwd`, `background` (enabling parallel fan-out while refusing `read_only=true` with `background=true`), and forwards trimmed `description` onto `BashTool` `action=run` metadata and `ShellJobSnapshot`. Background task composer chips prefer readable task summaries over raw IDs, and shell work rows and completion notices display the normalized shell description when provided. (CW-8221)
- **DeepSeek Tools ASR, TTS, OCR, and uploaded runtime voice endpoints:** integrates DeepSeek Tools `/v1/tools/asr`, `/v1/tools/tts` (`stella` / `tide`, `wav` / `pcm`), and opt-in `/v1/tools/ocr` fallback (`CODEWHALE_DEEPSEEK_OCR=1`); adds recorder-free `POST /v1/voice/transcribe` and `POST /v1/voice/tts` runtime HTTP routes plus `upload_available`, `tts_available`, `max_upload_bytes`, and `tts_voices` capability flags on `GET /v1/voice`, and enables DeepSeek in `SpeechTool` and CLI `speech`. (CW-8218)
- **DSH market npm installs and extension catalog service:** DSH market `npm` entries with an exact semantic version (and optional `https` registry) now resolve to reviewed registry-tarball install plans (`npm:<pkg>@<ver>` or exact `.tgz` URL) without executing `npm` or bypassing plugin trust review. Inside the extension host, the `dsh/catalog` broker arm now plans reviewed installs without writing to disk, returns only verified approved provider routes scoped to the calling plugin, and serves account balance read-only while withholding credentials and account mutations (CW-7988).
- **Plugin settings service backend (0.10.3):** adds the internal `settings` host-service handler (`describe`, `update`, `replace`, `mutate`) and extension-host adapter helper so plugins can inspect and atomically edit only their own reviewed `[plugins."<name>".config]` keys in `config.toml` through the session permission gate and live write posture, leaving comments, unrelated tables and other plugins' configuration untouched (writes return `applies: "reload"` and take effect at the next reload). This backend is not yet wired into live host-service dispatch or plugin grants, so no active plugin exposes it yet. (CW-7983)
- **Skill install and update controller:** installing an already installed skill now updates it in place (reporting any replaced source and preserving `skills_state.toml` enabled/disabled state), local folders and `.tar.gz`/`.tgz` archives install and update as managed skills with path-safety and archive-bound checks, person-started global installs are trusted automatically without marking project skills, and mutations emit a one-line outcome receipt. (CW-8184)
- **DeepSeek Chatbot API parity:** added DeepSeek web search (`deepseek_web_search` with `search`/`deep_search` and `deepseek_read_url`) with multi-turn passthrough, `ServerToolUsage` accounting, strict `tool_choice` and route guards, `safety_check` with refusal handling and delayed stream `content_filter` refusal events, `latest_reminder` message placement before user turns, `title` conversation title events with sanitized TUI rendering, `anthropic-beta: files-api-2025-04-14` document file references, and bounded `/files` upload helpers. (CW-8216)
- **Plugin LLM broker arm (gated off):** adds the `dsh/broker` `llm` service arm (`catalog`, `complete`) and TypeScript SDK adapter, routing completions over the active session route with an isolated plugin prompt (omitting workspace instructions, account constitution, and other plugins' prompt sections), session permission-gate checks (`Read`/`Reach`), and bounded concurrency; host injection stays disabled by default pending final review. (CW-7973)
- **Charts in the transcript:** the model can now show numbers as a small chart with the new read-only `show_data` tool: a one-row sparkline, up to 24 labelled bars, or a multi-row trend. The TUI paints it in the transcript with the terminal kit, including after a session is restored, and a plain-text summary accompanies each chart for the model and other clients. Input the chart cannot show honestly (a non-finite number, more than 1024 points or 24 bars, a label over 120 characters) is refused with the limit it broke.
- **Plugin lifecycle from the shell:** `codewhale plugins` now has `install <spec>`, `show <name>`, `update <name>` and `uninstall <name>` (each with `--json`) alongside `status`, `restage`, `trust`, `enable`, `disable` and `revoke`. `plugins install` uses the same reviewed installer as `codewhale install`, `show` prints the capability review without prompting or trusting, `update` refreshes from the recorded source and reports either the new version or `already current`, and `uninstall` disables an enabled bundle first and asks in a terminal unless `--yes` is passed (non-interactive and `--json` runs require `--yes`). (CW-8161)
- **Signed catalog updates:** a pinned cloud-facts signing key now has a role. A new `automation` role is limited to its own `-models` channels and to model additions, corrections and deprecations that expire within seven days; it cannot sign for the `stable` channel, set a default model or endpoint, publish release information, announcements or prices, or remove a model. No automation key is pinned and no client reads a `-models` channel yet, so nothing changes for an install today. A signed release whose expiry equals its publication time is now rejected, as the website already did. (CW-8180)
- **First-time guide on the website:** a new docs page, "Use Codewhale for the first time" (`/docs/first-time`, English and Simplified Chinese), walks someone who has never used a terminal through opening one, installing, choosing the folder Codewhale works in and when that choice matters, opening a terminal in a folder from Finder or File Explorer, connecting a model, a first task, and stopping, undoing and quitting. The install page gains a short "New to the terminal?" block for macOS and Windows that links to it, and `llms.txt` carries the same steps.
- **Plugins from a shell:** `codewhale plugins trust <name>` prints the same capability review as `/plugin trust` with its bundle review token and, in a terminal, asks once. `--review-token <token> --yes` trusts without a prompt while that token still matches the installed content and capabilities; the token ties trust to the exact content, does not show that anyone read the review, and is not the host-service review token. A `--yes` trust is recorded as the command line and grants no host service. Every command the agent runs (shell, persistent terminal, verifier and test runs, the Python kernel, MCP servers it starts) now carries `CODEWHALE_AGENT_PROJECT` with the session's project, while hooks and configured MCP servers do not; with it, a trust or enable is recorded as the agent's, for that project only, even when a prompt is answered through a terminal, and the agent may trust only a plugin it installed from a folder inside the project. `plugins enable`, `disable` and `revoke` work the same way, each with `--json`, and `plugins status` shows who approved. The agent's shell commands that run them go through the session's approval like any other shell command, so a Full Access agent can trust and enable a plugin it wrote; the mark is a label the agent could remove in Full Access. (CW-7891)
- **Sandbox:** a managed configuration can set `tool_launcher` (Linux) to run every sandboxed tool command as another user, in front of bubblewrap; commands then run inside the sandbox or not at all, masks are computed for that user, `/tmp` is private per command, and `GET /v1/runtime/info` reports `sandbox.kind` and `sandbox.tool_launcher`. Without the key nothing changes. A managed configuration named by `CODEWHALE_MANAGED_CONFIG_PATH` or `managed_config_path` is applied on every load, and one that is missing or cannot be read stops the load instead of loading with no managed layer; a blank `CODEWHALE_MANAGED_CONFIG_PATH` is now ignored instead of switching the managed layer off, and a config file's `managed_config_path` can no longer point away from an existing file at the default managed path. Fleet local workers inherit the managed-config variable, and `codewhale serve --mcp` does not expose shell tools when the managed configuration it loads sets `tool_launcher`. A configuration whose provider is declared only by a plugin fails to load under a managed configuration, with an error that says to declare the provider table or pick a built-in provider.
- **Receipts:** a terminal session's receipt (`/receipts`, `codewhale receipts`) now shows the provider's token counts and the same cost report `/cost` prints, saying "unknown" and why when the route's price is not known, never a guess. A Runtime thread's receipt shows token counts only; its cost line follows in a later release. `codewhale metrics` now counts usage saved in terminal sessions instead of reporting none. Sessions saved by 0.10.2 carry only a combined token total.
- **Creator skills:** Codewhale now ships DeepSeek Harness's four plugin-authoring skills (`cordis-plugin-development`, `editing-cordis-compositions`, `cordis-composition-reference`, `agent-experience`) bundled, unmodified, with their reference and template files and DeepSeek's MIT notice beside each. They stay hidden from the model until Creator mode. A bundled skill can now carry files; `load_skill` prints its base directory and a short Codewhale host-notes block, and a file you edited is never overwritten on upgrade.
- **Conversation modes (Engine):** `GET /v1/modes` lists two built-in modes, `standard` (default) and `creator`, each with `id`, `name`, `description`, `source` and `available` (plus `reason` when not; Creator is listed unavailable when `[features] plugin_creator` is off or no Node.js or Bun plugin runtime is found). A thread's mode is `agent_preset`, set on `POST /v1/threads` or by `PATCH /v1/threads/{id}` until the thread has a turn, saved on the thread record and the terminal session file and shown in `GET /v1/threads/summary`; records without it load as `standard`. An unknown or unavailable id, a change after the first turn, or a mode together with another vendor's agent is refused with `error.code` `unknown_mode`, `mode_unavailable`, `mode_locked` or `mode_not_supported_with_executor`.
- **Model Studio Token Plan:** Token Plan users can now pick `qwen4-max-preview` on both the OpenAI and Anthropic dialects. It was added from the model table Alibaba publishes on its Token Plan pricing page and has not been exercised against the live endpoint. Alibaba publishes no context window, output limit, tool calling or thinking control for it, so Codewhale records image input only and sends it no thinking switch on either dialect. The Coding Plan does not list it.
- **Read-only builtins over the Runtime API:** `POST /v1/threads/{id}/commands/builtin` runs `/system`, `/tokens` or `/cost` against a thread and returns the same answer the terminal prints, including the effective system prompt the engine sends. Any other command name answers 404, a thread whose engine is not loaded or has no live context estimate answers 409, and the route never starts an engine or writes settings ([#7277](https://github.com/codewhale-hq/Codewhale/pull/7277)). Verified by the app-server route tests and terminal-host tests; no editor client uses it yet. Thanks [@gaord](https://github.com/gaord).
- **Website maintainer:** a scheduled `web-maintainer` workflow proposes website upkeep as pull requests only: regenerated facts, and three DeepSeek lanes (stale version mentions, moved links, docs drift) that may edit only allowlisted copy files and must pass `npm run check` and the web tests. It is off until the repository variable `WEB_MAINTAINER_ENABLED` is set and a capped `WEB_MAINTAINER_DEEPSEEK_API_KEY` secret exists, and it has never run. The Worker's triage, PR-review, stale, duplicate and curate (Today's Dispatch drafting) cron tasks are removed; the digest stays.
- **Installer PATH setup:** when the install directory is not on PATH, the macOS and Linux installers now add Codewhale's marked three-line PATH block to your shell profile, print exactly which file and lines they added and the command that removes them, and skip this with `--no-modify-path` or `CODEWHALE_NO_MODIFY_PATH=1`; the Windows archive installer adds the directory to your user PATH the same way and skips it with `-NoModifyPath`. Release archives carry this from 0.10.3 on, and the Windows installer has not been run yet. (CW-8036) The website serves install.sh, so this reaches people only when the website is next deployed.
- **External agent options:** `GET /v1/agents/external/{id}/options?cwd=` returns the models, modes and options an external agent itself offers for a folder, and which Codewhale actions it will not carry. A saved agent model the agent no longer offers is refused with a stable `choice_not_offered` code instead of being ignored, per-turn settings an agent cannot honor are refused as `unsupported_control`, and each agent turn records the context window and tokens the agent reported, with cost shown as unknown (CW-7879). Probing starts a real agent session in the folder, which the agent may keep in its own history. Mode and config choices are listed but cannot yet be chosen through thread creation. Verified on Linux by unit and local HTTP tests against a fixture agent; no real installed agent, macOS, Windows or hosted CI run.
- **Plugins the agent approved run apart:** a plugin the agent approved now runs, in a host process of its own for that project, separate from the plugins you reviewed. It has its own data folder and its own crash and restart handling, and it never shares a host service with reviewed plugins or pauses theirs. When you review it, it moves into the shared process and its stored data moves with it; if a data folder for it is already there, the move is refused and the plugin stays off until you resolve it. `/plugin` shows each such host. One more Node process runs per open project that has such a plugin. (CW-8074)

- **Approvals name the client that answered:** `POST /v1/approvals/{id}`
  accepts an optional `client` (`desktop`, `phone`, `web`, `tui`, `acp`), and
  the resulting `approval.decided` event carries it as `responder`. The phone
  and web mirrors and the ACP server send theirs. It is a label the client
  declares, not an authenticated device identity. Repeated answers from two
  clients wait for the same saved decision before acknowledging success.
- **Sessions on your own installed agents:** `POST /v1/threads` with
  `executor: {kind: "acp", agent_id}` runs a session on an agent CLI already
  installed and signed in on this computer (OpenCode, Kimi Code, DeepSeek
  Harness, Antigravity, and Claude or Codex when their ACP adapter is
  installed). The agent's messages, reasoning, tool calls and plan arrive as
  ordinary session events, its permission requests are approval cards answered
  through the usual approvals route under the session's posture (Full Access
  allows, Plan rejects, Accept Edits allows only edits inside the workspace,
  everything else asks), stop cancels it and ends a process that does not
  stop, and the session reopens the same agent session after a restart. The
  agent keeps its own login; Codewhale never reads, stores or passes its
  credentials and never downloads an agent or adapter. Refusals carry a code
  (`not_installed`, `adapter_missing`, `below_min_version`, `needs_sign_in`)
  beside the sentence, session summary rows name their agent, and the agent's
  own usage reports are recorded as `agent reported` with cost unknown.
  Steering, compaction, forking and images are not available in these
  sessions. Quitting Codewhale, or abandoning a session while its agent is
  still starting, ends that agent before shutdown finishes. See
  `docs/RUNTIME_API.md`.
- **DSH market indexes are readable:** `/plugin marketplace add` and
  `GET /v1/apps/marketplaces` now parse the DeepSeek Harness plugin market
  index (format 1) alongside the Kimi, Claude, Codex and Codewhale catalogs.
  Entries keep npm package identity, localized title and description, a
  resolved icon, declared category and label ids, and every version ordered
  by SemVer precedence; the highest version decides the row. A version whose
  `engines.dsh` range admits none of the DSH versions this host targets is
  refused before any download. npm sources with an exact version resolve to
  reviewed registry tarballs without executing npm, and a commit-pinned GitHub source without
  a package subdirectory installs from the pinned commit.
- **Plugin catalog over the Runtime API:** `GET /v1/apps/plugins/catalog`
  lists the built-in plugin settings (Subagent, Web search, Shell, Agent
  loop), the experimental features and the remaining features as rows the
  desktop Plugins page renders directly. Enable, disable and the subagents
  concurrency setting persist through the same config writer and reload as
  `/v1/config`; the agent loop itself cannot be turned off.
- **Optional host policy on model HTTP clients:** embedders can install an
  in-memory `ModelHttpPolicy` that vets or configures the HTTP builder for
  the primary, model-list, HTTP/1.1 and vision transports before a client is
  built. Config files cannot install the hook, and transport behavior
  without a policy is unchanged. Thanks
  [@zhuowp](https://github.com/zhuowp)
  ([#7251](https://github.com/codewhale-hq/Codewhale/pull/7251)).
- **DSH bundles install from tarballs and admit CJS packages:** installing a
  DeepSeek Harness bundle from a `.tgz` now detects the `dsh.bundle` manifest,
  converts it during staging, and admits CommonJS packages (including
  `require` exports and bundled `node_modules`) alongside ESM. Admission
  checks `engines.dsh` as a real npm semver range against the host's supported
  DSH versions and refuses bundles whose `dsh.bundle.platforms` excludes this
  computer; native `.node` addons stay refused.
- **Prune pasted images:** `codewhale sessions prune-images` lists pasted
  clipboard images that no saved session, checkpoint, Runtime thread, draft or
  history still names and that are older than 7 days (`--older-than-days`);
  `--apply` deletes them. If any file it must scan cannot be read, it deletes
  nothing. Run it while no Codewhale session is open. Thanks
  [@Asteria1028](https://github.com/Asteria1028) for the report (Refs #7221).
- **Task wall clock pauses for answerable human waits (#5898):** a durable task run by the Runtime API server no longer spends its wall-time budget while a prompt on that run waits for an approval or user-input answer. `[tools] task_human_wait_cap_seconds` (default 1800, maximum 86400) bounds the total wait and fails an unanswered task with `human_wait_timeout`, releasing its worker. Only a Runtime serving its HTTP API pauses the clock; local Stdio, Socket and ACP control frontends keep the wall deadline, and a wall deadline crossed before the prompt still ends the task. The TUI's own tasks are unchanged. Thanks [@asto18089](https://github.com/asto18089).
- **MCP servers say why they are not connected:** the Runtime API's
  `GET /v1/apps/mcp/servers` now includes a configured server's last
  connection error while it is retrying, so the desktop and other clients can
  show the reason instead of only "disconnected".
- **Inspect and repair plugin snapshots:** `codew plugins status [name]
  [--json]` reports bundle state and diagnostics without changing plugin
  stores. Runtime loading restores a missing snapshot only from bytes matching
  its enabled review and policy; `codew plugins restage <name>` or
  `/plugin restage <name>` retries explicitly. Recovery preserves review and
  generation and refuses an existing changed snapshot. Isolated macOS checks
  exercised the published Code Review 1.0.8 Native status lifecycle and official
  filesystem MCP reconnect; live review execution and other plugins remain
  unqualified.
- **Shared optional account sign-in:** `/connect` offers Codewhale sign-in or
  on-computer provider setup. Desktop and terminal use the same profile-scoped
  Rust account session; sign-in preserves the selected model and local keys.
  Ordinary logout removes the account session, while `logout --all` explicitly
  clears saved model credentials. Startup prompts keep missing-model setup
  visible instead of covering it with the optional working-agreement checkpoint.
  Real sign-in acceptance remains open.
- **Refresh model catalogs during use:** Runtime provider refresh now checks
  public Models.dev metadata alongside the exact provider's model list;
  `force_catalog=true` bypasses the public cache TTL and retry backoff.
  `GET /v1/providers` exposes catalog revision and freshness so clients can
  pick up new models without repeatedly loading an unchanged catalog. The
  runtime rechecks in the background, retains the last good snapshot on
  failure, and preserves explicit model selections and account/route scope.
- **Tinker beta route:** configure Thinking Machines Tinker's OpenAI-compatible
  endpoint and a serverless model or sampler checkpoint ID. Model-list discovery,
  key verification through that list, and cost estimates remain unavailable;
  live conversations, tools and image input have not been qualified in
  Codewhale. See [provider setup](docs/PROVIDERS.md).
- **Worktrees for parallel workspaces:** `GET /v1/worktrees` lists a repository's worktrees, `POST /v1/worktrees` creates a branch and its own checkout under `<repository>/.codewhale/worktrees/` through the existing lane provisioning, and `POST /v1/worktrees/remove` archives a clean managed one without `--force`, keeping the branch. A client starts a thread in the new folder, so several agents can work on one project without sharing files. (codewhale-hq/codewhale-app#3500)
- **Thread-scoped snapshots:** `GET /v1/snapshots` and `POST /v1/snapshots/{id}/restore` accept `?thread_id=` and act on that thread's workspace under the same restore admission rule. (codewhale-hq/codewhale-app#3500)
- **Reviewed plugin UI assets (preview):** native plugin bundles with supported client entries can expose reviewed assets through the Engine's loopback descriptor and asset routes. Runtime and workspace authorization are required; exact asset bytes also require the current opaque grant. Responses keep bounded sizes, confined paths and safe MIME/no-store behavior. The desktop host binds grants to individual plugin frames; real Electron transport and teardown qualification remains open. Imported DSH client halves remain unsupported and refuse UI grants. (#2, #3)
- **Present final files:** the read-only `present` tool takes 1–32 existing
  workspace files, streams their SHA-256 and byte counts, and returns an
  auditable handoff receipt without copying, moving or uploading them. It is
  eager in Act/Operate and Plan; the `present-handoff` feature is experimental,
  and there is no dedicated app card yet.
- **Truthful background jobs:** shell job snapshots and completion events now
  carry the exact start time, a typed termination cause (`producer`, `killed`,
  `timed_out`, `unknown`) and whether the producer reported it. A killed job is
  no longer indistinguishable from a failed one, and the bash guidance tells the
  model to collect or cancel live jobs before a final answer.
- **`/export` writes HTML and JSON:** `/export file report.html` saves a self-contained page (light and dark, no scripts, a strict content-security policy, tool calls collapsed) and `report.json` a versioned, typed-block envelope. `--format md|html|json` overrides the extension, and `--no-tools` drops tool calls and results from the conversation. `/export file` with no path now writes an auto-named `codewhale-<title>-<timestamp>` file under `<codewhale home>/exports` and reports the format, line count and redactions; `~` expands and quotes keep a path with spaces together. `--force`, `--no-tools` and `--format` are accepted in any position. HTML and JSON are file-only; the clipboard and `/export turn` remain Markdown.
- **Tencent HY4:** the stable `tencent/hy4` model is available through OpenRouter with its published multimodal, tool, reasoning and context metadata. `/provider tencent` adds the direct TokenHub route with `hy4` and `TENCENT_API_KEY`; direct availability and prices remain separate from OpenRouter, and preview/HY3 selections are preserved.

- **WeCom steers a running turn (#7211):** a WeCom message sent while a turn is running is forwarded to the Runtime's steer endpoint instead of being dropped with the busy notice, which remains the fallback when the steer is rejected. Thanks [@gaord](https://github.com/gaord).
- **WeCom accepts media and voice (#7212):** the WeCom bridge downloads image, video and file messages into `WECOM_MEDIA_DIR` (default `<workspace>/media`) under a sanitized name and replies with the saved name, size and path; a failed download tells the sender the link expires after about five minutes. Voice messages use WeCom's transcription as the prompt, and other message types get an explicit answer instead of a blanket refusal. Thanks [@gaord](https://github.com/gaord).
- **Pinned local thread controls (preview):** initialized App Server clients can list retained loaded Engines with cursor paging and rename the canonical thread through `thread/loaded/list` and `thread/name/set`. Saved but unloaded threads stay out of the loaded list; existing aliases remain available. Full-tool turns and subscription parity remain unfinished.


- **Reply style and sub-agent limit over the Runtime API:** `GET /v1/config`
  reports and `POST /v1/config` writes `verbosity` (`normal` or `concise`) and
  `subagents_max_concurrent` (how many sub-agents may run at once, `0` to
  `128`, where `0` turns them off), so the desktop's Settings can show and
  change both. An unset limit reads as the one the Engine applies; nothing
  writes a default for you.
- **Local whale voice (preview):** the host can edit its private, revision-checked SOUL.md through the Runtime API. The Engine captures it for the next turn within the existing instruction budget and records its source; invalid private files refuse the turn with a terminal failure.

- **MCP tool approval rules (preview):** exact tool names in the global server configuration can use Always, Ask or Off across workspaces. Off wins, server edits invalidate the prior grant, and required Computer Use consent and nested-program approval remain in place.

- **Attested watch-turn ingress (preview):** a configured Runtime master bearer can admit typed schedule or pull-request receipts through the existing thread and turn owner, with exact operation replay and read-only recovery lookup. This supplies the Native ingress prerequisite; it does not qualify the complete continuous-operation workflow.

- Goal continuations send the objective once per live conversation window. Later passes show the current goal state, estimated conversation input and the applicable compaction setting. Full notes stay available through `get_goal`. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) for measuring the repeated text and identifying the misleading token figure ([#7172](https://github.com/codewhale-hq/Codewhale/issues/7172)).
- **Composition on the first request:** `execute_tools` accepts a bounded named batch from the current MCP catalog, with argument names from its allowed members and the same nested gate as a JavaScript program. Exact tool-name searches work with regex anchors. Stream receipts hash the executable in the background; `CODEWHALE_TIMING=1` reports phase durations.
- **The model can read what compaction replaced (#7173):** two read-only tools,
  `context_archive_search` and `context_archive_get`, search the session's
  saved pre-compaction snapshots and read one archived message by id, with
  bounded results (12,000 characters per read, 20 hits and a 200-character
  query per search). Each message is masked whole for credential shapes and
  currently configured secrets before it is searched or paged, and
  `codewhale sessions scrub-secrets` now also rewrites those snapshots. A
  `/fork` cannot read the archive its handoff note refers to, and a bare secret
  absent from current configuration is not masked. Thanks
  [@SparkofSpike](https://github.com/SparkofSpike).
- **Opper as a bundled provider (#7131):** `/provider` offers Opper, an
  EU-hosted OpenAI-compatible gateway, with `OPPER_API_KEY`,
  `https://api.opper.ai/v3/compat` and the `claude-sonnet-4-6` pool name as the
  bootstrap model; `provider/model` ids pin one route. Live
  `/v3/compat/models` is the model authority and billing stays Unknown. No live
  Opper call was made here. Thanks [@Felixkw12](https://github.com/Felixkw12).
- **Runcrate is a bundled provider:** `runcrate` reaches the OpenAI-compatible host at `https://api.runcrate.ai/v1` with `RUNCRATE_API_KEY`, and `codewhale models --update --provider runcrate` refreshes its public model IDs before a key is configured. Inference requires the route key. Thanks @heydryft for the request and the vendor details. (#7085)
- **MCP connection status reaches the model:** one existing history snapshot now records permitted configured, connecting, failed, authorization-required, unknown and connected servers, with bounded inert names and no raw errors. Stale status and server guidance are withdrawn on contention, configuration/scope changes and restore; observation does not connect servers or promise callable tools. (#6866)
- **Bundled-skill policy:** `[skills.bundled]` separates automatic, authoritative and disabled installation from discovery, with per-name selection, disable and explicit-only controls. Aliases share policy; disabled shipped copies reveal user alternatives. Modified and managed files remain intact, and doctor plus `/skills inspect` show the effective policy. (#7066)
- **Configurable skill routing index:** `[skills] listing_max_description_chars` and `listing_budget_fraction` control the shared parent/child catalogue. Defaults use 120 characters and 0.2% of the route window, within the existing total bounds. Load warnings, localized inspect notes and `/context` explain shortening; full skill loading stays available. (#7073)
  - *Erratum, 2026-11-29:* in 0.10.3 and 0.10.4 these two keys size only the catalogue preview shown by `/context` and `doctor --context-json` and a note in `/skills inspect`. No skills index is written into the parent or child prompt, and `load_skill` lists cut each description at 120 characters whatever the keys say.

- **Compact approvals keep their authority visible:** cards show three choices and default to Deny. An exact saved rule requires its scope preview on screen. Shortcuts for additional actions require opening Details; a hidden saved-rule choice never falls back to granting the session.
- **Quicker everyday navigation:** top-level help separates everyday and advanced commands, `doctor --all` expands path/backend details, and the launch screen labels how to resume recent work. Up selects the newest recent session. Whale cameos stay out of transcript text.
- **Session-window diagnostics:** the audit log records when a saved window starts a new journal root while retaining the previous branch, helping distinguish window replacement from lost durable history. `session.window.rerooted` now names a `cause` (`engine_projection`, `session_restore` or `unattributed`) and also fires when a journal with entries has no active path. (#7142)
- **Usage reporting counts models, tokens and tools:** when usage reporting is on, each session now also reports, per provider and model, its turns by outcome, input, output and prompt-cache tokens, and turn-time buckets, plus how many times each built-in tool ran and failed. A model is named only when it is in Codewhale's bundled public model catalog; custom, local and fine-tuned names are sent as `other`, and MCP and plugin tools as `mcp` or `other`. No prompts, outputs, tool arguments or paths are sent. Runs under CI or the GitHub Action report the `ci` session source. The first-run notice is shown once more to describe this. `DO_NOT_TRACK=1` now turns usage reporting off for that run, like `CODEWHALE_TELEMETRY=0`; `codewhale config set telemetry false` still turns it off for good. See `docs/TELEMETRY.md`.
- **`exec` and `doctor` follow the TUI onto local Ollama:** with no cloud key and no explicit route, `codewhale exec` uses a running local Ollama chat model and says so, and `codewhale doctor --probe-local` checks that route. Nothing is saved. (#7115)
- **Thinking starts at auto:** new configurations and the built-in default use `reasoning_effort = "auto"` instead of `max`; an effort you set is never changed.
- **DSH Git review scopes:** the extension host brokers bounded, read-only Git metadata to reviewed DSH plugins through a new `git_review_scope` action (extension-host policy v8).
- **Safer, more complete uninstall:** for a receipted release copy, `codewhale uninstall --yes` now also removes this install's exact three-line `# >>> codewhale PATH >>>` block from your shell profiles and the Codewhale-generated completion files at their documented paths (bash, zsh and fish, honouring `XDG_DATA_HOME` and `XDG_CONFIG_HOME`). It touches nothing else in a profile, leaves a symlinked or unreadable profile for you to edit, keeps the completion files while another Codewhale copy remains on PATH, and exits non-zero if that cleanup fails after the program is already gone. The `codewhale.net/install.sh` hint and the install guide now print the PATH line as that marked block, so there is something provably yours to remove; a bare `export PATH=…` line you added earlier is never touched. Data purge requires a receipted removal in the same confirmed run. Both Unix installers reject unsafe or managed destinations before creating them and still never edit shell profiles themselves. Uninstall instructions match the explicit-home purge scope in English and Chinese. Not yet observed on a real Windows host or an installed release artifact. (Refs #7091)
- **Nested and deletable threads (Runtime API):** a fork (including a backtrack fork) records `parent_thread_id`, `POST /v1/threads` accepts one naming an existing thread, and `GET /v1/threads/summary` returns it so clients can nest child conversations. `DELETE /v1/threads/{id}` removes an idle thread with its turns, items, events and goal, and its saved session unless another thread shares it or a terminal holds it open; a running thread answers 409.
- **Hunk actions in Review (Runtime API):** `POST /v1/git/stage`, `/v1/git/unstage` and `/v1/git/discard` take a `patch` holding hunks of the one path in `paths` and apply only those hunks through `git apply`, under the same `expect` preconditions as whole-path writes. A patch that no longer applies fails with git's message and writes nothing; renames, mode changes and binary patches are refused. The tasks tool can also `suggest` a task, shown as a Start/Hide card, without starting anything.
- **Live `/models` ceilings reach the route:** a provider that states per-model context and output limits in its own `/models` body now keeps them instead of falling back to the legacy 128K window. OpenAI `limit` blocks, flat `context_length` / `context_window` / `max_model_len` / `max_context_length` fields, `max_output_tokens` / `max_completion_tokens`, and a relay `metadata` block (`context_limit`, `context_budget`, `output_budget`) are read; `metadata.context_limit` outranks `context_budget` because the first is the model capability and the second the share one deployment accepts. Each field is parsed on its own, so an unreadable one costs only its own candidate instead of hiding the readable fields below it.
- **Change mode and permissions while the agent works:** Tab, Shift+Tab, `/mode`, the hotbar and `/config mode` no longer refuse while a turn is running. A response that is already streaming is not restarted; the change applies at the agent's next step in the same turn (before its next tool batch, at every approval gate, and before its next model request, which carries the new mode notice). The status line says so until it applies. A call still waiting for approval goes back to the model under the new posture, and a call you already approved runs only if the new posture is equal or broader. Model, thinking level and provider stay locked until the turn ends.
- **Steering interrupts thinking:** a steer (Ctrl+Enter, or Enter twice after queueing) now closes the in-flight model request at once, whether the model is waiting on headers, reasoning, writing text or emitting a tool call, and continues the same turn with your message. Text already shown is kept as interrupted output; unfinished reasoning and partial tool calls are discarded, never run.
- **Modern MCP client:** MCP servers now connect through the official MCP SDK (2.4) behind Codewhale's Rust broker by default (`mcp_backend = "host"`; `"rust"` stays available for one release). Servers that speak the 2026-07-28 revision are discovered with `server/discover`; other stdio and HTTP servers fall back to the legacy `initialize` handshake, and configured SSE servers keep theirs. Rust keeps process, network, credential, catalog, approval and cancellation authority.
- **DeepSeek Harness plugins:** reviewed DSH plugins (definition API pinned to DSH 0.2.2-rc.1 in a shared compatibility table) run in the Native extension host. Tool output is validated against its declared schema, unsupported options are refused instead of ignored, and plugin commands can submit a prompt with visible plugin attribution. Terminal command receipts are kept in thread snapshots without entering model history. Changing the compatibility table invalidates earlier trust. A newly enabled plugin's tools are offered on the first turn: the turn waits up to 10 seconds for the plugin host to finish loading instead of adding them only from the next turn. The importer reports that it does not convert `dsh.client` UI; Engine routes and a desktop slot exist, but isolated end-to-end plugin UI remains unqualified, including network containment. A plugin tool can call `ctx.sessions.flush(exec.agent.session)` to have the Engine save the conversation so far before it continues (Runtime, terminal and `exec` sessions); it reports failure instead of claiming a save. Installing a plugin whose bytes changed after review now returns a 409 conflict instead of a server error. A plugin tool can ask you a question with `ctx.userQuestions.ask` and gets back the options you picked, your own text, or a skip; the question shows like any other Codewhale question in the terminal and through the Runtime API. A plugin tool can start a child agent with `ctx.subagents.startActivation` (the `spawn` provider): the child runs through Codewhale's own sub-agent manager, needs the same approval as the model's `agent` tool, can carry an extra persona section and a narrower tool list set in its `agent/created` handler, and returns its result to the plugin.
- **MCP catalogs stay fresh:** a server's tools, resources, prompts and skills are rediscovered on their own connection when an advertised `ttlMs` expires or the server sends a list-changed notice. A tool resolved against the old catalog is refused with "retry the call", a removed tool cannot run, and a failed refresh reconnects instead of serving stale entries. Catalogs are never shared across servers, credentials or reconnects.
- **MCP Skills extension:** servers that advertise the published Skills extension have their skills listed in `list_mcp_resources`. Listing never activates a skill, and reading a skill file is refused unless its size and sha256 digest match the listing. MCP skills do not yet join `/skills`.
- **Updates install themselves:** release-binary installs check for a new release every 6 hours (was 1), download and checksum-verify it in the background, and apply it the next time `codewhale` starts, never during a session. One line says `Updated to v… · What's new: … · Undo: codewhale update --rollback`. Until releases are signed, the download waits for your OK (one `[y/N]` question at the next start, or `/update install`); a release with a valid Ed25519 manifest signature applies on its own. `codewhale update --rollback` puts back the version the last update replaced and keeps the rolled-back version from returning automatically. Turn it down with `codewhale config set update.mode notify` (or `off`, or `CODEWHALE_UPDATE_MODE`); an organization's root-owned `policy.toml` overrides both. Offline and rate-limited checks retry about an hour later instead of on every launch. Package-manager and desktop-app copies only get their manager's command. Builds with the release key refuse a missing or invalid signature, and re-check the staged binary against the signed manifest at start. The checksum manifest now always comes from GitHub Releases; on Linux x64 the CNB mirror can still serve the binary, but only bytes that GitHub's manifest lists.
- **One view of every Codewhale on the machine:** `codewhale doctor` has an Installations section and `codewhale doctor --installs` (`--json`, `--brief`) lists every `codewhale`, `codew`, `codewhale-tui`, `deepseek` and `deepseek-tui` with its owner: install receipt, package manager (with its exact removal command), the desktop app, a backup, or not ours. Nothing found is ever run. `codewhale doctor --fix` adds one plan to tidy them: old backups move to `~/.codewhale/recovery/<stamp>/` (kept 30 days, then deleted by a later `--fix`), an unreceipted `codew` is brought in line with `codewhale`, and the directory gets an install receipt; each move prints its undo and `codewhale doctor --restore <stamp>` reverses the lot. Package-managed, desktop-app, symlinked and foreign files are never touched, and neither is user data. `codewhale uninstall` now lists other copies with the same classification. Restoring an older command set now keeps its ownership receipt consistent and preserves the displaced receipt for undo. A partial restore retains ownership of unchanged commands.
- **Uninstall guidance on every install route:** `codewhale uninstall` previews receipt-owned release files and `--yes` removes only checked files, with the running command last. Both Unix installers and the Windows archive installer record command ownership; self-update renews existing receipts on both. On Windows the running `codewhale.exe` is renamed, then a hidden PowerShell process deletes it after the command exits. Package-managed copies are left alone, and the command prints their exact removal command: npm with its prefix, Cargo with its root, the Homebrew formula, `scoop uninstall codewhale`, `winget uninstall --id HunterBown.CodeWhale`, or the Windows setup's `Uninstall.exe`. Every other `codewhale`/`codew` still on PATH is listed. User data is kept unless you add `--purge-data`. With `--yes` it runs only after a receipted installation was removed in that same run, and then deletes only `~/.codewhale` (or a `CODEWHALE_HOME` named `.codewhale`) and `~/.deepseek/snapshots`, refusing symlinks, home ancestors and directories owned by another user. A copy from an older `curl | sh` installer that wrote no receipt is adopted on `--yes` when it sits in a known older curl-installer directory: the commands byte-identical to the running program get a receipt and are removed, anything else is preserved, and a symlink or hard link among them stops adoption before any receipt is written. (Refs #7091)
- **GitHub Action reviews:** analysis can export a structured Engine review for a separate trusted publisher job. The publisher checks the current PR revision and line anchors, deduplicates its findings, and keeps uncertain or preexisting claims out of inline comments.
- **DingTalk bridge:** an optional internal-app Stream adapter reuses the same Engine, shared admission and approval helpers. Tenant/staff allowlists, durable acceptance before acknowledgement and retained uncertain deliveries protect recovery. Managed account linking is separate from this advanced self-hosted bridge.
- **Answerless output-limit recovery:** opt into `[reasoning_only] on_output_limit = true` to request an answer again after a length stop with no answer or tool call, including hidden reasoning and ordinary Fleet workers. Retries share `max_reprompts`, retain existing output and control limits, and record request-scoped nudge receipts without adding them to resumed conversation context. RLM keeps its existing stop protocol. Thanks [@M-Maciej](https://github.com/M-Maciej) for the long-proof Fleet report. (#6990)
- **OrcaRouter recommendation:** `/provider` and `/model` offer a shared partner recommendation with the DeepSeek V4.1 Flash 30% top-up-match link, public referral disclosure and localized offer details. F7 or a click opens the existing pager while retaining the current route.
- **Per-scope instruction budgets:** global and project standing instructions now have separate token budgets (100,000 estimated tokens each, capped at 25% of the usable context window), every trim, skip or refusal reaches the model and `/context report`, and `[instruction_budget] policy = "refuse"` stops a request before dispatch. Other tools' instruction files stay opt-in through `project_instruction_imports` or `claude_fallback`, and the table is user config only. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) for the design and implementation. (#6526, #7086)
- The TUI Terminal dock now also shows the model's shell commands for the
  session: each running or recent command is a read-only tab with its live
  output, beside the interactive shells. "No live terminals" appears only when
  there are neither.
- Preview: `dispatch --computer` starts an account cloud conversation that can
  also be opened in desktop. `--thread` continues or inspects it; `--stop`,
  `--approve` and `--deny` control its current task. Explicit `--key-stdin`
  installs provider access in the running computer's memory. Retries retain
  one operation key and the account/VM binding. Existing Agent Work dispatch
  remains available when no computer conversation is selected.
- A long draft or paste now grows the composer past its density row limit, up
  to half the screen (never less than that limit) while leaving room for the
  transcript, so the text can be read and edited before sending. While a
  slash, mention or history-search menu is open the composer keeps its usual
  height (#7049).
- **Scheduled work can post into an existing conversation:** automations,
  `send_later` triggers and tasks accept `destination_thread_id`. A run then
  starts a turn in that thread instead of a new one, retrying while the thread
  is busy up to the task's time limit, and a missing or archived thread fails
  the task by name.
- **Audit receipt as Markdown (Runtime API):** `format=md` on the thread and
  turn receipt routes returns the same text the terminal shows; other formats
  return 400.
- **Native HarmonyOS binary:** releases build `aarch64-unknown-linux-ohos` as an
  eighth target and publish a signed `codewhale-ohos-arm64`, so HarmonyOS users
  no longer need a Rust toolchain and the OpenHarmony SDK, and
  `npm i -g codewhale` there picks the native build.
- **Pinned whale routes (preview):** `codewhale account agents create NAME
  --provider P --model M` pins the exact route on the whale's saved Agent, and
  `account agents list` shows each whale's provider and model.
- **Cloud dispatch reuses a configured API-key model (preview):** plain
  `dispatch` picks your only running account computer and carries a portable
  configured model; the key is sent in memory only, bound to the account and
  the exact HTTPS endpoint.
- **Mistral Vibe key setup documented:** the Mistral provider docs point to
  current Vibe Code key guidance, with its shared-allowance and billing limits.
  Live use in Codewhale is not verified.
- **Website:** an Enterprise page at `/enterprise` lists what Enterprise will
  deliver, with no pricing or availability claim, and the FAQ is finished.
- **Runtime API: find the agent CLIs already installed on this computer.**
  `GET /v1/agents/external` reports Claude, Codex, DeepSeek Harness,
  Antigravity, OpenCode, Kimi Code, Mistral Vibe, Qoder, CodeBuddy and Grok,
  with the version each one reports, whether it answers Agent Client Protocol
  itself, and `runnable` when a thread can run on it now. The probe runs
  `--version` and one `initialize` handshake, gets no Codewhale or provider
  credentials, and stores nothing. Google's agent is Antigravity (`agy acp`,
  1.5.0 or newer); Gemini CLI is no longer listed.
- **Runtime API: check a provider key before storing it.**
  `POST /v1/providers/{id}/key/check` asks the provider's own `/models`
  endpoint once whether it accepts a key, and never stores it. A key the
  provider rejects answers `422`; a provider that cannot be reached answers
  `502`, so a client can still save the key. The desktop app uses it so a wrong
  key is refused with a clear message instead of being saved. See
  `docs/RUNTIME_API.md`.
- **Website: the homepage whale comes alive.** It starts as the flat Codewhale
  mark, is colored in as the live whale, then becomes a field of breathing
  lights made of the same 64 points as the desktop app. Pointing at it or
  picking a terminal view brings the whale back. Reduced motion keeps the still
  whale. Not yet published to codewhale.net.

- **Website and docs:** installation now leads to a version check and a verifiable first task, article search finds text and commands with section links, and GitHub star links show the fetched count. The hero reuses the generated drone whale, and control/tool references identify v0.10.2 as the latest published release; the homepage leads with the live project and a new headline, a public roadmap and contributing guide put issues first for features, the shared project sections are translated into all 18 site locales, task guides no longer carry the retired mode instructions, and the missing-reply guide diagnoses a failing provider call without assuming the key is missing. These website changes still await deployment.

- **Chinese docs:** a short setup page for people new to Codewhale ([zh_hans/PROVIDER_QUICKSTART.md](docs/zh_hans/PROVIDER_QUICKSTART.md)) walks through choosing a provider, setting an API key on macOS, Linux or Windows, picking a model and reading `codewhale doctor --probe-api` when the first call fails; the Receipts, Claude plugin compatibility and GitHub review bot pages are now translated into Simplified Chinese and linked from the Chinese index ([#7266](https://github.com/codewhale-hq/Codewhale/pull/7266), [#7264](https://github.com/codewhale-hq/Codewhale/pull/7264), [#7263](https://github.com/codewhale-hq/Codewhale/pull/7263), [#7265](https://github.com/codewhale-hq/Codewhale/pull/7265)). Thanks [@luochen211](https://github.com/luochen211).

### Changed

- **Sub-agents inherit your instructions and know their capabilities:** every child now starts with the user and project instructions pinned for the parent session (each scope capped at 64 KiB, given once even to forked children) and an identity block stating its workspace, isolated worktree and branch, file/shell/network/delegation grants and approval posture, with the rule to return a missing capability to the parent as a BLOCKER with the exact command instead of working around it.
- **Worktree guidance for write-capable sub-agents:** `general`, `implement` and `custom` children are told to work in their own worktree (one agent per worktree, based on current upstream main), never switch or reset a shared checkout, commit coherent slices and report branch and SHA, and leave pushing, merging and cleanup to the parent.
- **Clearer sub-agent start refusals:** a read-only role given `deliverables`, `write_roots`, `exact_files` or `coordination_contracts` is refused before it starts, naming the roles and saved profiles that can write; a task model that conflicts with a role or profile pin now names the roles and profiles that accept that model; and invalid-input feedback for tools with large schemas lists required fields and property names instead of echoing the whole schema.
- **Core `read`, `file_search`, and `grep_files` model-facing contracts:** `read` now returns a model-visible header (`[lines X-Y of Z | N bytes | truncated=...]`) with 1-based line numbers (`N: <line>`), supports PDF `pages` extraction via `pdftotext`, fails fast with a route-capability error when reading images on text-only routes (and points to `read_media` for crop/detail inspection), and retains internal paging metadata; `file_search` now returns a compact `{files, total_matches, truncated}` object with truthful match counts and limit truncation; `grep_files` now appends caller `exclude` globs to default non-code exclusions unless `replace_default_excludes=true`, defaults `context_lines` to `0`, and adds `mode` (`"matches"`, `"files_only"`, `"count"`).
- **CNB and GitCode mirrors follow every published release and re-sync every half hour:** `Sync to CNB` and `Sync to GitCode` now also run on `release: published` (a release published outside `release.yml`) and at :17 and :47 past each hour. The schedule re-mirrors `main` so a push that started no workflow still reaches `cnb.cool/codewhale.net/codewhale` and `gitcode.com/HunterBown/Codewhale`, and copies a missing latest published release tag (CNB after the inventory check; GitCode without `--force`), failing when a mirrored tag differs or the CNB checksum manifest is unreachable. Nothing here creates a tag or release; `CNB_MIRROR` and `GITCODE_MIRROR` still switch the mirrors off.
- **The `codewhale` npm package needs Node.js 22 or newer:** its `engines` field and install check move from Node.js 18 to 22, so `npm install -g codewhale` on Node.js 18 or 20 stops and asks you to upgrade Node.js. Other install methods are unchanged. (CW-8205)
- **Faster secret redaction before every model request:** `redact_model_bound_secrets` now skips lines with no credential signal through a byte-level fast path and gives byte-identical output to the previous code, checked against an unoptimized reference on a generated corpus, so long sessions no longer pay full redaction cost on ordinary text each turn. (#7347)
- **Bundled offline model catalog refreshed:** refreshed the bundled Models.dev offline seed and public `/models` catalog to add `google/gemini-4-neon`, `openai/gpt-6.2-astra`, `openai/gpt-6.2-sol`, and `meta/muse-ember-1.0` (each discovered from `models.dev` and marked unreviewed).
- **Cohesive rounded workbar frame and ocean column:** the bottom, top and side workbar panels now share the composer's rounded border frame, integrate dock tabs and the close control into the top border rule, place overflow scrollbars along the right border flush with the transcript's right-edge scrollbar, and continue the Underwater theme's ocean water column seamlessly behind ordinary workbar cells while preserving selected and hovered row highlights.
- **The Underwater ocean is alive again, and quieter:** the Underwater theme's water now holds a fish school, a far shoal of minnows, a visiting jellyfish, drifting marine snow, bubbles and a distant whale that crosses the deep every few minutes, on the home screen, while idle and beside a conversation instead of only in an empty session. Every creature is dimmer than before, keeps two columns and a row clear of text, and is drawn in braille at half-cell steps. The water's own colour no longer shimmers, so a tick redraws only the cells a creature moves through, at 4 frames a second when nothing else is moving. The ocean holds still while you scroll back through the transcript, while a decision is waiting, when the terminal loses focus, under reduced motion, and on 16-colour or `NO_COLOR` terminals; the water's breathing colour also stays still without synchronized output and in macOS Terminal.app.
- **Pickers and setup overlays share the rounded 5.4.0 frame:** `/model`, `/provider`, `/settings`, `/theme`, `/mode`, `/status`, `/fleet`, `/router` and the login and connection overlays now paint one rounded, theme-aware card (ASCII corners in ASCII-safe terminals) with a right-aligned count or step pill, `▸` selection markers, `·`-separated action hints and a scroll rail; `/model` groups its default view into Current, Pinned, Recent, Connected providers and More models, `/provider` gains a Configured · All · Local tab bar with section headings, `/theme` gains a live palette and sample preview pane, and `/settings` shows booleans as `●`/`○` with action-hint footers. New picker copy ships in all 15 locales. (CURRENT_DECISIONS §234)
- **Rounded TUI surfaces:** `/sessions`, `/automations` and its editor, `/help`, `/plugins`, the pager, the context inspector, the file and feedback pickers, the launch resume prompt and onboarding now share the 5.4.0 rounded frame (ASCII corners under `ascii_safe`) with a hairline above the action footer; session rows show coloured mode, model and workspace badges, and automation rows show a short schedule badge such as `daily 09:00`.
- **Leaner tool surface and tool search:** persistent terminal tools are now `terminal_run`, `terminal_send`, `terminal_wait`, `terminal_cancel` and `terminal_reset` (the old `terminal/*` names still resolve as hidden aliases and stay covered by the same shell rules); `list_dir` is loaded up front while `get_goal`, `update_goal` and `task_shell_wait` load on demand when a goal is active or a background shell job starts; `tool_search` no longer returns tools that are already loaded, ranks common words such as `pdf`, `git`, `test` or `background` toward the right tool, and readmits an evicted tool by exact name; calling a deferred tool before its schema is loaded now returns a failed result that lists each field's description and nested shape; and the deferred-toolbox notice is only repeated when the set of loaded tools actually changes. (CW-7957)
- **Terminal and website design tokens updated to 5.4.0:** vendored `codewhale-design` `5.4.0` and `codewhale-ratatui` `5.4.0` roles (`Subagent` and `LivePeak`), exported the updated `5.4.0` CSS custom properties to the website (`web/app/tokens.css`), fixed `adapt_fg_for_depth` ANSI-16 appearance awareness (bright 9–14 on dark, dark 1–6 on light) so warnings and status lines stay legible on light 16-color terminals, and preserved green/red hues (`22`/`52` dark, `158`/`224` light) on 256-color diff line backgrounds. (CW-8264)
- **Crisper 980-dot whale and activity forms in `/pet`:** the terminal pet's 980 dots now compile from perimeter-anchored hexagonal-lattice silhouettes with rorqual throat illumination at rest and cleaner edges across all thirteen running, waiting and done forms, while keeping zero motion under Hold still and Reduce motion. (CW-6453)
- **A working turn now looks alive:** while a tool runs, a soft light sweeps across its verb and status word (never the file name or command) at 15 frames a second, every running row and the footer's `working` clock in one shared wave; the footer clock's glow is stronger; and while the model is thinking or streaming between tool calls the composer border is lit and slowly breathes, turning gold while it waits on you. A running row's elapsed time now appears from the first second and sits after the file name (`find running · READINESS.md  12s`), so the name no longer jumps sideways. Quiet shells stop sweeping, idle stays completely still, and reduced motion, `fancy_animations = false`, 256/16-colour terminals and `NO_COLOR` keep steady lit states with no loops. (CW-8264)
- **A finished tool row flashes its outcome once:** when a tool settles, its status mark and outcome word light briefly in the success or failure colour and fade back over about 0.7 s, so a run of tool calls reads as work completing rather than rows silently changing. The summary, path and command never flash, and reduced motion, `fancy_animations = false`, 256/16-colour terminals and `NO_COLOR` show the settled row with no flash. (CW-8264)
- **The terminal transcript folds finished work like the desktop app:** when a turn ends, its settled tool steps collapse into one dim line, `Worked for 1m 12s · 6 steps ›` (just the step count after a resume, when no time was measured), with `N files changed +a -b · Enter to review` under it when the turn edited files; Enter on that line opens the turn's own diff, and Space or a click opens the steps again. Failed, warning, stopped, and guarded steps (shell commands, MCP calls, reviews, plan updates, and write/edit/delete/commit/push tools) stay visible, and the headline adds `1 failed` for failures. A finished sub-agent shows as one line with its name tag (`reviewer · done · two findings ›`) until opened, while failed or interrupted sub-agents stay expanded. A running turn (including when a follow-up is queued) and `tool_collapse_mode = "expanded"` are never folded.
- **One configured-model selection chain:** a model id that a provider does not accept now gives the same clear error in every command (`codewhale model resolve`, the terminal UI, and the app-server) instead of being sent anyway by some of them, and configured default models resolve through one shared chain across every surface. (CW-8250)
- **Model limits, capabilities and prices follow the resolved route:** context windows, output limits, thinking support, request wire selection, Google thought-signature and reasoning controls, and turn prices now come from the same catalog entry the request uses, so they match the model actually sent. (CW-8251)
- **Model shorthands work the same everywhere:** short names that previously worked only in `/provider <name> <model>` or `codewhale model resolve` — such as `flash`, `pro`, `v4-flash` and `v4-pro` on DeepSeek-hosting routes, Anthropic `opus-5-5`, `sonnet-5-5` and `fable-5-1`, Google `gemini-3.7-flash` and `gemini-3.1-pro`, Mistral `codestral` and `mistral-code`, Sakana `fugu-ultra`, and Xiaomi MiMo `pro` and `text` — now resolve to the same model in `/model`, `/config model`, sub-agents, speech and vision tools, and the Runtime API. (CW-8252)
- **`/provider` custom slot & Unix `codew` hard link:** keep the blank `Custom` (OpenAI-compatible) slot in `/provider` `Configured` search and Details labeled `needs endpoint` instead of `legacy` or `not checked (unadmitted route)`, and install the Unix `codew` command alias as a hard link to `codewhale` in the release installers and `codewhale update` (falling back to copying if linking fails) with explicit sibling-group ownership in receipted `codewhale update` and `codewhale uninstall`. (CW-8034)
- **Dependencies:** Codewhale now uses clipboard-win 5.4.3 (with arboard 3.7.0) for the Windows clipboard, replacing 5.4.1, which its author withdrew from crates.io; updated the TLS, HTTP/2 and crypto libraries (rustls-webpki 0.103.17, rustls-pki-types 1.16.0, rustls-native-certs 0.8.5, rustls-platform-verifier 0.7.1, webpki-roots 1.0.12, h2 0.4.20, hyper 1.12.0, hyper-rustls 0.27.10, tokio-rustls 0.26.6, tokio 1.54.1, aws-lc-rs 1.19.0 with aws-lc-sys 0.47.0, and zeroize 1.9.1); and refreshed compatible transitive crates in `Cargo.lock` with a three-day publish-age cooldown while holding `rmcp` at 3.9.0 and keeping `keyring`, `rusqlite`, `jsonschema`, `lru`, `parking_lot`, and `schemars` (1.2.3 reorders generated schema properties) at their current lines. (CW-8205)
- **One reading of a model id:** the model picker, requests, pricing and the context window now read a model id the same way, from one set of per-provider naming rules, so a short name or alternate spelling no longer resolves to one model in the picker and a different model, or a 128K fallback window, in the request.
- **Runtime API CORS defaults:** the built-in CORS allow-list no longer includes `tauri://localhost`; the Codewhale desktop app does not use it. A UI that still runs from that origin can add it with `--cors-origin`, `CODEWHALE_CORS_ORIGINS` or `[runtime_api] cors_origins`.
- **Featured provider disclosure line:** `/provider` and the model picker now show the localized referral disclosure directly below the featured OrcaRouter row across widths (and hide the row when both cannot fit above the list), while keeping `zh-Hans` and mainland China sessions hidden. (CW-8149)
- **Permission dial receipts and Plan footer label:** every Shift+Tab step across the permission dial now writes one `Permissions changed to …` transcript receipt (including entering and leaving Plan), and switching to Plan announces `Permissions: Plan (read only)` instead of `Ask · Plan`. (CW-8150)
- **First-run setup:** installer downloads retry up to three times and remove partial files after a failed attempt. Folder trust uses 1 to trust, 2 to continue untrusted, and 3 or Esc to quit; letters do nothing. Provider pickers consistently say "needs key", and the unconfigured custom placeholder says "needs endpoint" while configured-route errors remain visible.
- **Usage-reporting collector:** accepts runtime schema 6 alongside existing versions and keeps schema 6 reports first-party only.
- **Source-build toolchain:** Rust 1.100.0 is pinned consistently across local source builds, CI, Docker, Dev Containers and CNB recipes. The minimum supported Rust version remains 1.89.
- **Terminal widgets:** narrow action hints wrap, scrollbars reach the final row, progress bars show fractional cells, focused tabs and panels are clearer, and the shared terminal kit supports measured ocean themes and reduced-motion-aware water drift.
- **Website Plugins page:** The website's Plugins page now describes what the released version does, and a labelled section says what 0.10.3 adds: one Plugins place, Standard and Creator mode, and the Permissions control.
- **Website terminal frames recorded with a real model:** the home page's session, model and receipt frames are now real captures of Codewhale 0.10.3 (development build) working with `gemini-4-hydrogen` through Google's API on a small `ls.py --json` task, replacing frames recorded against a scripted local model. The provider frame is now the model picker, the captions and frame descriptions in all 19 site languages name the real model, and the provenance file records how the frames were grabbed.
- **Website shows only real sessions:** the docs guide terminal tour and the README image now use the same real `gemini-4-hydrogen` session as the home page (with the guide noting it is an unreleased 0.10.3 development build), and the scripted demo captures are gone. On `/app`, `/plugins`, `/models` and the home page, the earlier `/app` captures (`conversation.webp`, `approval.webp`, `model-picker.webp`) are replaced by real screenshots of the desktop development build (real engine, `qwen3:4b` locally through Ollama) in light and dark, with the home page showing the approval card and `/plugins` cropped below the development build's auto-enable sentence. The home page has its multi-agent section back, Plugins and the desktop page are in the top navigation, and `/desktop` opens the desktop page.
- **Model thinking:** New installs show model thinking by default: it streams live in the transcript and collapses under a "Thought for …" header when the answer starts. Existing installs keep their saved setting; turn it on under Model reasoning in chat in /config.
- **Usage reporting:** Installers now run their closing diagnostic with usage reporting and update checks off and print how to turn usage reporting off. `codewhale doctor` now says a saved opt-out comes from the config file, not the environment, and help and English notices call the feature "usage reporting".
- **External agents over ACP:** Codewhale now drives external agents through the official Agent Client Protocol SDK. Request ids on the wire are strings, and an agent's error is treated as a sign-in problem only when it carries the protocol's auth-required code.
- **Website models and plugins:** /models leads with recently added models, three ways to connect (DeepSeek, first-party providers, any OpenAI-compatible endpoint) and a catalog grouped by maker; Ollama and OpenRouter are listed but no longer featured. /plugins leads with "Everything is a plugin" (credited to DeepSeek Harness) and shows MCP connectors from the connection catalog.
- **Gemini 4 output limit:** Gemini 4 Carbon and Gemini 4 Argon now allow 65,536 output tokens per reply, up from 32,768, matching Google's published limit.
- **Website brand and app pages:** the header, footer and favicon use the black-and-white Codewhale mark, keeping the colored whale for character moments. New /app and /docs/account pages say plainly that the desktop app is a development build, the browser app is not open yet, and how sign-in works where it exists. The terminal demo was recaptured from the 0.10.3 source.
- **Website measurement:** the first-party ingest now accepts a closed website funnel schema while preserving existing runtime and browser batches. Reader confirmations remain self-reports, new website data stays first-party, and no deployment or live conversion gain is established by the source change.
- **Installer PATH ending:** when `codewhale` is not on PATH, the installers' last lines are now the copy-paste `export PATH=...; hash -r` command and `codewhale --version`, and when it is on PATH the last line is `Next: codewhale --version`; the Computer Use notice moves above them and shows on macOS only. (CW-8030) The installers reach people through the website, so this is not deployed yet.
- The cost label shows an exact cost, an estimate or unknown.
- **Docs for agents match the release:** `/llms-full.txt` and `/docs-markdown/*` now serve the documents as they were at the published release tag, from a committed snapshot that is checked against the published release.
- **Extension host (experimental): trusted plugins ask for review once more.** With `extension_host` turned on, plugins you already trusted are shown for review again after this update, because the capability table they were reviewed against gained the `remote` service. No plugin can use that service yet: none is granted it.
- **Website text for agents:** llms.txt now gives agents the install steps for the released version, the current release and the state of each part of Codewhale, from the same content as the pages. `/docs-markdown/install.md` serves those install steps as a page, and the main-branch documents beside it now say which release they can run ahead of.
- **Website design:** codewhale.net now uses the desktop app's 5.3 light and dark colour roles and Geist / Geist Mono, replacing the warm-paper palette and Shannon Sans; the vendored design copy is synced to 5.3.0 and the whale-road ocean bands are unchanged.
- Extension host: the `sessions` and `systemPrompt` services now come from a reviewed DSH adapter instead of inline shims, and `sessions.flush` refuses an empty checkpoint ticket. Session reads and events and the `agent/pre-step` hook are still not available to plugins. (CW-7959)
- Extension host: DSH service adapters now have one ticketed `dsh/broker` request to the core, each ticket is bound to the plugin, the service and the session, and every service (workspace, llm, network, settings, catalog, terminal and remote) refuses with a typed `not_available` until its broker lands. Nothing new is offered to plugins yet. (CW-8012)
- Fleet member starts are now durable: replaying an operation key after a timeout or restart returns the original worker, and GET /v1/threads/{id}/members/operations/{key} reports the outcome. A member start now answers with `state` `accepted` (200) or `unknown` (202) instead of `started` or `queued`. Verified by local HTTP tests on Linux; a real Engine restart is simulated, not exercised. (CW-7964)
- Plugin activation now says when a requested service belongs to the Codewhale core and is not exposed to plugins yet. No plugin, provider or installed-app run exercised it; checked by the extension-host tests only.
- Codex App Server v2 contract record (paused, not part of 0.10.3): the selected Codex v2 contract is frozen as a generated manifest in the protocol crate, with typed Rust and TypeScript shapes checked against the pinned Codex schema. It changes no wire behavior and adds no dispatch, so nothing is reachable through it yet.
- **Website copy:** The site's headline is now "The model can be anyone's. The agent should be yours.", with its subhead, belief and labelled product map in every language.
- **Website routes:** Pages that repeated each other now redirect to the one page that does the job, the header and footer list only pages that exist under their current names, the sitemap drops redirected and catalogue pages, and machine-drafted translations say so.
- **Website privacy:** The website no longer counts anything when your browser sends Global Privacy Control or Do Not Track, and the privacy page says exactly what is counted and how it is keyed.
- **Whale forms replace the large activity words:** while the agent works, the pet's 980 dots now leave the whale and become the thing the work is, in motion: a wrench turning a bolt for running commands and tools, a pencil writing for edits, a book with a turning page for reading, a lens for searching, a bubbling flask for tests, a turning globe for browsing, a pointer clicking for computer use, settling layers for memory, a bulb for thinking, a typing speech bubble for replies, a pod of small whales for parallel agents, a ringing bell when it needs you, and a check mark when a turn is done; then they return to the whale. Both whale styles and the still pose use the forms, and the caption under the pet keeps the activity in your interface language. `/pet language` and the studio's large-text language control are removed; saved appearance files that still name a language keep loading. (CW-6453)
- **Model commands and routing:** `codewhale model list` now lists every custom endpoint you have configured, under its own name. `codewhale model resolve` no longer refuses a model on a custom endpoint, router or local server whose model list has not been fetched yet; once a list is fetched, a model missing from it is still refused. Automatic routing marks a context window as verified only when the route itself supplies it, and no longer reports a guessed output limit.
- **README and contributor credit:** the repository front page now opens the way the website does: the line "The model can be anyone's. The agent should be yours.", one sentence on what Codewhale is, the install command and one picture, with reference detail moved into the linked guides; the 18 translated READMEs follow the same structure and say they are machine-drafted. The contributor wall and the website now count the same 435 people (415 GitHub accounts and the commit authors whose email is not linked to an account), where the website had counted accounts only. `DEPENDENCY_SECURITY.md` moved into `docs/dependency-maintenance.md`, and `.github/SUPPORT.md` says where to ask for help.
- **Plugin docs and plugin-creator:** Docs now say everything you add is a plugin. The bundled plugin-creator skill no longer tells an agent never to trust or enable a plugin (in Full Access it may, for one it wrote and installed from its project), points code and screen plugins at cordis-plugin-development, and an untouched copy from 0.10.2 now upgrades. The Chinese extension and Runtime API docs now say editor ACP sessions get plugin tools and configured MCP servers.
- **ACP server on the official SDK:** The ACP server (`codewhale serve --acp`) now runs on the official Agent Client Protocol SDK. Its messages follow the official v1 types, and it no longer advertises the non-standard `modelSelection` capability or session `models` field. Session list entries carry `createdAt` and `messageCount` under `_meta.codewhale`, terminal sign-in methods are advertised only to clients that enabled terminal authentication, a notification is never answered, a permission request always carries text, and session list and configuration requests are served while a turn runs, response ids are echoed unchanged for every client (the Zed-only string rewrite is gone), and `initialize` without `protocolVersion` is refused with `-32602`.
- **ACP file tool calls name their file and show the edit:** in `codewhale serve --acp`, a read or edit tool call now carries its file as an absolute `locations` entry, so an editor can follow along, and a file write or edit starts with an ACP `diff` of the requested text. Shell output stays text; ACP editor terminals are not used ([#7280](https://github.com/codewhale-hq/Codewhale/issues/7280)).
- **Website home page, rebuilt around one first screen:** the headline stays "The model can be anyone's. The agent should be yours.", centred, with one plain sentence under it that says what Codewhale is (an open-source coding agent for your terminal, written in Rust, working with any model and able to split a task across several agents), the install command, and one wide picture of a real terminal session that runs off the bottom of the first screen. A row of facts under the picture takes its counts of provider routes and models from the published release, and the facts row lists many agents on one task only while the release has it. The route of where the product is going moves lower and smaller, and the home page names no other coding agents. The dated OrcaRouter offer strip, English only, with its referral disclosure, stays below the first screen until it ends; the models and contribute pages keep their own content. The new text in the 17 non-English languages is machine-drafted and is labelled as such in the footer; the Arabic page now reads the opening sentence right to left. Unused home copy was removed from all 18 site languages.
- **Responses dialect profiles:** Codex, DeepSeek and Concentrate Responses behavior now comes from one checked dialect table instead of per-provider code, a custom `wire = "responses"` provider can set `responses_profile = "standard"` (the default when omitted), and preview shows the profile each Responses request used. A Responses client whose route cannot be resolved now fails when it is created rather than at its first request ([#7261](https://github.com/codewhale-hq/Codewhale/pull/7261)). Thanks [@SamhandsomeLee](https://github.com/SamhandsomeLee).
- **Website facts:** the website now reads the installed version, asset list and repository numbers from the published release and a dated snapshot instead of the source tree, shows nothing rather than 0 when a live number cannot be read, stamps its facts revision and date together, no longer calls the desktop app native, says when the release was read, and drops the price from its structured data. This is a source change and is not deployed yet.
- **Website surface status:** the status of the terminal, browser, desktop, cloud and accounts surfaces now comes from typed states with copy in every locale, the desktop download appears only for a signed, notarized release with a checksum, the cloud-invitation and plan switches are committed values that default to off, the partner strip expires at render time, and repository numbers show when they were read. This is a source change and is not deployed yet.
- **Website capabilities:** the website now lists a capability as available only when the published release has it, labels features that exist only in source as not yet released, keeps held features (cloud computers beyond invite-only, other vendors' agents over ACP, and plans) hidden behind committed switches that default to off, and prints provider route, catalog model and tool counts as they are at the published release tag instead of on main. This is not deployed yet.
- **Installer uninstall lines:** the installers now print the uninstall command, the update-mode sentence and the shell-profile marker sentence only when the Codewhale they just installed reports an `uninstall` command, and older releases such as a pinned v0.10.2 get the manual removal steps instead of a command that would be sent to the model as a prompt. (CW-8029) The installers reach people through the website, so this is not deployed yet.
- ACP: editors can start, list, load, prompt and cancel Codewhale sessions and approve or reject tool permissions through the Runtime; prompts with image or audio blocks and relative session directories are now refused instead of ignored, and edit and read tools report the right kind. Sessions an editor drives now run the plugin tools (TypeScript and DSH, when the extension host is on) and the MCP servers configured in Codewhale; their calls show as ACP tool calls and ask through the session's permission setting, and `initialize` reports the state under `agentCapabilities._meta.codewhale`. MCP servers an editor passes in `mcpServers` and configured shell hooks still do not run in ACP sessions. A real-editor journey is not yet proved.
- **Plugin host services and who approved:** a plugin can now be granted a Codewhale host service, and only by a review that shows it. The review names each service and the plugins it is shared with, and every review records who approved it: you, the agent (in Full Access, in Auto-Review, or from a shell command carrying the agent's mark), or the command line with `--yes`; who turned the plugin on is recorded too. Reviewed plugins share one process while a plugin the agent approved runs in its own host process for that project, so a service works in a host process only while every plugin loaded in it holds the same grant. A plugin the agent approved is active only in its own project and its code never runs beside the plugins you reviewed until you review it. A plugin reviewed before this release holds no grant until it is reviewed again. Once a plugin has been reviewed or turned on in this release, Codewhale 0.10.2 and earlier cannot read the plugin state file and turn every plugin off when run on the same home folder. (CW-8012)
- Plugin UI: the Runtime API now serves reviewed DSH client closures on six seats (customize.plugins.detail, conversation.composer.dock, conversation.chat.node, workpane.panel, sidebar.section, command.row) with coded refusals, drops a plugin's UI grants the moment it is disabled, revoked or uninstalled, and adds a plugin route bridge that refuses until a plugin web server exists. No real DSH package has been served end to end yet, and a client that imports `@deepseek-ai/dsh-client-*` modules is still refused. (CW-7956)

- **Terminal Plugins screen:** The terminal's Extensions screen is now called Plugins; its tabs filter by kind (Installed, Skills, Connectors, Hooks, Marketplace, Command), and `/plugin` is listed with the main commands. `/skills`, `/mcp` and `/hooks` work as before.

- **`read` pages in lines only (breaking).** One `read` call returns at
  most 2,000 lines — the default and the maximum `limit` — inside a 50 KiB
  output cap, and a line longer than 2,000 chars comes back truncated with
  a marker instead of dead-ending the read. The model-facing `max_bytes`
  parameter is gone: continuation is always the next line offset, and
  footers say only that ("Showing lines 1-51 of 2000; output cap reached.
  Continue with offset=52."). The byte cap stays as an internal bound;
  operators can still widen it process-wide with
  `[workshop] read_result_max_bytes`.

- **A leaner first request.** The pinned system prompt sheds its duplicate
  guidance: the base layers shrink to about 4,300 characters, the skills index
  no longer rides in every prompt (`load_skill` searches and lists the
  catalogue on demand), and MCP Registry guidance moved into the
  `registry_sync` and `tool_search` descriptions, where it is read when the
  tool is used instead of on every turn. **This changes the session-pinned
  prompt, so each session re-pins its prompt cache once after upgrade.**
- **Workspace instructions arrive as a conversation message.** `AGENTS.md` and
  other standing instructions are delivered once as a user-role history
  message instead of being pinned inside the system prompt, capped at 64 KiB.
  The guidance is unchanged; editing the file now takes effect as a visible
  message rather than silently rewriting the pinned prefix.
- **`grep_files` is eager; `workflow` and the context archive load on demand.**
  The default first-turn tool set trades `workflow`, `context_archive_get`
  and `context_archive_search` (now one `tool_search` away, including after
  compaction) for `grep_files`, and tool descriptions are trimmed to the
  first-relevant detail without changing any schema.

- **Sub-agent shell runs no longer wait on a peer's write claim.** A child that
  holds a shared write claim can run `bash` while another child writes; the
  claim still coordinates bounded `File`/`Edit`/`Patch` targets, and the
  execution envelope, sandbox and approval posture govern executable work. A
  bounded write tool whose target overlaps a live peer still refuses. The old
  refusal told analysis agents to re-run with `read_only=true`, which cost
  steps without protecting a peer's files.
- **The footer cost chip shows confirmed dollars only.** A session with some unpriced turns shows exactly the confirmed amount, such as `$0.34`, instead of `subtotal 0.34 + unknown (request outcome unknown)`, and a session with nothing priced shows no cost at all instead of `cost: unknown (…)`. The accounting is unchanged: unpriced turns stay excluded rather than guessed, and `/cost` still lists each one with its reason, now in plain words ("the provider never confirmed the request finished", "this session predates cost tracking"). The price view says `unknown` for a session with no confirmed price.
- **The transcript shows the work, not the decoration.** The idle footer no longer carries a `Work bar` label (its key still opens the dock); fish, bubbles and the whale cameo swim only on the empty start screen and never behind transcript text; a streaming reasoning block is one `Thinking…` line instead of `Thinking…` above `reasoning...`, and the hidden-reasoning line and window title say thinking too; the tool-card hint reads `⌥V details` in dim text instead of `⌥V:details`.
- **Sub-agents and goals by default.** The constitution now tells the agent to start independent parts of a request as parallel sub-agents in one message, keep working while their results arrive on their own, and end the turn when only waiting remains; to give each child a complete prompt and its own files; to inspect a write-capable child's evidence, review the diff and run the checks itself; to have an independent reviewer try to refute a non-trivial change before calling it done; and to start a goal for any request, in any language, whose verifiable end state needs more than one turn. Sub-agents, workflows and goals within the current request are in scope; spending real money (purchases, paid providers, billing) still needs the user's express authorization. Cost alone is not a reason to stop; only limits the user or configuration sets apply. **This changes the session-pinned prompt and tool descriptions, so each session re-pins its prompt cache once after upgrade.**
- **Operate's contract is retired.** The Engine no longer appends the Operate contract to a session; its review, cost and evidence rules now live in the constitution for every session. Saved sessions that contain it still replay.
- **The Operate mode is gone; Work and Plan are the two modes.** The Shift+Tab permission dial reaches both, `/mode` and the config editor offer only those two, and a saved `default_mode = "operate"` loads as Work with a one-time notice that `/fleet` runs parallel agents. `operate`, `operation`, `ops` and `3` still parse, as Work, so an old setting or script never errors. Fan-out is unchanged — 64 live sub-agents per message, workflows at a 64 default with a 128 ceiling — while the Operate-only launch-concurrency floor and its top-level child auto-accept posture are gone; a child's edits follow the permission posture like every other action. "Plan stays Read Only; this applies in Work" now says exactly that.
- **Clearer tool text.** The `agent` description leads with when to delegate, gives one trigger per role and an example child brief, and drops Operate and legacy wording; the start receipt says results arrive automatically. `create_goal` and `update_goal` say when to start a goal and what complete, blocked and yield mean (blocked means the same obstacle persists; difficulty is not blocked). `tool_search` lists the deferred tool groups. The eager tool schemas shrink by 681 bytes.
- **Workflow fan-out default 16 → 64.** `[workflow] max_concurrent` now defaults to 64 live agents per run, matching sub-agents; the per-run ceiling rises from 16 to 128. No spend caps were added.
- **Bundled skill `goals` is now `personal-goals`.** It tracks personal resolutions in `goals.md` and no longer collides with goal mode; `goals` still resolves to it. An untouched installed `goals` copy becomes `personal-goals` on upgrade; an edited one stays as `goals`.
- **Each sub-agent is told its name, its scope and that its final answer is delivered to the parent automatically.**
- **Thread-owned terminals (Runtime API, breaking):** Engine terminal shells now belong to the conversation that started them, so two conversations using `term-1` in one folder get separate shells instead of sharing cwd, running command and output. Clients list a thread's shells at `GET /v1/threads/{id}/terminals` and drive one at `/v1/threads/{id}/terminals/{terminal_id}/output|input|resize|kill`; a reset shell, another thread's or workspace's shell, or one from before an Engine restart answers 404 instead of attaching to a same-named shell. The name-addressed `/v1/terminal/{name}/*` routes now answer 410, and `/v1/runtime/info` advertises `thread_scoped_terminals` in place of the four `terminal_*` flags. Client input meets the thread's shell consent and sandbox-reuse guard, and a lone Ctrl-C uses the dock's confirmed interrupt. In the TUI, a new conversation starts its own `term-1` rather than reusing the previous conversation's shell, which the dock still lists.
- **Ask asks before every edit; new Accept Edits posture (#5185, #5186):** Ask now opens a
  card for file edits inside the workspace too, as its name and the Plan
  handoff ("Edits and commands ask you first") promise. The in-repository edit
  rule moved to a new posture, **Accept Edits** (Claude Code's `acceptEdits`):
  an edit whose every target stays inside the workspace git work tree runs
  without a card, while `.git`, `.codewhale`, `.env*`, credential and key
  files, folders without git, commands, network and connected apps still ask.
  Accept Edits is the default (see the permission dial entry below).
  `/permissions`, `/status`,
  `/config` and the Plan handoff offer it; the Runtime wire spells it
  `permission_posture: "accept_edits"`, settings and `config.toml`
  `accept-edits`. Project config may tighten Accept Edits to Ask but never
  loosen Ask to it. ACP sessions run it as Ask.
- **One permission dial; Tab no longer changes the mode:** Shift+Tab
  steps Ask → Accept Edits → Plan → Auto-Review → Full Access → Ask. Plan is the
  Plan mode; every other stop is Work with that posture. Tab only completes
  commands, file mentions and suggestions. The footer shows one chip for the
  current stop with `Shift+Tab to change`; the separate mode chip and its Tab
  hint are gone. The dial moves mid-turn too, into or out of Plan, and applies
  at the agent's next step without restarting a response or changing the pinned
  prompt. When config or managed policy owns the posture, the dial still
  alternates between that posture and Plan.
- **Accept Edits is the default posture:** new installs, unset settings and new
  Runtime threads that send no `permission_posture` start on Accept Edits. A
  saved permission posture, including `ask` from an earlier build, is preserved.
  The "Normal agent" setup preset now writes Accept Edits and Settings shows it
  as the unconfigured default. Saved choices, including Ask on existing and new
  installs, survive upgrades and restarts, and managed approval policies keep
  their stricter startup posture when the dial is used.
  ACP still runs Accept Edits as Ask.
- **Full Access copy says what it does:** its settings description now reads
  "Tools run without asking first, and commands can reach anything on this
  computer." in every language, instead of implying a folder fence.
- **Operate compatibility:** `/mode operate` selects Work and says
  Operate was retired; a Runtime API request with `mode: "operate"` runs as
  `agent` with the default posture and logs one notice per process, never an
  error. Agents forked from a conversation saved by an earlier Operate build no
  longer inherit its contract message.
- **Brighter terminal working states:** the Ocean palette has stronger accents,
  and active work uses a restrained left-to-right text sweep. Quiet and
  reduced-motion settings keep stable working indicators. The shared
  `codewhale-ratatui` kit carries the same palette and motion updates.
- **Managed ACP requirements outrank Full Access:** when organization
  requirements manage approval policy, ACP no longer lets `--full-access`
  override them. The TUI already locked YOLO this way; ACP now matches.
- **Cleaner, safer Markdown export:** headings no longer carry `Content N:` numbering, a text block that opens a message is bare, tool results show their tool name and appear under a `tool` role instead of `user`, and `Error:` appears only on an error. Tool output is now fenced, so a tool result can no longer forge a heading or a message in the transcript. A trailing `--force` is a flag rather than part of the path. `/share` now publishes the same HTML page as `/export file x.html`, still as a redacted secret gist after confirmation.
- Internal coarse split: Runtime owns bounded owner work, Paths owns the protected socket layout, and Protocol owns shared avatar data. App Server now owns the Runtime host and control transports previously embedded in the TUI. Engine and Sandbox do not depend on App Server; the remaining Stage B boundaries stay open (#5586).
- **Newer DeepSeek Harness plugin compatibility:** the Native host targets
  DSH 0.2.2-rc.1 with Cordis 4.1.0 and refreshed reviewed composition
  packages (loader, include and group 1.1.0). Reviewed compositions are still
  never rewritten, and plugin module loading still goes only through the
  reviewed closure. Boolean `deferLoading` hints are accepted while the Engine
  keeps tool-loading policy; `when` remains refused. Plugins receive host services only through explicit reviewed grants; `dsh.client` UI rendering remains gated until client bootstrap support lands. The changed compatibility
  digest requires fresh plugin review and trust. The legacy preset adapter keeps
  its recorded source pin; this is local compatibility evidence, not release
  qualification.
- **Goal tool guidance while awaiting an answer (#7177):** the tool schema now
  tells the model to yield when it needs the user’s answer and reserves blocked
  for stalled progress. Existing runtime semantics are unchanged; no live-model
  qualification is claimed. Thanks [@SparkofSpike](https://github.com/SparkofSpike).
- **A goal pauses to ask instead of inventing the answer (#7175):** the goal
  continuation prompts now tell the model to call `update_goal` with
  `status: "yield"` when the next pass needs an answer only the user can give,
  and that asking in prose does not pause the goal. This is prompt steering, not
  enforcement: a model that ignores it still keeps the goal active. Thanks
  [@SparkofSpike](https://github.com/SparkofSpike).
- **Newer model rows in the offline catalog:** the bundled seed now carries `kimi-k3.1-pro` and `kimi-k3.1-pro-highspeed` (Moonshot), `MiniMax-M3.1-Flash` (MiniMax and its Anthropic-compatible endpoint) and `gpt-6.1-terra` (OpenAI), which Models.dev already listed and Codewhale did not pin. Live refreshes from Models.dev were already showing these online; the seed is what a first run, an offline start and a deep-offline install read, so it is now re-locked at 2026-10-30 and rendered. `seed render --check` matches and `defaults audit` reports no stale default.
- **Skills ownership (internal):** skill discovery, provenance, mutation and bundled skill content move into `codewhale-skills`. Native roots still use the existing host manager's selection and lifetime checks. (S20, #5316)

- **Model pricing ownership (internal):** hand-sourced price metadata and recorded-time rules move into `codewhale-models`; cost auditing and live catalog callers use the same owner. (S24p1, #5316)

- **`codewhale-error-taxonomy` crate (internal):** `error_taxonomy` moves out of `codewhale-tui` into a new crate; the `LlmError` envelope conversion stays in the TUI crate until the model-wire split. No behavior change. (N13, #5316)

- **`codewhale-tui-kit` crate (internal):** terminal rendering helpers (markdown, diff, text width, paste burst, OSC-8, streaming) move out of `codewhale-tui` into a new crate, and `syntect` is no longer a direct `codewhale-tui` dependency. No behavior change. (S52, #5316)

- **Terminal kit on design tokens 5.0.0:** the vendored `codewhale-ratatui` reuses the current shared blue, Ocean grounds and contrast-checked state colors (upstream codewhale-hq/codewhale-ratatui 8311b65). Primary actions use blue fill with white text; raised panels keep a visible edge where 256-color backgrounds collapse. Built-in TUI palettes retain their own overrides, and existing working-motion and reduced-motion guards remain in place.
- **Fleet workers run the same Codewhale:** `codewhale fleet run` and Runtime API Fleet runs (`POST /v1/fleet/runs`) now start workers from the running `codewhale` binary instead of whichever `codewhale` is first on `PATH`, so they work with a minimal `PATH` and never pick up a stale copy. `CODEWHALE_FLEET_CODEWHALE_BINARY` still overrides it. (#7119)
- **Switching provider lands on its current model:** `/provider stepfun` now selects Step 5 Preview instead of the older Step 3.7 Flash; a model you saved for a provider is still kept. `/model` now lists the current provider's own models (bundled and live, newest first, up to 20) instead of only the selected one. Search also matches ids typed without separators (`step5`). While you search, Shift+P and Shift+F type their letters rather than pinning or adding to Fleet, so `Step-5-Preview` can be typed in full; Ctrl+P and Ctrl+F pin or add the highlighted row at any time.
- **First run without a key:** `/provider` now opens on the full provider list (DeepSeek and the other cloud providers) when only a keyless local runtime is set up, no longer shows a disabled Antigravity row that was never configured, and Shift+A toggles the view like `a`. A local Ollama model that is not loaded yet is loaded before the first turn, so the route uses its real context window (for example 32K for `qwen3:4b`) instead of an 8K fallback that refused the second message with "~5120 tokens usable"; the footer's context reading follows the same window. The TUI resolves an unknown Ollama default to an installed chat model on startup. If the daemon or chat model appears later, selecting `/provider ollama` retries discovery. Embedding-only tags keep the model unresolved. An installed Ollama model is listed in `/model` and `GET /v1/providers/ollama/models` once its own catalog has answered, even when another provider is active. (#7113, #7114, #7116)
- **Computer Use delivery:** the standalone Engine uses the separately released Computer Use plugin; desktop packaging owns its embedded background helper. The marketplace pins plugin 0.16.3 and its archive checksum. Consent tools load on first use, and decisions still require a human approval card.
- **Upgrading over older installs:** `codewhale update` writes an install receipt for a copy installed before receipts, and moves a mismatched `codew` to the recovery folder and replaces it instead of refusing the update. The `curl | sh` and archive installers upgrade an earlier Codewhale in the install directory instead of refusing, keep the old files in the recovery folder rather than as `.bak` files beside the commands, and finish with `codewhale doctor --installs --brief`; a symlink or a non-Codewhale file at the destination is still refused. The Windows archive installer keeps the replaced files in the recovery folder too.
- **The desktop app's Engine is never self-updated:** `codewhale update` refuses to write inside `*.app/Contents/MacOS/` or the app's pinned Engine store, and the update notice for that copy says to use Codewhale > Check for Updates.
- **GitHub Action needs an explicit provider:** the Action's `provider` input no longer defaults to the `codewhale` account relay. Name your BYOK provider (or `codewhale` for a separately verified account machine key); a missing provider stops with `configuration_missing` before any download or model call. The repository's own (disabled) review workflow now pins CLI `v0.10.2` by default instead of `v0.10.0`.
- Local Ollama defaults now come from chat-capable tags, and `/provider ollama`
  refreshes the live catalog before switching. Exec and Runtime API defaults use
  the same discovery path. Fresh context observations come from loaded models'
  served windows; unloaded models retain an explicitly unverified fallback (#5848).
- The Runtime API's `turn.usage` receipts now carry each model call's priced
  cost on the route that served it and the prompt size the provider billed, so
  a client can follow a long turn while it runs. The mobile control page shows
  live token usage and a partial cost estimate in its header, keeps the
  estimate after the turn settles, starts fresh for the next turn, and counts a
  replayed receipt once (#7074). Thanks @gaord.
- `--full-access` is now the documented flag for Full Access (`--yolo` stays an
  alias), and `serve` accepts it after the subcommand: `codewhale serve --acp
  --yolo` used to fail with "unexpected argument". `serve --acp` also writes one
  stderr line naming the permission and sandbox it runs with, and the ACP
  permission option's Full Access hint names the working command. A configured
  `sandbox_mode = "danger-full-access"` still never widens Ask or Auto-Review
  (#6992, #4955). Thanks @eugenicum for the request.
- Ctrl+C on an idle composer that holds a draft now clears the draft instead
  of arming exit, and Ctrl+Z restores it. The "press Ctrl+C again" exit prompt
  arms only once the composer is empty, and Ctrl+C during a running turn still
  cancels the turn first. Clearing a draft with Ctrl+C or Esc also resets a
  pending exit prompt (#6237, #7084).
- While a background job runs, the git status probe now backs off after 30
  seconds without input or engine events, as it already did in an idle
  session, instead of starting about a dozen git processes every 2 seconds for
  as long as the job lives (#6728).
- An idle session wakes less often. While an approval, elevation or question
  prompt waits on you, while a background job runs, or while only a
  once-a-second label ticks, the event loop now relaxes to its 250 ms quiet
  poll instead of polling every 24 to 48 ms; animations and the prompt's
  timeout still wake it on their own deadlines. The terminal input thread
  polls every 200 ms instead of 50 ms after 5 seconds without input. Measured
  on macOS with release builds: an approval wait went from 29 to 12 timer
  wakeups per second, a background job from 32 to 16 and an idle composer
  from 25 to 11 (#6728).
- Saving a session no longer copies every message body: journal entries
  share their content, so the snapshot taken on each update copies ids and
  pointers. Resuming a session compares a leftover crash checkpoint against
  the saved document's metadata instead of parsing the whole document first,
  so `--resume` and attach read the document once (#6842).
- Multiline mode now has a send key on every terminal: with
  `composer_multiline_mode = true`, `Enter` inserts a newline and `Alt-Enter`
  sends. `Shift-Enter` also sends where the terminal reports it distinctly; on
  Linux terminals that report it as plain `Enter`, multiline mode previously
  had no way to send. `Ctrl-J` always inserts a newline. Thanks
  [@luestr](https://github.com/luestr) for the report. (#7093)
- **Faster repository checks:** the Engine reads a repository's HEAD in-process
  instead of starting `git`, without running the repository's filters or
  fsmonitor.

### Removed

- **Standalone pet apps removed:** the standalone macOS, iOS and Android pet apps, the standalone browser demo, `/pet window` and `F9` are removed. The pet is shown by the terminal (`/pet`), its browser view (`F8` or `/pet appearance`) and the Codewhale apps; the shared pet owner and its recorder are unchanged.
- **Removed (crate API):** the unwired `codewhale-hooks` dispatcher and its stdout, JSONL and Unix-socket sinks; `codewhale-core`'s `session`, `journal` and `ids` modules and the `hooks` argument of `Runtime::new`; `codewhale-runtime::resource_telemetry`; ten unreferenced public functions; and the duplicate `codewhale-agent` crate. `hook_sinks.unix_socket_path` still parses and is ignored. CLI, TUI and app-server behavior is unchanged.

- **Claude subscription sign-in (breaking):** Claude subscription sign-in is
  removed: it used Claude Code's sign-in, which Anthropic doesn't allow other
  apps to use. Use an Anthropic API key instead, through
  `codewhale auth set --provider anthropic`, `/provider setup anthropic` or
  `ANTHROPIC_API_KEY`. `codewhale auth claude` and `/auth claude` now explain
  the removal, and `/provider setup anthropic` goes straight to API-key entry.
  A config that still selects `auth_mode = "oauth"` for Anthropic fails with
  the same guidance instead of switching billing to an API key. Saved Claude
  sign-in files are not deleted; `codewhale logout` removes them with your
  other saved credentials (Refs #6932).

### Fixed

- Stopping an external agent while it waits for approval now records the turn as interrupted even when the agent replies that it finished. (CW-7965)
- Provider errors in the terminal history now show whether a request was never sent, was rejected, or ended with an unknown outcome. The same detail is available after reopening the session.

- Large session usage ledgers keep settled and unresolved usage and discard only the oldest routing diagnostics needed to stay within the storage limit. Thanks [@donglovejava](https://github.com/donglovejava) ([#7449](https://github.com/codewhale-hq/CodeWhale/pull/7449)).

- **Shell policy:** statically available AWK and sed programs are scanned for shell commands. AWK analysis that exceeds its scan budget is treated as unresolved. (CW-8300)
- **Bounded terminal-multiplexer policy parsing:** tmux arguments and prompt templates are checked within a finite allowance. Expansion that runs out of allowance is reported as unresolved. (CW-8302)
- **Shell groups preserve command-owned input:** policy evaluation keeps each command's explicit stdin source when a redirection supplies default input to its enclosing group. (CW-8303)
- **Sub-agent budget-stop receipts show clipped output:** the receipt gives the character count and points to the retained child transcript. It also keeps the workspace preservation receipt visible when the partial output is long. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) for [issue 7434](https://github.com/codewhale-hq/Codewhale/issues/7434). (CW-8317)
- **TUI command input:** while the terminal’s raw-paste fallback detects a possible paste, Enter inserts a newline before slash completion can change the draft. This also applies to fast typing that matches the paste cadence. After the brief paste window passes, Enter can submit the command. (CW-8301)
- **Permission controls during an approval:** Shift+Tab and Full Access in the approval’s additional choices open permission settings while leaving the current approval pending. (CW-8320)
- **Tool-call identity:** generated IDs stay distinct from literal provider IDs, including when a provider sends the ID late in a stream. Thanks [@donglovejava](https://github.com/donglovejava) ([PR 7423](https://github.com/codewhale-hq/CodeWhale/pull/7423)).
- **PR review:** pass prompts direct the reviewer to inspect relevant callers with available read-only tools. Findings stay anchored to the commentable diff, and coverage follows the pass manifest. Thanks [@swf1996120](https://github.com/swf1996120) for the report ([issue 7435](https://github.com/codewhale-hq/Codewhale/issues/7435)).
- **Headless resume:** `exec --resume` asks for explicit provider or model reselection when the saved endpoint or account binding changes. (CW-8311)
- **Terminal translations:** Auto-Review fallback, provider badges, theme previews, and automation schedules use the selected language.
- **AICraft setup:** the bundled descriptor lists the mainland and international API endpoints. Thanks [@BX166](https://github.com/BX166) ([PR 7421](https://github.com/codewhale-hq/CodeWhale/pull/7421)).
- **Background shell output:** explicit background `bash` jobs retain the complete piped output and return its artifact from `task_shell_wait`.
- **Session recall:** session summaries omit internal tool-history repair receipts while preserving the surrounding conversation and tool summaries.
- **Workflow gates block roles written with older names:** a gate whose `role` or `blocks_role` uses an alias such as `implementer`, `verify` or `verifier` now matches the canonical role a task is dispatched under, so the blocked role waits for the gate and receives its handoffs instead of running early.
- Workflow gates apply to implicit roles. A blocked planner cannot start a reducer or receive its inputs until the gate passes.

- **Tool surface fixes:** a ```` ```repl ```` block in an ordinary assistant reply is now shown as text and never executed (only a recursive `rlm` turn runs its fenced Python); the `lsp` tool accepts `include_warnings` for `diagnostics`/`read_lints`, lets `symbols` with a `query` omit `path` to search session language servers in a stable order with shared result bounds, and can run in parallel with other reads; `remember` reports why a proposal was rejected or could not be stored and adds `action: "list"` to look up current notes for a correction, without initializing an absent store, checking workspace freshness and applying the limit only to eligible notes; the `diagnostics` tool runs its git/toolchain probes off the async runtime; and resuming a crashed session preserves signed thinking and interrupted turn boundaries during tool-history repair.
- Shell artifact writes stream large output. Background output remains available for another collection attempt if the artifact write fails.
- Automation confirmation controls stay visible and usable in short terminal windows.

- **Stop terminal scroll-away redraw flicker ("scrolling demon"):** scrolling up into transcript history now holds status animation ticks, the working clock glow, and Underwater ocean/completion animation still until you return to the live tail, preventing Terminal.app and other terminals without synchronized output from repainting at 8–12 fps while reading history during active multi-agent turns.
- **Long shell output no longer turns into a tool error when a background process keeps the pipe open:** a `bash` or `run_tests` command that printed more than the in-memory limit while a detached child (for example `ssh -fN`) still held stdout, or a Windows cancel, now returns the retained tail with a "Full output was not persisted" notice instead of failing the call and retrying its completion every turn.
- The offline model catalog uses the updated Models.dev prices for OpenRouter’s GLM 5.2 and DeepSeek V4 Pro routes.

- Verbose Cargo tests keep recoverable shell output and flag omitted bytes. When capture is incomplete, the test result omits aggregate counts. Completed shell output remains retrievable after a provisional preview.
- Delegated test runs stay in the foreground when the child cannot collect a background job. Managed Cargo test runs preserve argument boundaries on Windows, including spaces and ampersands in workspace paths.

- After a connector session expires, Codewhale checks the replacement operation before retrying. Calls carrying an explicit consent attestation require a new request. (CW-8312)
- Terminal output preserves Unicode alongside shell formatting. Test jobs retain their child owner, and a child without permission to wait for a detached job runs tests in the foreground. ACP approvals show the requested path and operation when a verified file diff is unavailable.

- **Auto-Review review failures ask you instead of blocking:** when the Auto-Review reviewer times out, cannot be reached, answers incompletely or unparseably, or the review context is over budget, it now retries once after a timeout or transport failure within the same 90-second budget, then opens the normal approval card for that call on an interactive turn you are attending instead of blocking it. Child workers and unattended or headless runs still deny fail closed, now with a message that says the review failed rather than that the action is unsafe. (CW-6881)
- **TUI recovers terminal modes after a caught panic:** when a caught panic runs the process panic hook and restores the terminal, the event loop now re-enters raw mode, the alternate screen, and keyboard/mouse/paste modes on its next foreground iteration instead of leaving input degraded until restart.
- **TUI keeps per-workspace plugin commands and requires saved rules for always-allowed receipts:** listing another workspace's plugin commands no longer evicts the first workspace's cached plugin command sources on subsequent reads, and the `Always allowed in this repo` approval receipt is now emitted only when persisting the permission rule to disk succeeds.
- **Cached toolbox tools obey the schema budget and `execute_tools` bounds escaped string returns:** `tool_search` now runs already-cached tools through the same protected-set budget check as newly admitted ones (without double-counting pinned tools or reporting retained tools as held), and `execute_tools` string truncation now measures JSON-encoded byte length so escape-heavy strings cannot exceed the 16 KiB return cap.
- **Gemini OpenAI-compatibility parallel tool calls, `gemini-4-hydrogen` `xhigh` effort, and error envelopes:** Google `/v1beta/openai` sessions no longer fail permanently after parallel tool calls because only the first `tool_calls` entry in an assistant message carries `extra_content.google.thought_signature`, streaming `delta.tool_calls` chunks that omit `index` no longer collide onto slot `0` or drop continuation `thought_signature` fields, `gemini-4-hydrogen` preserves `reasoning_effort = "xhigh"` while Gemini 4 and 3.1/3.8 models without `"minimal"` map `off`/`minimal` to `"low"` so outbound catalog checks succeed, and single-element JSON array HTTP error responses (`[{"error": …}]`) surface their provider message, quota code, and `retryDelay`.
- **Scrolling up into history no longer flickers ("scrolling demon"):** while the transcript is scrolled away from the live tail, status animation ticks, the working clock glow and the Underwater ocean and completion animation hold still until you return to the tail, so terminals without synchronized output such as Terminal.app stop repainting at 8-12 fps while you read history during an active turn.
- **DSH package import can no longer copy files from outside the package through a linked skill folder:** a local DSH bundle whose `customSkillDirs` directory holds a symlinked skill directory or Markdown file is now refused with the existing "Source paths must not contain links or reparse points." message instead of reading through the link and copying outside files into the installed plugin's skills. Enumerated skill sources and every copied directory root are now checked with `symlink_metadata`, matching the containment rule the rest of the import already applies.
- **DSH plugin clients at the package root can use relative requires:** a `client.js` entry at the package root could not `require("./helper")` — the served module loader resolved it against a bogus directory and threw "the plugin client requires a file outside its reviewed closure". Root-level entries now resolve `./x` against the package root. (CW-8288)
- **Slow-injected pastes keep their line breaks on Windows Terminal:** pasting a multi-line draft on Windows Terminal (which delivers console input records at its own pace) could drop newlines and concatenate the paste into one line — or worse, submit the half-written draft mid-paste when input processing lagged behind the key queue. The composer Enter gate and the paste-burst tick now judge the paste stream on each key event's own arrival timestamp instead of a fresh `Instant::now()`, so a stream delayed in the queue is never read as stale, and on Windows the detector also treats ≥3 plain characters arriving within a 60 ms stream window as a live paste — a deliberate Enter inside a fast typing burst there can still be absorbed as a newline (press Enter again to send); elsewhere the bound stays at the 8 ms burst interval, so a deliberate Enter after typing or an IME sequence still submits normally.
- Sub-agents can use the MCP tools their parent session has connected. A sub-agent started while the parent or a sibling was mid-way through an MCP call used to get none of them; a call to an MCP tool a sub-agent cannot reach now names the server and why.
- **Shell policy:** option and subcommand names that depend on shell expansion are treated as unresolved. A known option with a directly double-quoted scalar variable as its value remains supported. (CW-8297)
- **Command policy no longer stalls on repeated `--`:** each `--` made the deny check re-expand every later suffix again, so `npm` followed by 24 `--` took about 14 seconds and 50 never finished. A suffix already checked at the same or a shallower depth is now skipped; a suffix list that grows past the deny cap is reported as unresolved so the command falls back to the reviewer instead of passing silently.
- **`grep_files` stays compact on huge single-line files:** a match inside a very long line (JSONL fixtures, minified JavaScript, lockfiles) now returns an 800-byte window around the match, and context lines their first 800 bytes, each marked with how many bytes were left out, instead of the whole line; results stay valid JSON well under the spillover threshold. When a large tool result is one or a few long lines, its recovery footer now suggests `retrieve_tool_result` `mode="summary"`, `mode="json"` with a `jsonpath`, or `mode="query"` instead of a `lines="120-160"` range that does not exist.
- **`read` on a directory says so:** reading a directory now fails with "path is a directory; use file_search or list_dir to see its files" instead of "must be one regular, non-hard-linked file".
- **`file_search` skips hidden directories and keeps its default exclusions:** hidden dot-directories (`.operator`, `.scratch-*`, `.github`, …) are no longer walked unless `path` points into one or the query names one (for example `.github/workflows`), and caller `exclude` globs now add to the default build/dependency exclusions instead of replacing them; set `replace_default_excludes=true` for the old replace behaviour, matching `grep_files`.
- **`edit`/`write` diff visibility, per-edit fuzzy fallback, and `Git` diff/validation fixes:** `edit` and existing-file `write` tool responses now include a bounded unified diff directly in tool output (truncating large diffs and large brand-new file previews while keeping full diffs in structured mutation metadata), and `edit` match failures include the closest numbered region and first differing line from the file. Batch `edit` calls now accept unique exact matches without tripping on fuzzy-normalized duplicates elsewhere in the file and apply fuzzy fallback per edit rather than batch-wide, leaving exact items' untouched whitespace and punctuation intact; legacy `edit_file` recovery messages now point to `read` instead of retired `File action="read"`. `Git` aligns its static capabilities with `fetch` while keeping inspection actions read-only per `is_read_only_for`, validates allowed parameter keys per `action`, and adds validated `rev`, `base`, and `target` revision-diff parameters to `Git(action="diff")`.
- **Clean PTY terminal output, non-blocking `Run` tests with empty-filter detection and per-action key validation, and smart JSON summary in `retrieve_tool_result`:** persistent PTY commands (`terminal/run`, `terminal/send`, `terminal/wait`, `terminal/cancel`) now strip internal heredoc wrapper setup, `heredoc>` prompts, ANSI/OSC escapes, zsh `%` prompt marks, and internal sentinel lines, returning structured JSON (`stdout`, `exit_code`, `cwd`, `status`, `session`, `session_id`); `Run` now validates allowed parameter keys per `action` (failing with an explicit `invalid_input` error instead of silently ignoring cross-action keys), `Run(action="tests")` now supports `background` and `timeout_ms` with a 30-second default auto-background fallback matching `bash`, and both `Run(action="tests")` and `Run(action="verifiers")` flag zero-test empty filters (`0 passed; 0 failed; N filtered out`, `0 tests run`, `No tests found`, `collected 0 items`, `testing: warning: no tests to run`) with `zero_tests_matched: true` instead of reporting silent success; `retrieve_tool_result(mode="summary")` now returns a compact structural JSON summary (root type, byte size, bounded top-level keys/types/lengths/previews with base64 blobs omitted, and concrete `mode="json"` `jsonpath` hints) for JSON artifacts and shows the true end of non-JSON artifacts in `tail` without duplicating `head`.
- Compact agent start receipts omit the transcript preview and retain the routing details and transcript handle.
- Detailed status pages resume at the first undisplayed child event when a long page needs to shrink.

- **Compact sub-agent lifecycle responses and bounded `explore` children:** `agent` `start`, `peek`, `status` (`detail=true`), and `cancel` now pass through context compaction as compact structured JSON carrying the actual `role`, `usage`, `activity`, bounded recent events, and `transcript_handle` without self-report wrapping, raw `checkpoint.messages`, base64 thought signatures, or 500 KB event dumps, while post-completion snapshots preserve `transcript_handle`, worktree `workspace`, and `git_branch`; explicit parent `agent(action="cancel")` suppresses duplicate `<codewhale:runtime_event kind="subagent_completion">` user turns while asynchronous finishes and failures still deliver; `explore` children default to a 24-step ceiling (overridable when configured) and cap inherited reasoning effort at `medium` (preserving explicit `thinking` overrides and lower parent tiers); and child prompts strip `<mcp_server_instructions>` for any MCP server excluded from the child's admitted tool set.
- **Read-only tools run in one parallel wave:** `read`, `read_media`, `Git` status/diff/log, read-only `bash`, `load_skill`, `retrieve_tool_result`, session/memory/archive lookups, `Web` search and fetch, read-only MCP tools and `tool_search` no longer fall back to a global exclusive lock, so a batch of reads runs together while writes, mutating shell, background starts and a second `tool_search` keep their barriers. `task_shell_wait` with `task_ids` claims only the listed tasks. `[tools] max_parallel_shell_exec` (default 4, maximum 32) bounds concurrent shell commands in one wave.
- **Sub-agents no longer carry the whole skill index:** child system prompts stop embedding every installed skill name, description and shadow warning (often 10–15K tokens per spawn); a child finds skills through `load_skill` with a query, the same way the parent does.
- **Skill context accounting:** `/context` and `doctor --context-json` report the available-skill catalog as a preview and exclude it from prompt token totals. Parent and child sessions discover skills on demand through `load_skill`. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) for [issue 7432](https://github.com/codewhale-hq/Codewhale/issues/7432). (CW-8315)
- **Smaller `agent(action="roster")`:** the cost-basis caveat is stated once at the top level instead of on every member and profile row, and with no Fleet selected the empty `models` list now says that any routable model is accepted for unpinned roles.
- **One sub-agent name across `wait` and completion notices:** `agent(action="wait")` and the sub-agent done and failed notices now report the same display name the TUI shows, instead of the raw `agent_<id>` in one place and a generated whale name in the other.
- **Auto-Review approval prompt:** when the reviewer times out or fails, the terminal names the failure beside the proposed action and explains it in the approval details.

- **The workbar's Fleet tab tells the truth about sub-agents:** after a turn delegates work, the Fleet tab lists every sub-agent that ran this session, with its count on the tab, its input and output token totals and a failure colour when it failed, instead of saying "No agents have run this session" while the parent turn is still running or after a finished agent's live card has expired. Switching sessions or running `/clear` resets the Fleet and workbar lists, a resumed session shows the agents it already ran, and files a sub-agent wrote appear in the Files tab.
- **Leaner, more truthful model context:** the Repo Working Set no longer lists paths the session may not read or paths named only in an instruction not to touch them (`never read …`, `do not touch …`, `off-limits`), and its top-level directory list is sorted with a `(+N more)` count instead of an arbitrary eight; `execute_tools` no longer carries a deferred MCP server's full batch schema on every request; `tool_search` returns four results by default, ranks first-party and name matches above MCP description matches and drops weak matches, so a search no longer evicts tools you were using; the trimmed-instructions notice arrives without a second Repo Working Set and without a `/context report` instruction the model cannot run; the Previous Session Relay has its own `session_relay` context fragment, is cut at a line boundary within that fragment's cap, and says to read `.codewhale/handoff.md` for the rest; `bash` keeps the last 400 lines or 16 KB inline and leaves the rest in its output artifact; and the interrupted-session hint names `session_get` with the full session id and how to load it.
- **Tool contracts say what they enforce:** a truncated or incomplete model response is no longer mistaken for a context-length overflow and retried with compacted history; `request_user_input` explains a too-short or too-long option list with a step the model can take and no longer advertises an `allow_free_text` flag the dialog ignores (the user can always type an answer); `todo_write` rejects more than one `in_progress` item instead of silently demoting all but the last, and no longer declares that it writes files; `apply_patch` drops the top-level `oneOf` and the deprecated `changes` field from its schema (still accepted) and its stale-hash recovery names `read`; `Web(action="fetch")` runs in parallel with other read-only calls while keeping its approval; and read-only `task_shell_wait` polls run in parallel.
- **Cost reporting for Google Gemini 4 and major providers:** turns on Google (`gemini-4-carbon`, `gemini-4-hydrogen`, `gemini-4-argon`, both bare and `models/`-prefixed), OpenAI, Anthropic, OpenRouter offline, Z.ai PAYG, and StepFun PAYG now freeze catalog dispatch quotes and report real USD spend instead of falling to `$0.00` (`unverified_live_pricing`) when a provider's `/models` roster returns costless or `models/`-prefixed IDs or when the live `models.dev` cache is stale; multimodal models with `input_audio` rates and equal-rate `reasoning` fields also price text turns and `agent(action="roster")` probes instead of returning `missing_usage_breakdown`, while genuinely unpriced custom models and distinct-rate reasoning models without reasoning telemetry remain unpriced.
- **Exported conversations preserve failed/interrupted turn outcomes and error cards show typed error codes:** `/export` (including clipboard / `last-copy.md` recovery copies, Markdown, HTML, and JSON exports) now interleaves failed and interrupted turn outcomes at their `after_message_count` positions with `status`, `ended_at`, optional typed error `code`, and secret-redacted error text, keeping `--no-tools` positions aligned. TUI error cards and error-cell copy/pager output now display the typed error code (for example `[llm_network_error]` or `[llm_rate_limited]`) in muted styling without duplicating codes already in the message, and `SavedTurnOutcome` persists optional `code` backwards-compatibly so resumed error cards and exports retain it. (#7328)
- **`execute_tools` JavaScript runtime adds `console`, `URL`, `URLSearchParams`, and clearer determinism errors:** `console.log`, `console.info`, `console.warn`, `console.error`, and `console.debug` now route into the bounded receipt `log` array (capped at 200 lines, 1 KiB per line, and 8 KiB total with an omitted-entries notice) instead of throwing `ReferenceError: console is not defined`; deterministic `URL` and `URLSearchParams` globals are now available without I/O; and `Date.now()`, `new Date()`, and `Math.random()` inside `execute_tools` now report that they are unavailable in `execute_tools` programs rather than naming Workflow record/replay.
- **OpenCode Zen no longer offers `*-free` models that cannot work from Codewhale:** OpenCode restricts Zen's free rows to its own client, so every request from Codewhale failed with HTTP 429 `FreeUsageLimitError`. The curated Zen snapshot drops the `*-free` rows, the provider docs say why, and that error now explains the restriction and points to paid Zen models, `opencode-go` or another provider instead of a generic quota message. (#7365)
- **A frozen background copy no longer freezes every launch:** if a stopped or suspended `codew`/`codewhale` process is holding the telemetry lock, a new Codewhale launch now waits at most a few seconds and skips telemetry arming instead of hanging on the lock before any command or prompt runs. When you explicitly turn telemetry off, Codewhale waits for any delivery already holding the privacy lock before confirming.
- Gemini parallel tool calls now match streamed continuations by identity and reject ambiguous batches. A late thought signature stays with its original tool call.
- Oversized Bash results retain the full stdout and stderr beyond the in-memory window. Managed test jobs also expose their raw output through the job byte-stream API.
- **Large pastes no longer freeze the composer:** pasting tens of thousands of characters — especially CJK/emoji text on terminals without bracketed paste — keeps image paths embedded in chunked text literal and retains every character across input chunks instead of rescanning or truncating the burst, and the composer stops re-wrapping the whole draft three times per frame.
- **Flag-only launcher commands no longer crash the turn:** running `npm --version`, `nix --version`, `launchctl --help`, `docker --version`, `podman --version`, or another launcher command with global flags and no subcommand no longer panics with an out-of-bounds index during command policy expansion.
- **Command policy sees payloads behind empty words and `--entrypoint`:** command policy now also checks the nested command in launcher lines with empty-string words before the subcommand (`npm '' exec -c 'rm -rf /'`, `docker '' -D run alpine rm -rf /`) and checks `docker run --entrypoint rm alpine -rf /` as the entrypoint plus the arguments after the image, checking every `--entrypoint` value before the image, so deny rules and approval review match them. A launcher line with so many options that the option walk hits its state limit is now treated like other commands whose words are only known at run time: while deny rules are in force it asks for approval, or is refused where approval is unavailable, instead of dropping the nested command.
- **Long-prefill and high-thinking requests no longer time out at 45s waiting for response headers:** raised the default `stream.open_timeout_secs` response-header wait from 45 seconds to 180 seconds (and its maximum from 300 to 600), and updated the response-header timeout message to mention large-context or high-thinking prefill alongside cold model loading with `codewhale config set stream.open_timeout_secs 300` (up to 600).
- **Thread forks no longer stall unrelated conversations:** named-turn `/undo`, `/fork`, and `/retry` now prepare and stage cloned turn records outside the manager-wide session admission lock and only take the guard for the brief pre-check and final atomic thread commit (failing closed if the source thread changed mid-preparation), so restoring or reloading unrelated threads no longer waits on a large conversation fork. A file-restoring `/undo` still holds admission while it prepares, and deleting a thread whose saved session a fork is reading now asks you to retry instead of leaving that session behind. (CW-8227)

- **Less flicker while you read back through a running turn:** the composer's breathing border now holds still while the transcript is scrolled away from the latest output and resumes when you return. While scrolled up it had repainted the composer and footer rows on every frame, about 2.5 times the output of 0.10.2, which flickered visibly in terminals without synchronized output such as macOS Terminal.app.
- **One row per background shell in the transcript:** polling a background shell with `task_shell_wait` no longer adds a separate `run · task_id: shell_…` row for every check; the shell's own row already shows it running or stopped. Stopping a shell shows one `Cancelled command …` row, gate checks and multi-shell waits keep their own row, and a check that fails still shows its error.
- **Less tool noise in context:** `load_skill` lists project and Codewhale skills first, summarizes global compatible skills by source, and ranks multi-word queries across all skills. `session_get` hides internal events and summarizes tool-only turns. Active paths track explicit file targets and patch receipts, not search or tool output. Invalid shell directories now point to `bash(cwd=…)`.
- **Foreground `bash` session artifacts and quieter background shell completions:** large foreground `bash`, `Bash`, and `task_shell_wait` outputs now save their full un-truncated bytes into the session's `art_…` artifact store instead of leaving `/tmp/codewhale-bash-*` files outside the workspace or dropping the omitted middle past 30 KB before spillover, so `retrieve_tool_result` can inspect the full output in `Ask`, `Auto-Review`, sandboxed, and `Full Access` modes while inline display stays bounded. Terminal background shell completions already surfaced by `task_shell_wait` (including `cancel=true`) no longer inject a duplicate `<codewhale:runtime_event kind="background_shell_completion">` message afterward while un-waited jobs still fire once and `/jobs` stays intact, and small inline background shell completions omit unnecessary `art_background-shell-completion-…` files and `retrieve_tool_result` boilerplate.
- **File search in very large folders returns results instead of timing out:** `file_search` (shown as `find`) no longer fails with "operation timed out after 30s" in a huge folder that is not a git repository. It now walks the tree in parallel, searches the top four levels first so shallow files are found even when the rest of the tree is too large, also skips `.venv`, `__pycache__`, `.next`, `.turbo` and `.gradle` by default alongside `target`, `node_modules`, `.git` and build output, and, if the tree is still too large to finish in 20 seconds, returns the best matches found so far marked `partial` with a note to narrow `path` or the query. Results in an ordinary repository are unchanged apart from those newly skipped folders. (CW-8265)
- **Auto-Review on the desktop app sees what you asked for:** the Auto-Review reviewer refused every command started from the desktop composer with "No person request provided (person_messages is empty)", because the desktop reaches its Engine with the local runtime token, which counted as an automation caller. A runtime-token caller that names the owner surface (`"client": "desktop"`) on `POST /v1/threads/{id}/turns` or `.../steer` now records the typed prompt as your message, the same way the signed-in web composer and the terminal already do; a paired device or phone that claims `desktop` is refused with 403, and a runtime-token caller that names no owner surface, a tokenless local server, scheduled work, automations and agent-created threads still record nothing. The reviewer still blocks actions your messages do not cover. (CW-8270)
- **Scheduled catalog refresh pushes with a branch-tip lease:** the Catalog refresh workflow now resolves the remote `catalog-refresh` branch tip before pushing, aborts if `catalog-refresh` has commits outside `origin/main` not committed by `codewhale-agent[bot]`, and passes that resolved tip (empty when absent) to `--force-with-lease` so pushes no longer fail with `stale info`. (CW-8266)
- **A command that ran and exited non-zero keeps its exit code:** a `bash` call that runs and exits with an error (for example a failing `pytest`) now records its `exit_code` and `status` on the Runtime tool item, as a successful call does, so clients can tell a command that ran and failed from one Codewhale refused. (CW-8270)
- **A session keeps the name of its first message:** a Runtime API thread without a title is now named from its first message when that turn starts, so a follow-up such as "Please try that again." no longer becomes the session's name in clients that show the newest message for an untitled thread. A rename still replaces it. (CW-8270)
- **Provider status reflects the last real call:** `GET /v1/providers` now carries `lastCheck` for a provider once a turn has used it: `ok` after a completed turn, or `ok: false` with the error category and a short reason after a provider-owned failure such as HTTP 402 (credits used up), 401 or 429. The record lasts for the running process. (CW-8270)
- **No approval note in tool output sent to the model:** an approved tool call's result no longer starts with "[approval] This tool call required approval…", which models sometimes pasted into their answers. The approval stays in the result's `approval` metadata and receipts; older recorded results that carry the note still have it hidden from the person. (CW-8270)
- **Quieter snapshot and MCP notices:** the "Snapshots and /undo are off" notice is emitted once per scope per session (with one "back on" line when snapshots recover, without repeating on subsequent turns or transient pre-delivery clears), snapshot-prune warnings log via tracing instead of stderr, and `codewhale exec` (including JSON modes) prints snapshot notices to stderr. MCP servers that need sign-in or fail to connect are named in one line per session (`MCP · ⚠ auth required: slack · failed: beta · /mcp`, with compact counts on narrow terminals), retries and reconnects add nothing, and a server that signs in is announced once; the footer no longer keeps a standing MCP failure chip, and details stay in `/mcp` and `/status`. (CW-8263)
- **Sub-agent receipts agree on name, build and thinking:** a sub-agent started with a `name` now goes by that name in its completion event as well as its wait receipt, instead of a generated whale name. When a route clamps an explicit `thinking` request to its capability ceiling, the start acknowledgement (after admission) and the completion event now carry a `reasoning_note` naming both tiers and the route ceiling; the pin itself is unchanged. `scripts/dev-cargo.sh` clean release and `install` builds now stamp `CODEWHALE_LOCAL_BUILD_SHA` from `HEAD` for `--version` and receipt `runtime_build_sha` without setting telemetry release provenance (which remains `null` for local builds), while check, test, debug, and dirty builds stay unstamped. Claude Code agent files whose unquoted `description:` runs over several lines (the `Examples:` blocks Claude Code itself writes) now load, unknown frontmatter keys with values still fail closed regardless of position, and an agent file that cannot be parsed is reported as one line. (CW-8266)
- **Honest automation ownership and adoption, plus `session_search` skipping the live session:** active automations owned by another runtime or unbound now show `not scheduled here` on both list and detail views instead of a stale or projected `next_run_at` that this runtime will never fire (`GET /v1/automations` and `automation` `list`/`read` include `scheduled_here` and `execution_ownership`), while owned schedules keep their true owed or held slots. An explicit adopt path (`POST /v1/automations/{id}/adopt`, `/automation adopt <id>`, `a` in `/automations`, and `automation` `adopt`) binds an orphaned automation to the active runtime so overdue slots ask per the missed-run policy before advancing. `session_search` no longer lists the session you are in under "Prior sessions for this workspace". (CW-8266)
- **Install housekeeping reports the truth:** `codewhale doctor` now says why a leftover is left alone (changed within the last hour, or a receipt or marker file rather than a backup) instead of a blanket "in use or recent"; the recovery size it prints now counts files in nested folders; and `codewhale doctor --restore` refuses a recovered file that is too large to have been hashed when its size no longer matches what was recorded. `codewhale uninstall --yes` now has an end-to-end test.
- **Plugin details name files, and `/v1/commands` attributes plugin commands:** a plugin's review detail (`GET /v1/apps/plugins/{name}`) now lists the commands, profiles and hooks it adds by file name instead of by their folder names (`commands`, `agents`), and `GET /v1/commands` under `codewhale serve` now carries `plugin_id` on a plugin's markdown commands, which were not loaded without a terminal session.
- **Read-only shell commands get a private temporary directory:** under `bash` with `read_only: true`, `zsh` heredocs (`<<EOF`), Linux shell heredocs, `mktemp -p "$TMPDIR"`, and other tools that honor `TMPDIR`/`TMPPREFIX` no longer fail with `Operation not permitted`. Each command gets its own empty `TMPDIR` (a Darwin system scratch directory protected against root unlink under Seatbelt on macOS, or the sandbox's private `/tmp` under bubblewrap on Linux) that is deleted when it ends; the workspace and home stay read-only. When a read-only command is still refused, the result now says why: writes such as `git fetch` need a run without `read_only` (`git ls-remote` reads remote refs), macOS will not start setuid `ps`/`top` in a sandbox (use `pgrep -lf` or `lsof`), a bare macOS `mktemp` ignores `TMPDIR` (use `mktemp -p "$TMPDIR"`), macOS `/bin/sh` and `/bin/bash` heredocs ignore `TMPDIR` (use `/bin/zsh -c`, `printf`, or a file under `"$TMPDIR"`), and an offline `gh` that reports an invalid keyring token is named as a network failure, not a keychain one. (CW-8266)
- **`tool_search` and the deferred toolbox:** the `tool_search` description now lists only deferred tools that exist in the session (it no longer advertises `Git` or `Run` when they are absent); `lsp` is offered only when the session has LSP enabled, and the engine now attaches the session LSP manager so an offered `lsp` works instead of failing with "LSP manager is not attached"; regex queries match tool names case-insensitively, so `^(Web)$` finds `Web`; the toolbox soft targets rise to 16 deferred tools and 32 KiB of added schemas, and MCP tools are evicted before first-party tools such as `Web`, `automation`, `lsp` and `apply_patch`; and a tool re-admitted in the same search is no longer also reported as evicted. (CW-8266)
- **`codewhale doctor` gives one answer for the model route:** Setup State and API Connectivity now both show the configured default route (the provider and model a new session uses) and where each comes from: `config.toml`, a profile, `settings.toml`, environment variables, managed configuration, `--probe-local`, or the built-in default. API Connectivity also shows the route of the most recent saved session, and notes when it differs from the configured default (sessions keep the route they ran with; `/provider` or `/model` without saving as default changes only that session). The provider line `/setup` saved is now labelled as recorded at setup and flagged when the default has changed since, and the top/bottom verdict checks whether the current route has credentials. `codewhale doctor --fix` moves eligible plaintext provider `api_key` values from the inspected config file into the secret store without clobbering OAuth routes, conflicting shared slots, or active keyless routes. Skills that are no longer bundled (`feishu`, `v4-best-practices`, `contributor-onboarding`, `feedback`, `social-media`, `health`) are no longer reported as unknown names, and listing one in `[skills.bundled].disabled` hides an unmodified installed copy (keeping `.installed-from` or user-edited copies active). The "last repair" line now names the session items it could not inspect and says how to list them all, and session repair no longer reports regular files in the task runtime folder as errors. (CW-8266)
- **Large MCP results stay usable:** MCP tool results no longer carry the server's transport metadata (`_meta`, such as the GitHub MCP server's base64 PNG icons, and `resultType`) to the model or to `execute_tools` programs. An `execute_tools` nested result over the 100 KiB per-call cap now keeps its JSON shape (leading array elements, object members and string heads) instead of becoming a cut string a script cannot parse, and its `truncated` record carries a `ref` that `retrieve_tool_result` can open. `retrieve_tool_result` splits lines longer than 2 KiB into numbered segments for summary, head, tail, lines and query, instead of returning one giant line or refusing a line over 1 MiB, and a new `json` mode returns a `jsonpath` selection (JSON inside text fields, such as an MCP text block, included) cut to `max_bytes` as valid JSON. (CW-8266)
- **Undo to a named turn reads the session history once:** undoing to a chosen turn (`/undo` with a turn, `POST /v1/threads/{id}/undo` with `turn_id`) no longer loads every turn and item a second time before preparing the fork, so long sessions spend less time holding the thread while undo is prepared. The selected turn and everything after it are still removed, and the source session is unchanged ([#7362](https://github.com/codewhale-hq/Codewhale/pull/7362), [#7355](https://github.com/codewhale-hq/Codewhale/issues/7355)). Thanks [@laozidabo](https://github.com/laozidabo) for the fix and [@soarkit](https://github.com/soarkit) for tracing the duplicate reads and the file-open benchmark.
- **MCP tools with optional parameters reach Moonshot (Kimi) models:** an MCP tool with an optional parameter written the way Pydantic and FastMCP write it, an `anyOf` with a `null` branch plus `"default": null` (for example `limit: int | None = None` or `filters: Filters | None = None`), is no longer dropped from Kimi requests. The null default is removed from a parameter that already accepts null, so the model sees the tool and the parameter stays optional. Thanks [@ruanchaves](https://github.com/ruanchaves) ([#7364](https://github.com/codewhale-hq/Codewhale/pull/7364)).
- **A turn that ends as the next one starts no longer freezes the terminal:** saving the finished turn now waits at most two seconds for the Engine's session snapshot. When the Engine is already busy with the new turn, the terminal stays responsive, skips that save and keeps the recovery checkpoint, and the save notice says whether the snapshot timed out or no longer matched the session ([#7360](https://github.com/codewhale-hq/Codewhale/pull/7360), refs [#7357](https://github.com/codewhale-hq/Codewhale/issues/7357)). Verified by unit tests of the bounded wait; the terminal reproduction is not automated. Thanks [@deosiree](https://github.com/deosiree) for the fix and [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) for the report.
- **Refocusing the terminal no longer blanks the screen:** when the terminal window regains focus, Codewhale restores its terminal modes and repaints every cell of the viewport without first erasing the screen, so terminals that ignore synchronized output (DEC 2026) no longer flash an empty screen. Resizing, suspending, theme changes and handing the terminal to an external program still clear and redraw as before. Thanks [@laozidabo](https://github.com/laozidabo) for the fix and [@scripting-drafts](https://github.com/scripting-drafts) for the report and control-stream diagnosis ([#7363](https://github.com/codewhale-hq/Codewhale/pull/7363), #7343).
- **Undo of selected files no longer leaves a half-restored workspace:** when restoring individual files from an undo snapshot failed partway, after earlier files had already been checked out or removed, Codewhale reported the failure but left those earlier changes in place. It now rolls the attempted files back from the safety snapshot taken just before the restore, leaves alone any file that changed again in the meantime, and names any file it could not recover along with the safety snapshot ID. Emptied folders are pruned only after the whole restore succeeds. Thanks [@laozidabo](https://github.com/laozidabo) for the fix and [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) for reporting partial restores ([#7366](https://github.com/codewhale-hq/Codewhale/pull/7366), #6559).
- **Remaining English text in the translated interface:** tool card subtitles (`Reading`, `Listing`, `Searching for`), the collapsed activity row's separators, `/help` entry counts and alias lists, the command palette's alias and match counts, the `/diff` summary and per-file hunk counts, the composer's `resolved on send` context preview and the `/status` catalog source row now come from the locale packs in all 15 languages, with plainer zh-Hans and zh-Hant wording. English output is unchanged. Thanks [@luochen211](https://github.com/luochen211) (#7367, #7304).
- **Withdrawn desktop account plugins connector removed on upgrade:** the old desktop app's `codewhale-desktop-account-plugins` bundle, whose one connector (shown as `plugin-…-codewhale-desktop-account-plugins-codewhale-plugins`) failed on every session start, is now removed at startup together with its plugin record, and a `plugin.retired` line is written to `audit.log`. Only an installed copy whose single connector still points at the retired account endpoint is removed; other plugins, and a bundle of that name you changed or placed by hand, are left alone.
- **Linked AGENTS.md inside the workspace:** a project `AGENTS.md`, `CLAUDE.md`, `.codewhale/instructions.md` or rules file that is a symlink to another file in the same directory tree now loads instead of being refused with `Refusing symlinked file` and leaving the session without project instructions. Every link in the chain is resolved first and the file is still refused, with a visible skip notice, when it resolves outside the workspace through `..`, an absolute target, a chain of links or a Windows junction. (CW-8266)
- **A connector tool switched Off leaves conversations that already used it:** turning off a tool such as `close_issue` in Settings or with `PATCH /v1/apps/mcp/servers/{name}` now takes it out of the next turn of a conversation that had already found it through tool search, not only out of new conversations. The Engine rereads the connector configuration when it gathers a turn's tools and reconnects the changed server under the new settings.
- **Side-repo snapshot lock fairness:** rapid snapshot and prune operations poll every 5 ms and yield for up to 50 ms on immediate same-process re-acquisition after releasing the side-repo write lock, preventing back-to-back acquires from starving waiting writers past the 30-second lock timeout, and skip redundant `git rev-parse` calls when rebuilding survivor chains. (CW-7957)
- **Thread events under heavy disk load:** reading or appending a thread's runtime events no longer fails with "Runtime event lock timed out after 5s" while another write is still flushing to disk; the event-store lock now waits up to 25 seconds for in-progress writes before giving up. (CW-7957)
- **Timed-out hooks on Windows report the timeout:** on a busy Windows machine, a hook that hits its time limit now reports "Hook timed out" instead of "hook could not be reaped after its timeout". CodeWhale now waits up to 10 seconds, rather than 2, for Windows to finish tearing down the hook's process tree. (CW-7957)
- **Ctrl-C reliably stops a terminal command that is just starting:** `terminal/cancel` and Ctrl-C in the terminal dock no longer report "cancellation was not confirmed within 2 seconds" while the command keeps running when the interrupt lands just as the command takes over the terminal; the interrupt is re-sent at most every 500 ms, only while the command still holds the terminal, within the same 2-second limit. (CW-7957)
- **Plugin installs no longer report a false start failure:** installing or enabling a plugin no longer fails with "the extension host did not finish starting native plugin code in time" while the host is still loading it within its own start-up deadlines, for example on a busy machine or behind another plugin that is slow to start, and a bundle with no native code no longer fails because a different plugin is still loading. (CW-7957)
- **Task wall-time and pending questions:** a task whose approval or question was recorded before its wall-time budget ran out no longer ends with a `wall_timeout` because a task watchdog read the prompt late; the human-wait window now starts when the prompt was recorded, in both the turn drive and the worker supervisor. (CW-7957)
- **Installer on Debian 12 and other mawk 1.3.4-2020 systems:** the `curl | sh` installer verified the release checksum manifest with an awk regular-expression interval that the 2020 mawk shipped by Debian 12 does not support, so it stopped with `checksum not found for codewhale-linux-x64` on a correct download. The digest check now uses a plain length-and-character test.
- **Installed agent versions without a trailing period:** an agent CLI that ends its `--version` line with a full stop, such as GitHub Copilot CLI (`GitHub Copilot CLI 1.0.82.`), is now listed as `1.0.82` instead of `1.0.82.` in `GET /v1/agents/external` and the agent pickers that read it.
- **Named custom providers in the web client's new-thread dialog:** when several `[providers.<name>]` routes share the generic `custom` kind, the browser client now preselects the configured route, loads its models by that exact route, and creates the thread on the route you picked, instead of failing with "custom is not a wildcard for a named provider". Thanks [@Gyuke](https://github.com/Gyuke) (#7352).
- **`show_data` charts tell the truth at the edges:** a small value such as `0.004` is no longer shown, or reported back to the model, as `0`; a trend with more points than the chart is wide keeps its spikes and dips instead of skipping them; a bar for any value above zero is always visible; and on a narrow terminal the label is shortened before the number is.
- **Worktree-side renames in the Runtime API:** `GET /v1/git` and `GET /v1/changes` now show the source of a rename in the worktree column that leaves the workspace as a `deleted` row, as they already did for a staged rename; a copy is still never shown that way. Thanks [@SparkofSpike](https://github.com/SparkofSpike) (#7325).
- **Multiline XML tool arguments:** a text-fallback tool call whose parameter value, in either the `<parameter name=...>` or the `<key>` form, contains a newline, such as multiline `write_file` content, no longer arrives with empty arguments. Thanks [@Ricardo-M-L](https://github.com/Ricardo-M-L) (#7341).
- **Assignments inside CLI argument values:** the fallback tool-call parser no longer invents an extra parameter from text inside a `--argument` value, so `--command "MODE=dev node app.js"` stays one command. Thanks [@Ricardo-M-L](https://github.com/Ricardo-M-L) (#7342).
- **Network rules for internationalized domains:** a `[network]` entry written with a non-ASCII domain such as `例子.com`, including the one `/network deny` writes, now matches the host it names instead of never matching. Thanks [@luochen211](https://github.com/luochen211) (#7320).
- **Plugin storage on Windows:** a plugin's `ctx.storage` reads and writes no longer fail with `EPERM` inside the Windows Native isolation; the storage directory is resolved the same way the reviewed-closure checks already resolve paths there. (CW-8049)
- **Workflow approval cards for `nodes` plans:** Workflow approval analysis for `nodes` plans now shares the canonical tool-authority classifier with object plans so shell, network, and write tools named by their current families (`Bash`, `Web`, `File`, and related names) are reported accurately on approval cards.
- **Sub-agent file edits across `/undo`:** Settled child sub-agent workspace writes (including `file_path` / `filePath` aliases and `File` tool actions) are now attributed to their parent turn across live turns, `/resume`, `/branch`, and runtime threads, so `/undo` restores delegated sub-agent edits together while still refusing when unattributed edits occurred during the turn or delegated work is still running.
- **Receipt edit line counts:** `/receipts` and session summaries now count `edit_file` additions and deletions using a line diff of each search/replace pair instead of counting every line of both texts, matching `git diff --stat` and edit cards (with multi-edit calls summed per pair). (CW-8147)
- **Quota-window reset text:** a rate-limited turn now gives the reset time in plain words such as "19h29m" instead of Rust debug output like `Some(70168s)`, and leaves the reset clause out when the provider gives no reset time. An OpenCode Go message points at that provider's own key with `codewhale auth set --provider opencode-go`, without repeating a hint the message already carries. (CW-8209)
- **Terminal input recovery:** retains a wake event from a replaced reader, suppresses retired events observed during a child-terminal handoff, and closes only the handoff window owned by that scope.
- **Plugin index hooks:** hooks with the same name and event now have distinct row IDs, so clients can keep every configured hook visible.
- **Installers no longer say Computer Use comes bundled:** the macOS install script and the install guide no longer print or state that Computer Use ships with the binary or needs Node.js 20. Computer Use is released separately and stays off until you turn it on.
- **Renaming sessions with Chinese titles:** the session picker no longer rejects a Chinese, Japanese, Korean or emoji title of more than about 33 characters as "Title must be 1–100 characters". It now counts characters, as the message says and as `/rename` and the Runtime API already did, so any title up to 100 characters is accepted. Thanks [@luochen211](https://github.com/luochen211) (#7322).
- **Non-ASCII file names:** `/diff`, the `@git` and `@diff` mentions and the Runtime API workspace diff now show paths with Chinese, emoji and other non-ASCII characters as written instead of as quoted octal escapes, and the turn context no longer lists the workspace root as an empty "Active paths" entry. Thanks [@luochen211](https://github.com/luochen211) (#7317).
- **Blank environment variables:** exporting a variable empty (for example `CODEWHALE_MODEL=` from a compose `${VAR:-}` template) no longer hides its legacy alias. `DEEPSEEK_MODEL`, `DEEPSEEK_BASE_URL`, `KIMI_BASE_URL`, `DEEPSEEK_FORCE_HTTP1`, `DEEPSEEK_STREAM_OPEN_TIMEOUT_SECS` and the other provider alias variables now apply as they do when the primary is unset. Thanks [@luochen211](https://github.com/luochen211) (#7315).
- **Telemetry setting default:** the settings schema API reports telemetry's default as on, matching what Codewhale does when you have not chosen.
- **Auto routing abstention:** when the decision model marks a tier, effort or shadow answer `abstained: true`, Auto no longer acts on it, even with `min_confidence = 0`: an abstained tier takes the local fallback, an abstained effort keeps the tier and drops only the effort, and the routing receipt lists the abstained questions.
- **ACP:** when a plugin tool asks the core to run a tool that needs approval, the editor now gets a `session/request_permission` on the plugin tool's call that names the nested tool and its input; before, the prompt ended with an internal error (CW-8050).
- **Footer clock:** The footer clock and phase now say "thinking", matching the transcript.
- **Paused stream:** A paused stream now shows the thinking it has already received instead of waiting for the next token.
- **Sign-in notice:** The "Account not loaded" notice now appears once per sign-in in the footer, and Esc dismisses it; it no longer lands in the transcript.
- **Starting after a hard kill:** the Engine now starts when its process was killed and its data directory was then deleted, including when its home was spelled through a symbolic link (for example under `/tmp` on macOS) or, on macOS and Windows, in a different letter case: a dead socket owner's record for the deleted data directory is discarded instead of failing every start.
- **Context window labels:** the model picker and fleet capability badges now show `1.5M` and `2.1M` for 1,500,000- and 2,100,000-token windows instead of `1.50M` and `2.10M`. Thanks [@Aboysky](https://github.com/Aboysky) (#7295).
- **REPL output limit:** REPL output is now cut to its byte limit, so Chinese, Japanese, Korean or emoji output no longer comes back up to three times longer than the limit, and the cut never splits a character. Thanks [@Aboysky](https://github.com/Aboysky) (#7296).
- **Git status with renamed files:** the Git and Changes views no longer fail with "git status failed" or show a phantom row when a file is renamed on the worktree side (for example a moved file marked with `git add -N`), including when the original name starts with non-ASCII text such as Chinese. Thanks [@luochen211](https://github.com/luochen211) (#7310).
- **Tool output escape stripping:** tool output no longer shows a stray character after a character-set escape such as the `ESC ( B` that `tput sgr0` prints, and a stray `ESC [` no longer hides the Chinese, Japanese or Korean text after it. Coloured tool output now keeps only well-formed colour sequences. Thanks [@luochen211](https://github.com/luochen211) (#7313).
- **Script tools with `env -S` shebangs:** a script tool whose first line is `#!/usr/bin/env -S python3 -u` now starts `python3 -u` instead of failing to launch a program named `-S`. Other `env` options, the attached `-Sprogram` form and `env -S` quoting are still not interpreted. Thanks [@luochen211](https://github.com/luochen211) (#7288).
- **Timeline summaries:** a thread or task timeline summary that already fits its length limit is now shown in full, instead of having its last characters replaced by `...`. Thanks [@luochen211](https://github.com/luochen211) (#7289).
- **RLM context names:** `rlm_open` without a `name` now keeps non-ASCII letters and digits from the file name, so `docs/报告.txt` and `docs/总结.txt` open as `报告_txt` and `总结_txt` instead of both becoming `txt` and the second open failing with "already exists". Names derived from ASCII file names are unchanged. Thanks [@luochen211](https://github.com/luochen211) (#7290).
- **Simplified Chinese punctuation and /status:** in the zh-Hans interface, the `/router` setup and test screens, label prompts and usage lines now use full-width punctuation (`：；，（）`) instead of ASCII marks next to Chinese text, and `/status` values start in one column under Chinese labels instead of starting at a different column for each label. Thanks [@luochen211](https://github.com/luochen211) (#7314).
- **Git tool on older git:** the Git tool's `review_scope` action no longer passes `--no-lazy-fetch`, which git older than 2.44 rejects, so it failed on every call there. It sets `GIT_NO_LAZY_FETCH=1` instead, which keeps the same protection on newer git and is ignored by older git.
- **Anthropic xhigh effort:** Choosing xhigh effort on an Anthropic model that documents it, such as Claude Fable 5.2 or Claude Opus 4.8, now sends xhigh instead of max, so the model uses and bills the level you picked.
- **`codewhale exec` prompt input:** `codewhale exec "prompt"` no longer hangs when stdin is an open pipe that sends nothing (it continues after 2 s and says so, and a slow producer can be included by piping the prompt as well), and a flag typed after the prompt in full-width or typographic-dash form is rejected like `--auto` instead of being sent to the model as text. Tested on Unix only; no Windows, hosted CI or real-provider run.
- **Website docs:** documentation pages no longer stack a second "Codewhale documentation" header under the site navigation; the line saying which release the docs describe now sits under the breadcrumb.
- **External agent interrupts:** Interrupting a turn while an external agent waits for approval now answers the agent's permission request as cancelled. (CW-7958)
- **CJK text in terminal columns:** the command palette, the hotbar setup rows, the `/config` detail labels, the workflow history lanes, the approval card intent and parameter lines and the elevation prompt now pad and cut text by the columns it takes on screen, so Chinese, Japanese and Korean labels no longer push later columns right or get cut to a third of their space. Thanks [@luochen211](https://github.com/luochen211) (#7273).
- **Slash-command arguments after any whitespace:** `/config` splits its key from its value, and finds a trailing `--save`, after a tab or a full-width space (U+3000) from a CJK input method, not only after an ASCII space, and a user command's `$ARGUMENTS` and `$N` are filled in one pass, so `$1` or `$10` written inside your own argument is not expanded again. Thanks [@luochen211](https://github.com/luochen211) (#7269).
- **Negative retry delays:** a `[retry]` setting with a negative or non-finite `initial_delay`, `max_delay` or `exponential_base` is now refused when the configuration loads, where `jitter = false` with `max_delay = -1` made the first transport retry panic. Thanks [@luochen211](https://github.com/luochen211) (#7275).
- **Search include globs in linear time:** a model-supplied include pattern with many `*` wildcards, such as `*a*a*a*a*a*a*a*a*a*a*b`, no longer takes exponential time against a long file name; matching is the same, only bounded. Thanks [@luochen211](https://github.com/luochen211) (#7276).
- **MCP connections that cannot answer a server:** when Codewhale cannot send its answer to a request from an MCP server (the connection broke, or the call was cancelled mid-write) the connection is now marked disconnected and the call fails, and discovery of a server's resources, templates or prompts stops with an error when the connection drops during a server request instead of finishing with a partial list.
- Cost tracking can no longer fail your work: a turn, a review, an Auto-Review check, a purge, a sub-agent or an Auto routing decision finishes even when Codewhale cannot record its cost, and the cost then shows as unknown.
- Child processes now inherit only the standard locale variables (`LC_ALL`, `LC_CTYPE` and the other locale categories, plus `LC_TERMINAL` and `LC_TERMINAL_VERSION`) and a listed set of `DOTNET_` host, SDK and runtime settings. Other `DOTNET_` variables, including application configuration keys, are no longer passed to child processes or MCP servers.
- The install guide's note for a first message that gets no answer now describes v0.10.2: connect a model with `/provider`, and restart if messages stay saved for later after you connect. It described v0.10.0's key screen. The Chinese guide carries the same correction.
- Project activity on the site now comes from a server-side snapshot with a freshness record, the browser no longer calls GitHub, and count sentences use the right plural form in every language.
- The install page now gives the exact steps for the released version on every platform, including what the installer adds to PATH, how to turn off usage counting, and how to remove it, and the install command no longer gets cut off on phones.
- After choosing "explore offline" on first run, connecting a provider or Custom endpoint with /provider now takes effect immediately; messages are no longer held as "Saved for later" until restart, and a message held while offline returns to the composer.
- The pet browser view opens with a one-time code instead of the long-lived owner token, so the token no longer appears in the URL or the launcher command line. The code lasts 30 seconds and works once; the owner token itself is still stored in the cookie and connection file and is not rotated. Not run in a real browser.
- On Windows with Caps Lock on, Ctrl+E moves to the end of the line again instead of opening the file tree; the file tree now needs an explicit Shift (Ctrl+Shift+E or Cmd+Shift+E), so a terminal that reports an uppercase E with Ctrl but no Shift flag can no longer toggle it. The Caps Lock key event is simulated from the input library source; no native Windows run.
- Cancelling or timing out a read-only Git tool (git_status, git_diff, git_commit_plan, git_log, git_show, git_blame, git_merge_tree) now stops the git process and anything it started, instead of leaving it running in the background. Verified on macOS by unit tests; Linux, Windows and hosted CI are not yet run, and the filter-override probe is still not contained.
- TUI: the launch resume confirmation no longer treats Meta+Enter, Meta+Y or Hyper+Enter as "resume"; only a plain Enter/Y or Shift+Y answers it. Verified by the focused unit tests only; not tried in a terminal that sends Meta or Hyper.
- TUI: mentioning a huge directory or a far-away line range (`@file:N-M`) now stops after a bounded scan and says the result is partial instead of claiming end of file. Verified by the focused `file_mention` unit tests; no real 64 MiB file was tried.
- Runtime `patch-undo` now restores a turn's own file changes in the default (Ask) posture without trust mode or Full Access; later edits and changes the turn did not make are still refused with nothing changed, and the `restore_requires_trust` error code is gone ([#6970](https://github.com/codewhale-hq/Codewhale/issues/6970)). Verified by app-server and TUI unit tests on Linux; no Windows `/undo` or process-restart run.
- **Website terminal frames:** The site can render terminal frames captured from the released version, and chooses each frame's caption from where it was captured.
- **Website docs truth:** Documentation pages now describe the released version first and show what exists only in source in a labelled section that switches on when a release carries it.
- **Website Arabic pages:** On Arabic pages, English text that has no translation yet keeps its own direction and language, so punctuation, commands and dates no longer appear reversed.
- A DSH plugin whose package includes a `.gitignore` at its root now installs instead of being refused as a hidden file; nested `.gitignore` files, other hidden files, credential files and links are still refused. (CW-8023)
- `install.bat` in the Windows release archive now passes its arguments to `install.ps1`, so `install.bat -NoModifyPath` declines the user PATH edit like the PowerShell installer does, and the install guide says so. It has not been run on Windows. The batch file reaches people in the next release archive, and the guide sentence when the website is next deployed, because the site serves the guide but not `install.bat`. (CW-8046)
- **Desktop browser tools when another Codewhale session is already open:** starting the desktop app while a terminal or `codewhale serve` session already holds `~/.codewhale` no longer fails browser-tool registration with a 400 (`Desktop browser owner is unavailable`). An attached Runtime API listener now carries its own validated Ed25519 browser-owner public key over the local owner channel without inheriting another listener's key or breaking attachment to an older host. (CW-8240)
- **Model id fixes:** Google ids written as Google's model list spells them (`models/gemini-4-hydrogen`) now resolve to the bare id with its real limits; Moonshot `kimi` and Xiaomi MiMo short names such as `mimo` and `asr` are now sent as the model they name instead of unchanged; extra spaces around a model id are ignored; and an unknown model id on official DeepSeek or OpenCode Go is refused the same way by every path instead of being accepted by some. Legacy DeepSeek names (`deepseek-chat`, `deepseek-reasoner`) are now sent as the model they map to.
- **Fewer false task idle timeouts while progress is being saved:** when a supervised task's idle deadline passes while the task supervisor is busy saving its previous progress, the supervisor now polls the task once, without waiting, before applying the deadline, so progress the task can report on that single poll is counted. Progress that needs more than one poll to be sent can still end in `idle_timeout`, and a task that is genuinely idle times out as before. (CW-7957)
- **Required MCP connectors during a host recycle:** installing or enabling a plugin that requires a native MCP connector no longer fails with `restarting after: planned restart after repeated dirty teardowns` when the extension host recycles at that moment; it waits for the restarted host within the existing connect deadline. Inspecting a plugin bundle for review now allows 60 seconds instead of 10 before it reports `timed out inspecting plugin bundle for review` on a busy machine. (CW-7957)
- **Provider failure causes in the diagnostic log:** when a provider request fails while opening or reading a stream, or during context recovery, the default diagnostic log now records a `provider request failed` warning with the error code, category, whether the request was sent, and the HTTP status or timeout duration when known; it never records the error text, response body, URL or credentials. Thanks [@laozidabo](https://github.com/laozidabo) for the fix and [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) for the log analysis (#7353, #7328).
- **DeepSeek models behind OpenAI-compatible gateways:** an `openai-compatible` provider row that serves a DeepSeek model from a host other than DeepSeek's own no longer sends DeepSeek's native `thinking` object, which aggregating gateways reject with a 400; it sends `reasoning_effort` instead, with `off` as `none`. A row pointed at `api.deepseek.com` keeps the native toggle. Thanks [@SparkofSpike](https://github.com/SparkofSpike) (#7349).
- **Usage reporting survives a killed session:** when usage reporting is on, a session ended by a terminating signal or, in `codewhale exec`, a broken pipe now records its session end at once and makes one send attempt of at most 1.5 seconds, after consent and the opt-out are checked again; a second signal still ends the process immediately. Each process keeps its own local spool, and what a process that died left unsent is sent once by the next terminal UI, `exec` or `serve` start (at most four spools, none older than seven days), deleted before the request so it is never sent twice. Nothing new is sent. See `docs/TELEMETRY.md`. (CW-8190)
- **Usage reporting counts turns and sub-agents on every surface:** when usage reporting is on, `codewhale exec` and `codewhale serve` sessions now report their turn count, turn-time buckets and sub-agent spawns instead of zero, because the engine counts them rather than the terminal UI. Sub-agent turns do not add to the session's turns, and terminal-UI turns that never reach the model (shell-command turns, rejected submissions) no longer count. Nothing new is sent. See `docs/TELEMETRY.md`. (CW-8190)
- **Idle wakeups while a background shell job runs:** a running background shell command that prints nothing no longer keeps the terminal on its 48 ms idle poll, for the whole life of the job. Its elapsed time, its "no output for" label and its row in the background jobs panel still update, at most once a second, but those ticks no longer count as activity, so the event loop reaches its 250 ms quiet poll after 5 quiet seconds as it does with nothing running. Thanks @Gabriel-Degret for the measurements that found it (#6728).
- **Session names after a crash, and keep-forever snapshot retention:** a session name saved right after a crash that cut off the previous session-index line is no longer lost, because the new entry now starts on its own line; and a very large `[snapshots] max_age_days` (such as `9223372036854775807` for "keep forever") no longer wraps around and deletes every undo snapshot at session start. Thanks [@luochen211](https://github.com/luochen211) (#7316).
- **MCP and language servers that send requests mid-call:** a tool call no longer fails with "neither a result nor an error" when an MCP server sends a `ping` or other request that reuses the call's id while the call is running, and a language server's `workspace/configuration` or similar request no longer ends a pending LSP request. Codewhale now answers `ping`, answers other server requests with "Method not found" (it never advertised them), keeps waiting for the real reply, and a refused answer over Streamable HTTP no longer drops the connection to legacy SSE. Thanks [@luochen211](https://github.com/luochen211) (#7319).
- **Long tool names:** Tools whose encoded name is longer than the route's limit are now left out with a visible warning instead of failing every request with a 400. The limit is 64 characters on OpenAI and on other OpenAI-compatible providers that document no larger limit, and 128 on Anthropic-style routes, DeepSeek, Ollama, Ollama Cloud, vLLM, SGLang and custom routes. Forcing such a tool gives an error that names the tool and the limit, and a session that already called one on a route with a documented limit (Anthropic, OpenAI, Codex, DeepSeek) is refused with a message saying to switch route or start a new session. A forced tool_choice in any chat form now names the encoded tool, and a tool whose real name looks like an encoded escape can no longer be mistaken for another tool.
- **Skill install and import:** `/skill install` now works out an archive's wrapper directory from every entry instead of the first one, so a GitHub repository laid out as `<name>/SKILL.md` installs instead of failing with "missing SKILL.md in archive", a repository-root `SKILL.md` is chosen ahead of a nested `skills/<name>/SKILL.md`, and a flat tarball that lists `scripts/run.sh` before `SKILL.md` no longer installs without its `SKILL.md`. Importing an external skill that contains dotfiles such as `.DS_Store`, `.gitignore` or `.config/` no longer fails with "imported content digest mismatch"; the dotfiles are copied, and the source's own `.trusted` and `.installed-from` are still left behind. Thanks [@luochen211](https://github.com/luochen211) (#7311).
- **Workflow authoring:** a declarative Workflow or structured `workflow` plan whose goal or prompt mentions words such as "async", "import" or "open(" is no longer rejected as an unsupported construct. Fleet TOML values written as 'single-quoted' strings, or with escapes such as `\"`, are now read without their quotes. Workflow scripts can no longer reach the internal `__workflow_slot_dropped` binding, which had let a script mark a clean run as Degraded. Thanks [@luochen211](https://github.com/luochen211) (#7312).
- **Patches with short hunk headers:** `apply_patch` now reads every line of a hunk when the `@@` header counts are too small. Lines past twice the header counts used to be dropped without an error, so a long hunk, or a new file written under `@@ -0,0 +1 @@`, could lose its later lines. A header with an enormous count no longer crashes the parser, and stray text after such a hunk now fails as a context mismatch. Thanks [@luochen211](https://github.com/luochen211) (#7287).
- **Web fetch and `web.run` entities:** text a page escaped on purpose now stays escaped. A page that writes `&amp;lt;br&amp;gt;` to show a literal `&lt;br&gt;` now reads as `&lt;br&gt;` in fetched text, `web.run` lines, page titles and meta descriptions; before, it was decoded twice into `<br>`. Both tools now use the search scraper's single-pass decoder, so numeric references such as `&#8212;` and names such as `&mdash;` are decoded there too. Thanks [@luochen211](https://github.com/luochen211) (#7291).
- **Credential redaction:** text, JSON, and workflow-disclosure redaction now masks multi-line private-key blocks across PGP armor headers (including `Comment:` URLs), longer preambles, and 16-character wrapped lines; masks credential values inside nested or escaped JSON assignments, escaped quotes, `\u003c`/`\u003e` delimiters, and spaced or nested JSON objects and arrays; and treats plural token keys (`API_TOKENS`, `ACCESS_TOKENS`) and credential-shaped `tokens` values as credentials while keeping model and tokenizer metric names (`max_tokens`, `tokenizer`, `token_limit`, `tokens=5`) visible.
- **Deny rules and command safety:** a command whose command word is not a plain literal, or that redefines a command name earlier in the same call, is now refused while a deny rule is configured; the background destroyer hold reads commands the shell tokenizer rejects, decodes ANSI-C escapes inside shell payloads, and holds Windows drive, UNC, and backslash recursive delete targets; and `sed`, `find`, `sort`, `rg`, `fd`, `uniq`, `env`, `less`, `more`, `ag`, `info` and `git` count as read-only only when their words are literal and use read-only flags, with `codewhale --version` and Windows trailing-backslash paths normalized before checking.
- External agents installed through npm on Windows (`claude.cmd`, `codex.cmd`, ...) are now found instead of the unrunnable shell shim, `GET /v1/agents/external` says whether an agent answered with an unsupported protocol rather than reporting every failure as no answer, and a hung `--version` or handshake probe no longer leaves the agent's child processes running. Verified on macOS and Linux; the Windows code has never been compiled or run, and no agent row is qualified by this change.
- The Runtime API's `POST /v1/git/push` now pushes exactly one branch at one commit (`<commit>:refs/heads/<branch>`, no follow-tags or submodule recursion), so `push.default`, `remote.<name>.push` and `push.followTags` can no longer publish other branches or tags. Clients can bind a push to a named branch and expected HEAD with `branch` + `expect.head` (advertised as `named_push` in `GET /v1/git`); a stale branch or HEAD answers `409 git_state_changed` and pushes nothing. A bare push from a detached HEAD or an unborn branch is now refused, and the desktop app has not yet adopted the named form. Verified on macOS by unit tests against a local bare remote; no real network remote, Linux, Windows or hosted CI run.

- **Saving a Fleet role on Windows no longer fails with a sharing violation:**
  choosing a model for a saved project or personal agent profile wrote nothing
  and reported "The process cannot access the file because it is being used by
  another process". The write-lock identity check now reopens the lock without
  denying the writer that already holds it.
- **A missing or unreachable state directory no longer breaks the turn:**
  when sub-agent state under `.codewhale/state` does not exist or is a
  symlink loop, the session warns once, naming the path, and keeps going
  without durable sub-agent cleanup instead of erroring every cycle. A
  state directory that exists but is invalid still refuses, and the
  credentials-directory error now says which case it hit.
- **`resume` and `fork` work without a terminal:** run from a pipe, cron job
  or other non-TTY launcher, `codewhale resume` (and `fork`, which forks
  first) now continues the session through the headless `exec` path — prompt
  from stdin or trailing words — instead of refusing to start. In a real
  terminal both still open the TUI.
- **An MCP capture that fails no longer reads as an empty registry.** A
  timed-out or changed-during-capture MCP snapshot emits nothing instead of
  withdrawing every server's instructions; withdrawals now happen only on a
  successful empty capture.

- **Deleting a conversation ends its terminal sessions and background jobs.** A Runtime thread's terminal PTYs and running background shell jobs are killed when the thread is deleted, and the PTYs leave the live registry with their durable record marked cancelled. Jobs that already exited and other conversations' shells are untouched. The desktop tab-close half remains separate work.
- **A question waits for you.** An answerable prompt from the desktop Runtime API no longer hits the 30-minute durable-task human-wait cap; it waits until you answer or cancel. Headless and unanswerable tasks keep the fail-safe cap.
- **A plugin refused for its runtime snapshot now says why.** The warning and the enable error carry the reason the saved snapshot was rejected (for example the stage root is not read-only, or its content identity differs) instead of only "no staged snapshot". On Windows, 119 of the 135 hosted test failures were this one message with the cause discarded, so the next run can name it. Not a fix for those failures.
- **Listing installed agent CLIs no longer blocks the runtime.** `GET /v1/agents/external` looks for each binary with `tokio::fs` instead of synchronous file calls on a runtime worker.
- **A failed custom-provider switch leaves the provider you were on.** When saving a custom provider succeeds but switching to it fails (its identity cannot be resolved, or the engine refuses the route), the next request keeps going to the provider the footer shows instead of the half-configured one.
- **A zero page size over stdio still advances.** `thread/loaded/list` on the App Server's stdio transport treats a requested limit of `0` as `1`, so a client that sends `0` reaches the next page. `GET /v1/threads` is unchanged.
- **Anthropic and Messages-compatible routes accept any tool name.** Tool names that Anthropic's pattern rejects, such as `web.run` from a loaded tool group, are encoded on the wire and decoded in replies, as the chat and responses routes already did, including when such a tool is forced through an object-form `tool_choice`. Before, one such name made every request fail with "tools.N.custom.name: String should match pattern", which stopped sub-agents that had loaded it ([#7252](https://github.com/codewhale-hq/Codewhale/issues/7252)). Thanks [@ychu824](https://github.com/ychu824) for the report.
- **A large sub-agent fan-out no longer exhausts the usage journal.** The per-session limit of live usage receipts rises from 64 to 256, above the workflow ceiling of 128, so a full fan-out keeps its cost receipts instead of running with cost unknown.
- **A turn that stalls before it starts is now bounded.** The stall watchdog covers the setup before the first model request, so a wedged start is logged, cancelled after 180 seconds with a stated reason, and leaves a stall record instead of waiting silently. A warning names the case where all four blocking-work slots are held. Refs #6184.
- **One unreadable saved session no longer empties the recent-sessions list.** The launch card and ACP `session/list` show the readable sessions and log the failure. Refs #7095.
- **Windows uninstall removes the receipt and update leftovers.** The installer's uninstaller also deletes `.codewhale-install.sha256` and `codewhale.old-*`/`codew.old-*` left by a self-update, so `bin` can be removed. Refs #7091.
- **Windows `/undo` matches recorded file paths regardless of case.** A write recorded under a different drive-letter or directory case, or a `\\?\` prefix, is no longer dropped from the restore plan. Refs #6970.
- **Windows: Fleet and metrics read live files again.** Replaying a Fleet ledger and reading audit or receipt records no longer fail with a sharing violation while their writer is still open; the same regular-file, link and identity checks apply. Plugin enablement now says which snapshot check refused (stage root, content identity or final check) instead of one generic message. Generated protocol and SDK exports keep LF line endings in Windows checkouts.
- **Sessions in one folder no longer leave each other's sub-agents read-only or private:** a second session works beside another one, stale or suspended included, the older sub-agent store upgrades right away, and a store that cannot be opened is retried on the next sub-agent change instead of needing a restart. While another Codewhale session, a suspended one included, is open in a folder the desktop app or `serve` was asked to work in (other than the folder it started in), that Runtime still refuses sub-agents that would edit the folder directly; isolated worktrees are unaffected. A sub-agent store that cannot be opened shows its refusal once instead of repeating cleanup warnings on every sidebar refresh. Restart any session started with Codewhale 0.10.2 or older: once the folder upgrades it can no longer save sub-agent state (Refs #7232).
- **A dev server can outlive the turn in an interactive session.** `persist:true` now works in the TUI and desktop when the thread has Full Access; restricted postures and Fleet/sub-agents still refuse it.
- **`codewhale exec --add-dir <path>`** (repeatable) and `addDirs` on `POST /v1/threads` let the file tools read and write a sibling directory, a second checkout or a shared scratch root without turning on Full Access.
- **Unsettled usage is persisted in production, not only in tests.** The interactive sink now records a legacy usage receipt when a provider response has no settlement, so children and turns stop reporting settlement failure.
- **A full usage journal no longer fails a turn before dispatch.** The request runs with cost unknown instead of stopping on “native usage journal capacity reached”.
- **Reverting a file works in any posture.** Restoring a file the thread's own turns changed no longer requires `/trust` or Full Access; the exact snapshot and reviewed-hash checks still apply. **`fetch_url` can reach a typed `localhost` name or local IP literal you allowed** with `/network allow <host>` (domain names resolving to private addresses and cloud metadata stay blocked). Both refusals now name the setting.
- **`codewhale exec` offers tools by default**, still under the configured sandbox and approval posture. `--no-tools` is the one-shot. A pipe on stdin is the prompt when no arguments are given, or is appended to them.
- **A child no longer dies when usage settlement is not acknowledged.** The turn continues and cost stays unknown, matching the parent path.
- **Workspace memory works without a git origin.** A plain folder or a repo with no `origin` remote gets a stable workspace id. `codewhale plugin list` is an alias of `plugins status`. A heavy command runs after 30 seconds instead of waiting forever for an admission slot. An MCP registration 4xx names the status and the manual client-id path.
- **Wafer** is a selectable OpenAI-compatible host at `https://pass.wafer.ai/v1`. The public model list is the catalog; the default is `GLM-5.3`. Inference uses `WAFER_API_KEY`.
- **Provider defaults follow the provider's own model list.** A same-line successor (`grok-4.6` to `grok-4.7`, `muse-spark-1.2` to `muse-spark-1.3`) replaces a stale pin. A different line, such as GPT-6 beside GPT-5.6, does not. The provider pane shows one current model per line and spreads a gateway list across authors, instead of filling the screen with every Claude snapshot.
- **Turns no longer fail on a cost bookkeeping error.** When Codewhale could not
  settle its own usage record ("previous usage publication has not been
  acknowledged"), the whole turn failed and sub-agents were interrupted, even
  though the model had answered. The turn now continues, the receipt keeps the
  accounting error, and the status line says the cost is uncertain.
- **OrcaRouter offer:** no longer shown when Codewhale is in Simplified Chinese
  or your computer is set to mainland China, and its note now says the link is
  part of a referral campaign.

- **Cost line: a finished request is never "outcome unknown":** the cost
  line drops "request outcome unknown" (and "provider omitted usage") once
  the requests behind it have settled, even when another turn is still
  unpriced for a different reason, and a request that is still running now
  reads "request in progress" instead. A request that an exit or crash left
  unsettled still reads "request outcome unknown" after a restart.
- **Sub-agents in `codewhale exec`:** a sub-agent started from
  `codewhale exec` now runs. It used to stop before its first provider
  request with "child provider call has no captured accounting origin",
  because the exec session's accounting origin never reached the turn's
  tools, so a fan-out ran in one context instead.
- **IME candidate window under modals:** the hidden terminal cursor now
  follows the caret in `/config` search and its value editor, so the
  input-method candidate window can appear there instead of over the
  composer. Real Pinyin input on macOS and Windows is not yet confirmed.
  Thanks [@cmdcorp6534](https://github.com/cmdcorp6534) for the report
  (Refs #2323).
- **Fleet members:** a replayed member start now matches only within its own
  session, so two sessions that reuse an operation key no longer receive each
  other's agent.
- **Plugin stages created during a registry load are checked:** a plugin whose staged copy appears while the registry is loading now goes through the same restage lock, receipt and policy checks as any other stage instead of being left unstaged; invalid bytes are still refused and stay in the failure cache.
- **Host-provided model clients:** keep configured session isolation and
  approval deadlines when optional credential preflight fails.
- **Runtime SDK exports:** include the existing thread-scoped Git, snapshot,
  worktree and job-operation capabilities in the committed schema and types.
- **Plugin enablement revalidates its review:** enabling rechecks the staged
  snapshot and, under the existing state lock, refuses a changed review
  generation or trust receipt. The macOS stale-enable check passed (1/1);
  a separate Linux run reported 202 passed and one ignored on an earlier base
  with matching plugin files and lockfile. Snapshot checking is point-in-time;
  missing-stage recovery reuses the current receipt and policy. Filesystem
  race coverage and final-candidate native qualification remain open.
- **Plugin status and UI admission:** an enabled, trusted plugin whose reviewed
  runtime snapshot is missing or invalid now reports
  `runtime-snapshot-unavailable`. Both plugin UI metadata and assets require a
  declared DSH client; ordinary plugins cannot expose staged files through the
  client UI route. Missing snapshots recover only from receipt-matching
  canonical source; authenticated assets require an exact current grant.
  Native and Electron qualification remains open; existing modified snapshots
  require review.
- **DSH package-directory imports:** the existing offline reviewer uses npm's
  version-range parser with the pinned DeepSeek host's prerelease policy, and
  bare self-package exports resolve inside the selected package directory.
  Invalid or incompatible ranges and paths outside the reviewed package still
  refuse. Real published-plugin activation remains unqualified.
- **A local proxy that stops mid-session no longer strands the session (#7231):** the model, catalog, search, vision, finance, MCP-registry, profile and remote-control clients watch a loopback proxy port and go direct while it refuses connections, then resume proxying when it returns. Only a definite refusal from every resolved address changes the route; remote proxies, `NO_PROXY` matches, credentials and the existing precedence are unchanged. Set `CODEWHALE_LOCAL_PROXY_FALLBACK=0` to keep the old build-time snapshot.
- **Proxy diagnostic privacy ([#7233](https://github.com/codewhale-hq/codewhale/issues/7233)):** malformed MCP proxy warnings omit configured values; local-proxy log labels mask userinfo and omit URL paths, queries and fragments. Routing is unchanged. All 23 existing proxy tests passed on macOS; runtime log capture and other platforms remain unqualified. Thanks [@SparkofSpike](https://github.com/SparkofSpike) for the report.
- **Fork, undo and retry work after a workspace drift notice (#7234):** the history-boundary walks now treat a whole `<context_update>` envelope as engine-owned, so a session that received one can be cut at every saved turn. A person quoting a notice or a truncated envelope still counts as their own prompt.
- **Git writes land in the right workspace:** stage, unstage, discard, commit, push and branch take `?thread_id=` and run in that thread's recorded workspace, matching the read routes. Before, they always ran in the server's own folder, so a commit asked for a thread in another folder could land in the wrong tree.
- **ChatGPT sign-in no longer depends on the device clock (#7203):** identity- and access-token expiry and not-before times are checked against the issuer's clock, read from the `Date` header of the issuer's key response, with a 60-second tolerance; without that header the device clock is used as before. Time errors report how far the device clock is from the issuer's when the difference exceeds the tolerance. A token signed with a key missing from the first key download triggers one fresh download before verification fails, and a missing or malformed claim is named exactly. Signature, issuer, audience, subject, nonce, account and plan-scope checks remain exact. Thanks [@mickey1204](https://github.com/mickey1204) for the report.
- **Remaining long-blocking work moved off async callers (#6553):** route
  credential and certificate preflight, worktree creation, Runtime Chat relay
  and remote-control journal transactions, and the remaining session, branch,
  tree, skill, plugin and memory command I/O now run on the supervised blocking
  owner. Results are still awaited before state publication; sync APIs remain
  where sync callers still use them.
- **Frozen prices on DeepSeek endpoints:** published rates are captured for DeepSeek's root, `/v1`, `/beta` and Anthropic endpoint variants, and remain bound to the exact endpoint on replay. Other providers keep their existing pricing scopes; official credential aliases alone do not establish equivalent regional or plan prices. Request outcomes, missing provider usage, legacy usage and unverified corrections now have distinct cost explanations; saved receipts without a frozen quote remain unpriced.
- **Clipboard image persistence:** the existing confined writer handles relocated user state directly, without a second filesystem fallback that bypassed its protections and exceeded the blocking-call budget.
- **Case-sensitive model selection (#7214):** the provider picker restores the exact configured or wire model ID before trying case-insensitive compatibility matches. Thanks [@liuyy2](https://github.com/liuyy2) for the diagnosis and [@SparkofSpike](https://github.com/SparkofSpike) for the compatibility-preserving fix.
- **WeCom replies carry the API's error (#7208):** a rejected WeCom call now shows its `errcode` and message in the bridge reply instead of `[object Object]`. Thanks [@gaord](https://github.com/gaord).
- **WeCom streams survive the ten-minute expiry (#7210):** the bridge finalizes the current stream and opens a fresh one before WeCom stops accepting updates, and reopens once on a rejected update. Thanks [@gaord](https://github.com/gaord).
- **Non-English packs lose stale mode-jump and rail copy (#7225):** the sweep covers every non-English locale and a test pins it. Thanks [@asto18089](https://github.com/asto18089).
- **`image_analyze` accepts absolute paths inside the workspace (#7226):** POSIX and Windows spellings that resolve under the workspace are read instead of refused. Thanks [@asto18089](https://github.com/asto18089).
- **Sub-agent follow-ups report what happened (#7228):** a message to an existing successor says whether it was delivered without a resume, the focus view follows the actual recipient, and an undelivered follow-up keeps focus and shows the failure. Thanks [@asto18089](https://github.com/asto18089).
- **A long turn no longer ends at 64 model requests:** a turn that had recorded 64 provider usage receipts failed on the next one with "captured usage sink did not acknowledge its source", discarding the person's answer. The per-turn receipt cap is removed. Receipts keep recording exactly once; a sink refusal now retains the exact receipt for a later admitted flush and continues the turn, while owner-lock loss or thread mismatch still fails closed.
- **The `verify` tool names a callable surface (#7223):** its description taught the model to use the retired, hidden `run_verifiers` name; it now says to use the Run tool with `action="verifiers"`, and the retired-name guard test now covers `verify`'s description. Thanks [@asto18089](https://github.com/asto18089).
- **A home-directory workspace no longer refuses its own state (#7207):** a session started in the home directory treated it as a confined workspace, which broke the supported layout where `~/.codewhale` is a directory junction onto another volume (Windows `mklink /J`); only the home state directory is now exempt, and confinement for links elsewhere is unchanged. Thanks [@SparkofSpike](https://github.com/SparkofSpike).
- **The command palette keeps your draft (#7205):** picking a command that takes an argument, such as `/rename`, no longer discards what was in the composer; the draft is stashed so history search can recover it. Thanks [@Lstarsky0](https://github.com/Lstarsky0).
- **Old sessions restore with the topology checkpoint in place (#7229):** sessions saved by v0.9.10 to v0.9.12 that compacted with live sub-agents placed the agent-topology checkpoint at the end of the history, which left a tool-then-user message pair that strict Chat Completions templates reject with HTTP 400. Restore now moves the checkpoint to where current saves place it, deletes nothing, and a restore followed by a re-compaction no longer keeps a superseded duplicate. Thanks [@asto18089](https://github.com/asto18089).
- **`/patch-undo` undoes the turn you chose (#7216):** `POST /v1/threads/{id}/patch-undo` ignored `turn_id` and undid the latest turn instead, so a caller got a different turn than `/undo` removes for the same request. It now removes the named turn and every turn after it. `GET` previews the exact turns and the files that would be restored; sending them back as `expected_turn_ids` and `expected_paths` makes a changed selection answer `409 undo_selection_changed` before any file is touched. Clients should require the `thread_patch_undo_turn_id` capability before sending a selected turn, because older Engines ignore the field. Thanks [@soarkit](https://github.com/soarkit) for the report.
- **`grep_files` matches brace and nested-directory globs (#7215):** `include` patterns such as `*.{txt,md}` and `**/*.{txt,md}` no longer return an empty result with no error; they match the same files the equivalent separate globs do, at the root and in nested directories. Nested brace groups and long runs of `**/` are now bounded, so a hostile pattern can no longer expand to billions of patterns or hang the search ([#7254](https://github.com/codewhale-hq/Codewhale/pull/7254)). Thanks [@Lstarsky0](https://github.com/Lstarsky0).
- **Sub-agent write claims accept absolute in-workspace paths (#7227):** a write-capable sub-agent that spelled an in-workspace target as an absolute path was refused while the relative spelling succeeded. Absolute paths that resolve inside the claimed workspace are accepted; paths outside it, `..` traversal and symlinked ancestors that escape are refused exactly as before. Thanks [@asto18089](https://github.com/asto18089).
- **WeCom replies are split by UTF-8 bytes (#7209):** the WeCom bridge now caps each reply chunk at 3,800 bytes (`WECOM_MAX_REPLY_BYTES`) on code-point boundaries, so a long Chinese reply is no longer delivered silently truncated at WeCom's 4,096-byte limit. Callers that do not pass a byte cap keep their behavior. Thanks [@gaord](https://github.com/gaord).
- **`file_search` reports workspace-root paths (#7213):** a search scoped with `path` now returns matches the way `read` and `grep_files` resolve them, so reading a result opens the file that matched. A `path` naming one file and glob searches under a subdirectory are fixed too. Thanks [@Lstarsky0](https://github.com/Lstarsky0).
- **Sub-agent worktree isolation no longer adopts unrelated checkouts (#7224):** only the session anchor itself may adopt nested repositories; ancestors are probed for containment only, so a workspace a few levels below the home directory no longer fails with "Multiple git repositories found" over unrelated projects. Thanks [@asto18089](https://github.com/asto18089).
- **`fetch_url` no longer claims to be sandboxed (#7222):** its description now says it is an in-process HTTP client guarded by the network policy and the SSRF/DNS checks, and attributes the sandbox contrast to `exec_shell`. Thanks [@asto18089](https://github.com/asto18089).
- **Usage on long tool turns:** physical model-call receipts remain available after the 64th response without dropping earlier sources. A completed tool-only provider response uses its terminal stream event for accounting, while incomplete streams retain unknown coverage.


- **Retained browser connections follow their desktop owner:** authenticated runtime registration binds the browser endpoint and credential to its workspace; existing Core catalogs and connections retire a replaced registration before reuse.

- **`/new` waits for the Engine:** the terminal keeps the current session, transcript and draft until the exact session switch is acknowledged. A refused closure preserves them; a late acknowledgement can finish once while retaining input edited during the wait. Pending or uncertain switches pause new work and retain the existing scoped Stop controls.

- **Interactive command confirmations keep their stack headroom:** the existing interactive startup chain heap-pins its large futures instead of embedding their debug state machines in each caller.

- **Live MCP status includes runtime servers:** the existing pool snapshot now includes workspace-scoped dynamic servers, retaining static-name precedence and the same permission and connection checks.
- **Plugin reload confirms its workspace:** the status translation receives the required workspace value instead of producing an empty acknowledgement.

- **MCP credentials fail clearly:** missing or invalid required credential configuration stops before connection, stored OAuth discovery failures retain their cause, and reviewed-plugin errors redact credential details. Explicit reconnect still reloads saved credentials.
- **Desktop browser MCP stays with its workspace:** the paired desktop host registers its authenticated loopback server at runtime, late registrations refresh the tool catalog, and another workspace cannot inherit the connection. Recognizable obsolete global browser entries are ignored without rewriting user configuration.
- **Closing an empty delegated fleet avoids an unnecessary writer lock:** a session with no locally owned agent or worker records can close while another Codewhale process coordinates the workspace. Read-only or failed-admission state and sessions with owned records retain the existing coordination checks.

- Child, review and Auto usage keeps its captured session and route through late completion and persistence retries. Unreported usage stays unknown, cache writes and reasoning remain distinct, and cost calculations use the quote captured for the request.
- Interrupted children persist their continuation checkpoint and complete their workflow task instead of leaving it waiting on a worker whose execution already ended. Live approval waits retain their existing behavior.
- Session publication compares the document and crash checkpoint captured before work was queued. A delayed save refuses changed records without replacing newer history or clearing its checkpoint. Ordered completion retains real checkpoint acknowledgments, and native turn/control identity follows restores, undo and terminal saves. Legacy checkpoints require explicit recovery; canonical history recovery retains its original source and exact prepared generation.
- Damaged usage sidecars keep valid recovery data readable with incomplete coverage and no publication receipt. Known retirement, changed raw records and unsafe writes still refuse.
- Local control and ACP output serialize within the existing 8 MiB frame limit and stop a damaged or stalled output stream. Compatibility replies, events and relay stdout now share the 30-second write deadline; owner forwarding keeps its tighter 5 seconds. Standalone and attached ACP recover after complete invalid UTF-8 or oversized input frames, discard oversized tails through the real newline, and preserve cancellation, permissions and actual Core receipts.
- MCP composition records actual schema or description changes before the next request, so a conservative batch withdrawal re-pins the declared tool surface instead of failing the C5 prefix guard. Semantically unchanged runtime refreshes preserve the original serialized catalog and schema key order. The `execute_tools` description also explains that visual input needs a direct capture call because nested results do not deliver inline images to the model.
- Runtime SDK declarations for event, image and dynamic-tool messages are generated from the same Rust wire contracts. Output schemas retain required nullable fields while request defaults remain optional.
- Inference requests stop after uncertain delivery or an interrupted stream instead of silently sending another request. Automatic retries require an ordinary rate limit or a transient connection failure before dispatch. Redirects and HTTP protocol retries cannot bypass this policy; retained output and missing usage coverage remain visible. Terminal `exec` failures return exit 1; error categories no longer imply that repeating a saved command is safe.

- MCP calls inside `execute_tools` expose a single bare JSON result directly through `content`. Rich or annotated results retain their envelopes, and oversized results keep the original raw size and spill receipt.

- Session metadata reads stop at a bounded scan and report unreadable records without hiding healthy picker rows. Queued saves preserve durable renames, archive state and Runtime ownership under the session write lock; uncertain metadata refuses writes and cleanup. Persistence batches run off the async executor, and explicit placeholder-title renames retain their intent.

- Worker coordination serializes durable admissions across processes, preserves foreign workers and winning completion receipts, and fences stale checkpoints. Fleet restart reservations retain uncertain prior processes until exact teardown is confirmed; final output, usage and the receipt publish together without duplicate accounting on retry. Retained transcripts follow committed ownership.

- JSONPath projections bound path length, traversal steps and intermediate matches before cloning results. Direct fetches share the same parser and enforce one aggregate serialized-field budget; oversized selections refuse with narrower-selection guidance.

- Long tool output and diffs use bounded display windows and a byte-limited row cache. Retained details load verified byte ranges and label what search and copy include; explicit source copy keeps stored text with control-sequence cleanup. Oversized Unicode is shown safely without changing question answers; long answers retain their exact bytes in the existing owned output artifact before bounded model-context projection. New pager notices are translated across all 15 complete language packs.
- **Markdown character references:** ordinary prose renders valid references once, while inline code, plugin approval text and argv retain their literal values. Long URL punctuation stays linear to scan. Thanks [@Lstarsky0](https://github.com/Lstarsky0) for the report and original fix ([#7192](https://github.com/codewhale-hq/Codewhale/pull/7192)).
- Managed Fleet validates overlapping write roots with a component-sorted scan and deduplicates roots once. Large valid request bodies no longer spend quadratic CPU before admission; existing write-scope refusals and execution limits remain in force (#6554).
- MCP transports, connection pools and child Engines retain the owning host credential context for placeholders, headers, bearer tokens and OAuth setup. Missing injected values never fall back to process secrets. Reviewed plugins keep their captured environment authority, whose Debug output now masks values. Durable OAuth token custody and full subprocess isolation remain separate work (#5637).
- Python REPL drains stderr while code runs, retains at most 64 KiB of diagnostics and reports omitted bytes, so noisy code cannot block request completion (#6554).
- Saved tool results use bounded streaming inspection while preserving session ownership, digest and generation checks. Text refuses oversized lines or selections with byte-recovery guidance; verification also has explicit scan and cancellation limits (#6554).
- Telemetry bounds its pending event queue and disk-tail reads, keeps final flush admission available, and skips invalid UTF-8 records without discarding intact neighboring records. Existing opt-out and privacy ordering remain in force (#6554).
- Workflow history summaries retain large child totals without allocating one row per claimed child. Missing outcomes, usage and elapsed time remain unknown, including in the workbar (#6554). The independent terminal kit advances to unpublished 0.2.0 for its `u64` total API; registry-based TUI packaging waits for separately approved kit publication.
- Web build dependencies cap glob preprocessing and stop cancelled directory traversals through compatible, verified upstream backports. Raw dependency findings remain visible. Thanks [@isaacs](https://github.com/isaacs) for the [minimatch](https://github.com/isaacs/minimatch/commit/77a0f5c4b80bdc641c3c930a1d9edf5ad2db57f8) and [glob](https://github.com/isaacs/node-glob/commit/4682e8c9babee1b385202ede36389634e12076d7) fixes (#6560).
- Repeated requests no longer make `/undo` restore files from an older invocation. `/undo select` chooses a request range and shows checking, restoring and saving progress. Missing, ambiguous or stale restore points refuse before changing files. Esc–Esc continues to rewind only the conversation. Thanks [@luestr](https://github.com/luestr) for reporting [#6970](https://github.com/codewhale-hq/Codewhale/issues/6970).
- `web.run` refuses more than 64 operations across its command arrays before starting network work or changing its session cache (#6554).
- Skill discovery and audit marker reads stop at 512 KiB. Approved linked global skills still load; oversized, invalid and non-regular files produce visible refusals instead of unbounded reads (#6554).
- OpenSandbox caps successful responses at 8 MiB before parsing and limits remote error details to 4 KiB with terminal controls removed. Oversized responses fail explicitly. Remote execution cancellation remains a separate requirement (#6554).
- The WinGet manifest generator now selects the published x64 portable executable by exact name and records its checksum and Visual C++ dependency.
- The Windows setup uninstaller preserves a trailing separator in the current-user PATH and retains other settings stored in the CodeWhale registry key.
- Inline code in terminal replies preserves embedded backticks. Text after an unmatched delimiter keeps its normal styling. Thanks [@Lstarsky0](https://github.com/Lstarsky0). [#7185](https://github.com/codewhale-hq/Codewhale/pull/7185)
- Windows Ctrl+Break and terminal-close events now request the same bounded session checkpoint and persistence flush as Ctrl+C.
- When a keyless local Ollama route has no resolved chat model, retrying `/provider ollama` refreshes the catalog in the background. You can keep typing while the daemon responds. [#5848](https://github.com/codewhale-hq/Codewhale/issues/5848)
- Auto checks the served context window on an active keyless Ollama route when its default model still has an unverified limit. A later turn can use the running model’s window once Ollama has loaded it. [#5848](https://github.com/codewhale-hq/Codewhale/issues/5848)
- The bundled catalog recognizes the bare `deepseek-v4.1-flash` model ID. It reports a 1,000,000-token context window and a 384,000-token output ceiling. [#7183](https://github.com/codewhale-hq/Codewhale/pull/7183)
- After `/undo` restores files, Codewhale saves the conversation rewind before reporting completion. Pressing Esc twice and choosing an earlier request also saves that exact conversation boundary, even when two requests have identical text. The picker keeps workspace files as they are. Thanks [@luestr](https://github.com/luestr) for reporting [#6970](https://github.com/codewhale-hq/Codewhale/issues/6970).
- Feishu and Weixin persist each incoming message ID before handling it. Concurrent deliveries share one result. After a restart, a message with an uncertain outcome stays pending until the bridge can tell the user to check its status. Thanks [@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX) for the durability audit (#6555).

- Custom OpenAI-compatible routes now honor explicit output requests within the
  configured window and serving limits. A hosted model with the same name
  could previously truncate reasoning at 32,768 tokens. Thanks
  [@Gabriel-Degret](https://github.com/Gabriel-Degret) for reporting [#7179](https://github.com/codewhale-hq/Codewhale/issues/7179).
- Saving a user turn when the Engine adds its metadata preserves the journal entry and its place in history. Sessions with a fork keep the earlier branch intact. Thanks [@SparkofSpike](https://github.com/SparkofSpike). ([#7180](https://github.com/codewhale-hq/Codewhale/pull/7180))
- **Star keycaps stay intact in Markdown (#7176):** plain and escaped text
  preserve the full grapheme, and a keycap cannot open emphasis. The separate
  Windows Terminal font-fallback issue remains unqualified. Thanks
  [@SparkofSpike](https://github.com/SparkofSpike).
- **Codewhale runs from a HarmonyOS user directory (#7168):** on HarmonyOS hmdfs (the 2in1 `/storage/Users/currentUser` mount), which reports its own owner and a group-writable mode for every object and refuses `chmod` and advisory locks, a GUI start failed one feature at a time — the workspace lease, the owner control socket, then the OAuth credential directory. Private directories, the secret store and credential files now probe the mount once, keep the strict ownership check everywhere it can be expressed, and on a mount that cannot express ownership still enforce no-follow, single-link and atomic publication, with one warning naming what the mount reported. A filesystem without advisory locks serialises secret-store writes within the process instead of refusing; a held lock is still contention. Not observed here on a real HarmonyOS device. Thanks [@gaord](https://github.com/gaord).
- **Notes stop swallowing a backslash:** a transcript note is machine-generated and names paths, but it went through the markdown renderer, where CommonMark §2.4 reads a backslash before ASCII punctuation as an escape. A note naming `C:\Users\asus\.codewhale\setup_state.json` therefore printed as `C:\Users\asus.codewhale\setup_state.json` — a directory that does not exist, in the one line a user would copy to find the real one. Notes are now escaped where they are rendered. Fenced blocks, and lines carrying inline code or a table row, are passed through untouched, because the renderer already copies those verbatim and doubling a backslash inside one would print it doubled.
- **Setup state survives a second instance:** two running Codewhale windows share one home, and both rewrite `setup_state.json` when the provider or model changes. The replacing rename is now retried briefly when the destination is held open for a read — Windows refuses it outright while that handle lives — instead of surfacing a write the caller could have made. The failure message also carries the underlying I/O error instead of only the outer context, so the next occurrence is diagnosable.
- **`doctor` stops flagging a user's own temp-named logs:** the `stale_setup_temp_files` check matched any file whose name starts with `.tmp`, so scratch files such as `.tmp-build-release.log` made a clean home report as half-applied. It now matches the shape a staged write leaves when it never lands (`.tmpXXXXXX`, no extension).

- **Approval cards are translated in every locale (#7071):** the "Do you want to proceed?" question, the Why and Stop explanations on destructive actions, the Approve, Edit plan and Cancel choices on workflow plans, the Save row, the details pager's title and the card's impact lines (one sentence per tool category plus the Reads, Writes, Target, Connected app, Agent type and Primary input rows) came from English literals, or from Simplified Chinese only. They now use the shared message catalogs, so all 15 packs carry them. The 14 non-English translations were written without native-speaker review. Still English outside Simplified Chinese: a workflow plan's own impact lines and detail labels, and the delegated-authority rows.
- **Local vLLM models keep their own reasoning ladder (#7124):** a vLLM or SGLang route treated every model as low/medium/high and folded low and medium onto high. Reviewed model-template facts (`crates/config/src/local_reasoning.json`) now give Qwen3.8, Qwen3.6-35B-A3B, Ornith, GLM-5.3-Flash and DeepSeek-V4-Flash-Vision-Exp the controls their template accepts, and the effort picker offers exactly those tiers, so low stays low and medium stays medium where the model has them. Unreviewed models are unchanged. Not yet observed against a real vLLM or SGLang server. Thanks [@gannp](https://github.com/gannp).
- **`/undo`, retry and fork-at-turn work on large and attachment-heavy conversations again (#7147):** a fork was measured by the shape it is stored in (a saved session repeats its conversation while it carries a journal, so the file can be twice the history) against the 8 MiB bound the reader judges by what the conversation carries, so a conversation the runtime kept opening and extending could still refuse `/undo` with "full history exceeds byte transport bound". The saved-history boundary also counted MCP-server notices, shell-completion handoffs, the deferred-toolbox snapshot and `<image>` attachment tags as prompts you typed, so a conversation that had received one refused with "Cannot identify an exact saved-history boundary". Both now use what the conversation carries. Thanks [@gaord](https://github.com/gaord).
- Table cells retain code, bold text and clickable links when they wrap. Inline code that fits its cell keeps its indentation and any space-only content. Thanks [@Lstarsky0](https://github.com/Lstarsky0). [#7181](https://github.com/codewhale-hq/Codewhale/pull/7181) · [#7184](https://github.com/codewhale-hq/Codewhale/pull/7184)
- **Markdown shows what was written:** a paragraph nested under a list item keeps its indent (#7146), `~~~` fences render as code blocks and keep backtick lines inside them as code (#7156), asterisks that do not open emphasis (`5 * 60 * 60`, `*args`) stay literal (#7157), a bare URL ends at full-width punctuation such as `。` and `）` instead of swallowing it (#7158), a link whose target has its own parentheses (`…/wiki/Rust_(programming_language)`) keeps its closing `)` (#7170), and inline code and links inside bold, italic or strikethrough render as code and links instead of their raw backticks and brackets (#7171). Thanks [@Lstarsky0](https://github.com/Lstarsky0).
- **Fleet changes no longer put a stray English status in the footer (#7152):** the engine's "Fleet roster refreshed for subsequent turns" arrived after the change's own receipt, stayed for seconds, took over the footer, pushed the Shift+Tab hint off the row and stayed English in every locale. `/config stream_chunk_timeout_secs` no longer leaves the engine's "Stream chunk timeout set to …" status in the footer after its own note either (#7169). Thanks [@Lstarsky0](https://github.com/Lstarsky0).
- **Simplified Chinese uses one form per term (#7150):** the pack addresses you as 你 throughout (the telemetry notice mixed 你 and 您), says 提供商 for provider and token for usage, and drops two stray spaces after full-width punctuation. Thanks [@luochen211](https://github.com/luochen211).
- **A turn can no longer wedge forever after a tool returns (#6184):** the heartbeat's tool phase carried no bound, on the assumption that per-tool timeouts covered it. They cover a *running* tool, not the engine's own work after a result comes back, so that window had no owner: the in-app watchdog deferred to the engine because the engine still looked like the owner, and the engine watchdog only reported. A real turn sat there for 56 minutes, produced no stall record and never cancelled. The tool phase now has a ceiling, and a watchdog report cancels the turn so it ends with a stated reason instead of hanging.
- **A restored conversation can be undone again:** a saved document keeps each turn's `<turn_meta>` envelope before the prompt while a thread rebuilt from its turn records keeps it after, and only the leading shape was stripped before comparing the two. Every record-side prompt was therefore longer than its transcript twin, so the exact-boundary search never matched and `/undo` on a resumed thread refused with "Cannot identify an exact saved-history boundary" instead of answering. Both shapes are now stripped, so the comparison sees the prompt text alone.
- **MCP servers that reject the modern probe now fall back to the legacy handshake:** a server answering `server/discover` with HTTP 400 and a JSON-RPC error (for example `-32600 Unsupported protocol version`) was treated as a hard failure instead of evidence that it speaks the older handshake, so such a server could not connect at all. Codewhale now reads a parsed JSON-RPC error on the probe as a transport refusal and negotiates the legacy `initialize` handshake, which is what a server that clearly answered in JSON-RPC means. Reproduced against `mcp.deepwiki.com` (three tools after the fix); Linear is unaffected.
- **MCP servers reject requests that carried two framing headers:** Codewhale sent every Streamable HTTP request with a duplicated `Accept` and `Content-Type`, because the extension host forwarded the SDK's headers and the Rust send path added them again. A server that validates those headers answered `415`, which Codewhale read as "this endpoint is not Streamable HTTP" and answered by switching to the deprecated SSE transport; servers that refuse `GET` then returned `405` and the connection failed with only `SSE error: Non-200 status code (405)`. Linear was unreachable this way. The send path now collapses the framing headers to one value each. Verified against Linear: discovery, tool listing (77 tools) and connection succeed.
- **One context window from planning to compaction (#7133):** the window a route resolves (from provider facts, your configuration or a fallback) and where it came from now travel together. Turn planning, automatic compaction, tool-output sizing, output caps, child agents, the context inspector and the model picker all use the same window. Previously a custom model with no context metadata was sent with a 128K fallback while compaction planned against 1M. A model switch or re-sync that keeps the same model and limits keeps that window. On resume, `/context` shows the last Auto route’s saved window and its source. Each new turn resolves its own window from current settings and provider facts. After a model switch, the `/preview-request` body hash includes the compaction setting the new route will send. The `/context report` command identifies the Engine as the source of both its bundled constitution and the session relay template. The original Windows report has not been reproduced.
- **Session saves no longer fail silently (#7095):** if the session store has stopped, a checkpoint or reset save now reports the failure in the status line instead of being dropped with only a log line.
- **Saves keep your recovery checkpoint (#7095):** a finished turn is saved even when a newer in-progress checkpoint arrives at the same time, and a `/clear` or `/new` reset no longer drops its own snapshot when saves queue up. If the reset snapshot cannot be built or written, the previous recovery checkpoint is kept and the save failure is shown in the transcript and status line instead. Retrying an interrupted session deletion finishes it without removing the shared checkpoint an older Codewhale may still be writing. These fixes do not yet reproduce the original report.
- **Context inspector shows the real compaction trigger (#7133):** `/context` uses the current route's effective threshold, including when it is zero. When automatic compaction is off, it says so, and the Work rail points to manual `/compact`.
- **`doctor --probe-local` changes nothing (#7115):** when a configured route rules out local Ollama, the check skips credential inspection. Otherwise it reads credentials without migrating the legacy secret store; `exec` keeps its normal resolver.
- **Blockquotes keep their rail when wrapped (#7144):** every wrapped row of a blockquote keeps the quote rail, and copying a selection still leaves the rail out. Thanks [@Lstarsky0](https://github.com/Lstarsky0).
- **Localized activity and file receipts:** grouped tool activity, file counts, patch outcomes and tool status use the shared 15-language catalog. Language changes refresh cached summaries; filenames, diffs and execution receipts keep their original data.
- **Automatic compaction stays off when disabled:** preflight and provider context-overflow recovery preserve the conversation and report the setting instead of forcing a summary. Manual compaction remains available, and a rejected recovery request retains its actual cause in both paths. (#7142)

- **VS Code packaging security:** use patched MSAL Node in the extension packager, addressing [GHSA-xcx6-jx8p-x3h5](https://github.com/AzureAD/microsoft-authentication-library-for-js/security/advisories/GHSA-xcx6-jx8p-x3h5).

- **Compaction preserves task state:** a summary that is empty, a placeholder or only leaked reasoning tags (as local models sometimes return) no longer replaces your history. The recent tail is chosen by token budget on whole tool exchanges, the older span and any earlier checkpoint are summarized, and the original history is saved before the swap. Context budgeting learns from provider-reported usage within a turn and reports repeated rapid refills instead of looping. (#7133)

- **Vim Normal mode works on every terminal:** with `composer_vim_mode = "vim"`, Normal-mode keys no longer land in the draft as text on Windows terminals or on any terminal that does not report bracketed paste (everything except ghostty, iTerm, WezTerm and Apple Terminal, tmux and VS Code's terminal included). A held key now reaches Normal mode, shifted keys such as `G` move instead of typing, and `k` history recall repaints at once. Keys that arrive in one burst are still taken as a paste. (#7126, #7130) Thanks [@Lstarsky0](https://github.com/Lstarsky0).
- **Remote-control start failures stay visible:** a refused or failed `/rc` start now leaves the controller in the Failed state with its reason, logs a redacted line, and keeps `/rc status` in the footer after the toast expires instead of reporting "off". (#7127, #7120) Thanks [@laozidabo](https://github.com/laozidabo).
- **`/undo` follows your language:** what `/undo` reports (the request it undid, each file it restored, what it left in place) now comes from the locale catalog in all 15 complete packs instead of English text in the code; English output is unchanged. If a localized report cannot be built, the restore still syncs with the Engine and an English report is shown. (#7121, part of #7071) Thanks [@Aboysky](https://github.com/Aboysky).
- **TSX files get TSX diagnostics:** the language server now opens `.tsx` documents as `typescriptreact`, so valid JSX is no longer reported as a TypeScript syntax error. (#7140) Thanks [@Ricardo-M-L](https://github.com/Ricardo-M-L).
- **Work stays with the session that was saved (#7118):** saving, forking, renaming and rewinding a conversation now publish only the Work (To-do) state that belongs to the session just saved, and a newer update stays pending instead of being overwritten. A rewind that applied but could not be saved says so and puts the retry or replacement prompt where you can copy it. Tasks missing from `/task list` while the tracker shows them are not explained by this change.
- **Interrupted session hint stays visible (#7095):** when a plain `codewhale` launch finds a session whose turn never finished, the "Run `codewhale --continue` to resume it" hint now appears in the TUI's status line instead of being printed to the terminal just before the TUI covered it.
- **Interrupted sessions are kept and listed (#7095):** crash checkpoints are no longer deleted after 24 hours. The resume picker shows a session that exists only as a checkpoint, labelled Interrupted, `--resume <id-prefix>` finds it, and `codewhale sessions` lists it with an `interrupted` mark. A newer checkpoint is promoted into its saved session only under the session lease, and only for the same workspace. Retained checkpoints are not yet capped in number.
- **Resume an interrupted reply (#7095).** Escape preserves the visible partial reply. On SIGINT, SIGTERM or SIGHUP the terminal has up to two seconds to save the active turn and flush pending writes. A second signal exits immediately. On Ubuntu, killing the process after its regular checkpoint preserved the visible text through that checkpoint. On resume, the transcript marks the partial reply interrupted, and `/copy` returns the last completed answer. Thanks [@laozidabo](https://github.com/laozidabo) for the signal handling in [#7122](https://github.com/codewhale-hq/Codewhale/pull/7122).
- **Remote control works again:** `codewhale rc` (`/rc`) can attach to the hosted control plane for web Chat again. The control plane had only accepted the retired 0.9.13 runtime identity, so every 0.10.x Engine was refused with `runner_runtime_identity_unavailable`; it now accepts the exact released runtime identity (commit, image and digest) and fails closed when they are not configured.
- **MCP compatibility fixes:** older servers that answer the discovery probe with an error or an unrelated result now connect through the legacy handshake instead of being refused after the probe. A server that rejects sign-in reports its real 401 and the `/mcp login` hint rather than the probe's "method not found". A stale OAuth token is refreshed once when the probe itself is rejected. A server whose command cannot start now says why (for example, command not found) instead of a generic broker refusal.
- **Image-heavy session recovery:** ordinary image reads use a 256 KiB delivery budget. Requests measure serialized bytes; over the local budget, older images are omitted from the outbound copy first, with receipts. An initial HTTP 413 is retried exactly once without image attachments, each replaced by an omission note. Saved images and executed tool actions remain intact.
- **Composer history honors `CODEWHALE_HOME`:** with `CODEWHALE_HOME` set, prompt history reads and writes `$CODEWHALE_HOME/composer_history.jsonl` instead of sharing `~/.codewhale` across isolated homes; an invalid `CODEWHALE_HOME` keeps no history rather than falling back to your real home. (#7069)
- **Slow tools are not reported missing:** a tool whose `--version` probe is still running at its 3-second deadline (for example the `cargo` rustup shim on a busy machine) now counts as installed instead of being cached as missing for the rest of the session.
- **Telegram recovery:** prompts and their initiating identity are durable before the polling cursor advances. Restart recovery reuses the original Engine operation, questions preserve human ownership, and uncertain final replies remain available through `/status` without an automatic resend.
- Long drafts now show a localized external-editor hint when the actual composer
  viewport clips their text. The hint uses the shared F4 binding and preserves
  queue, running-turn, history, and menu hints (#7049). Thanks @Lstarsky0.
- Archived context markdown now uses the active theme's palette when rendered
  in the transcript, preventing unreadable dark text on dark backgrounds (#7043).
  Thanks @Statter.
- Plan-to-Work handoff now names the seeded To-do item in a localized reminder
  to keep it on the list and complete it after the plan (#7068).
- Localized question footers, approval and plan-handoff chrome, tool waiting
  status, and /color receipts use the shared locale packs (#7071).
- Clearing a conversation with no goal no longer shows a misleading "Goal cleared."
  receipt. Clearing an existing or configured goal still reports it (#7089).
  Thanks @Lstarsky0.
- A fatal engine error no longer turns on offline queueing by itself. When the
  error came from a step that never starts a turn (a finished background
  shell, a goal continuation or a child completion that cannot resolve its
  route), every later message used to be queued behind it; it is now sent
  normally. An environment-only authentication failure still reopens provider
  setup and queues until you fix it (#6561).
- `codewhale --provider <name> resume <id>` now moves the saved session to the
  named provider, as `exec --resume` already did, so a session whose provider
  table was deleted can be reopened on a provider you still have. It takes
  that provider's default model unless `--model` is also given. Without
  `--provider` the resume still refuses rather than fall back, and the refusal,
  now also on the `codewhale resume` and `fork` mount path, names this command
  beside `codewhale sessions export <id>` (#6996). Thanks @luestr.
- The model's skills index now says when it shortens skill descriptions.
  When a description hits the 400-char row cap, or rows are cut to fit the
  context budget, the index ends with "descriptions shortened for N of M
  skills" and points to `load_skill` with `name="list"` for the full text;
  `/context report` and `/context json` show the same count on the skills entry.
  `/skills inspect` now
  flags a description by the same rule the index uses (#7073).
- A shell command that spans several lines (a heredoc, a loop, an `&&` chain
  split across lines) now shows those lines on its Live card while it runs and
  after it succeeds, within the card's usual line limit, instead of only the
  first line. Transcript shows the whole command. Single-line cards are
  unchanged (#6436, #7082).
- `codewhale review` no longer accepts leaked tool-call markup as a review: a
  pass whose reply is a DeepSeek DSML (or other) tool-call wrapper outside code
  now fails as incomplete, with no tally and nothing posted (#7072). Reviews no
  longer have fixed per-risk output caps (a Low-risk review used to get 4,000
  tokens, which a reasoning pass could spend entirely on thinking): every pass
  may use the route's own output limit, and the step, tool and money budgets
  still stop a review early as a named partial review rather than truncating
  it. The `review` tool bounds its reasoning level to leave room for the review,
  and an exhausted pass reports the allowance and reserve actually sent and
  says "cut off" when visible text came back (#7067).
- A delegated agent still marked running that has reported no progress for 10
  minutes no longer holds its parent turn open: the turn's stall watchdogs can
  recover again, and the stall record names the agent. A child's running time
  stays unlimited; only silence counts (#6184).
- Code blocks inside reasoning cells now take their syntax colours from the
  active theme instead of the terminal's detected light or dark mode, so a dark
  theme such as Shoreline in a light-profile terminal no longer paints
  near-black code on its dark reasoning surface. The pager and clipboard copies
  still follow terminal detection (#7043).
- `/balance` and the balance status chip work on the default DeepSeek route
  again. The balance request now goes to the DeepSeek API root instead of the
  `/beta` inference path, which failed with "Could not fetch DeepSeek account
  balance". A failed balance request now names its reason, such as HTTP 401
  Unauthorized (#7055).
- An `AGENTS.md` or global instruction file over 100 KiB is no longer
  skipped (which could let a sibling file load in its place): Codewhale loads
  its first 100 KiB, ends it with a marker giving the bytes omitted, and names
  the file in `/context report`. The shared 48 KiB instruction budget still
  applies after that, and the marker it leaves when it drops broader scopes
  now gives the bytes dropped and the total (#6526).
- `write` over an existing file now says when it kept that file's CRLF or LF
  line endings, so the agent no longer reports a line-ending conversion that
  did not happen (#7070).
- The To-do that a Plan-to-Work handoff seeds is now titled with the plan's
  first non-heading line outside code fences, without list or emphasis
  markdown, instead of the whole plan run together
  (#7068).
- Right-click "Open in editor" on a transcript cell now also offers a bare
  workspace file path with no line number, opening it at line 1 (#2342).
- Composer history is no longer rewritten from a partial read: when the
  history file cannot be read, new entries are not saved over it and a
  warning is logged. An empty declarative workflow is refused ("workflow must
  contain at least one node") instead of succeeding with no work (#6559).
- A `SKILL.md` that is not a regular file is reported as a skill load warning
  instead of being read, so a FIFO in a skills directory can no longer stall
  discovery (#6554).
- `app-server`: a turn whose `response_start` could not be written to stdio
  is now interrupted instead of running on with nothing able to stop it
  (#6558).
- Session saves no longer fail with "Fleet artifact path must stay within the
  workspace" when the Codewhale state root is a symlink or Windows junction to
  another volume: the state root is resolved before session-side state is
  opened. Thanks [@SparkofSpike](https://github.com/SparkofSpike). (#7097)
- **Dollar signs stay dollar signs:** `$5 a month`, `10$ per year` and
  `PATH=$HOME/bin:$PATH` no longer start inline math that swallows the text up
  to the next `$`.
- **Math with non-ASCII text no longer crashes the TUI:** a reply with
  `\text{如果}` or Greek letters inside `\begin{cases}` or `\begin{aligned}` used
  to panic, and the saved reply panicked again on `--continue`. Escaped
  characters (`\%`, `\{`, `\$`) and delimiters such as `\left\{` now render.
- **Markdown tables, rules, images and tabs:** table columns size to their
  content instead of taking equal shares; `<br>` in a table cell breaks the
  line; `- - -` and `* * *` are rules, not bullets; images render as their alt
  text; and tabs in replies and sent messages expand, so Go and Makefile code
  keeps its indentation.
- **The read tool opens text that starts with "BM":** a note beginning "BM25
  is..." came back as "[Image omitted...]". A file is treated as a bitmap only
  when its header is valid.
- **The launch card keeps the folder you are in:** on a narrow pane its path
  drops to the folder name before it clips, and `/context` keeps the end of the
  workspace path instead of its root.
- **A narrow rail keeps urgent notices:** warnings and errors are cut to fit
  instead of vanishing when their first clause does not fit.
- **Truer status text:** "Model set to" appears only when the model changes, so
  `/effort high` shows its own message; `/status` shows an unpriced session's
  cost as unknown instead of `$0.0000`; and `/cache` no longer prints
  `Σ hit: 0` for routes that report no cache tokens.
- **Compaction never drops history to fit:** when a complete summary cannot fit
  the context window, the pass fails and your history stays, instead of
  retrying with older messages silently left out.
- **`/diff` keeps its place on resize:** resizing the terminal no longer jumps
  the pager and its search match back to an earlier line. (#7087)
- **First downloads for `npx` and `uvx` MCP servers:** a stdio server started
  through `npx`, `pnpx`, `bunx` or `uvx` with no `connect_timeout` of its own
  now gets at least 120 seconds to connect, so a recommended server such as
  Playwright no longer fails its first `/mcp add` on a cold download.
- **The Linux extension host falls back to Node when Bun cannot run in the
  sandbox:** a Bun that is a shim or script (asdf's, for example) now triggers
  the `runtime = "auto"` fallback instead of failing the start.
- **Shell jobs hold their worktree (Runtime API):** removing a managed worktree
  while one of its tracked shell jobs runs is refused with 409
  `worktree_busy`, and the folder stays until the job ends.
- **The installer reuses an identical download:** `codew` is not downloaded
  again when its manifest digest matches `codewhale`'s. (#7102)
- **The zsh missing-key hint reads as guidance:** the first-run hint no longer
  looks like a shell error.
- **Website:** recovered warm paper, clear-blue actions and original drawn water accents; added Computer Use and automatically refreshed terminal/plugin release links; shortened copy, clarified contribution paths and checked setup guidance against published versions.

- **Edit tool:** when an edit only matches after quote, dash or full-width normalization, the rest of the touched line keeps its original characters instead of being rewritten (`：１００（）` no longer becomes `:100()`), and two adjacent fuzzy edits no longer overlap ([#7257](https://github.com/codewhale-hq/Codewhale/pull/7257)). Thanks [@Lstarsky0](https://github.com/Lstarsky0).

- **File mentions:** an `@` mention typed straight after Chinese or Japanese text, such as `请看@src/main.rs`, now attaches the file, completes with Tab and shows its chip, and full-width closing punctuation after a mention is no longer read as part of the file name; mentioning two line ranges of one file attaches both instead of dropping the second ([#7258](https://github.com/codewhale-hq/Codewhale/pull/7258), [#7259](https://github.com/codewhale-hq/Codewhale/pull/7259)). Thanks [@Lstarsky0](https://github.com/Lstarsky0).

- **Footer context meter:** after `/load`, resume, `/branch` or a fork, the context percentage shows the restored conversation instead of the size of the one you left ([#7256](https://github.com/codewhale-hq/Codewhale/pull/7256)). Thanks [@Lstarsky0](https://github.com/Lstarsky0).

- **Custom commands:** a custom slash command now runs when its arguments follow a full-width space or start on a new line, instead of being reported as unknown ([#7260](https://github.com/codewhale-hq/Codewhale/pull/7260)). Thanks [@Lstarsky0](https://github.com/Lstarsky0).

- **/config:** the detail pane lines its values up in one column in every language, including locales with long or full-width labels such as Ukrainian and Chinese ([#7267](https://github.com/codewhale-hq/Codewhale/pull/7267)). Thanks [@Lstarsky0](https://github.com/Lstarsky0).

- **Recovery safeguards:** workflows reject results that cannot yet exist, implicit session storage refuses an unresolved home, and future-dated provider catalogs cannot stay fresh indefinitely.

- **A provider timeout no longer reads "after 0ns":** a timed-out request used to report `Request timed out after 0ns`, which looked like a zero-length budget and hid the real failure. The retry loops now measure the elapsed time per attempt, and where it is unknown the message says so instead of printing a made-up duration ([#7253](https://github.com/codewhale-hq/Codewhale/pull/7253)). Thanks [@gaord](https://github.com/gaord).

- **A failed send keeps what you typed since:** when a message fails to send after you have started a new draft, the failed message is stashed rather than written over the draft, so it stays recoverable ([#7255](https://github.com/codewhale-hq/Codewhale/pull/7255)). Thanks [@Lstarsky0](https://github.com/Lstarsky0).

- **Windows: plugins enable again on a finalized runtime root.** The sandboxed plugin host adds its own AppContainer read and execute grant to the finalized plugin root, and Windows stored the root's inheriting read/execute entry as more than one entry; both made enabling refuse. The root now carries one non-inheriting entry, the verifier still requires a protected owner-only DACL with nothing above read and execute, and the refusal names the underlying check. Fleet ledger compaction is no longer blocked by a live appender, and a blocked checkpoint inspection is reported as such instead of clearing save health. The Windows suite has not been shown green for this change, so this is not a Windows qualification.
- **ACP tool cards settle when an external agent finishes them:** a tool call reported by an external agent over ACP no longer stays pinned as pending after it completes — the completion update now matches the external agent's own tool call id, so the card closes with its status and result.
- **ACP sessions no longer run `shell_env` hooks:** shell calls inside an ACP-driven session no longer launch operator-configured `shell_env` hook processes, matching the documented rule that the ACP surface fires no hooks. Terminal, desktop, and runtime API sessions still run them.
- **Mobile reconnects no longer invalidate each other's stream tickets:** refreshing a mobile stream ticket no longer replaces a ticket another in-flight reconnect still holds — a mobile session keeps up to 32 pending tickets like the web client instead of a single slot, so rapid reconnects stop flickering between connected and expired.
- **LSP HTTP responses declare their position base:** `/v1/diagnostics`, `/v1/definition`, `/v1/references` and `/v1/symbols` responses now carry `position_base` (`1` for the normalized diagnostics items, `0` for the raw LSP ranges in the semantic operations) so a client no longer has to guess that 1-based inputs come back as 0-based positions.
- **Auto-Review no longer holds the read-only deferred tools for explicit review:** `load_skill`, `tool_search`, `handle_read` and `retrieve_tool_result` were missing from the tool-category table, so Auto-Review treated them as unclassified and routed every call to the reviewer — in Web sessions that blocked read-only skill loads and deferred-tool discovery and retrieval. They now classify as read-only and run without a prompt. (#7372)

- **Parallel tool calls without ids no longer fail the turn on a non-streaming reply:** when a provider, or a gateway in front of it, answered a non-streaming `chat/completions` request with several tool calls that carried no `id`, every call was given the same placeholder id and the whole response was then rejected for a duplicate pairing, failing the turn. Each call now gets its own fallback id, matching streaming replies.
- **Plugin conversion names the pnpm dependency limitation instead of dropping it:** importing a source that links `node_modules` dependencies to directories (the pnpm layout) now refuses with a named explanation instead of silently omitting the linked packages from the converted bundle. Links to files inside `node_modules` (`.bin` shims) are still skipped harmlessly.
- **External-agent tool receipts keep the reported line number:** a location an external agent attaches to a tool call is recorded as `{ path, line }` (line is optional, 1-based as ACP declares) instead of only the path, so a client can jump to the touched line.

### Security

- **`tool_launcher` in a user config is refused by every command:** `codewhale model resolve`, `codewhale config`, the other CLI subcommands and the desktop's config and secrets calls now stop with the same error the Engine gives when `config.toml` sets `tool_launcher` at the top level or in a profile, instead of loading the file and exiting 0. The key is still read only from the managed configuration. (CW-8021)
- **Provider keys next to CJK text:** secret redaction now masks a provider key written beside Chinese text or full-width punctuation, and no longer masks the Chinese text after it. Thanks [@luochen211](https://github.com/luochen211) (#7318).
- **Deny rules and rebound command words:** a command `deny` rule now also holds against a command word rebound with `hash`, alias values expanded in later code, a leading `=cmd` word, and operands run through `parallel`, `chpst` and `screen`. Thanks [@luochen211](https://github.com/luochen211) (#7321).
- **Deny rules and launcher programs:** Command `deny` rules now also match commands run through additional launcher programs, shell dialects, `--` separators, and launcher subcommands, while the configuration docs clarify that `deny` rules match command lines rather than interpreters or remote/container execution and that the sandbox is the real containment control.
- **Remote pairing HTTP sessions (CW-8093):** block paired devices from overriding turn posture, model, or tool surface and close open thread SSE streams immediately with non-retryable stream.end on revocation, archive/delete, plugin withdrawal, or expiry.
- **Plugin install symlink and reparse guard (Windows):** Plugin install on Windows refuses a source folder that contains a junction or another reparse point, as it already refused symbolic links.
- **Tool deny rules across scheduled work:** tasks, automations, delayed messages and the threads that run them now keep the tool deny rules of the session that created them; older versions refuse such records instead of running them without those rules.
- **Project MCP approvals:** Project `.codewhale/mcp.json` servers now load only after you approve the file's exact contents with `/mcp review` and `/mcp approve <digest>`, as project hooks do. A changed file loads none of its servers until it is approved again, and existing project files must be approved once after upgrading.
- **Extension service approvals:** plugin service acts use the session permission gate and retain their approved or refused act records when a tool call fails. Closing a call seals its broker-act record so a late approval cannot authorize an unrecorded act. Ordinary nested-call receipts may still show an in-flight outcome when cancellation ends the call early.
- **Extension workspace confinement:** plugin workspace file reads, listings, and overlay writes now verify pinned ancestors and non-linked targets at the point of use without letting session trust flags escape the workspace, reject Windows alternate data streams and 8.3 short-name aliases for protected metadata directories, and check caller deny rules for git review queries before requesting approval. (CW-8056)
- **Delayed-message workspaces and shell stdin approvals:** `send_later` `schedule` now keeps its workspace inside the session's reachable paths instead of accepting an arbitrary directory, and `send_later` approval prompts show the requested workspace; session shell grants now match exact inputs when `stdin` (`stdin`, `input`, `data`) is supplied instead of reusing a command-only grant across different `stdin`.
- **Sub-agent approvals and worktree isolation:** a child sub-agent's built-in verification calls now ask the same approval as the main session, a read-only agent started with `workspace_policy: "worktree"` shows the approval card, and a sub-agent worktree is refused when its root or nested adoption path passes through a symlink.
- **OCR image signature check:** `image_ocr` and the OCR branch of `read_file` now refuse files without a PNG, JPEG, TIFF, BMP, GIF, or WebP signature before any OCR backend runs, and run `tesseract` in an empty temporary working directory.
- **Release download transport checks:** self-update, `npm` postinstall, and `install.sh` downloads now enforce HTTPS (with TLS 1.2+ in `install.sh`), restrict redirects and download URLs to trusted release hosts or explicitly configured `CODEWHALE_RELEASE_BASE_URL` / `CODEWHALE_UPDATE_ALLOWED_HOSTS` hosts, and redact URL credentials from download errors and logs.
- **Repository-isolated git calls:** project init, Fleet profile drafting, sub-agent worktree setup and delivery checkpoints (no longer commit-signed), repository-origin lookups, and Runtime worktree provisioning now use `Git::workspace_command` with repository hooks, fsmonitor, and filter drivers neutralized while keeping user global filters working, and `Git::status_command` delegates to `Git::workspace_command`.
- **Website maintainer and cron secrets:** the manual cron trigger is rate limited, admin sign-in and the cron secret require a 32 to 512 character secret with at least 8 distinct characters that is not a repeated pattern, and changing the maintainer token signs out existing admin sessions.
- **Skill and plugin installs:** skill and plugin installs now enforce the uncompressed size cap on the whole decompressed archive, and reject archive entries with names longer than 4096 bytes.
- **Built-in execution rules:** a `Bash` deny rule now also blocks built-in test and verifier runs (`Run` / `run_tests` / `run_verifiers`), `workflow` runs with `verify: true`, and delayed-message scheduling (`send_later` `schedule`) while keeping task reads, status checks, management actions, and the bounded verifier's own default verification runs working.
- **Plugin service hardening (terminals, remote pairing, network):** plugin background terminal sessions enforce the per-plugin cap inside the shared session registry after approval waits and close when the plugin owner is revoked or disabled (CW-8051); plugin remote pairing and status serve reviewed plugins only, refuse child-agent and stale requests, validate pairing labels and one-time loopback redemption through host secrets, and keep `remote` in the refused Cordis service and inspect catalogs (CW-8000); plugin network credentials are bound to a single `https` origin per plugin build in a private credential file, check live session posture and destination guards before egress, serialize first-send confirmation per site through `plugin_network_send`, and scrub returned URLs, headers and bodies before returning to plugins (CW-7979).
- **Network guard and portable config bundles:** `/network allow` now admits a local or private address only for `fetch_url`, `web.run`, and `config import` when the host is a `localhost` name (resolving to loopback only) or a local/private IP literal you typed and explicitly allowed (with IPv6 `deny` rules matching across bracketed and uncompressed spellings and wildcard rules never matching IP literals); domain names resolving to private addresses, skill and plugin installs, extension-host requests, and all cloud metadata forms (including `64:ff9b:1::/48` and `::ffff:0:0:0/96` embedded addresses) plus `0.0.0.0/8` stay refused on every hop. `codewhale config import <url>` now validates every redirect hop and refuses cross-host redirects to visibly local hosts, and portable config bundles reject on import and omit on export visibly local `network.allow` entries (including `localhost` names, local-domain wildcards such as `.localdomain` and `*.localhost`, and local IP literals).
- **Git status reads:** `codewhale review`, the `git` tool (`status` action), `@git` mentions, the file picker, the GitHub close check, and Runtime API status routes now share `Git::status_command` with repository-scoped filter neutralization and `--ignore-submodules=dirty` (global filters such as Git LFS keep working, while dirty submodule contents no longer show in status reads and submodules hidden with `ignore = all` show when their commit changes).
- **Python REPL & RLM sandbox:** the Python kernels behind `rlm` and inline `repl` fences now start through the same sandboxed launcher as `code_execution`, so the session's sandbox policy, network setting and external sandbox backend apply to them, and the kernel bootstrap moves empty/current-directory `sys.path` entries behind the standard library. A kernel receives its input over stdin instead of a temp file, runs in the workspace, and is dropped whenever the sandbox policy changes (an `rlm` context opened under another policy must be opened again); `rlm` status no longer reports `context_path`.
- **Chat bridges thread ownership:** Chat bridges now list and resume only the threads the chat itself created: `/threads` shows owned threads, `/resume` refuses any other thread id with one fixed message, and `/new` always starts a new thread. In an existing thread map each chat keeps only the thread it is bound to, so threads it created earlier and left are no longer listed or resumable; a thread that several chats already pointed at is usable from none of them (send `/new`). Review `thread-map.json` after upgrading.
- **Document conversion, speech output, and workspace Fleet rosters:** `pandoc_convert` and `speech` now replace their output path atomically instead of writing through a symbolic link; `pandoc_convert` rejects unknown input fields, and its write-scope checks follow `output_path`; and repository Fleet and Reasoning Router files (including `--fleet` on the CLI) that are symbolic links are refused as I/O errors rather than being followed or treated as absent.

- **Pet companion owner token compared in constant time:** the local companion server's Bearer and cookie checks no longer use plain byte equality, so response timing cannot reveal how much of a guessed token matched. The surface was already loopback-only with Host and Origin pinning and a private owner-checked directory.

- **MCP client advisory (RUSTSEC-2026-0462):** the MCP library moves to
  rmcp 3.9.0, closing unbounded response-body buffering in its Streamable
  HTTP clients that a hostile or broken MCP server could use to exhaust
  memory.
- Saved tool-result reads refuse links in the selected session, including a linked session directory, while preserving deliberately relocated application storage. Owned files and digest-checked legacy results keep their existing access paths.
- **Pinned marketplace archives:** a Codewhale or Claude marketplace entry whose tarball source carries a `sha256` now installs only when the downloaded bytes match it; a mismatch, a malformed pin or a pin on a non-archive source refuses the install with nothing written. The pin also applies to direct installs as `https://…/x.tar.gz#sha256=<hex>`.
- **Sandboxed commands cannot plant git hooks or edit git config:** in workspace-write mode, `.git/hooks` and `.git/config` (and a linked worktree's shared `hooks` and `config`) are read-only to sandboxed commands, so a command cannot leave a hook or `core.hooksPath` that later runs outside the sandbox. The workspace's `.codewhale/` is protected even before it exists (on Linux it is created first, because bubblewrap can only protect existing paths). `git commit` and ordinary file writes are unaffected; `git config` writes and hook edits need an approved unsandboxed command.
- **Tool image validation:** an image returned by a tool must decode before it is sent, so truncated or corrupt files are omitted with a receipt even when they are already within the delivery budget.
- **Terminal graphics advisory (RUSTSEC-2026-0430):** the terminal emulator
  library moves to rio-vt 0.5.29, closing a path traversal in its Kitty
  graphics handler that could read or delete files outside the intended
  directory.
- **Workspace status no longer runs repository filter drivers:**
  `GET /v1/workspace/status` and the Git status detail neutralize clean and
  process filters a repository defines, so opening a cloned repository cannot
  run its code. A failing filter used to make the route report a clean tree; it
  no longer does.
- **Bridge and extension dependency advisories:** the Feishu and WeCom bridges
  move to `follow-redirects` 1.16.2 (high severity), and the VS Code extension
  build no longer pulls a vulnerable `minimatch`.
- **Approval answers must match their request (Runtime API):** an approval,
  user-input or tool answer that names a different thread, turn or call is
  refused with 403 instead of being delivered. Callers that send no binding,
  such as the existing HTTP route, behave as before.
- **Bounded release discovery:** `codewhale update` reads at most 8 MiB of
  release metadata and 4 KiB of error text, strips control characters from
  remote errors and no longer echoes malformed input.
- **heapless unsound advisories (RUSTSEC-2026-0574 through 0582):** nine
  advisories flag `heapless` 0.8.0 collection APIs. The crate remains in the
  graph only as a non-optional dependency edge of `faster-hex` 0.10.1 (via
  `gix-hash`, `gix`), whose `alloc` feature — enabled by `gix-hash` — compiles
  out its sole `heapless` use, so none of the flagged APIs is reachable. No
  patched release exists in a compatible range, so `cargo deny` records the
  deferral with a February 15, 2027 review date;
  `docs/dependency-maintenance.md` carries the assessment.

### Known limits

- **Terminal.app alternate-screen view can detach from scrollback:** if the Terminal.app view stops following the live conversation after scrolling, scroll down to the bottom or type a character to re-attach it. Other terminals are not affected.
- **macOS Terminal.app window scroll bar:** Terminal.app keeps your normal shell scrollback above the alternate screen, so dragging Terminal.app's own scroll bar up can scroll the window above Codewhale's TUI. Scrolling Terminal.app back to the bottom or typing in the window re-attaches it.
- **Codex App Server v2 remains paused:** the typed Tier A and B method inventory stays in `codewhale-protocol`, while dispatch, subscriptions and WebSocket transport remain out of `0.10.3`. The HTTP/SSE Runtime API remains the supported client contract and the legacy JSON-RPC dialect is not retired in this release.
- **Terminal session lifetime across Engine restarts:** deleting a conversation ends its terminal shells and background jobs, and shells survive quitting or updating client apps, while restarting the Engine process loses live PTYs (reported as a new terminal `instance`) and scrollback beyond the 512 KiB ring.
- **External ACP agent capabilities:** sessions on installed agent CLIs keep the agent's own login and support prompts, permissions, cancellation and restart recovery; steering, compaction, forking and image input are not available in external-agent sessions.
- **DSH client UI and plugin state downgrade:** reviewed DSH plugins run unmodified against DSH `0.2.2-rc.1` (Cordis `4.1.0`) with grant-gated host services, while `dsh.client` UI rendering remains gated until client bootstrap support lands. Once plugins are reviewed or enabled in `0.10.3`, older `0.10.2` binaries cannot read the upgraded plugin state file and turn plugins off (`#7091`, `#6992`, `#6970`, `#7203`).
- **Rollback floor and deferred investigations:** `codewhale update --rollback` refuses recorded targets below `0.10.3` once running `0.10.3` or newer; manual or package-manager downgrades remain outside that guard. The original Deepin 25.2.2 whole-history disappearance ([#7095](https://github.com/codewhale-hq/Codewhale/issues/7095)) and hours-long silent stalls beyond the turn and tool-phase watchdogs ([#6184](https://github.com/codewhale-hq/Codewhale/issues/6184)) move to `0.10.4`.
- **ChatGPT sign-in on Windows:** sign-in no longer depends on the device clock and reports clearer verification errors, but the reported 0.10.2 failure after browser sign-in has not been confirmed fixed in the reporter's environment. ([#7203](https://github.com/codewhale-hq/Codewhale/issues/7203))
- **Permission dial:** a manual pass through every stop of the `Shift+Tab` dial on a real terminal and on each client that reads the posture has not been recorded.

### Maintenance

- Native release bundles, the Windows installer, npm packages and published crates include the Codewhale license and both third-party notice documents.
- The Simplified Chinese telemetry guide now explains which files each process keeps, how much disk space they use and when old files are removed. (CW-7987)

- **Windows release harness:** the terminal-clipboard check strips Windows PowerShell's UTF-8 BOM before parsing cleanup receipts and still runs the bounded private-path cleanup fallback after its controller has exited; the vendored terminal kit lock follows Protocol 0.10.3.
- **Windows release import floor:** the 10 ARM64 import pairs that the native export probe resolved on Windows 11 ARM64 are qualified, and 12 x64 pairs are recorded as documented API contracts until a native x64 export probe exists. The Windows 10 build 14393 floor, the guard and the x86 profile are unchanged; the next frozen candidate's import job is the real check.
- MCP regression fixtures retain private extension-host roots and wait for their own workers to finish, preventing parallel checks from borrowing a deleted fixture home. Production connection and credential policy is unchanged.
- **Independent terminal kit candidate 0.2.0:** its workflow totals use `u64`, and its existing avatar API reexports the shared Protocol contract. All local consumers pin 0.2.0. Protocol 0.10.3 must be published and verified before the kit, followed by the dependent Engine packages; each publication retains its separate approval.
- **`codewhale-plugins` crate:** plugin discovery, review, install and marketplace parsing move out of `codewhale-tui` into a new crate; MCP server config types move to `codewhale-mcp`, and the skill parse core and recommendations to `codewhale-skill-install`. Review and trust behavior is unchanged. (S19, #5316)
- **`codewhale-config` modules (internal):** the 8,100-line `lib.rs` is split into 23 modules (provider TOML, permissions, fleet, config resolution, env overrides, state dirs, config store and backup, and others); `codewhale_config::` paths are unchanged. No behavior change. (S57, #5316)
- **`codewhale-app-server` modules (internal):** `lib.rs` is carved into `http`, `stdio`, `turns`, `bridge` and `config_rpc` modules; `BoundedLines` and `runtime_compatibility_router` now live at `codewhale_app_server::stdio` and `::http`. No behavior change. (S49, #5316)
- **`codewhale-account-cli` crate (internal):** the cloud account, cloud computer and dispatch CLI commands move out of `codewhale-cli` into a new crate. No behavior change. (S50, #5316)
- **`runtime_threads` store and manager (internal):** `runtime_threads` is split into the durable store (`runtime_threads.rs`) and the thread manager (`runtime_threads/manager.rs`); callers import from `runtime_threads::manager`. No behavior change. (S35, #5316)
- **Crate split S24a (internal):** the workshop byte-budget slot moves to `codewhale-runtime`, `AutoRouteDecisionEvidence` to `codewhale-models`, and cost-status session persistence to a tui `usage_persistence` module, so billing no longer reaches the session manager or model routing. No behavior change. (#5316)
- **Provider pre-cuts B (internal):** client wire helpers, reasoning-effort mapping and the Ollama catalog parsers move into their own client modules, and test-only provider gates use the shared test-isolation predicate. No behavior change. (#5316)
- **`codewhale-dependencies`, `codewhale-snapshot`, `codewhale-lsp`, `codewhale-repl` crates:** external-tool resolution, workspace snapshots, the language-server client and the Python REPL runtime moved out of `codewhale-tui` into their own crates; `write_context_file` now lives in `codewhale-repl`. No behavior change. (#5316)
- **`codewhale-skill-install` crate:** the community-skill installer, package content digest and `SKILL.md` frontmatter reader move out of `codewhale-tui` into a new crate; the install SSRF guard and timeouts are unchanged in production builds. (#5316)
- **`codewhale-util` crate:** shared utilities, confined workspace file access, link and file-identity checks, bundle file readers, the `.git` name rule and the owner file lock move out of `codewhale-tui` into a new crate; no behavior change. (#5316)
- **Crate-split contract hygiene:** the `canonical_action` policy table now lives in `codewhale-execpolicy`, `required_action`, the file path-alias folding and the `apply_patch` preflight parser in `codewhale-tools`, and `DEFAULT_SPAWN_DEPTH`, `PermissionCeiling` and `ShellCeiling` in `codewhale_protocol::fleet`, so `codewhale-agent-contract` no longer depends on `codewhale-config` or `codewhale-workflow`. Approval and authority behavior is unchanged. (#5316)
- **Provider pre-cuts (internal):** schema sanitizing, prompt-turn classification, image-window capping, tool-projection warning names and the reasoning-effort tier moved into `codewhale-models`; stall records and route-label sanitizing moved into `codewhale-runtime`. No behavior change. (#5316)
- **Linux hardening tests:** the NoNewPrivs child matrices now respect a parent that already holds the irreversible flag, keeping the full assertions on unpinned hosts and checking the kernel ratchet on pinned hosts. Thanks [@asto18089](https://github.com/asto18089) for diagnosing the hardened-container failure. (#7021)
- Removed the internal config re-export facade and its model-constant wrapper;
  provider types, shared constants, credential helpers, and notification types
  now come directly from their shared owners. Configuration and saved settings
  keep their existing behavior.
- Removed superseded home-directory and Fleet-role re-export shims, unused
  tool-context sandbox/MCP fields, and the redundant core tool-parser facade.
  Consumers now call their existing owners directly; tool denial rules, approval
  posture, strict tool schemas, home resolution, and legacy saved-role migration
  retain their behavior. The cleanup removes three dead-code suppressions and
  keeps the engine as the sole owner of human approval attestations.
- Removed unused plan/journal accessors, an unused plan-status glyph helper,
  and a cancellation case that no execution path issued. Active mailbox and
  cancellation wiring stays in place; its stale unused-code suppressions are
  removed. No supported command or feature is retired by this cleanup.
- README translations carry refreshed source stamps after the 0.10.3 batch.
  Thanks [@Aboysky](https://github.com/Aboysky). (#7104)

### Contributors

- **[@knowhycodata](https://github.com/knowhycodata)** — added the LLMTR gateway descriptor and provider documentation ([#7450](https://github.com/codewhale-hq/Codewhale/pull/7450)).

- **[@swf1996120](https://github.com/swf1996120)** — reported that the PR review prompt discouraged checking callers with the available source tools ([issue 7435](https://github.com/codewhale-hq/Codewhale/issues/7435)).
- **[@NieZhuZhu](https://github.com/NieZhuZhu)** — hardened shell-command policy expansion: classified local read-only deferred tools as safe for Auto-Review ([#7431](https://github.com/codewhale-hq/CodeWhale/pull/7431)), scanned bounded AWK and sed programs for embedded shell commands ([#7430](https://github.com/codewhale-hq/CodeWhale/pull/7430)), kept each command's stdin source under group redirection and `numactl --strict` ([#7429](https://github.com/codewhale-hq/CodeWhale/pull/7429)), failed closed on dynamically resolved flag and verb names ([#7427](https://github.com/codewhale-hq/CodeWhale/pull/7427)), modeled additional tmux execution verbs within a shared work budget ([#7428](https://github.com/codewhale-hq/CodeWhale/pull/7428)), modeled the `oc`, `vagrant`, `op`, `opam` and `helm` launchers ([#7425](https://github.com/codewhale-hq/CodeWhale/pull/7425)), and propagated the dynamic flag-word bit through `nix` and launcher flags ([#7424](https://github.com/codewhale-hq/CodeWhale/pull/7424)).
- **[@BX166](https://github.com/BX166)** — clarified the AICraft provider setup for mainland China and international users ([#7421](https://github.com/codewhale-hq/CodeWhale/pull/7421)).
- **[@donglovejava](https://github.com/donglovejava)** — covered large raw and bracketed terminal paste, individual chunk flushes, and the Enter-key append path, fixed fallback tool-call IDs in streaming chat completions, and preserved usage records when compacting diagnostic receipts ([#7422](https://github.com/codewhale-hq/CodeWhale/pull/7422), [#7423](https://github.com/codewhale-hq/CodeWhale/pull/7423), [#7444](https://github.com/codewhale-hq/CodeWhale/pull/7444), [#7449](https://github.com/codewhale-hq/CodeWhale/pull/7449)).
- **[@gabsferreira](https://github.com/gabsferreira)** added the SearchApi web search provider ([#7410](https://github.com/codewhale-hq/Codewhale/pull/7410)).
- **[@cmdcorp6534](https://github.com/cmdcorp6534)** — reported the Chinese input-method candidate window appearing away from the field being typed into ([#2323](https://github.com/codewhale-hq/Codewhale/issues/2323)).
- **[@Asteria1028](https://github.com/Asteria1028)** — reported pasted clipboard images piling up with no way to remove them ([#7221](https://github.com/codewhale-hq/Codewhale/issues/7221)).
- **[@zhuowp](https://github.com/zhuowp)** (git author `z27014`) — added bounded HTTP rate-limit recovery and corrected retry deadlines, quota guidance and recovery receipts ([#7220](https://github.com/codewhale-hq/Codewhale/pull/7220)). Allowed an optional host policy on model HTTP clients ([#7251](https://github.com/codewhale-hq/Codewhale/pull/7251)).
- **[@printf033](https://github.com/printf033)** — enabled exclusive rename on Android so Fleet publication does not fall back to SELinux-denied hard links (`fbe9f24ee`).
- **[@liuyy2](https://github.com/liuyy2)** — diagnosed case-sensitive model selection collisions in the provider picker ([#7214](https://github.com/codewhale-hq/Codewhale/issues/7214)).
- **[@isaacs](https://github.com/isaacs)** — upstream minimatch preprocessing and glob cancellation fixes reused in compatible web build dependency backports.
- **[@Gabriel-Degret](https://github.com/Gabriel-Degret)** — reported that a hosted output limit truncated reasoning on a custom endpoint ([#7179](https://github.com/codewhale-hq/Codewhale/issues/7179)), and measured background shell idle wakeups ([#6728](https://github.com/codewhale-hq/Codewhale/issues/6728)).
- **[@soarkit](https://github.com/soarkit)** — reported that `/patch-undo` ignored `turn_id` and undid the latest turn ([#7216](https://github.com/codewhale-hq/Codewhale/issues/7216)), and traced named-turn undo reading the history twice ([#7355](https://github.com/codewhale-hq/Codewhale/issues/7355)).
- **[@mickey1204](https://github.com/mickey1204)** — reported ChatGPT sign-in failing token verification on Windows after a successful browser sign-in, with clock and endpoint checks that narrowed it to local verification ([#7203](https://github.com/codewhale-hq/Codewhale/issues/7203)).
- **[@Felixkw12](https://github.com/Felixkw12)** — added Opper as a bundled provider ([#7131](https://github.com/codewhale-hq/Codewhale/pull/7131)).
- **[@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX)** — per-scope instruction budgets with visible truncation ([#7086](https://github.com/codewhale-hq/Codewhale/pull/7086), [#6526](https://github.com/codewhale-hq/Codewhale/issues/6526)), durability and repeated-goal measurements ([#6555](https://github.com/codewhale-hq/Codewhale/issues/6555), [#7172](https://github.com/codewhale-hq/Codewhale/issues/7172)), and provider-failure log analysis ([#7328](https://github.com/codewhale-hq/Codewhale/issues/7328)).
- **[@Lstarsky0](https://github.com/Lstarsky0)** — kept the `/diff` pager's place across a resize ([#7087](https://github.com/codewhale-hq/Codewhale/pull/7087)), said "Goal cleared." only when there was a goal ([#7089](https://github.com/codewhale-hq/Codewhale/pull/7089)), and stopped printing an unpriced session cost as `$0.0000` in `/status` ([#7090](https://github.com/codewhale-hq/Codewhale/pull/7090)), kept Normal-mode keys out of the draft on terminals without bracketed paste ([#7126](https://github.com/codewhale-hq/Codewhale/pull/7126)) and let shifted keys such as `G` reach Normal mode ([#7130](https://github.com/codewhale-hq/Codewhale/pull/7130)), kept the quote rail on every wrapped row of a blockquote ([#7144](https://github.com/codewhale-hq/Codewhale/pull/7144)), kept a nested list paragraph's indent ([#7146](https://github.com/codewhale-hq/Codewhale/pull/7146)), rendered `~~~` fences as code ([#7156](https://github.com/codewhale-hq/Codewhale/pull/7156)), left asterisks that do not open emphasis literal ([#7157](https://github.com/codewhale-hq/Codewhale/pull/7157)), ended bare URLs at full-width punctuation ([#7158](https://github.com/codewhale-hq/Codewhale/pull/7158)), kept a link target's own parentheses ([#7170](https://github.com/codewhale-hq/Codewhale/pull/7170)), rendered code and links inside emphasis ([#7171](https://github.com/codewhale-hq/Codewhale/pull/7171)) and stopped the engine's fleet-roster and stream-timeout statuses from taking over the footer ([#7152](https://github.com/codewhale-hq/Codewhale/pull/7152), [#7169](https://github.com/codewhale-hq/Codewhale/pull/7169)). Preserved indentation and space-only inline code in table cells ([#7184](https://github.com/codewhale-hq/Codewhale/pull/7184)). Reported `file_search` matches relative to the workspace ([#7213](https://github.com/codewhale-hq/Codewhale/pull/7213)). Matched brace and nested-directory globs in `grep_files` ([#7215](https://github.com/codewhale-hq/Codewhale/pull/7215)). Kept the draft when the command palette inserts a command ([#7205](https://github.com/codewhale-hq/Codewhale/pull/7205)). Bounded nested brace expansion and repeated globstars in `grep_files` ([#7254](https://github.com/codewhale-hq/Codewhale/pull/7254)) and kept a typed draft when a failed send comes back ([#7255](https://github.com/codewhale-hq/Codewhale/pull/7255)), restored context percentages after session loads ([#7256](https://github.com/codewhale-hq/Codewhale/pull/7256)), preserved untouched characters on fuzzy edits ([#7257](https://github.com/codewhale-hq/Codewhale/pull/7257)), recognized `@` mentions after CJK text and repeated file ranges ([#7258](https://github.com/codewhale-hq/Codewhale/pull/7258), [#7259](https://github.com/codewhale-hq/Codewhale/pull/7259)), accepted full-width spaces and newlines after custom commands ([#7260](https://github.com/codewhale-hq/Codewhale/pull/7260)), aligned `/config` detail values across locales ([#7267](https://github.com/codewhale-hq/Codewhale/pull/7267)), and kept Markdown character references literal in code and argv ([#7192](https://github.com/codewhale-hq/Codewhale/pull/7192)).
- **[@gaord](https://github.com/gaord)** — a running turn's cost and context in the Runtime ([#7074](https://github.com/codewhale-hq/Codewhale/pull/7074)) forks that measure the history they carry ([#7147](https://github.com/codewhale-hq/Codewhale/pull/7147)), and private state on a HarmonyOS mount that cannot express ownership ([#7168](https://github.com/codewhale-hq/Codewhale/pull/7168)). Capped WeCom reply chunks by UTF-8 bytes ([#7209](https://github.com/codewhale-hq/Codewhale/pull/7209)). Accepted media and voice messages on the WeCom bridge ([#7212](https://github.com/codewhale-hq/Codewhale/pull/7212)). Steered a running turn from the WeCom bridge ([#7211](https://github.com/codewhale-hq/Codewhale/pull/7211)). Surfaced WeCom API error details in bridge replies ([#7208](https://github.com/codewhale-hq/Codewhale/pull/7208)) and rotated WeCom stream replies before the ten-minute expiry ([#7210](https://github.com/codewhale-hq/Codewhale/pull/7210)); both were harvested with the original commits kept. Stopped provider timeouts reporting "after 0ns" ([#7253](https://github.com/codewhale-hq/Codewhale/pull/7253)), exposed read-only `/system`, `/tokens` and `/cost` builtins over the Runtime API ([#7277](https://github.com/codewhale-hq/Codewhale/pull/7277)), and carried reviewed session memory and hygiene guidance into sub-agents ([#7359](https://github.com/codewhale-hq/Codewhale/pull/7359)).
- **[@luochen211](https://github.com/luochen211)** — one form per term in the Simplified Chinese pack ([#7150](https://github.com/codewhale-hq/Codewhale/pull/7150)) and dropped blanket dead-code allows in fleet alerts and the pet worker ([#7149](https://github.com/codewhale-hq/Codewhale/pull/7149)). Added a Chinese provider setup page ([#7266](https://github.com/codewhale-hq/Codewhale/pull/7266)) and translated the Receipts ([#7264](https://github.com/codewhale-hq/Codewhale/pull/7264)), Claude plugin compatibility ([#7263](https://github.com/codewhale-hq/Codewhale/pull/7263)) and GitHub review bot ([#7265](https://github.com/codewhale-hq/Codewhale/pull/7265)) pages; fixed CJK column widths, slash-command whitespace, negative retry delays, linear-time search globs, short patch hunk headers, `env -S` script shebangs, timeline summaries, non-ASCII RLM context names, single-pass HTML entity decoding, worktree rename status, skill archive wrapper detection, declarative workflow keyword checks, escape stripping, zh-Hans `/router` and `/status` alignment, blank env-var alias fallback, crash-safe session index newlines, non-ASCII diff paths, CJK secret redaction, mid-call MCP/LSP server requests, IDN network rules, rebound command deny rules, and CJK session-title character counts ([#7269](https://github.com/codewhale-hq/Codewhale/pull/7269), [#7273](https://github.com/codewhale-hq/Codewhale/pull/7273), [#7275](https://github.com/codewhale-hq/Codewhale/pull/7275), [#7276](https://github.com/codewhale-hq/Codewhale/pull/7276), [#7287](https://github.com/codewhale-hq/Codewhale/pull/7287)–[#7291](https://github.com/codewhale-hq/Codewhale/pull/7291), [#7310](https://github.com/codewhale-hq/Codewhale/pull/7310)–[#7322](https://github.com/codewhale-hq/Codewhale/pull/7322)), and translated the last English tool labels, `/help`, `/diff`, composer and `/status` catalog text in every locale pack ([#7367](https://github.com/codewhale-hq/Codewhale/pull/7367)).
- **[@gannp](https://github.com/gannp)** — reported vLLM effort values that ignored the local model template and fixed it with a reviewed template registry ([#7124](https://github.com/codewhale-hq/Codewhale/issues/7124), [#7125](https://github.com/codewhale-hq/Codewhale/pull/7125)).
- **[Sh1Zuku / @SparkofSpike](https://github.com/SparkofSpike)** — resolved a relocated state root before session-side state opens ([#7097](https://github.com/codewhale-hq/Codewhale/pull/7097)) and made a goal pause to ask instead of inventing the answer ([#7175](https://github.com/codewhale-hq/Codewhale/pull/7175)), and gave the model a way back into the transcript compaction replaced ([#7173](https://github.com/codewhale-hq/Codewhale/pull/7173)). Also preserved journal history when a provisional input receives its Engine metadata ([#7180](https://github.com/codewhale-hq/Codewhale/pull/7180)). Added the bare DeepSeek V4.1 Flash catalog entry ([#7183](https://github.com/codewhale-hq/Codewhale/pull/7183)). Stopped a home-directory workspace from refusing its own state ([#7207](https://github.com/codewhale-hq/Codewhale/pull/7207)), preserved exact-first model selection ([#7214](https://github.com/codewhale-hq/Codewhale/issues/7214)), reported proxy diagnostic privacy ([#7233](https://github.com/codewhale-hq/Codewhale/issues/7233)), surfaced worktree-side rename sources in Runtime git routes ([#7325](https://github.com/codewhale-hq/Codewhale/pull/7325)), and selected `reasoning_effort` for DeepSeek models behind OpenAI-compatible gateways ([#7349](https://github.com/codewhale-hq/Codewhale/pull/7349)).
- **[@ddlw](https://github.com/ddlw)** — repaired main for the 0.10.3 batch: clippy `-D warnings` across protocol, runtime, util and tui (boxed review and MCP-add payloads, scoped dead-code expectations, cfg-gated platform test helpers), rustfmt, split extension-host imports, the provider-registry identity check, Windows-stable DSH receipt bytes, and the first-party marketplace receipt ([#7108](https://github.com/codewhale-hq/Codewhale/pull/7108), [#7109](https://github.com/codewhale-hq/Codewhale/pull/7109)).
- **[@laozidabo](https://github.com/laozidabo)** — localized `/diff` feedback ([#7101](https://github.com/codewhale-hq/Codewhale/pull/7101)), flushed queued saves before signal exit ([#7122](https://github.com/codewhale-hq/Codewhale/pull/7122)) and kept `/rc` start failures visible ([#7127](https://github.com/codewhale-hq/Codewhale/pull/7127)), logged redacted provider failure causes ([#7353](https://github.com/codewhale-hq/Codewhale/pull/7353)), stopped named-turn undo from rereading the session history ([#7362](https://github.com/codewhale-hq/Codewhale/pull/7362)), and rolled back partial file-scoped undo restores from the safety snapshot ([#7366](https://github.com/codewhale-hq/Codewhale/pull/7366)).
- **[Boyce / @Aboysky](https://github.com/Aboysky)** — refreshed the README translation source stamps ([#7104](https://github.com/codewhale-hq/Codewhale/pull/7104)) and localized `/undo` feedback ([#7121](https://github.com/codewhale-hq/Codewhale/pull/7121)), formatted context-window labels and UTF-8 REPL output limits ([#7295](https://github.com/codewhale-hq/Codewhale/pull/7295), [#7296](https://github.com/codewhale-hq/Codewhale/pull/7296)), and added GitHub Copilot CLI to the external ACP agent registry ([#7326](https://github.com/codewhale-hq/Codewhale/pull/7326), [#7279](https://github.com/codewhale-hq/Codewhale/issues/7279)).
- **[@Ricardo-M-L](https://github.com/Ricardo-M-L)** — opened `.tsx` documents with the `typescriptreact` language ID ([#7140](https://github.com/codewhale-hq/Codewhale/pull/7140)), preserved multiline XML tool arguments ([#7341](https://github.com/codewhale-hq/Codewhale/pull/7341)), and kept CLI argument assignments literal in the fallback tool-call parser ([#7342](https://github.com/codewhale-hq/Codewhale/pull/7342)).
- **[@M-Maciej](https://github.com/M-Maciej)** — reported answerless output-limit stops in long Fleet proofs ([#6990](https://github.com/codewhale-hq/Codewhale/issues/6990)).
- **[@asto18089](https://github.com/asto18089)** — diagnosed the NoNewPrivs child-matrix failure on hardened containers ([#7021](https://github.com/codewhale-hq/Codewhale/issues/7021)). Dropped the false sandbox claim from the `fetch_url` description ([#7222](https://github.com/codewhale-hq/Codewhale/pull/7222)) and limited nested-repository discovery to the sub-agent worktree anchor ([#7224](https://github.com/codewhale-hq/Codewhale/pull/7224)). Accepted absolute in-workspace paths in sub-agent write claims ([#7227](https://github.com/codewhale-hq/Codewhale/pull/7227)). Repaired pre-0.10.0 topology checkpoint placement on session restore ([#7229](https://github.com/codewhale-hq/Codewhale/pull/7229)). Pointed the `verify` description at the Run tool instead of a retired name ([#7223](https://github.com/codewhale-hq/Codewhale/pull/7223)). Swept stale mode-jump and rail copy from the non-English packs ([#7225](https://github.com/codewhale-hq/Codewhale/pull/7225)), accepted absolute image paths that resolve inside the workspace ([#7226](https://github.com/codewhale-hq/Codewhale/pull/7226)) and reported follow-up delivery truthfully ([#7228](https://github.com/codewhale-hq/Codewhale/pull/7228)); all three were harvested with the original commits kept. Paused the durable task wall clock while an answerable prompt waits ([#7230](https://github.com/codewhale-hq/Codewhale/pull/7230)).
- **[@Statter](https://github.com/Statter)** — reported black-on-black text on terminals that do not report their background ([#7043](https://github.com/codewhale-hq/Codewhale/issues/7043)).
- **[@eugenicum](https://github.com/eugenicum)** — asked for a visible Full Access flag for `serve --acp` ([#6992](https://github.com/codewhale-hq/Codewhale/issues/6992)).
- **[@luestr](https://github.com/luestr)** — reported file and conversation rollback diverging ([#6970](https://github.com/codewhale-hq/Codewhale/issues/6970)), the Linux multiline send key ([#7093](https://github.com/codewhale-hq/Codewhale/issues/7093)) and session export guidance ([#6996](https://github.com/codewhale-hq/Codewhale/issues/6996)).
- **[@ychu824](https://github.com/ychu824)** — reported every Anthropic request failing with a 400 once `tool_search` added a tool whose name contains a dot, such as `web.run` ([#7252](https://github.com/codewhale-hq/Codewhale/issues/7252)).
- **[@MannXo](https://github.com/MannXo)** — added Qwen Code to the external agent registry so an installed Qwen Code CLI runs as a session over ACP ([#7293](https://github.com/codewhale-hq/Codewhale/pull/7293)).
- **[@SamhandsomeLee](https://github.com/SamhandsomeLee)** — drove Responses request, URL and stream behavior from one checked dialect profile table ([#7261](https://github.com/codewhale-hq/Codewhale/pull/7261)).
- **[@Gyuke](https://github.com/Gyuke)** — kept the exact named custom route in the web client's new-thread provider picker so models load and threads start on the route chosen ([#7352](https://github.com/codewhale-hq/Codewhale/pull/7352)).
- **[@vshulcz](https://github.com/vshulcz)** — documented a hybrid Claude bundle that installs declaratively with `/plugin install` and keeps its lifecycle hooks in `config.toml` ([#7346](https://github.com/codewhale-hq/Codewhale/pull/7346)).
- **[@deosiree](https://github.com/deosiree)** — bounded the terminal's wait for the session snapshot at turn end so a newly started turn no longer freezes the UI, and exposed request transmission in terminal provider errors ([#7360](https://github.com/codewhale-hq/Codewhale/pull/7360), [#7448](https://github.com/codewhale-hq/CodeWhale/pull/7448)).
- **[@ruanchaves](https://github.com/ruanchaves)** — kept MCP tools whose optional parameters carry a Pydantic `default: null` in Moonshot (Kimi) requests instead of dropping them ([#7364](https://github.com/codewhale-hq/Codewhale/pull/7364)).
- **[@b84330808](https://github.com/b84330808)** — reported that secret redaction runs on every model request and is slow on ordinary text, with a benchmark that led to the faster redaction pre-scan ([#7347](https://github.com/codewhale-hq/Codewhale/issues/7347)).

## [0.10.2] - 2026-10-22

Codewhale v0.10.2 adds an animated pet view (`/pet on`), a live Terminal work
dock, per-chat composer colors (`/color`) and a one-time note on the first
start after an update that says what changed. It closes three session
data-loss paths and a `codewhale web` session leak; adds the default Runtime
daemon socket locations to the sandbox deny-list; holds a `curl` or `wget` that uploads a
credential; refuses shell commands containing invisible Unicode; keeps the
Linux sandbox working when a hidden credential directory is a symlink; and
reduces idle TUI redraw work. `/undo` takes back a whole
request, including long and multiline prompts. `exec --auto` explains its
Full Access default, honors an explicitly stricter sandbox, and saves
tool-enabled runs and their failure receipts. Local runtimes appear during
onboarding, `/diff` works outside a Git repository, DeepSeek's Responses route
no longer rejects replayed tool history, and contributor fixes improve token
accounting, relay model lists, localized replies and Windows launcher
guidance. Delegated work continues without model-invented turn or time caps,
and independent workflow steps can continue after another child fails.

### Latest fixes

- Linux sandboxed terminals deliver Ctrl-C to the foreground program without
  killing the bubblewrap wrapper. A program that handles SIGINT can keep running
  and accept more input. PTY jobs and persistent terminals retain their sandbox
  and process-tree cleanup; this path requires util-linux `setsid`.

- Full Engine integrations now point explicitly to `codewhale app-server --http`.
  Compatibility HTTP, stdio and socket turns require `allowed_tools: []` and
  reject interactive execution and goal starts before work begins, closing the approval and
  clarification dead end. ACP new/load rejects unsupported supplied MCP servers
  instead of silently ignoring them; ACP v1 MCP support remains partial. The
  Runtime SDK guide states its Fleet/event coverage and provides authenticated
  HTTP examples for the remaining client controls.

- `tokio` moves to 1.53.3, which retires `RUSTSEC-2026-0386`. The advisory
  covers `tokio::io::unix::AsyncFd`'s safe constructors accepting a file
  descriptor they do not own; the lock now sits in a range the advisory lists as
  patched, and Codewhale never calls `AsyncFd` at all.

- A signed-in ChatGPT account refreshes its model list at launch. The plan roster
  was only fetched at sign-in or on an explicit `models --update`, so an account
  that never re-authenticated kept reporting models it no longer offers and never
  heard about new ones; the launch sweep that refreshes the other catalog layers
  now refreshes a missing, stale or invalid roster too, at the cost of one
  freshness probe when it is current. A roster past its 24-hour limit also lists
  its last known models instead of none, and only a fresh fetch supplies the
  preferred default.

- Two sessions can share one folder again. The embedded TUI runtime mounted its
  delegated-coordination lock exclusively, so a second `codewhale` in a workspace
  that already had one running was refused with `another Codewhale process owns
  delegated coordination for <workspace>`; `codewhale resume <session B>` beside a
  running session hit the same wall. The exclusive holder is now only
  `codewhale serve`, which the architecture doc already reserved it for (`#7042`).

- A reasoning effort the route cannot honor is no longer sent to it. OpenAI wire
  requests resolve the session's effort through the row's declared ladder and
  clamp to the nearest rung upward, because `gpt-5.5-pro` declares only
  `["medium","high","xhigh"]` and was being handed `off` and `low`, while
  `gpt-5.5` and `gpt-5.3-codex` start at `none` and `gpt-5.6*` add `max`. An effort
  the row already declares is passed through untouched (`#6396`).

- ChatGPT-plan routes report their reasoning controls. The plan roster carries
  only ids and labels, so every `openai-codex` row advertised
  `reasoning_effort: unsupported` with no levels at all. Rows are now joined
  against the merged catalog for the fields the roster leaves blank, and
  `gpt-6-astra` reports `["low","medium","high","xhigh","max"]`. Context windows
  are deliberately not filled from that join: the plan snapshot's 272,000
  describes a different wire than the 1,050,000 the catalog lists.

- A boot that never reports back no longer claims to be connecting forever. The
  launch card's prediction for configured MCP servers now carries the moment it
  was made and retires after five minutes without a receipt, so a pass that dies
  before posting its finished event settles on the last known snapshot instead
  of leaving rows that never resolve (`#7035`).

- `python3 scripts/catalog_models_dev.py defaults audit` is the release step
  that staleness needs: it re-reads a models.dev payload and reports every
  provider whose shipped default a newer stable row in its own namespace has
  overtaken, failing the run on an unrecorded one and taking an explained hold
  from `DEFAULT_AUDIT_REASONS` otherwise. And the `anthropic` default moves to
  `claude-sonnet-5-5`: a forced `tool_choice` is now softened to `auto` for
  Opus 5.5 and Sonnet 5.5, which reject it, instead of being sent and refused.

- The model picker's browse views list models you can talk to. `Catalog`, `New`,
  `Coding`, `Cheap` and `LongContext` now skip image, embedding, video, speech,
  transcription, reranking and realtime rows — 445 of the 8,849 live catalog
  entries — instead of threading them between the chat models you were scanning
  for. `Configured` is untouched, so a route you already set up stays visible,
  and a search still reaches everything: typing an image model's id finds it.

- The model picker can be read one provider at a time. `Sort: Provider` now
  prints a provider header for each block instead of one flat run of names,
  and `⇧T` narrows the list to one provider at a time and clears on the next
  cycle; the title names the active filter and the footer advertises `⇧T`
  beside `⇧A`, so a shortened list is never unexplained. Choosing a provider sort
  also browses the whole roster rather than the rows the current view admitted,
  so one keystroke turns the Configured view into a full catalog grouped by
  vendor — which is what "sort by provider to find models" needs to mean.

- `openai-codex` defaults to `gpt-6.1-sol`. Its ChatGPT plan roster served
  seven ids and no bare `gpt-5.6`, which the descriptor defaulted to: a fresh
  roster redirected the choice, but a stale, expired or absent roster sent a
  model the account does not serve and the request failed. `codewhale models`
  also stops claiming "availability not verified" for a route that did use a
  fresh snapshot, and now reports the real snapshot layer, fetch time and row
  count. The offline seed check compares every descriptor default against the
  seed default and refuses to write when they disagree, and
  `seed lock --dry-run` reports providers whose default a newer upstream id
  has overtaken, plus locked rows the spec no longer references.
  `docs/CATALOG_REFRESH.md` states the limit plainly: nothing offline can
  detect that a vendor shipped a model.

- A persisted `/models` partition from an official endpoint no longer hides a
  newer catalog snapshot. `openai` listed a two-generation-old roster while
  the shipped snapshot already carried `gpt-6-astra`, `gpt-6-luna`, `gpt-6-sol`
  and `gpt-6.1-sol`, and refreshed `anthropic` and `deepseek` ids were
  suppressed the same way. A route that owns its live catalog (a relay, a
  private endpoint, a custom base URL) stays authoritative however old the
  fetch; an official endpoint's partition must be fresh to shadow the
  snapshot, and an unfresh one still contributes its own ids as an offline
  tail so a withdrawn model does not vanish by omission.

- One catalog row without a price no longer costs you every model in its
  provider. `models --update` reported `failed / cache_write_failed` with
  `model_count 0` for OrcaRouter while the endpoint answered 468 rows, because
  a row whose price was dropped still carried a live cost stamp and one such
  row rejected the whole refresh as `invalid_response`; the same all-or-nothing
  rule also discarded an entire cached scope on the next read. Rows are now
  judged one at a time, a refresh fails only when rows arrived and none
  survived, and a cached scope that loses every row to validation is still
  dropped rather than loaded. A failed refresh names its typed reason instead
  of `cache_write_failed` and still reports the rows you have left.

- A new OrcaRouter session with no saved wire model defaults to
  `deepseek/deepseek-v4.1-flash-1017`. Every OrcaRouter catalog row has
  `default_for_provider` false, so the descriptor was the only thing deciding
  the default and it named an older model. The `deepseek-v4-pro` and
  `deepseek-v4pro` shorthands still select `deepseek/deepseek-v4-pro` on this
  provider, so naming a pro model never silently lands on Flash.

- `POST /v1/threads` is replay-safe. A retry under the same `operation_key`
  returns the original thread — after a restart too — instead of minting a
  second one and orphaning the conversation; a changed request under the same
  key is refused with 409 rather than replacing or duplicating. The
  capability is advertised as `thread_create_idempotency`, and clients must
  require it.

- A sandboxed shell can read a tool's own auth config again. The credential
  deny-list still refuses those files to Codewhale's file tools, but it no
  longer refuses them to the programs that own them, so `gh`, `glab`, `aws`,
  `npm`, `cargo`, `docker`, `kubectl` and `git` can authenticate from a
  `read-only` posture. Key material, keychains, other agents' credential
  stores and Codewhale's own secret stores stay denied to subprocesses.

- The website and README link the supplied Codewhale × OrcaRouter offer
  graphic to its redemption page, with readable link text and referral disclosure.

- Development test builds use a boxed future at the shared Engine event-loop
  boundary, keeping its large concrete async type out of callers. One local
  warm-build comparison fell from 29m 31s to 2m 24s with the same compiler,
  profile and features; this is not a cold-build or cross-platform guarantee.

- Delegated workers no longer inherit model-selected turn, time or output
  caps, and the default 30-minute child deadline is removed. Launch receipts
  identify ignored legacy limits and show
  the limits that actually apply. The 75% child "wrap up" and 80% parent
  "stop exploring" prompts are removed, as is the instruction to give up after
  two failed tool calls. Explicit owner limits are no longer silently shortened
  to 100,000 turns or 24 hours. The stopship example also drops forced response
  counts and its two-call discovery limit. Children can use the final allowed
  turn for useful work; the host preserves partial results without reserving
  time or issuing an extra model request for a forced summary. Default child
  and workflow nesting caps are removed; explicit owner bounds still apply.
  Existing installations receive the updated delegation guidance while keeping
  customized or deleted skills intact (#7044).

- Workflows can continue independent steps after a child fails, with dependent
  steps recorded as skipped. The cumulative 1,000-child cutoff is removed;
  owners can still configure a total child limit. Recursive work no longer
  stops at 25 rounds, three replies without code or printed output, or an
  invented enclosing or subquery deadline. Code-mode scripts can make more
  than 50 admitted tool calls. Cancellation,
  permissions and inherited owner deadlines still apply. Long-running live
  children are no longer treated as abandoned merely because 35 minutes passed.

- Read-only workflow children receive their response schema in the first
  request; write-capable children keep the verification report contract.
  Unmetered workflow usage is shown as unknown instead of zero. Mode history
  follows changes between Plan and Operate, and `/goal resume` can restart an
  idle active goal without replacing its identity or clearing stall evidence.

- ChatGPT sign-in opens your regular browser and returns to Codewhale with
  credentials and a model list for the account you selected. The unsupported
  `originator` parameter that caused `invalid_authorize_request` is removed
  (#6925). PKCE, account binding and granted-scope validation remain in place.
  A real browser sign-in, account model list and model response were verified
  for this release candidate.

- Renaming a session in `/sessions` shows its title prompt once, preserving
  the validation and saved-title messages (#7054). Thanks @Lstarsky0.

- Deferred-tool admission measures schemas after the provider's wire conversion.
  Search results show the active toolbox, soft-limit overflow and readmission
  state. Per-request receipts join those wire measurements with the current
  prefix change and reported usage, including separate transparent retries.
  Missing cache usage remains unknown; these receipts do not add charges.

- The community website uses Next.js 16.4.1, which includes the upstream
  security fixes for cache deserialization, image optimization and Server Actions.

- Haiku 4.5 metadata preserves its image input and extended-thinking support,
  keeping review output reserves consistent with its provider capabilities.

- Clearing or replacing an OrcaRouter key cancels pending browser sign-in,
  including a code exchange already underway. A late callback can no longer
  restore the cleared key, and disconnecting the client does not interrupt
  credential cleanup.

- Cloud Runtime provider keys can stay in process memory. Session-only mode
  disables saved-key, environment and OAuth fallback, keeps keys bound to their
  exact endpoint, and advertises support for memory-only set and clear.
  Clearing affects subsequent turns; already running turns retain their key.
  In-process subagents remain available; external Fleet execution is refused
  in this mode because its processes do not share the session-key overlay.
  Supervised HTTP servers can adopt a validated inherited loopback listener,
  preserving supervisor ownership across Engine restarts.

- Opening a folder in the desktop Runtime no longer fails because a terminal
  session is already using it, including when attaching a second folder.
  Delegated workers still respect the folder's writer lock, including after
  a restart. If the Runtime starts without its own coordination lock, stop and
  restart its process after the other session exits to regain delegated writes.
  It cannot overwrite newer coordination records with the snapshot it opened earlier.

- Credentials in tool-call arguments are now redacted before a session is
  saved. A command the model wrote with a key in it (`curl -H
  'Authorization: Bearer …'`, `API_KEY=… ./run`, a `.env` write) was stored
  verbatim in the saved session and journal and replayed on resume; only tool
  output was redacted. `codewhale sessions scrub-secrets` now also cleans tool
  arguments in sessions already on disk. `[redaction] model_bound = false`
  still lets the model see exact file bytes for edits, but no longer turns off
  redaction of what is written to disk.

- Provider requests follow redirects only on the same host. A cross-host
  redirect or a downgrade from HTTPS to HTTP now stops the request, so an open
  redirect on a configured `base_url` can no longer collect an `x-api-key`
  header. The network guard also refuses IPv6 forms that reach private
  addresses: NAT64 (`64:ff9b::/96`, checked as its embedded IPv4 address),
  6to4, Teredo, site-local and IPv4-compatible addresses. An MCP server can no
  longer grow the resource-template cache without bound, and a prefix allow
  rule no longer matches a command that adds shell metacharacters after the
  allowed prefix.

- On Windows, a session in Russian or another language written in a
  non-Latin script no longer crashes the TUI with `start byte index N is not a
  char boundary` when Codewhale checks a shell command before running it
  (#7048). Thanks @8sero.

- Computer Use can be authorized in Full Access. Asking for an app grant was
  refused before it ran, so the most permissive mode was the one mode where
  Computer Use could never work. Ask and Full Access now show the approval
  card; Auto-Review and Never still refuse, because nobody is there to answer
  it. A grant still always needs your answer and is never approved
  automatically.

- A plugin state file larger than 1 MiB no longer makes every plugin fail to
  load. The limit is now 16 MiB, and the read stays bounded.

- The OrcaRouter model list now shows only models OrcaRouter serves over Chat
  Completions, the protocol Codewhale uses with it. Models offered only through
  another protocol, such as Gemini-only image models, no longer appear and fail
  when chosen. OrcaRouter price estimates now include its long-prompt price
  tiers instead of quoting every prompt at the base rate; a model whose tiers
  cannot be read is shown without a price.

- The first `/pet on` in a new session no longer shows `Source changed;
  review the current source before interacting`. The pet view acted on a frame
  older than the source it had just selected and sent a second, stale
  selection.

- Resuming a session after Codewhale was killed mid-turn no longer undoes a
  rename or archive made while it was down, for example from the desktop app
  or the Runtime API. The interrupted turn is still restored. A restored
  session also no longer shows Codewhale's internal note about sub-agents
  still running in the background as a message you typed.

- The `Web` tool now tells the model which JSONPath its `fields` option
  accepts (`$`, `.field`, `[index]`, `[*]`, `['field']`, for example
  `$.items[*].name`) and that recursive descent (`..`) and filters are not
  supported, so it stops sending projections that fail. Thanks @zhuowp
  (#7046).

- MCP servers are started, reconnected and stopped more carefully:
  - Editing your MCP config, or changing a plugin's MCP servers, restarts
    only the servers whose own entry changed. `/mcp reload` still restarts
    all of them.
  - `/mcp retry` no longer freezes the session while a slow server connects.
  - A tool call that loses its stdio server stops the dead process before
    reconnecting, so no second copy runs beside it. Sub-agents no longer
    start or supervise the parent's servers a second time. A Streamable HTTP
    server whose connection was cancelled reconnects.
  - `list_mcp_resources`, the resource-template list and `/mcp validate`
    (`/mcp doctor`) without a name report the servers already connected and
    the failures already recorded, instead of connecting every configured
    server.
  - `/mcp login` is no longer offered when the server's authorization server
    has no dynamic client registration and no `oauth.client_id` is set; the
    row says to set `bearer_token_env_var` or `oauth.client_id` instead. A
    token refresh no longer undoes a logout made in the meantime, and a token
    rotated by another process is picked up.
  - ACP sessions no longer start MCP servers they cannot use. With
    `[features] mcp = false`, MCP tools are neither listed nor run. The
    Runtime API's MCP management uses your `[network]` policy and OAuth
    callback settings. `codewhale exec --resume` starts MCP servers once
    instead of twice.

- `@git` and `@diff` mentions and the review Git-config check stop after 10
  seconds instead of freezing the TUI on a stalled `git`. They say "git
  command timed out" instead of "not a git repository", and one slow check no
  longer leaves later reviews asking you to upgrade Git. On Wayland,
  `wl-paste` and `wl-copy` get 2 seconds and are stopped if they hang, so a
  stuck clipboard no longer freezes the interface. Refs #6561.

- The provider lists in first-run setup and `/provider` line up their status
  column; before, each status started wherever the provider name ended.
  Thanks @Lstarsky0 (#6984).

- Runtime API: each `pending_approvals[]` entry, and `approval.required` on the
  authenticated thread surface, now carries the captured tool `input`. An
  omitted `input` means nothing was captured; an explicit `null` is a
  captured value.

- The WeChat bridge (`integrations/weixin-bridge`) now stays inside what
  Tencent's ClawBot allows. A bot may reply only within 24 hours of your last
  message and a handful of times per message, so the bridge sends at most 8
  replies per message you send (`WEIXIN_MAX_SENDS_PER_MESSAGE`). A longer
  answer ends with a "继续" prompt: reply 继续 for the rest. An answer that
  finishes after the window waits for your next message. An expired WeChat
  session (`errcode -14`) now pauses the bridge for an hour, as Tencent's own
  client does, instead of retrying forever. A rejected or rate-limited reply
  is held or backed off rather than resent every second. A reply that WeChat
  accepts without a message ID is reported by `/status` as possibly filtered.

- WeChat approvals are now answered with a short code: reply `1 k7m2fz` to
  allow or `2 k7m2fz` to deny. Codes are single-use, expire after 30 minutes,
  and `/status` issues fresh ones; `/allow` and `/deny` still work. Questions
  the agent asks now reach WeChat, and your next message answers them, by
  option number or in words. A typing indicator shows while the agent
  writes. Chinese command aliases (`/状态`, `/新对话`, `/停止`, …) and `/stop`
  are available.

- The WeChat bridge now accepts only the WeChat account that scanned the
  login QR code unless `WEIXIN_CHAT_ALLOWLIST` says otherwise. Other chats get
  one refusal that names their user ID, where they used to be dropped
  silently. A lock file stops two bridges from sharing one state directory,
  and `dev-up.sh` no longer allows every user by default.

- Skill and plugin downloads and skills registry sync now check the first
  request and every redirect. They refuse `localhost`, loopback, private,
  link-local and cloud-metadata IP addresses and hosts the network policy
  denies, refuse a redirect from HTTPS to HTTP, and stop after five
  redirects. Without a proxy, Codewhale resolves each host itself, refuses
  private answers and connects only to the address it checked. With
  `HTTPS_PROXY` or `HTTP_PROXY` set (lowercase works too), these downloads
  go through the proxy unless `NO_PROXY` matches the host; Codewhale then
  leaves host-name checks to the proxy and checks only IP addresses written
  in the URL. `ALL_PROXY` is not used. If your `[network]` default is deny,
  allow `codeload.github.com` as well as `github.com` for GitHub skill and
  plugin installs.

- `NO_PROXY` now accepts space-separated entries and `*` for MCP servers you
  configure and for skill and plugin downloads, an empty `HTTPS_PROXY` no
  longer hides `HTTP_PROXY`, and a `socks5://` or `socks4://` proxy is asked
  to resolve host names itself instead of Codewhale resolving them locally.

- Local state no longer follows links planted inside a workspace or session
  directory. The continual-harness lock file must not be a link, workspace
  notes are appended without following links below the workspace, session
  snapshots refuse a linked or multiply linked session file, and saving a
  project Fleet profile checks existing project identities without
  following a linked profile directory or file. New lane records and lane
  logs are readable only by their owner.

- The command splitter behind the destructive-command checks treats a
  backslash-escaped quote outside quotes as an ordinary character, as the
  shell does.

- Outside Full Access, background and headless runs now stop for review
  before a disk- or filesystem-destroying command placed inside a subshell
  or a command substitution, including one inside a `sh -c` script.

- Read-only agents and Fleet workers can now reach the network. In Full
  Access, `bash` with `read_only: true` allows outbound connections, so
  `curl`, `git ls-remote` and HTTPS clients work, while all local file writes
  stay blocked. `read_only` does not stop requests that change things on
  remote services. Ask and Auto-Review keep the mode offline, as do a
  `[network]` policy that defaults to deny and a role without the network
  grant. On macOS it reaches internet hosts over IPv4 and a local proxy set
  in `HTTP_PROXY`, `HTTPS_PROXY` or `ALL_PROXY`, but not IPv6 or any other
  port on the Mac's own addresses. On Linux it shares the host network
  namespace, including loopback and abstract unix sockets, like a networked
  workspace-write shell. A networked run is marked `sandbox_network: true`
  in its tool result, and `codewhale run sandbox run --policy read-only
  --network` now honors `--network`. Refs #7040, #5904.

- Plugin suggestions no longer treat Codewhale's own vocabulary as a reason
  to offer a plugin. A message about MCP servers stuck at connecting, or one
  that mentions agents, code, data, models, sessions or tools, no longer
  offers an unrelated vendor plugin; distinctive names, phrases and domains
  still match. The first-party marketplace check rejects the same words as
  manifest keywords. Refs #7036.

- When a route declares its own output limit in `[[custom_models]]`, on a
  named custom (`openai-compatible`) route or a built-in provider such as
  OpenRouter pointed at your own endpoint, `CODEWHALE_MAX_OUTPUT_TOKENS` can
  now raise a request up to that limit instead of stopping at the bundled
  limit for a model with the same name. Automatic requests keep their usual
  size. Without a declared limit the bundled limit still applies, and on a
  named custom route run receipts label it unverified rather than
  documented. Refs #6396.

- When a route publishes its own reasoning levels, Codewhale no longer
  refuses a level the route lists. It sends the level you chose, or the
  nearest level the route publishes, on Chat Completions routes and on
  named custom endpoints that use the Responses or Anthropic Messages
  wire, including `/cache warmup`. When a level still cannot be sent, the
  error names it and lists the levels the route publishes. Refs #6396.

- `codewhale resume` and `codewhale fork` now size a saved session the way
  it is handed over: compact JSON, with the conversation counted once
  instead of also as its derived message copy. A session that is over 8 MiB
  on disk only because of that copy, indentation, abandoned branches or
  finished shell operations opens again. A session whose current
  conversation and Work state alone exceed 8 MiB is still refused before
  anything is written: its file and archive are left unchanged and the
  refusal gives the size it would hand over. Reading the history through the
  Runtime API or the desktop app still applies the 8 MiB limit to the whole
  document. Refs #6955. Thanks @7jrxt42BxFZo4iAnN4CX.

- Saved sessions and crash checkpoints are now written as compact JSON
  instead of indented JSON. Files are smaller (16–27% on the two measured
  sessions from the report), and a session that was over the 8 MiB resume
  limit only because of indentation resumes again. Refs #6955. Thanks
  @7jrxt42BxFZo4iAnN4CX.

- A `codewhale resume` or `codewhale fork` that is refused before it
  reserves anything no longer tells you to recover it with an operation key.
  Refs #6954.

- The input, output and context limits your Codewhale account states for a
  model now apply to its requests. The desktop app and interactive sessions
  take them from the account's model listing, and `codewhale exec`,
  `codewhale review` and the workflow tool read that listing once before
  their first request; if it cannot be read, the run continues with built-in
  limits and says so on stderr.

- When a route states an output limit larger than half its context window,
  as a server that shares one window between input and output does,
  Codewhale compacts the conversation to keep a quarter of the window (at
  most 64K tokens, and never more than the route's request cap) free for the
  reply, instead of reserving the whole request cap, which on a small window
  left about a thousand tokens for the conversation. A request is still
  admitted while at least 128 tokens of output fit, so Codewhale's own
  instructions and tools can fill more of a small window when there is
  nothing to compact. Every request on such a route asks for no more output
  than the window has left after its input, up to the route's usual request
  cap, so a long prompt gets a shorter reply allowance instead of
  overflowing the window. When too little is left, nothing is sent: a turn
  compacts or stops with the usual context message, a compaction summary
  leaves out its oldest history until at least half the reserved allowance
  fits, and any other request fails with a context-length error. Other
  routes are unchanged.

- Once a session file passes 8 MiB, autosave moves all of its abandoned
  branch history to the session's journal archive, instead of keeping up to
  4,096 off-branch entries in the document. `/branch` can still restore
  archived entries. Refs #6842. Thanks @7jrxt42BxFZo4iAnN4CX.

- When a tool result is longer than the share of the context window one
  result may take, the model sees its head and tail and is told to read the
  rest with `retrieve_tool_result`. That tool is now offered whenever a
  result names a saved copy, and `codewhale exec --allowed-tools` no longer
  filters it out. A model on a small window, where most tool output is cut,
  is no longer told to recover output through a tool it does not have.

- A window that cannot save its queued messages because it holds no queue
  lease for the current session now logs both session ids, and failed
  session, checkpoint and queue writes log the raw OS error code. Refs
  #6978. Thanks @SergiuSSoluS.

- When the Linux sandbox cannot be set up (a bubblewrap mount error), the
  shell result says the command did not run, quotes the bubblewrap error and
  gives the ways forward, instead of the generic escalation hint. Nothing
  runs outside the sandbox, and each sandboxed call still fails while the
  cause remains. Refs #7007. Thanks @rafacouto.

- Auto-Review stops a turn after three guardian denials in a row, or ten of
  the turn's last fifty reviews, and the status line says why; the remaining
  calls in that batch are refused without another review. Timeouts and
  failed reviews do not count. Refs #6478.

- Runtime API: `POST /v1/threads/{id}/read` records the newest item a client
  has shown, and `GET /v1/threads/summary` now reports `last_read_item_id`
  and `unread` for each conversation. Marking a conversation read does not
  change `updated_at` or list order, and a marker never moves backwards.
  Refs #6164.

- On Linux, a Runtime owner record from before the last reboot no longer
  blocks recovery when its process id has been reused.

- The HarmonyOS guide now says the Linux ARM64 release runs inside the
  HarmonyOS PC Linux subsystem, an openEuler virtual machine, and lists
  Huawei's documented limits for it. It no longer describes a
  "glibc-compatible userspace", and native HarmonyOS stays on the source
  build. Refs #1072. Thanks @SakuraNeko.

- On native HarmonyOS, npm still installs the Linux build as a best effort.
  If it cannot start, Codewhale prints directions to use the Linux subsystem
  or build from source. The install script also warns that the build is
  untested there; npm 7 and later show that warning only with
  `--foreground-scripts`. Refs #1072.

- Fetching a page that builds its content with JavaScript no longer ends in
  a "no readable page content" error when the page has a title or
  description. `Web` fetch and `web.run` return those, marked `partial`,
  with a note that says why and what to try next. When a Playwright,
  Puppeteer, Chrome DevTools or Computer Use browser tool is connected, the
  note names it so the agent can render the page there. Refs #7038.

- Web search through a model provider's own search tool now checks each
  cited link before returning it, so Codewhale contacts the cited sites
  directly. The check uses the same protections and `[network]` policy as
  `Web` fetch, runs at most four checks at a time for five seconds each, and
  never requests a link that repeats your search query. Links that do not
  load are dropped and listed in the search receipt. The provider's written
  answer moves to a separate `unverified_synthesis` field, and the result
  says how many of the requested sources passed. When none pass, or when
  you ask for recent results only, the search falls back to your configured
  search provider. A cited site your `[network]` policy denies is dropped;
  one the policy would ask you about stays in the results, marked as not
  checked, until you allow its host. A backend that returns fewer results than
  asked is reported as a shortfall instead of an honored result cap, and a
  cited page the provider left untitled is named by its path or host rather
  than shown as a bare domain. Refs #7039.

- Searching for tools no longer unloads tools the agent is using. When the
  deferred toolbox is full, `tool_search` makes room from tools that were
  never called, then the least recently called, and keeps any tool called in
  the current or previous turn. Matches that do not fit, and tools it
  removes, come back with the exact `tool_search` input that loads them
  again. Refs #6969.

- Rendered markdown keeps nested list indentation, a to-do row keeps its
  status word when its title is long, and the approval footer's separators
  sit between its hints. Thanks @Lstarsky0 (#7030, #7033, #7034).

- Fleet tasks can choose an execution environment by declared data,
  capabilities, capacity, persistence and cost, with a preview explaining
  each decision (experimental). Configured Tailscale workers use a pinned
  node identity; placement and transport receipts preserve the selected
  environment and attempt. Declared resources do not reserve capacity.

- A runnable WhaleNet example uses real DeepSeek tasks, Python and a
  TypeScript MCP server to create a bounded analysis capability and reuse
  it in a fresh task after the first worker exits. The example records
  usage, process lifecycles, content hashes and a one-hour capability lease.

- ACP session history uses shared message recognition without depending on
  terminal rendering. Malformed archived-context text stays visible instead
  of panicking during history restoration.

- Linux and OpenHarmony credential storage can traverse directories that allow
  access without directory listing. The private credential directory still
  requires current-user ownership and protected permissions; symlinks remain
  refused. Filesystem-root errors now include the OS cause.

- Each file read and search keeps its own details when activity is grouped.
  Expanding the group and opening a selected item shows that call’s input and
  output instead of an arbitrary sibling’s.
- Local Skills setup creates its example in the project folder Codewhale
  discovers, and its setup and doctor output explain the workspace trust
  requirement. Skills help now points to the searchable Skills view and
  distinguishes it from management.

- Stopped shell jobs read as stopped instead of failed. Their detail view stays
  available after completion, a missing terminal exit code reads as unavailable,
  and delegated jobs identify their named agent. Refs #6931.
- `model list` respects the selected route's catalog instead of adding unrelated
  bundled models. `app/models` reads the captured Runtime's current catalog,
  including named custom routes, regional routes, limits and capability facts.
  Model listing remains available during a running task and reports an
  unavailable owner instead of returning a stale static list. Refs #6396.
- The model picker distinguishes stale catalogs and stale, unverified or
  unavailable pricing instead of calling them live or priced. Unknown
  reasoning support stays unknown, and unusable rates do not drive price sorting.
- Automatic Rust formatting no longer inherits Engine or provider credentials.
  The formatter keeps its normal toolchain and project configuration.
- If an exec session cannot be saved, text, JSON and streaming JSON now
  report the failure and exit unsuccessfully. The answer remains in the output,
  and the lifecycle receipt also records failure. This is not a retryable
  provider error: actions may already have completed.
- Unrelated or malformed requests to the local OAuth callback no longer abort
  sign-in. The listener keeps waiting within the original deadline; state and
  issuer checks still apply, and an authenticated provider denial still ends
  the attempt.
- Automatic goal turns no longer start with an obsolete objective when the
  goal is paused, completed, cleared or replaced while the turn is preparing.
- Updated certificate validation, MCP, and web dependencies to address
  dependency security advisories.
- Shell cards in the default view drop their `output:` and `time:` labels.
  Output rows follow without a label, and a command that ran for a second or
  more shows its duration after its status. Hidden output reads
  `… (+27 lines) · Alt+V:output`, translated, instead of `27 lines omitted`.
  A thought shorter than a second reads `Thought`. A notice that mentions
  "cycle" is no longer drawn as a bold divider.
- A shell card in the default view leads with the model's description, as
  written, and shows the command on its own `$` row underneath, in every state
  and at every width. A card without a description leads with its `$`
  command. A finished, successful command shows only `✓` (ASCII `Y`), without
  `done`; running, waiting for approval, queued, failed and "loaded, not run"
  keep their word, and a narrow terminal shortens the headline before the
  status. A failed card shows its whole command, up to six rows. The `▶ run`
  marker, the `note:` label and the `╭ │ ╰` rail shared by neighbouring tool
  cards are gone in this view; card rows are indented under their headline
  instead. `docs/ACCESSIBILITY.md` now says that every status carries a glyph
  and every state except this one also carries a word. With
  `show_tool_details = true` and `calm_mode = false` the labeled card is
  unchanged.
- ACP editors loading a saved session now receive its earlier messages and tool
  results instead of an empty conversation. Sessions saved by `codewhale exec`
  can also resume through ACP and the Runtime API. Saved reasoning and images
  are not replayed to the ACP editor.
- Replayed ACP tool results and Runtime receipts created from saved history
  now use the live receipt masking rules: private question answers become
  `User input submitted`, and configured credentials are redacted. This also
  covers history import, fork and rewind. Saved model history and the owner's
  session-export view keep their existing behavior.
- `serve --acp` refuses a second ACP owner in the same Codewhale home while
  still allowing an editor to attach to the desktop or HTTP Runtime. If that
  Runtime exits, the ACP guest exits with a recovery message instead of waiting
  for another line from the editor. An unsupported `approval_policy = "never"`
  is refused at startup, before it can fail every new session.
- A web fetch stopped at `max_bytes` returns the readable text received so far,
  marked as truncated. If the cap arrives before readable text, the error names
  the cap and the available recovery instead of making a second request and
  misdiagnosing the page as JavaScript-only. Complete pages retain their normal
  extraction rules.
- Windows state-file publication allows a longer retry window for transient
  sharing, locking and access-denied errors, reducing failures when another
  process briefly holds the destination. Permanent errors are still reported;
  the retry window is now about 1.27 seconds.
- `codewhale doctor --help` lists the doctor's actual options. Account and
  dispatch help no longer promise unavailable account-key storage or cloud
  execution. `codewhale review` rejects `--post` and `--repo` with local-diff
  options before loading credentials or contacting a model.
- `/model` reuses provider catalog data and route-readiness results instead of
  rebuilding them for every row. Its Auto hint no longer constructs the full
  model inventory. Thanks @SparkofSpike (#7026).
- `/feedback` marks shortened descriptions, including with `...` in ASCII-safe
  mode; `/statusline` shows a scroll rail when its list does not fit and then
  drops its padding rows, so a short terminal shows more items; and wide
  `/keys` layouts leave descriptions in the detail pane instead of repeating
  clipped fragments beside it. Thanks @Lstarsky0 (#7025, #7027, #7028, #7029).
- DeepInfra lists newer DeepSeek model IDs alongside its existing defaults.
  The defaults remain unchanged pending a live route check, and the new
  selections do not reserve bare model names that other providers accept.

- `/undo` takes back the latest request and its file changes without requiring
  trust mode, while refusing ambiguous snapshot matches. Trailing whitespace
  in a prompt label no longer prevents a match, and an empty first line in
  another request no longer blocks the whole conversation.
- `exec --auto` help and documentation now state its default Full Access:
  automatic tool approvals, no Codewhale shell sandbox, and trust mode on.
  Selecting any sandbox other than `danger-full-access`, by flag or config,
  keeps trust mode off. This includes `external-sandbox`, which relies on
  host-managed isolation and no longer grants file tools trust-mode access.
  Stream metadata reports whether the requested sandbox is actually enforced.
- Exec flags go before the prompt. A known long flag or `--flag=value` after
  the prompt now produces an error instead of silently becoming prompt text;
  use `--` for literal flag text or a prompt starting with `-`.
- Exec runs that offer tools save sessions in every output format. Exec and
  interactive sessions each keep their own retention allowance, so CI runs
  cannot archive interactive conversations. Live and saved receipts include
  retained terminal failures, and conversation rewinds discard outcomes from
  removed turns so they cannot be attributed to later requests.
- Onboarding lists Ollama, LM Studio, and vLLM even before a local runtime is
  detected, so they can be selected and configured. The `L` filter is available
  during onboarding after local-runtime detection.
- `/fork <id>` now shows the forked conversation. Before, the screen kept
  the previous conversation while the model already had the fork's history.
- With `/translate` on, each translated thinking block lands in its own
  cell. Before, two translations finishing out of order could swap them.
- Pasting text that contains an escape sequence written out, such as
  `print("\x1b[?25l")`, keeps it as pasted. Before, part of it was removed
  from the message box as if it were a stray mouse report.
- A question that appears while you are typing no longer takes an Enter you
  pressed for your message as its answer.
- `/new` and `/clear` start without the previous conversation's goal.
  Before, a paused goal followed you into the new conversation, where
  `/goal resume` picked it up again. The old session keeps its saved goal.
- After `/edit`, sending the revision with Ctrl+Enter replaces the earlier
  message as Enter does. Before, it was appended instead, and the next
  message then undid the wrong exchange.
- In `/resume`, pressing `d` and then scrolling with the mouse before
  answering `y` could delete the session you scrolled to instead of the one
  you chose. The prompt now ignores the mouse, and `y` deletes only the
  session `d` was pressed on.
- Typing a stop word (`stop`, `wait`, `pause` by default) while a turn is
  running cancels it at once. Before, Enter queued the word behind the turn
  it was meant to stop.
- Runtime API fixes:
  - `POST /v1/threads/{id}/undo` accepts `{"turn_id": "turn_…"}` to
    remove that user turn and everything after it. A client that edits a
    message can name it, instead of counting messages back, so a turn
    another client appends meanwhile can no longer make it edit the wrong
    message.
  - Goal events on a thread's event stream now follow the order the goal
    changed in. A set and a clear racing each other could leave the stream
    reporting an active goal after it was deleted.
  - `PUT /v1/sessions` for a thread with a queued or running turn now
    answers 409. Before, it waited for that turn to finish while blocking
    new turns, steering and compaction on every thread.
  - `PATCH /v1/threads/{id}` with a new `system_prompt` now takes effect
    on the next turn. Before, a thread whose engine was already loaded kept
    the old prompt. The change is refused while a turn is running.
  - `POST /v1/threads/{id}/retry` with a blank prompt now answers 400
    without first creating a fork.
  - Connecting a remote computer stops reading the probe response at
    64 KiB instead of buffering all of it first.
  - The computer event cursor can no longer move past an event that has
    not been published yet.
  - `POST /v1/stream` ends when the turn's own record fails to save,
    instead of sending keepalives forever.
- `web_search` can use DeepSeek's new Search API: set
  `[search] provider = "deepseek"` and give it your DeepSeek key through
  `[search] api_key` or `DEEPSEEK_API_KEY`. It returns raw results without
  a model round trip. DeepSeek bills $0.75 per 1,000 searches from
  November 1, 2026.
- In the desktop and web apps, a conversation stays compacted after
  Codewhale restarts or unloads it. Before, reloading replayed every earlier
  turn and then added the summary, so the next request carried everything
  compaction had removed. Each compacting turn now stores the history the
  model continued from, and forks, `/undo` and session exports start from
  it as well.
- When a provider stream fails before any content and Codewhale quietly
  resends the request, the tokens the failed attempt reported are now added
  to the session, goal and sub-agent totals instead of being merged away.
  The context meter still reflects only the request that succeeded.
- Esc, or a Runtime interrupt, now stops a `tool_call_before` hook that is
  still running: its process tree is killed and reaped, hooks queued behind
  it are skipped, and the turn stops at once. Before, the turn waited for the
  hook to finish, and the hook could still change files after the turn was
  reported as stopped.
- With a sub-agent open in the main pane, scrolling and redraws reuse its
  rendered transcript instead of re-rendering every message on every frame,
  and a finished sub-agent's transcript file is no longer reread from disk
  every 400 ms.
- While a slash command is in the composer, the TUI rereads your command
  folders and `config.toml` at most once a second instead of on every frame.
  A command file you add still shows up in completion within about a second.
- In a session long enough to fold its oldest transcript cells (past
  5,000), tool details, expanded tool runs, sub-agent cards and a streaming
  reply keep pointing at the right rows. Each fold had shifted them one row
  too far, so the inspector opened the previous cell's details.
- A sub-agent started with the parent's context that ends without writing
  anything no longer reports the parent's last message as its own result.
- When one reply carries several text blocks, as the Responses route sends
  for separate message items, the conversation now keeps all of them. Before,
  each new block replaced the previous one in the history sent back to the
  model, so it forgot what it had just said even though you saw it. Text a
  provider puts in a block's opening event is also shown now.
- `codewhale serve --insecure` and `codewhale app-server --insecure-no-auth`
  answer only requests addressed to `127.0.0.1`, `::1` or `localhost`.
  Without auth, a website could point its own domain at 127.0.0.1 (DNS
  rebinding) and drive the Runtime API from your browser; such requests now
  get `421 Misdirected Request`. Servers with auth are unchanged.

- Sandboxed commands can no longer reach Codewhale's Runtime daemon socket.
  On Linux with bubblewrap, and on macOS with sandbox network access on, a
  command the agent ran (a test script or a postinstall hook, say) could read
  the owner receipt and attach to the socket that `codewhale serve`, the
  desktop app, the VS Code extension or an ACP session holds. From there it
  could change the sandbox mode, the approval policy or a provider's base URL
  in your config, or start an unsandboxed turn. The daemon's default run
  directories are now on the sandbox's default deny-list, and on macOS no
  socket under a denied path can be connected to. Turning the default
  deny-list off (`sandbox_read_denylist_defaults = false`) also turns this
  off.
- `codewhale web` no longer gives its request proof to whoever holds the
  session cookie. The cookie is scoped to the host, not the port, so a
  listener on another `127.0.0.1` port could receive it, and `GET /` then
  returned the proof that unlocks the whole Runtime API. The proof now stays
  in the tab that opened the session, which keeps working across reloads
  when the browser allows session storage; a new tab opened by typing the
  address needs a fresh `codewhale web`.
- The `codewhale web` approval card shows the request summary, Codewhale's
  reason for asking (such as a sandbox escalation) and every argument of the
  call in full, with the model's own description below, labeled as such.
  Before, when the model had written anything, the card showed only that
  text and never the command, so a prompt-injected model could describe a
  harmful command as a harmless one.
- `/settings` choice lists that don't fit, such as Language and Theme, show
  a scroll rail. Thanks @Lstarsky0 (#7024).
- During an `/mcp` search that finds nothing, the status line says "No
  matches" like the list does, instead of "Nothing on this tab". Thanks
  @Lstarsky0 (#7023).
- Read and list cards show a path inside the workspace relative to it
  ("Reading src/lib.rs") instead of the full absolute path the model sent.
- `/statusline` shows its last two items, Workspace and Git branch, without
  scrolling. The picker had not counted its padding rows. Thanks @Lstarsky0
  (#7022).
- A shell or gate command that the safety check will refuse, such as one
  spanning several lines, is refused at once instead of first asking you to
  approve it.
- Diffs in the TUI number each line only on its own side: a removed line
  shows its old line number and an added line its new one. Unchanged
  context lines keep their indentation instead of starting at the left
  edge.
- A shell card shows a multiline command one line per row instead of running
  the lines together.
- A shell card whose command is waiting on your approval now says
  "waiting for approval" with a still mark, instead of "running (Ns)" with
  a spinner. A command queued behind it in the same step says "queued".
  Elapsed time starts when a command actually begins to run.
- `/color` gives a chat's composer box its own color. Bare `/color` cycles
  through red, orange, amber, green, cyan, blue, purple and pink; `/color
  <name>` picks one and `/color off` returns to the theme. The color is
  saved with that session and survives resume; other chats and the theme are
  untouched. It shows while you are typing, so the focus signal stays.
- Importing a session container or starting a new chat from the launch
  screen no longer carries the previous chat's `/title` onto the new one.
- Shell cards in the TUI:
  - A tool card that finished inside a turn that is still running opens its
    raw detail (tool id, input, output) with Alt-V or a click, instead of a
    rendered message view.
  - The work dock no longer shows a ✓ for a background job that was killed
    or timed out. Killed jobs get a neutral mark; timed-out jobs get the
    failure mark.
  - The keybinding docs now say what Alt-V opens with nothing selected, and
    that clicking a card keeps Alt-V on it while newer cards arrive.
- The TUI uses less CPU while it waits. With an approval, elevation or
  question prompt open, or with only background shells still running after a
  turn, the status spinner and elapsed-time labels refresh once a second
  instead of five times a second.
- On Windows, Codewhale processes that start at the same moment no longer
  lose the built-in plugins. The rename that publishes the built-in plugin
  snapshot now retries a brief sharing or access refusal, as the other atomic
  writers already did, instead of starting without built-in plugins.
- Six fixes from @asto18089, several ported from the Pinvou/CodeWhale fork
  with @zhuowp:
  - Claude 5 models and Haiku 5.5 no longer receive `temperature`/`top_p` on
    routes without exact catalog facts (custom or proxy base URLs, dated
    snapshot ids, Messages-wire gateways), which those models reject with a
    400 (#7014).
  - Kimi keeps a tool whose schema has an empty `items`: the empty node is
    dropped, as Moonshot's schema rules allow, instead of excluding the whole
    tool (#7015).
  - In a session that already has a stamped compaction checkpoint, a user turn
    that pastes a legacy summary header stays an ordinary turn: it anchors the
    round, is kept verbatim and no longer counts as a duplicated summary
    (#7017).
  - Turn-complete events carry their own `turn_id`, `submission_id` and
    `compaction_id`. A send whose route fails to install, and a manual
    compaction whose route is rejected, now end with a failed terminal event
    instead of only an error, so waiting hosts no longer hang (#7018).
  - Anthropic `redacted_thinking` blocks are captured and replayed byte-exact
    on native Anthropic routes, so a tool loop after a redacted block no
    longer fails with the same 400 on every retry. Other hosts withhold the
    block (#7019).
  - A named `[providers.<name>]` table with `wire = "responses"` or
    `"anthropic"` now uses that wire on every turn and across model switches,
    not only for the first request. The app-server's legacy
    `[providers.custom]` table now refuses a non-Chat wire with
    `provider_wire_format_unsupported` instead of forwarding a Chat body
    (#7020; Refs #6997).
- A background shell job that finishes while the agent is still working now
  reaches the model before its next step, instead of only when the turn ends.
  In `codewhale exec`, which stops at the end of the turn, that output used to
  be lost. The background notice now says that a job still running when the
  turn ends is stopped unseen in a headless run, so the model knows to wait
  explicitly when its answer depends on it. Sub-agents no longer pick up the
  parent's finished jobs, and the parent no longer consumes a sub-agent's.
- `codewhale review --base <ref>` gives the reviewer the `base..HEAD` commit
  messages as the author's stated intent, in a field of their own that it
  checks against the diff and reports on when the two disagree. They are
  treated as claims, not instructions, and capped at 8,000 characters.
- `codewhale --resume <id>` after the TUI was killed mid-turn keeps the
  interrupted turn. Before, the resume stamped the older saved document as
  newer than the crash checkpoint, and the checkpoint, the only copy of
  that turn, was then discarded as stale. `--continue` was not affected.
- Three session data-loss paths are closed:
  - `/load` of an older exported copy of a session no longer replaces the
    newer saved conversation with the same id. It refuses and points to
    `/resume`. Before, the next autosave deleted every turn made after the
    export.
  - A journal archive append that was cut short (disk full, or a kill)
    is trimmed back to its last complete line before the next append.
    Before, the next save glued new entries onto the torn line. That made
    the whole archive unreadable, and the document had already dropped
    those entries.
  - Launching with a legacy crash checkpoint keeps it when migrating it to
    the per-session format fails, instead of deleting it.
- Sub-agents stay within a turn's tool allow-list. `exec --allowed-tools`, a
  Runtime API `allowed_tools`, and a command's `allowed-tools:` frontmatter
  narrowed only the parent. A sub-agent it started got the full tool
  surface, including `bash`, `write` and `edit`.
- A `workflow` plan written with `nodes` (the declarative shape in
  `docs/WORKFLOW_AUTHORING.md`) is now judged for approval from its compiled
  plan, the same one the run uses. The old reader missed fields nested inside
  `agent` and `branch` nodes. A plan with write children could then start
  with no approval card, the card could say "Read-only plan", and the
  receipt recorded the run as approved.
- The other whole-file writers now refuse to replace an existing file that
  is unread or stale, as `write` does: `apply_patch` with `replace`, and the
  `write_file` and `File action=write` paths that older prompts still call.
  A successful patch counts as a read, so patch-then-write still works.
  `fim_edit` honors the read deny-list. It also refuses to write when the
  file changed while its completion was running, which used to overwrite
  your edit.
- `grep_files` (also `File search_content`) aimed at a single file, `rlm`
  `open` with `file_path`, and the cache-maximal working set now honor the
  read deny-list. Each read files such as `.env` past the check and returned
  their lines to the model. A deny-listed working-set file is skipped with a
  note.
- A `tool_call_before` hook that answers `ask` now always shows the approval
  prompt, as `docs/HOOKS.md` promises. Before, an earlier "approve for
  session" or a conversation grant for the same command answered it
  silently, so a hook could not re-gate a command the person had already
  approved once.
- `validate_data`, `review` and `verify` honor the read deny-list, as `read`
  does. They read files such as a workspace `.env`, or in trust mode
  `~/.aws/credentials`, without the check. `validate_data`'s TOML parse
  error could quote a line of such a file back to the model, and `review`
  and `verify` sent the whole file to the provider.
- Commands that start outside the shell tool now get the same sandbox as
  shell commands:
  - `terminal_*` PTY sessions used a default sandbox with no credential
    deny-list, so on macOS they could read `~/.ssh` or `~/.aws` while `bash`
    could not. On Linux they skipped bubblewrap, so workspace-write refused
    them. They now use the session's shell sandbox, and they refuse to start
    when commands run in an external sandbox backend.
  - Runtime API thread jobs (`POST /v1/threads/{id}/jobs`) started before the
    thread's first turn ran without bubblewrap and without the deny-list.
    They now get both, and they are refused when an external sandbox backend
    is configured, since a job starts a local process.
  - `codewhale run sandbox run` ignored `prefer_bwrap` and the deny-list.
    When no OS sandbox could enforce the policy, it ran the command
    unconfined. It now refuses.
  - On Windows, `bash` with `interactive: true` skipped the read-only check
    that every other command path applies. It is now refused like the
    others.
  - A sub-agent's posture line could say the local OS sandbox applied when
    its shell did not use one. It now reports what that shell actually
    uses.
- `write` refuses to replace an existing file that has not been read in this
  session, or that changed after it was read. The File `edit` action already
  made this check. Before, a whole-file write could overwrite contents the
  model never saw, or a change you or another agent made after the model's
  last read. Creating a new file is unchanged, and a file Codewhale wrote
  itself counts as read. The refusal names the recovery: read the file, then
  write again.
- `codewhale exec` warns again when the sandbox posture asks for confinement
  but no OS sandbox can enforce it, for example on a Linux host or container
  where bubblewrap cannot start. With no external sandbox backend configured,
  which is the default, the check read the absent backend as present, so the
  warning never printed and commands ran unrestricted with no notice on
  stderr. Found while proving the #7007 fix end to end in a container.
- The middle working mode is called Work everywhere in the TUI: the footer
  chip, the mode name and description, the hotbar action, settings errors,
  `/context` and exports, and the matching locale strings, which now use each
  language pack's existing word for it. The hook contract is unchanged:
  `DEEPSEEK_MODE` and `DEEPSEEK_PREVIOUS_MODE` still report `ACT`, and saved
  settings still read and write `agent` (Refs #6466). The `/statusline` Mode
  hint says Work too. Thanks @Lstarsky0 (#7012).
- The model catalog now carries current models from Anthropic, Google and
  Meta. Anthropic: `claude-opus-5-5`, `claude-sonnet-5-5`, `claude-haiku-5-5`
  and `claude-fable-5-1`; the Auto router's cheap tier and the Scout companion
  stay on `claude-haiku-4-5`. The `anthropic` default moves to `claude-sonnet-5-5`, and no default
  uses `claude-sonnet-4-5`, which retires on 2026-11-30. OpenAI's GPT-6
  family (`gpt-6-sol`, `gpt-6.1-sol`, `gpt-6-luna` and `gpt-6-astra`) is left
  out of the direct route because OpenAI does not support normal tool calling
  for them over Chat Completions. Google: `gemini-4-argon` and
  `gemini-3.8-flash`. Z.ai: `GLM-5.3-FlashX` is not offered because the
  Coding Plan endpoint the zai route defaults to does not serve it. Meta:
  `muse-spark-1.3`, `muse-spark-1.3-contributor` and the `muse-wonder-1.0`
  preview join the route, which stays on its previous `muse-spark-1.2`
  default.
  Several ids are retired. Xiaomi MiMo now defaults to `mimo-v2.6-pro`, and
  configs naming `mimo-v2.5-pro` or `mimo-v2.5` send `mimo-v2.6-pro` and
  `mimo-v2.6-flash`, because Xiaomi rejects the old names from 2026-10-21.
  A `[vision_model]` that names either old id gets the same mapping.
  `gemini-3.7-flash` and `gemini-3.5-flash`, which Google already serves as
  `gemini-3.8-flash` and `gemini-3.6-flash`, are now selector aliases of those
  models. `qwen3.8-max-preview` is gone from the Model Studio rosters. MiniMax
  M2.7 and M2.5 (including highspeed) leave the fallback picker before
  MiniMax closes them to new users on 2026-10-19, and keep working for
  existing configs until they retire on 2026-11-18.
- Direct DeepSeek routes now send `deepseek-flash` for `deepseek-chat`,
  `deepseek-reasoner`, the `flash`, `deepseek-v4flash`, `flash-vision` and
  `deepseek-v4flashvisionexp` shorthands, and the Auto router's fast tier.
  `codewhale model set` and `/provider` now write `deepseek-flash` for those
  shorthands too, matching what `model = "flash"` and `/model flash` resolve
  to.
  DeepSeek has retired the V4 Flash and V4 Flash vision models. It still
  accepts `deepseek-v4-flash` and `deepseek-v4-flash-vision-exp`, but serves
  them with V4.1 Flash, bills them at the Flash price, and calls that routing
  temporary. Turns on either name from 2026-09-10 04:00 UTC are now priced at
  the Flash rates ($0.003 cache hit, $0.15 cache miss, $0.60 output per
  million tokens off-peak, doubled at peak) instead of the old V4 Flash rates,
  which overstated a cache hit by about 2.3 times. The vision name was not
  priced at all before. Earlier turns keep the rates they were billed at,
  including turns recorded under a shorthand. On NVIDIA NIM, OpenRouter,
  Novita, Fireworks, SiliconFlow, SGLang, vLLM, DeepInfra and Together,
  `deepseek-flash` selects that host's V4 Flash model, so the `flash`
  shorthand keeps working there. On OpenCode Go, `deepseek-flash` and the
  `flash` shorthand select Go's `deepseek-v4.1-flash`; until this fix,
  `/provider opencode-go flash` was rejected as an invalid model.
- When `$SHELL` is zsh, the `bash` tool now runs commands with zsh's NOMATCH
  and EQUALS options off. Common Bash idioms such as `grep --include=*.rs`
  and `[ "$a" == "$b" ]` now run instead of failing with `no matches found`
  or `= not found`. In 310 local DeepSeek sessions, 334 commands had failed
  this way, which silently dropped searches the model believed it had run.
- `task_shell_wait` is now in the first-turn toolbox. A `bash` command that
  moves to the background now tells the model to call it directly. Before,
  every long build or test cost a `tool_search` round trip and a tool-catalog
  re-pin, and models often polled with `sleep` instead.
- `codewhale exec` receipts no longer report an empty final answer when a
  background shell finished after the model answered. This happened in 52
  of 185 DeepSeek exec runs, and a fleet worker then recorded no answer.
- A reasoning-only response cut off at the output limit is no longer re-sent
  up to two more times on Responses routes such as `deepseek-flash`. It now
  fails with the output-limit message. The engine's own check missed the
  `incomplete:` prefix that the Responses parser adds.
- `tool_choice: "none"` now reaches the provider on Responses routes and on
  DeepSeek Chat routes with thinking on. Compaction and final-report
  requests rely on it; DeepSeek documents it as valid in thinking mode.
  `required` and named choices are still not sent while DeepSeek is
  thinking, because that returns a 400.
- A DeepSeek Chat response that ends with `insufficient_system_resource` or
  `aborted` is now treated as incomplete, not as a finished answer.
- On DeepSeek, the Auto-Review guardian now asks for low reasoning effort.
  It used to leave thinking at DeepSeek's default (high), so the reasoning
  could use up the guardian's 4,096-token answer budget, report the review
  as unavailable, and stall auto-approval.
- Durability and blocking-call fixes from the #6553 and #6555 audits:
  - On Windows the updater syncs the staged binary, tries an atomic replace
    first, and reports where the previous binary is if restoring it fails.
  - Config writes sync the temp file before the rename.
  - The task store, Fleet run and receipt reads, and session listing now
    run off the async runtime.
  - Worktree names that are empty, start with `-`, or contain `..`, `\` or
    control characters are refused. `git worktree add` gets a `--`
    separator before the path.
  - The boot snapshot prune repairs a HEAD that names a missing commit
    before pruning, instead of logging "bad object HEAD" (Refs #6978).
- Typing into a terminal dock that has no sessions no longer shows the
  "reset or lost" error. Thanks @Lstarsky0 (#7010).
- The `/mcp` Extensions panel's detail pane grows to fit its wrapped text,
  up to a third of the panel, so names, descriptions and details are no
  longer cut off at 80×24. Thanks @Lstarsky0 (#7011).
- When a `tool_search` activation pushes an earlier deferred tool out of the
  bounded conversation toolbox (8 tools, 16 KiB of schemas), the search
  result now names it under `evicted_tool_references`. Before, the tool
  silently disappeared from the next request, and a model could go on
  calling it. A tool called in the current or previous turn is never
  evicted, so the toolbox can briefly hold more than that. Thanks @asto18089 for the cost and correctness analysis
  (Refs #6969).
- An ACP client that asks how to turn on Full Access is now told the
  routes that work: start the server with `codewhale --yolo serve --acp`,
  or set `yolo = true` in config.toml. The hint used to recommend
  `--approval-policy full-access` or `approval_policy = "full-access"` in
  config.toml. Both are refused when Codewhale starts, because config.toml's
  `approval_policy` only accepts on-request, untrusted, never, auto and
  suggest. Thanks @harryvizcaino-oss for the Paseo report (Refs #6992).
- On Linux, a credential directory the sandbox hides no longer breaks every
  sandboxed command when it is reached through a symlink, such as `~/.kube`
  linked into a synced dotfiles folder or a `~/.config` that links
  elsewhere. Each command used to abort before running with a bubblewrap
  mount error ("Can't mount on symlink destination"), because the mask was
  placed on the link. The mask now goes on the directory the link resolves
  to, so the credentials stay hidden through the link. Thanks @rafacouto for
  the report and the standalone bubblewrap reproduction (Refs #7007).
- `/help` keeps its head-noun shortening to English. In German and
  Indonesian it had kept the first and last words of a long description,
  which can say something else (`Periksa penyedia aktif` instead of
  `Periksa saldo akun`). Other languages now shorten to whole words from the
  start. Thanks @Lstarsky0 (#6995).
- `/theme` right-aligns its row numbers, so names, swatches and taglines in
  rows 10 and later line up with rows 1–9. Thanks @Lstarsky0 (#6998).
- `GET /v1/settings/schema` accepts `?locale=<tag>` and resolves row labels,
  descriptions and option labels in that locale, with the configured
  `locale` as the default. The desktop sends the interface language it
  shows, so a desktop opened from the Finder or the Dock on a Chinese
  system, which has no `LANG`, no longer lists its Settings rows in English
  under Chinese headings.
- `codewhale --continue` reopens a session whose terminal was closed or
  killed mid-turn. It used to print "Recovered interrupted session" and then
  exit with "session … is open in an interactive Codewhale session": the
  recovery had registered the session as this process's own live session,
  and the resume step that follows refused it. Recovery now holds the
  session's lease only while it promotes the checkpoint, as `--resume <id>`
  does.
- Queued messages restored from an earlier launch or another session are no
  longer sent automatically. They wait in the queue until `/queue send <n>`
  sends one or `/queue clear` discards them. The restore notice says so and
  is now also written to the transcript, because the "Resumed session" status
  used to hide it. Messages queued in the current session still send in order after each turn,
  ahead of the held ones. Before, restored messages went out one by one after
  your next message. On a machine where the queue file could not be cleared,
  that re-sent the same old messages at every launch (#6978). Editing a held
  message with ↑ and cancelling the edit puts it back as an ordinary queued
  message. A failed queue write is logged with the OS error and session id.
  Thanks @SergiuSSoluS for reporting the re-delivered turns (#6978).
- A long session whose history holds more images than its model accepts in
  one request no longer becomes permanently unsendable. When a provider
  refuses the number of images (for example vLLM's "At most 3 image(s) may
  be provided in one prompt", "too many images" or "maximum number of
  images"), Codewhale learns that limit for the provider and model (the
  number the provider states, otherwise half the images sent) and resends
  with only the newest images attached. Each older image is replaced by a
  fixed note telling the model it remains in the session and not to guess
  what it showed; a tool image's note says to take a fresh observation, such
  as a new screenshot, rather than repeat the action. Each resend carries
  strictly fewer images, there are at most three per turn and never an
  unchanged one; after that the turn ends with an `image_count_exceeded`
  error and the next message uses the learned limit. A stated limit of 0
  sends images as text, as for a model without image input. Before, a count
  rejection either ended every later turn the same way or was misread as
  "no image input" and stripped every image. The window moves in steps of a
  quarter of the limit, so the cached history prefix changes only once every
  few new images. Each change is recorded as a `request_image_window` event
  (runtime threads store it as a status item with that code, `exec
  --output-format stream-json` prints it and the TUI shows it), and
  `/preview-request` and the compaction summary request apply the same
  window. A summary request refused for its image count teaches the limit
  too, and the context recovery that sent it retries under that limit. A
  sub-agent no longer retries a count rejection as a transient
  failure. Known limits: nothing changes until a provider has refused once,
  and no documented per-model limits are applied; the learned limit is kept
  in memory per engine and per sub-agent, so a restart learns it again with
  one refused request; the oldest images go first, user attachments
  included; a refusal that arrives mid-stream ends that request and only the
  next send uses the limit; a gateway that reports the refusal as a 5xx is
  retried unchanged by the transport first; a request-body size (HTTP
  413) refusal on an ordinary turn still has no recovery; and the context
  budget estimate still counts every stored image, including those the
  window sends as notes, so a small context window can still trip context
  recovery.
- Switching provider is now refused while a turn is running, as model,
  thinking and permission changes already were. The refusal covers
  `/provider <id>`, the provider picker, a custom provider, setup and login
  flows, and adopting a local Ollama. The status line reads "Provider is
  locked while a turn is running — press Esc to interrupt first". Before, a
  mid-turn `/provider <id>` replaced the engine under the running turn
  (Refs #2982).
- `/init` now asks the model to write `AGENTS.md` in the interface language
  (for example Simplified Chinese when the TUI runs in zh-Hans), headings
  included, keeping commands, file paths and code identifiers as they are.
  Before, the prompt always said "Write in English". The non-interactive
  `codewhale init` template is unchanged and still English
  ([#6964](https://github.com/codewhale-hq/Codewhale/issues/6964)). Thanks
  @Asteria1028.
- A shell command, shell input or verifier that contains an invisible or
  bidirectional Unicode character is now refused before any approval card or
  reviewer call in Ask, Auto-Review and Never. This covers zero-width spaces
  and joiners, bidi marks, overrides, embeddings and isolates such as U+202E,
  tag characters, stray variation selectors and terminal control characters;
  ASCII control keys sent as input to a running program, such as Ctrl-C or an
  arrow key, stay allowed. The refusal names the code point and its position,
  because the approval card and other clients cannot show the character: the
  terminal drops it and other renderers may reorder the line around it. To
  use the character on purpose, resend the command with it written as a shell
  escape, for example `$(printf '\342\200\256')`. Emoji sequences, keycaps,
  subdivision flags and one variation selector after CJK or emoji text are
  unaffected; a joiner or mark inside Persian, Arabic-script, Indic or Hebrew
  words is refused too.
  The executed command is never rewritten, and Full Access is unchanged.
- A `curl` or `wget` whose request body uploads a credential is now held by
  the built-in safety gate. This covers `-d`/`--data*`/`--json`/`-F`/
  `--url-query`/`-T`/`--upload-file`/`-H @file`/`--post-file`/`--post-data`
  (and wget's abbreviations of them) carrying `.env`, `~/.ssh/id_*` (public
  `.pub` keys excepted, judged per comma or brace alternative),
  `~/.aws/credentials`, `.netrc`, a key file, a secret-named variable such as
  `$GITHUB_TOKEN` or `$OPENAI_API_KEY`, or stdin fed from one of those, from
  `env`/`printenv`, or from `echo`/`printf`/`<<<` of a secret-named variable.
  A shell command, shell input or verifier over 64 KiB or 4,096 words whose
  text contains `curl` or `wget` anywhere, or one nested too deeply to read,
  is held the same way under its ordinary heading, with a reason saying it
  was too large or too deeply nested to check. Ask shows a card headed
  "Upload credentials (…) with `…`" that a session grant or saved allow rule
  cannot answer; Auto-Review and Never deny the call. Runtime clients receive
  the same heading as the approval `summary`. A literal request header
  (`-H "Authorization: Bearer $TOKEN"`) is not affected, and other upload
  tools (scp, rsync, nc, httpie, `aws s3 cp`), secrets inside an ordinary
  file, here-documents, `$(printenv NAME)` inside a value and a credential
  name split across a brace or quotes (`.net{rc,}`, `.n""etrc`) are not
  detected. Full Access is unchanged.
- Switching provider, model route, profile or workspace, or changing plugins,
  while a `/compact` is running or queued no longer leaves the session stuck.
  The pass on the replaced engine is stopped and the transcript says "Making
  room stopped; the conversation was not changed". Before, `/new`,
  `/new --force` and `/resume` were refused with "context compaction is
  running" or "a manual compaction is queued", and `/compact` answered
  "Already making room.", until Codewhale was restarted. A `/compact` still
  waiting for a free engine slot is carried to the new engine as before. A
  context purge caught by a switch cannot be stopped: the replaced engine may
  still finish and bill its request, and the transcript now says "Session
  cleanup was abandoned with the replaced engine; the conversation was not
  changed" instead of blocking `/new` with "session cleanup is running". A
  turn still running when the engine is replaced is not covered and can keep
  `/new` refused. Thanks @luestr for reporting the refusal in #6981; this is
  one way to reach it, and the report stays open until the blocker that
  0.10.2 names confirms its cause (Refs #6981).
- DeepSeek on the Responses route (the `deepseek-flash` default) no longer
  fails with `400 reasoning_text must be passed back` when a session replays a
  tool call that has no stored DeepSeek reasoning: a turn that was interrupted,
  ran with thinking off, came from another provider, or where the model wrote
  text before its tool calls without visible reasoning. Codewhale now sends each
  assistant turn's reasoning first, ahead of its text and tool calls, using the
  same `(reasoning omitted)` placeholder the Chat route already uses when there
  is none. Live probes on 2026-10-19 returned 400 for text → reasoning → tool
  call and for no reasoning, and 200 for reasoning → text → tool call. The same
  multi-step task that failed in 2 of 4 runs on the first 0.10.2 candidate
  passed 6 of 6 with the fix. On Chat, DeepSeek enforces this only for
  tool-call turns, which were already covered.
- At reasoning effort `max`, the first-party DeepSeek route now asks for up to
  131,072 output tokens, DeepSeek's documented default at that effort, instead
  of 65,536. Every other provider and effort keeps 65,536, and explicit
  overrides and route limits still apply.
- `codewhale exec --output-format stream-json` adds the provider's
  `finish_reason` to each `turn_usage` record, so a tool-call stop can be told
  apart from an output-limit stop or a provider abort. The field is omitted
  when the provider reports none.
- The `/statusline` picker's item hints are localized in all 15 UI languages
  instead of always showing English.
- A custom OpenAI-compatible relay's model list is now discovered. Four
  separate defects kept it out of `/model`: a roster answering both `data` and
  `models` was rejected as a duplicate field; only the active route was probed;
  `/v1/models` was authenticated with `x-api-key` whenever the route declared
  `wire = "anthropic"`, which a relay that rejects that header answered with
  `401 missing_api_key`; and the picker's default view then hid the relay's own
  rows. The startup probe now covers every configured relay, a built-in
  provider name pointed at a private endpoint (`[providers.openai]` against a
  relay) counts as a relay, and the provider panel no longer reports its
  catalog missing while listing it. Thanks @SparkofSpike (#7013).

- The footer preview in `/settings` now uses the footer's own words and
  colours, in the UI language: Startup mode Work previews `● ask   work`
  and Plan previews `● read only   plan`, as the footer under the composer
  shows them. Thanks @Lstarsky0 (#6993, Refs #6466).

- `/resume`, `/load`, and a provider, profile or plugin change keep
  configured stdio MCP servers running, as `/new` already did: the replacement
  engine adopts each live process when its workspace, MCP backend and server
  config are unchanged. A workspace switch still restarts every server, and
  servers added at runtime still close.
- Provider lists no longer show two "MiniMax" rows or four "Alibaba Cloud
  Model Studio" rows. The variant endpoints are labelled "MiniMax (Anthropic
  API)", "Alibaba Cloud Model Studio (Token Plan, Anthropic API)", "Alibaba
  Cloud Model Studio (Coding Plan)" and "Alibaba Cloud Model Studio (Coding
  Plan, Anthropic API)"; the default MiniMax and Model Studio rows keep their
  names.
- Compaction no longer fails with "Chat API response missing choices" on
  gateways that wrap a non-streaming Chat Completions response as
  `{"data": {"choices": ...}, "success": true}`, such as Sub2API in front of
  Cline. A response with top-level `choices` parses as before, and an envelope
  without `success: true` still fails. Thanks @luestr for the response headers
  and sanitized body in #6981; the `/new` refusal reported there is not
  changed by this fix.
- Experimental extension host: a plugin can no longer provide the core
  `subagents` service. Its activation fails with "extension may not provide
  core service `subagents`", as it already did for `agents`, `approval` and
  the other core names. Codewhale's own sub-agents and the tools they can use
  are unchanged.

- OpenHarmony builds on Windows select Ninja, with an SDK-bundled fallback and
  a clear error when it is unavailable. The CLI keeps its download and Work
  context integrity checks available on OHOS by sharing an ungated SHA-256
  helper (thanks @shenjackyuanjie, #6989; reported in #6988).

- Windows mouse-wheel scrolling is restored after returning from the external
  editor. The handoff now releases both Windows console mouse capture and
  terminal mouse modes. Thanks @SparkofSpike for distinguishing terminal
  scrollback from transcript scrolling in #6652; the separate hours-long
  scrolling slowdown still needs reproduction.
- Shell classification accepts PowerShell’s call operator, quoted ampersands
  and combined output redirection without losing destructive commands in
  nested shell payloads or after command separators. Thanks @SparkofSpike
  for the diagnosis and fix in #6929, and @jayanthvee for the detailed
  Windows report in #6963.
- Windows commands that cannot be classified use the normal approval path
  with a direct explanation. Ask can request approval and Auto-Review can
  consult its reviewer; an unclassified command is no longer reported as an
  npm-launcher kill. Actual unbounded `node.exe` image kills keep their hold
  in reviewing modes; Full Access continues to bypass that floor. Thanks
  @jayanthvee for separating these cases in #6963.
- Pasting while a modal is open no longer changes a history-search query
  hidden underneath it. Existing modal key ownership and hidden-caret guards
  remain in place. Windows Terminal IME preedit is still controlled by the
  terminal; native IME retesting remains open (#2323).

- `codewhale model list`, `model resolve`, the model picker, sub-agent model
  validation and Runtime facts read endpoint-scoped catalog facts. `model set`
  saves the exact route selection, and `app/models` projects the captured
  Runtime's catalog. Compatibility aliases, advisory route checks, the agent
  `ModelInfo` capability flags and HTTP app-server route admission still read
  the bundled curated overlay; admission uses it only to reject a model the
  catalogue knows for a *different* provider. `model resolve` now prints
  `limit_overrides` whenever the resolver applied a sourced override, so a
  context or output limit names its origin instead of looking catalog-native.
  Cost estimates
  preserve complete price tiers, calculate exact decimal amounts per request,
  and freeze rates at dispatch.
  Missing rates or required usage breakdowns stay unpriced; public prices do
  not establish account access. A model priced only by a live models.dev
  refresh gets a cost estimate at the same confidence as bundled models.dev
  prices instead of showing as unpriced. The offline seed records its source snapshot
  and keeps absent default wire IDs as dated compatibility fallbacks. Refs #6396.

- Desktop and HTTP app-server turns feed an existing shared pet companion when
  its followed session has no live producer. Automatic selection is checked
  atomically by the owner; a live TUI keeps its source. The Runtime producer
  forwards activity metadata only and releases its connection after a 12-second
  completion tail. Refs #6155, #6139.

- `bash` accepts an optional `description`, shown on its card. It never
  changes execution, approval matching or Auto-Review input.

- A first launch with no key or route now opens the composer. Codewhale asks
  for a provider when you send your first message, keeps the message in the
  box, and offers a local model only when a local Ollama server answers. The provider list
  now shows what you type to filter it during first-run setup.
- Removed the own-sandbox cloud dispatch (`--own-sandbox`, `/dispatch`,
  `agent runtime:"cloud"`, the `cloud-agent` alias, and the `--confirm`,
  `--remote`, `--branch`, `--cwd`, `--status` and `--list` options).
  `codewhale dispatch "<task>"` now runs only through the signed-in account,
  with its quote and EU-compute consent. Cloud computers and accounts are
  paused for new users, so `codewhale dispatch` is not available to them.
- `codewhale dispatch` uses the account's neutral wording for cloud errors,
  runs for the quoted seconds unless `--seconds` is given, and asks for consent
  only when both stdin and stdout are terminals. It refuses a message that was
  not read as new Work, and prints the Message ID.
- MCP servers now connect when a session starts, including servers from
  enabled plugins; set `lazy = true` on a server you configure to connect it
  on demand instead. Finishing an OAuth login reconnects just that server, and
  `/mcp reload` redials every server that is not `lazy` and reports how many
  are not connected out of the configured total.
- The MCP status no longer stays at "connecting" after the servers have
  finished. The final status was lost when it arrived while a reply was
  running, when the interface was busy, or when the last server was removed;
  the newest status is now kept until the interface can show it. Refs #7035.
- `/new` keeps configured stdio MCP servers running: the next conversation
  adopts each live process when its workspace, MCP backend and server config
  are unchanged, and dials only what is missing. HTTP/SSE servers reconnect
  so they pick up current credentials and network policy; servers added at
  runtime and plugin-contributed servers are closed with the conversation.
  A workspace switch still restarts every server, and the MCP panel and
  `/mcp` now show the new engine's status instead of staying stale.
- The mobile page retires an approval card's Allow and Deny buttons when that
  approval is decided from another client, cancelled or timed out, and shows
  which happened.
- Settings name compaction "Compact at" with a plain-language hint, explain
  Input history as the number of sent messages kept for recall, and label the
  Anthropic-compatible DeepSeek endpoint "DeepSeek (Anthropic API)".
- Running shell commands open an inspector with their output and status. It
  follows new output until you scroll back, and drops Stop once the command
  ends. `Alt+V` opens the card you clicked, even after newer cards arrive or a
  tool run collapses around it. `/jobs wait` and `/jobs poll` open the same
  inspector instead of freezing the screen for up to 5 s, a shell row in the
  work dock opens it too, and a task row opens `/task show` instead of failing
  with "Job … not found" (#6931).
- In `/setup`, `u` and `d` act only on the working-agreement step. Pressed on
  another step they no longer close the wizard and switch your agreement off.
- `/setup` no longer says "You're ready." when no model is connected; its last
  step asks for a provider and lists the P and C keys it accepts. A rejected
  API key's reason stays visible at narrow widths.
- First run with a local Ollama model continues to the trust question and the
  ready screen instead of ending onboarding, and the next launch no longer
  starts onboarding again.
- A turn that ended in failure reads as an error, live and after resume. Retry
  notices stay in the transcript instead of flashing a red error that hid the
  recovery.
- File edits show as patches with their change summary once. Tool status
  words read `done`, `failed` and `loaded, not run` everywhere, and a tool
  that only loaded no longer gets a done check.
- Delegated agents' cards name the tool they are running instead of
  "Core tool <call id>".
- Markdown: a line like `#6235 fixed it` is no longer a heading, headings
  render inline code and emphasis, and tables draw one rule under the header
  instead of one between every row.
- The approval card shows its field labels and description in your language in
  every locale, not only Simplified Chinese.
- `/mode work` says "Switched to Work mode.", and `/zidong` says it switched to
  Full Access. `/overview` and `/setup` call the mode Work.
- The language screen points to `/config locale <tag> --save`, the Korean
  Never chip says it allows nothing, and the elevation dialog's Abort says it
  skips only that tool call.
- Less work on the UI thread and less memory per turn:
  - the context meter keeps its estimates for unchanged history;
  - tool calls share the turn's history instead of copying it;
  - compaction checks pressure with one pass;
  - write_atomic sweeps a directory for stale temps at most hourly;
  - the pet costs nothing while hidden;
  - `GET /v1/usage` reads the turn store once, not once per thread;
  - each save's session cleanup no longer reads every session's cost ledger;
  - sub-agent checkpoints copy only the tail they keep;
  - the underwater theme paints its background once per frame.
- `/resume`, `/load` and other session changes that cannot run yet now list
  what is still busy and how to stop it. Thanks @SparkofSpike (#6948).
- Sessions that ended without a clean exit show `interrupted` with their age
  in the session list.
- `codewhale logout` also deletes a stored legacy sandbox token.
- `codewhale lane list` prints an empty list instead of failing when no lane
  has been started, `codewhale completion` no longer errors when its output
  pipe closes early, and `session-diagnostics`, `receipts` and `features` help
  and errors say what to pass and where to find saved sessions.
- A missing `--config` file, a missing `-C` workspace directory and an unknown
  `--profile` now fail at startup with a clear message.
- `codewhale web` works when `$HOME` sits under a root-owned symlink.
- Typing `/exi` and pressing Enter now completes the command instead of running
  a different destructive command (`/exit`, `/clear`, `/new`, `/logout`,
  `/restore`).
- The Shift+Tab permission hint stays in the footer while in Auto-Review and
  Full Access.
- An idle pet view no longer builds animation frames while nobody is
  looking at it (#6728).
- On the pet main view, `Ctrl+]` cycles the pet's views: the
  companion `whale`, a crisp local `cove` whale without the fog, `braille`,
  `pixels` (kitty graphics), `particles`, `whale-girl` and installed avatar
  packs. Terminals with the kitty keyboard protocol can also send `Ctrl+Tab`
  and `Ctrl+Shift+Tab` to move forward or back; Terminal.app uses those to
  switch terminal tabs, so use `Ctrl+]` there. The footer names the view, and clicking
  it cycles. A view that cannot draw shows its fallback and says what it
  needs, for example `pixels needs kitty graphics · showing particles`.
  `/pet avatar <key>` jumps to a view, and the `/pet` usage lists every view,
  `style` and `language`.
- `F6`, `F8` and `F9` work on the pet main view, not only in the `F5`
  inspector. Every F-key hint on macOS, including the help overlay, reads
  `fn+F5`, `fn+F8` and so on, including in ASCII-safe mode. `/pet on`, `F8`
  and `F9` restart a companion view that stopped, so "/pet on retries" is
  true. A failed launch shows its own reason, a successful one says
  `habitat open`, and pressing `F8` several times while the companion starts
  opens one tab. `F8` and `F9` also restart a stopped companion from the inspector.
- The live dot whale stays dense in large panes, the whale-girl sprite scales
  by whole pixels, and avatars, the particle grid and the pixel view no longer
  show the whale through them. Avatars follow your theme and
  `CODEWHALE_ASCII_SAFE`, the pixel view's image is a whole fraction of the
  terminal's pixel size, and the pet's view worker sleeps until its next
  deadline instead of waking every 2 ms.
- The terminal dot whale respects studio brightness and sleep dimming. Normal
  companion startup no longer shows a missing-service notice, avatar atlas
  notices match the current frame, and pet fallback descriptions are translated.
- README: `codewhale exec --auto` is shown for headless runs that edit files
  or run commands.
- `bash` now moves a foreground command to the background after 30 s and
  reports the elapsed time and how long ago it last printed output.
  `task_shell_start` is removed.
- Every change of effective permission now writes a `Permissions changed to …`
  line in the transcript, and runtime threads record it as a `status` item and
  a `thread.permissions_changed` event.

- The bundled first-party catalog pins marketplace revision
  `2e3a6fba453c9b34d5b1444ab5bd6edc7b119189` with 19 catalog entries,
  including the bundled Skills pack. Installed bundles carry the reviewed
  Computer Use and bridge fixes and the MIT license.
- `codewhale app-server` no longer serves `GET /jobs`, which was always empty;
  background jobs are `GET /v1/jobs` on the Runtime API (#6513).
- `codewhale app-server` started inside a project no longer writes
  `.deepseek/events.jsonl` there; with no configured path the hook log sits
  beside the state database in the Codewhale home. Thanks @Lstarsky0 (#6921,
  Refs #6513).

- Streaming requests honor the configured retry count even when provider
  backoff or `Retry-After` exceeds the response-header timeout. Chat,
  Responses and Anthropic apply that timeout to each physical request;
  waiting between attempts does not consume it. HTTP/1.1 responses receive
  the same error classification and retry handling. Explicit weekly,
  five-hour and plan-reset usage exhaustion stops as a quota error, while
  temporary request-rate limits remain retryable. Closing retry receipts
  label each per-kind counter so it does not imply which failure ended the
  turn. Failed Chat opens retain the provider's `reasoning_content`
  diagnostic. Ambiguous transport failures can still replay a request the
  provider accepted and incur a second completion charge; protocol fallback
  remains limited to one HTTP/1.1 attempt per transport open. Refs #7045.
  Thanks @7jrxt42BxFZo4iAnN4CX.

- Body text on a screen that paints its own background now uses the theme's
  primary text colour, and on a terminal that does not report a background
  colour it uses the terminal's own foreground instead of an assumed ivory
  tone. The System and Blue Stage themes showed ivory text on a light
  terminal because Codewhale could not measure the ground it was drawing on;
  modals, the nested underwater surfaces, fleet setup, the automations view,
  the live transcript and the worktree manager now carry body ink explicitly.
  A theme that never sets an ink colour for one of its own surfaces can still
  be hard to read. Refs #7043. Thanks @Statter.

- A saved session that cannot be resumed because the provider it recorded is
  gone now says how to keep its history: the refusal names
  `codewhale sessions export <session id>` with that session's real id. The
  hint now appears at three resume sites - the TUI resume, the executor
  resume and the Runtime API - instead of only one. A Runtime resume refused
  because the persisted provider route needs an exact custom provider is now
  reported as a bad request rather than an internal error. Other persist
  refusals keep their current status; `codewhale resume` and `fork` on the
  mount path still refuse without the hint. Refs #6996. Thanks @luestr.

- A read-only role whose shell command is refused now reads that the run has
  no network, that a read-only command reaches the network only in Full
  Access with an allowing session sandbox, a `[network]` policy that does not
  deny by default and a network grant, and that it should use a web tool or
  report the source unreachable. That replaces a child reporting "bash denied
  for non-admitted programs". The same hint covers a command that starts with
  `cd ... &&` and the contract bash path as well as the legacy one. A network
  attempt made from Python or `gh` still gets no hint. A read-only child's own
  briefing states up front that its shell has no network and that `web` is its
  only route to a page, so it reports a source it could not fetch with the
  error it saw instead of blaming a blocked program. Refs #7040.

- A `codewhale resume` or `codewhale fork` that is refused no longer leaves a
  half-bound session behind that blocks the next attempt. A saved session
  whose beginning changed after an earlier resume, through a compaction
  checkpoint, contract pruning or a restored sub-agent handoff, now resumes
  instead of failing with "saved holder checkpoint differs from the saved
  history" or "saved holder has a successor outside the selected document".
  Refs #6954. Thanks @7jrxt42BxFZo4iAnN4CX.

- On Windows, Python run through the shell tool no longer garbles Chinese and
  other non-ASCII output. Windows shells were meant to start with
  `PYTHONIOENCODING=utf-8`, but adding hook variables replaced the whole
  environment and dropped that default on every run, so piped Python output
  used the system code page while Codewhale read UTF-8. The default now
  survives. A `shell_env` hook can still set its own value (on Windows,
  variable names match regardless of case), and the default replaces a
  different `PYTHONIOENCODING` inherited from your environment. Refs #4202.
  Thanks @zhuowp (#7041).

### Added

- **Herdr pane integration** reports Codewhale's idle, working and blocked
  state, releases the pane on quit, and supplies the current session's resume
  command to Herdr 0.9.2 or newer. Thanks
  [Dhruv Singal (@dsingal0)](https://github.com/dsingal0) (#7064).
- The desktop app can connect an OrcaRouter account without a terminal. The
  Runtime API's `POST /v1/providers/orcarouter/connect` returns OrcaRouter's
  consent link, waits for the browser to come back and saves the key the same
  way `codewhale auth orcarouter` does; `GET` and `DELETE
  /v1/providers/orcarouter/connect/{attemptId}` report and cancel the attempt,
  and `GET /v1/providers` marks the route with `browserConnect`.
- `codewhale review`, the `review` agent tool and `/review` now share one
  reviewer. It can read the repository with read-only tools (read, list,
  grep, file search and `git status/diff/log/show/blame`) when the checkout is
  clean and, for a pull request, `HEAD` is the PR head; otherwise it reviews
  the diff alone and says so. Findings use one severity scale, `blocker`,
  `concern` and `nit`; the old `error`/`warning`/`info` words map onto it.
  Review effort follows the change's risk: sensitive paths (auth, billing,
  migrations, secrets, sandbox, schema and similar) or large changes get more
  steps and tool calls, small low-risk changes get one pass over the diff.
- Every review body now ends with a severity tally as one HTML comment,
  `<!-- codewhale-review: {"blocker":0,"concern":0,"nit":0,"introduced":0,"preexisting":0} -->`,
  so a repository can gate a merge on "no blockers" without scraping prose or
  granting Codewhale `checks: write`. Findings also say whether the line they
  point at was introduced by this change or was already there, decided from
  the diff rather than from the model's own label. `codewhale review`,
  `codewhale review --pr --post` and the extension-host path write the same
  body.
  `--money-cap-usd`, with `--input-usd-per-mtok` and `--output-usd-per-mtok`,
  stops a review at a spending cap; without both prices the receipt says the
  cap could not be applied. A review that stops early names the limit and says
  that files it did not reach were not reviewed. Each finding says whether it
  was reproduced, traced or only suspected; suspected ones move to a short
  "worth a human look" list, and on high-risk changes a second pass tries to
  refute each finding and can only remove findings, never add them. A defect in
  code the change did not add is labelled pre-existing, kept out of inline
  comments and listed separately, and on its own does not raise the merge
  risk. The summary lists what the reviewer checked and found sound under
  "Checked, nothing wrong".
- Runtime API: `GET /v1/workspace/status` reports `workspace_trusted`, and
  `POST /v1/workspace/trust` with `{"trusted": true|false}` records the
  server workspace's project trust in the same record `/trust on|off --save`
  writes. It takes no path and needs write authority; watch tokens can read
  but not write. The answer is the decision read back, with the `config_path`
  that holds it. Revoking trust does not remove `AGENTS.md` or project rules,
  project hooks still need their own approval, and project MCP servers change
  only after the engine restarts. Thanks @gaord (#6959).
- Runtime API: when `capabilities.account_model_owner` is true, a turn can
  name the signed-in account in `account_model_owner`, with provider
  `codewhale` and an exact `provider/model` route. That turn runs only on that
  account's credential, never a local key, an environment variable or another
  provider, and is refused if the account's model access is missing, expired
  or revoked. The Chat relay takes the same field as `accountModelOwner`.
- The model can hand a goal back at a milestone: `update_goal` with
  `status: "yield"` ends the turn with the goal still unfinished, and your
  next message resumes it. A goal the model reported blocked, or one you
  paused, still needs `/goal resume`. Thanks @SparkofSpike (#6930).
- Bundled Computer Use can re-read only what changed in an app
  (`get_app_state` with `since`) and run up to eight steps in one
  `run_actions` batch. Each step can target a unique element found just
  before it runs, and the batch receipt says which steps completed and
  whether input was sent, so a failed batch is not replayed. On Linux, keys
  and pointer events go only to the window that will receive them, and are
  refused when that window cannot be determined (including under Wayland) or
  while a menu is open. Linux also gains AT-SPI focus, value reading and text
  selection, app-window capture, ffmpeg screen recording, `kill_app` and
  `list_sessions`. Computer Use remains a preview.
- Standard Compute is available as a bundled compatible provider, with the
  `standardcompute` router default and authenticated model discovery. Its
  billing basis remains Unknown (#6985).
- Sub-agents retain permitted code-mode tool composition. Nested calls keep
  the child's approvals, write scope, tool timeout and work deadline; approval
  waits do not consume that tool timeout. Refused nested calls still do not
  count toward Fleet's denial-loop guard. Refs #6841.
- `/connect [<provider>]` signs in to a model provider that a plugin adds,
  inside the TUI, and `/disconnect <provider>` removes that sign-in.
  `/login` and `/logout` are for your Codewhale account only.
- `codewhale install <source>` installs a plugin from the terminal through the
  same installer as `/plugin install`, without starting a model or needing
  model credentials. Both accept `git:github.com/<owner>/<repo>[@<ref>]` and
  `npm:<package>@<exact version>` as well as a local folder, GitHub archive or
  tarball URL. The plugin stays disabled and untrusted until you review and
  enable it; no Git hooks, npm lifecycle scripts or dependency installs run.
  Experimental. Thanks @LIghtJUNction (#6950).
- `codewhale auth claude` and `/auth claude` add Claude subscription sign-in
  to the existing Anthropic route, with protected owned credentials, refresh
  before requests, a provider-picker choice and local sign-out. API-key billing
  remains an explicit separate choice. This is experimental: live subscription
  grant and inference acceptance have not been qualified (#6932).

- `/pet on` makes the animated GPUI whale the main terminal view, with the
  existing message box, queued messages and permission controls always available.
  F5 or `/pet inspect` opens streamed replies, errors and the current session's
  agents; Escape returns to the same pet view and draft. `/pet off` restores the
  ordinary shell. Whether `/pet on` is active is remembered across launches,
  and the
  inspector can copy the last finished reply with c or its footer action.
  Motion preferences and unknown usage stay truthful (#6920, #6907),
  using the shared `codewhale-ratatui` components
  ([#23](https://github.com/codewhale-hq/codewhale-ratatui/pull/23), [#25](https://github.com/codewhale-hq/codewhale-ratatui/pull/25)).
- The pet view uses the latest Ratatui particle-whale renderer. Choose a
  smooth aurora or pixel whale with `/pet style smooth|pixel`, and choose
  English, Simplified Chinese, Traditional Chinese or Japanese activity words
  with `/pet language auto|en|zh-Hans|zh-Hant|ja`. Language follows the interface
  by default; a fixed choice lets you learn another language beside the normal
  status text. The 980 drones form the same full phrases as the interface,
  including `读取`, `搜索` and `调用工具`, then return to the whale. The appearance
  studio saves the same choices. Reduced motion uses a stable pose, and the
  reply inspector keeps priority on small terminals.

- A Terminal work dock (`/workbar terminal`) shows the model’s live PTY sessions
  in the current workspace, with ANSI-styled output, session selection, resize
  and direct keyboard input. `Ctrl+N` starts a separate shell; `Alt+Down` and
  `Alt+Up` switch sessions, and Esc returns input to the composer. Input remains
  bound to the selected shell’s identity across resets. Available on macOS and
  Linux; Windows names its current PTY limitation. The view shows a bounded
  output tail rather than emulating full-screen terminal programs (Refs #6912).

- When a Plan turn finishes with an answer, the TUI asks "How do you want to
  continue?". **Work (Ask)** and **Work (Auto-Review)** switch to Work with
  that permission and send the plan as the next message (a plan written only
  as prose adds one pending To-do); **Keep planning**,
  or Esc, stays in Plan and sends nothing; typed feedback is sent as the next
  message in Plan. The question appears only when the composer is empty, no
  message is queued, no other view is open and no agent is focused. If the
  chosen permission cannot be applied (for example it is locked by config),
  the session stays in Plan and the reason is shown
  ([#6902](https://github.com/codewhale-hq/Codewhale/issues/6902)).
- `/undo force` undoes a request whose end was never recorded, including
  edits made to its files since it started. Any other `/undo` option is
  reported as unknown and nothing runs.
- `/diff` opens the changed lines in a pager titled "Changes since session
  start", rendered like an edit in the transcript, under the file list and
  stat it already printed. Patch text is cut at 256 KiB and left out past
  200,000 changed lines; the message then says "The diff is too long to show
  in full. The file list above is complete."
- The model can stop a background shell command it owns: `task_shell_wait`
  takes `cancel=true`. That call needs approval, its card reads "Stop a
  running shell command", and it is refused when sent together with `gate`.
  The notices for a command moved to the background now name `cancel=true`.
- Each turn tells the model which configured MCP servers it may load, so a
  question can reach a server you never named. The note lists enabled, allowed
  server names only (at most 24), asks the model to `tool_search` a name
  before searching files or saying no tool exists, and is recorded again only
  when the list changes or a compaction dropped it. No server is started and
  no schema is loaded until the model searches.
- `codewhale mcp --help` lists the `mcp` subcommands with their descriptions
  and shows `Usage: codewhale mcp [OPTIONS] <COMMAND>`.
- A file-edit approval card in a folder with no Git repository says "No Git
  repository here, so edits ask first." on its question row. It appears only
  for `write_file`, `edit_file` and `apply_patch` in the posture where the
  same edit runs without a card inside a repository.

- Clients that start `codewhale serve` can declare a telemetry surface with
  `CODEWHALE_TELEMETRY_SURFACE`, including `vscode-extension`. This changes the
  session label while preserving collection settings and opt-outs
  ([#6916](https://github.com/codewhale-hq/Codewhale/pull/6916)).
- `codewhale account computers files` saves a Computer's workspace file (up to
  16 MiB) to account storage, lists its versions, and restores (up to 4 MiB)
  or downloads one. Restoring over an existing file needs its current
  `--expected-revision`; a download verifies size and SHA-256 and never
  overwrites a local file. `codewhale account computers delete` now asks for
  `--discard-files`. This is experimental.
- Runtime API: `GET /v1/goals` lists goal records across threads, newest
  update first, with `status` and cursor paging. Goals whose thread no longer
  exists are left out, and a cursor issued under a different `status` is `400`.
- Runtime API: `GET /v1/approvals` rows add a redacted `target` (a URL's host
  or a workspace path) and a one-line `summary`, plus `standing_rule` (`allow`
  or `deny`) when a remembered rule or grant answered instead of a person. A
  shell command keeps only its program name and plain arguments. Rows recorded
  earlier omit these fields.
- Runtime API: automations carry a `revision`. `PATCH`, `run`, `pause` and
  `resume` accept `expected_revision` and answer `409` `revision_conflict` on a
  mismatch. Create and those four accept an `Idempotency-Key`; a retry replays
  the first success instead of creating or running twice. `DELETE` honors
  neither. Clients check `capabilities.automation_mutation_preconditions`.

- The first start after an update says what changed, once: the version you
  moved to, how many features, fixes and other changes its notes list, and a
  link to that version's release notes on codewhale.net, in the UI language.
  The TUI shows it on the startup card, so the recent-sessions card no longer
  disappears on the first launch after an update; it moves into the
  transcript when the card leaves. Report and setup commands such as
  `codewhale doctor` print it to stderr in a terminal. `exec`, JSON output
  and non-terminal runs never show it, a fresh install or a downgrade shows
  nothing, and `[update] show_whats_new = false` turns it off.
  codewhale.net has a page for every version at `/en/changelog/<version>`
  and `/zh/changelog/<version>` with all of its entries.

### Changed

- `transcript_spacing` has two settings, `compact` and `spacious`, and
  `spacious` is the new default. `comfortable` drew the same conversation as
  `compact` everywhere except between activity rows, so the settings list
  offered a choice that did nothing. `spacious` leaves two blank rows between
  activity rows and three between turns. A saved `comfortable` (or `default`,
  `normal`) now reads as `spacious`; set `compact` to keep the denser layout.
- The OrcaRouter consent link that `codewhale auth orcarouter` and
  `/auth orcarouter` open now carries Codewhale's public `ref` identifier.
- The OrcaRouter sign-in origin can no longer be moved to another HTTPS
  address. `ORCA_AUTH_BASE_URL` and `ORCAROUTER_AUTH_BASE_URL` accept only a
  plain-HTTP loopback address, for local test fixtures, and `ORCA_BASE_URL`
  now moves only the inference origin.
- `codewhale account agents work-quote` and `work-launch` quote and start Work
  on your computer balance as well as the trial. `--seconds` picks whole
  seconds within the served offer; without it `work-launch` uses the default
  its quote showed instead of a fixed 300 seconds, so a balance-funded launch
  can no longer disagree with its quote. `--recovery-from <workspace id>`
  recovers a failed workspace on a fresh computer under the same Work ID.
  `codewhale account agents work` accepts `--context-file` (UTF-8, at most
  64,000 UTF-16 units) and up to ten `--file FILE_ID@VERSION` saved files, so
  Work needs no repository. `account computers create --computer-trial`
  replaces `--boat-trial`, which still works. Experimental, and available only
  to existing accounts while new accounts are paused.
- Goal mode has no step limit when `[goal].max_steps` is omitted or `0`.
  Positive values still limit the goal, with values above `100000` clamped to
  `100000` ([#6512](https://github.com/codewhale-hq/Codewhale/issues/6512)).
- MCP and provider browser sign-in allow 15 minutes for the callback instead
  of five ([#6865](https://github.com/codewhale-hq/Codewhale/issues/6865)).

- `/undo` takes back your last request in one step, in every access mode:
  every file the request changed, plus the request and its reply. It no
  longer asks for `/trust on`. Its report names the request and lists each
  file as `restored`, `brought back` or `removed`, then says whether the
  request and its reply were removed from the conversation. It changes
  nothing if one of those files was edited after the request, and names the
  file. For a request whose end was never recorded it changes nothing and
  points to `/undo force`. `/undo` no longer steps back one tool call at a
  time; `/restore` still reaches those points. When only the conversation is
  rolled back, the message adds "No file changes to undo." or says that
  workspace files were not reverted.
- `/restore` without trust mode or Full Access now says that it rolls every
  file in the folder back to the chosen point, including later edits, that
  nothing was changed, and that `/undo` takes back only your last request.
- `/diff` compares the workspace with this session's first restore point, so
  it works in a folder that is not a git repository and includes files
  created since. Before the session has a restore point it shows the
  workspace repository's uncommitted changes. With neither, it says "Nothing
  to compare yet: this session has not saved a restore point here, and this
  folder is not a git repository." instead of "No changes since session
  start".
- `/trust on` and `/trust off` leave a line in the transcript saying what
  changed; with `--save` the line also says what was saved for the folder.
- After Esc Esc the footer reads "Files not changed. Use /restore.
  Conversation rewound.", replacing "Rewound to previous user message — edit
  and Enter to resend" and the "`/undo` puts them back" promise it used to
  carry. `/restore` rolls the whole folder back to a point you pick and needs
  `/trust on` or Full Access; `/undo` still takes back the last request's
  files where it can prove which snapshots belong to this conversation.
  Refs #6970. Thanks @luestr.
- `/relay` writes the session relay to `.codewhale/handoff.md`, the path a
  new session reads first, instead of `.deepseek/handoff.md`. A relay left at
  the legacy path is still read when the primary file is absent, and the
  prompt block names the file that was actually read.
- The highlighted option on an approval card is tagged `(Enter)`, so the
  default `[3 / d / n] Don't allow (Enter)` row shows what Enter does.
- The edit approval card shows only the lines an edit changes, as `- ` and
  `+ ` rows. Lines shared at the start and end of the old and new text are
  left out, the "replace this" and "with this" sub-labels are gone, and a
  single edit is no longer headed "edit 1". Lines left out on a side are
  counted (`... (+2 more lines)`); several edits are numbered and each shows
  its first changed line.
- The three-row preview of a successful command shows one opening row and two
  closing rows, preferring closing rows that say something passed or failed.
  Blank rows no longer take a slot, and lines hidden after the last row shown
  are counted in the `… (+N lines)` marker too.
- An MCP server the session has not needed yet shows as `not connected` in
  `/mcp` instead of "not started", with its transport and "Not connected in
  this session yet. Connects when a tool is needed, or connect it now." in
  place of zero tool counts.
- `codewhale doctor` adds "works without an API key (limited quota; set
  FIRECRAWL_API_KEY or [search] api_key to raise it)" to the
  `search_provider` line when Firecrawl is the provider and no key is set.
- The stalled-tool notice now ends "Run /jobs to see it and /jobs cancel <id>
  to stop it." instead of naming `exec_shell_cancel`.
- A DeepSeek Harness (`dsh`) package refused with "No portable components in
  this package" now lists the skipped rows, each with its package and reason,
  and the Native composition refusal names the unresolved rows. Both name at
  most five rows and count the rest.
- Full Access runs the calls it grants. The built-in Auto-Review floor
  (publish-like commands, destructive background or headless work, and the
  Windows npm-launcher hold) applies only in Ask, Auto-Review and Never, and no
  longer blocks a call under Full Access, including a detached agent's.
- `file_search` is one of the model's default tools from the first turn
  instead of being loaded through `tool_search`
  ([#6934](https://github.com/codewhale-hq/Codewhale/issues/6934)). It also
  accepts globs (`src/**/*.rs`) and several space-separated terms that must
  all match. Literal matches rank above fuzzy ones, build and dependency
  folders are skipped by default, and `limit` goes up to 200. An `exclude`
  list replaces the default exclusions, and `[]` turns them off.
- `fim_edit` is offered only on routes that can run it: Chat Completions
  routes other than OpenCode Zen. The default DeepSeek Flash route speaks
  Responses and no longer lists it
  ([#6933](https://github.com/codewhale-hq/Codewhale/issues/6933)).
- Runtime session grants (`"remember": true`) are stored in the Runtime data
  directory instead of memory. After a restart a thread's grants stay
  suspended, and matching calls ask again, until an authenticated client
  resumes the thread. A grant store that cannot be read holds no grants, so
  every call asks.

### Fixed

- Delegated work uses the full explicit turn and time limit. Default child nesting and Workflow plan depth caps are removed; explicit owner restrictions remain. The host no longer reserves the last turn or part of the deadline for a forced report, or makes an extra reporting request after the limit; recorded work and files remain available in the partial-result receipt.

- Runtime child completions retain their original parent turn after the parent
  becomes idle or starts a newer turn; terminal receipts remain durable and
  deduplicated.
- Windows Native extension hosts resolve `DeriveCapabilitySidsFromName`
  at runtime and return an unsupported error during LPAC setup when the
  export is unavailable (#6953). Windows 10 1607 startup and Native-host
  acceptance remain unverified.
- `codewhale resume` no longer refuses a session whose saved history still
  holds a raw sub-agent handoff (#6954).
- Snapshot restore and `/undo` work with older git, such as the 2.43 that
  Ubuntu 24.04 ships. They failed there with "only one reference expected".
- When the model cancels its own background job, it no longer gets a
  "finished" event or starts a new turn from it; when you stop a job the
  model started, the model is told it was killed. Cancelling a job that had
  already exited keeps its real exit status instead of reading "killed, exit
  0", and `/jobs cancel all` no longer reports exited jobs as cancelled.
- A shell command that moves to the background after 30 seconds shows the
  same "keep running in /jobs" notice as `Ctrl+B`, and its card no longer
  shows the instructions written for the model.
- `todo_write` returns a short receipt (counts and the item in progress) to
  the model instead of repeating the whole list on every call.
- Goal usage counts the turn that completes, yields or blocks the goal, so
  `tokens_used` and `time_used_seconds` no longer stay at 0. `update_goal`
  accepts a progress estimate with `yield`.
- Waiting on a running shell job reports how long ago it last printed and
  whether it is still compiling or already running tests or the program.
  Stopping a job from `/jobs`, and the completion the model then receives,
  say whether build artifacts already on disk survive the kill (#6944).
- A shell command that has printed nothing for a minute still reads as
  running ("no output for 1m 05s"), keeps its Stop action and is reachable
  through the Runtime API; only a job whose process is gone after a restart
  is stale. `/jobs poll` and `/jobs stdin` no longer consume the output the
  model has not read yet (#6931).
- `/constitution`: `ratify` checks the digest you reviewed in `suggestions`,
  so a file that changed after your review is refused as documented; `preview`
  shows the block exactly as the model receives it; messages no longer claim a
  ratify or migrate moves the prompt-cache prefix; the setup wizard no longer
  lists an authority order that contradicts the base prompt, and it caps your
  own note so saving never cuts its end. The Simplified Chinese manager uses
  the glossary term 宪章 throughout. The manager checks whether your signed-in
  account profile takes precedence and labels an active local file as standby;
  the Runtime API returns the same guidance body from GET and preview. `doctor`
  reports autonomy only from an active local constitution and leaves account
  checks to sign-in. The context inspector shows the personal constitution as
  a recorded session message outside the system-prompt layer.
- The pet shows sub-agents while they run, and a finished one no longer stays
  "working". Half-block pet sprites are drawn crisply instead of blurred.
- A rate-limit 429 with a body retry delay of up to 120 s retries the interrupted
  model request. This includes ambiguous current-quota wording with billing
  guidance when the body supplies a bounded delay; explicit exhausted account,
  billing and subscription limits remain terminal (Refs #6923, thanks @Statter).
- Claude sign-in keeps its PKCE verifier out of the sign-in URL and gives its
  pasted authorization code one terminal input reader. Failed input restores
  the TUI; live subscription sign-in remains experimental (Refs #6932).
- Oversized-session refusals preserve compaction errors and no longer assume
  that the active conversation alone caused the remaining size limit
  (Refs #6955, thanks @7jrxt42BxFZo4iAnN4CX).
- A Codewhale home reached through a symlink or Windows junction keeps saving
  artifacts and compacting (#6947).
- Sub-agent state and transcripts also save through a relocated Codewhale
  home when its junction target already exists. Containment checks use the
  same resolved state root throughout the operation (Refs #6949, thanks
  @SparkofSpike).
- Saving a DeepSeek key in the TUI writes the provider's durable-key marker,
  so its saved credential remains visible after restart while another
  provider is active. Older saves missing that marker need one re-save
  (Refs #6972, thanks @gaord).
- A workflow gate that blocks its own role is rejected when the plan is
  admitted instead of deadlocking the run (#6945).
- Auto-Review gives its guardian an output budget a reasoning model can think
  inside.
- Skills are deduplicated across roots by file, ignored-key warnings are
  grouped, and in-workspace skill links are followed. A session warns once
  when a `[tools] always_load` entry matches no tool, and `codewhale doctor`
  names a bundled skill whose installed text matches no shipped version.
  Bundled skills you have not edited now update to the current version even
  when your Codewhale home is several releases behind; edited ones are still
  left alone. Bundled skills are installed only into Codewhale's own skills
  folder, so a custom `skills_dir` and a legacy `~/.deepseek/skills` folder
  are no longer written to, and `codewhale serve`, the desktop app and other
  Runtime hosts now install them there too, as the TUI does.
- Opening a conversation in a Git repository no longer adds an untracked
  `.codewhale/` to `git status` or the desktop app's Review panel. The
  sub-agent coordination folder `.codewhale/state` now holds a `.gitignore`
  that ignores only that folder. Files you keep elsewhere under
  `.codewhale/` are unaffected, an existing `.gitignore` there is left alone,
  and the file is never written through a link, so a cloned repository cannot
  redirect it to your global git ignore file.
- TUI messages and cards say what happened, once. Provider readiness reads
  "endpoint reachable · model not checked" instead of "models endpoint 2xx",
  since some providers list models for a bad key. A failed `/rc` reads as
  failed, not "not available", including in `/setup`. Copy and cut say
  "Copied to the clipboard", and a failed copy says "Clipboard copy failed:
  …", in every language. The provider-fallback notice leads with the switch
  so it fits at 80–100 columns, and the effort field reads `auto→high`.
  `Alt+V:full error` appears only when an error is cut short. The elevation
  card no longer repeats its heading or a `Tool: exec_shell` row, and the
  checklist card drops its `checklist:` row and shows translated statuses
  (`in progress`, not `in_progress`). A failed read or search names its
  reason, card bodies no longer repeat their header, run summaries say `read
  file`, and MCP calls are no longer folded into a run summary, because their
  side effects are unknown.
- DeepSeek V4/V4.1, `deepseek-chat`, `deepseek-reasoner` and R-series models
  on a custom Chat Completions provider now receive your reasoning effort
  (`low`, `high`, `max`) and thinking setting, as on the direct DeepSeek
  route. Before, both were dropped from every request.
- `grep_files` reports matches relative to the workspace when the workspace
  path goes through a symlink, such as macOS `/tmp` or `/var` or a symlinked
  project folder. Before, every match came back as a full `/private/...`
  path.
- On Android (Termux), workflow journals, compaction checkpoints, saved tool
  output and skills work again. Confined file access opened `/` for reading,
  which Android's SELinux policy refuses; on Linux it now uses path-only
  handles that need no read access, with the symlink and escape checks
  unchanged. Compiled Android builds and on-device use are not yet
  qualified. Thanks @printf033 (#6980, #6983).
- Runtime API servers that use different stores on one machine no longer
  refuse each other with "authenticated Runtime owner belongs to another
  selected store". On macOS and Linux a store with its own runtime directory
  gets its own control socket; the default store keeps its usual path. A
  second Runtime API server that tries to drive a workspace another one
  already drives is refused and told which process holds it. Watch-only
  clients are not limited. Windows keeps its current transport, and the
  standalone TUI and CLI do not take this workspace lease yet. Thanks @gaord
  (#6924).
- In Spanish (Latin America), Japanese, Brazilian Portuguese, Vietnamese and
  Simplified Chinese, `/provider`'s description now matches the English
  "Switch provider or model" instead of listing only deepseek, nvidia-nim and
  ollama. Thanks @Lstarsky0 (#6922).
- MCP servers reconnect when a session sync drops the eager connection pool.
- The shared pet owner exits after ten minutes with no client.
- Tool headers keep their clipped part visible at narrow widths, `/jobs`
  prints plain exit codes and a three-line tail, and a collapsed tool output
  shows a single hidden row instead of a "1 line omitted" marker.
- The shared pet pauses its world and periodic checkpoint writes after its
  viewers, producer and audio leases expire. Authenticated clients wake it
  through the existing request queue; its active clock waits for the next
  frame instead of polling every two milliseconds (Refs #6728, #6155).

- `Ctrl+B` and steering input release foreground and background shell waits
  without stopping their commands. Requests apply only to active waits in the
  current session, including waits on several tasks; a later wait starts fresh
  ([#6909](https://github.com/codewhale-hq/Codewhale/issues/6909)).
- Concurrent starts and reconnects for one workspace converge on one Engine
  owner. A receipt retired during a reconnect is observed again before
  attaching; files with unsafe ownership, permissions or multiple links are
  still refused.
- Local plugin updates retain a private recovery backup while replacing the
  installed version. Plugin actions marked as requiring approval keep that
  requirement in Full Access, and internal installation paths are excluded
  from discovery.
- Concurrent Files API creates publish a workspace file exclusively. A
  competing creator gets HTTP 409 and cannot overwrite the winning file.
  Within one Runtime, writes to an existing file are applied one at a time,
  so two clients sending the same `expected_revision` can no longer both
  succeed. Writes from another process or a shell are not covered.
- Cache usage accounts for cache-write tokens as well as cache hits when
  deriving cache misses. Missing cache details remain unknown, and explicit
  zero counts stay zero
  ([#6913](https://github.com/codewhale-hq/Codewhale/pull/6913)).
- `/profile` usage, switching, success and failure replies follow the UI
  language across all 15 complete locale packs
  ([#6919](https://github.com/codewhale-hq/Codewhale/pull/6919)).
- On Windows npm installs, the model's environment identifies `node.exe` as
  the launcher and warns that killing it by name also stops npm-launched
  Codewhale sessions. It points to stopping servers by PID or port instead
  ([#6906](https://github.com/codewhale-hq/Codewhale/pull/6906)).

- Persistent terminal commands keep interactive stdin available while preserving
  current-shell variables, directories and aliases. Human answers no longer
  consume the command's completion marker. Oversized raw input batches are
  refused before writing in canonical line-input mode, across the Terminal
  dock, `terminal/send` and the Runtime API.

- A stream request that receives no response headers in time now adds that
  the provider may still be loading the model, and names `codewhale config
  set stream.open_timeout_secs 180` (up to 300). `codewhale doctor
  --probe-api` reports a live check that ran out of time as "Not confirmed"
  with "API check got no answer in time", not as a failed credential, and no
  longer points at replacing the key
  ([#6889](https://github.com/codewhale-hq/Codewhale/issues/6889), thanks
  @BX166).
- When the same model fails with the same upstream HTTP status on two or more
  requests in a row, the error adds how many times it has failed, that a
  provider can list a model that is not serving requests, and to choose
  another model with `/model`. The count starts over when a request opens its
  stream, fails another way, or uses a different model or status
  ([#6889](https://github.com/codewhale-hq/Codewhale/issues/6889), thanks
  @BX166).
- A Chat Completions response that reports `stop` while its reported
  completion tokens equal the output ceiling the request asked for is treated
  as cut at the output limit. A partial answer is kept and continued; an
  empty one fails after that single request instead of being asked for again.
  The "Model reached the response output limit with no answer or tool call"
  error no longer depends on the provider having streamed reasoning
  ([#6889](https://github.com/codewhale-hq/Codewhale/issues/6889), thanks
  @BX166).
- A shell command with a descriptor redirect such as `npm test 2>&1` or
  `cargo build > /dev/null 2>&1` is no longer classified as a destructive
  action: its approval card reads "Runs a command" without "Can't be
  undone". `rm -rf /etc 2>&1` is still held as destructive, and a command
  after a bare `&` (`echo x&rm -rf /etc`) is still checked.
- A plugin command or skill typed on the startup screen resolves for the
  session that submit begins, instead of reading as an unknown command. The
  submit waits up to 2 seconds for the engine to install the new session.
- A session saved in Operate by v0.10.0 and resumed on this build has that
  release's internal Operate instructions recognized as a runtime message
  rather than as something you typed. Compaction keeps only the current
  instructions, so the two no longer disagree about who creates the goal.
- The `agent` tool's rejection of an invalid `thinking` value lists `xhigh`
  and `ultra`, the same values its schema offers. Its description now says
  that in Operate a child the main session starts edits files and runs the
  Run tool's built-in checks without a second approval, and that any other
  shell command follows the session's approval settings.
- A long line of tool output wraps between words instead of mid-word, and the
  first row, which sits after the `result:` or `output:` label, is no longer
  wrapped a second time when drawn.
- A running task's unsaved progress is written to its task record on the
  deadline set by its first unsaved event. Tool heartbeats and store polls no
  longer restart that wait, and heartbeats are kept in memory only.

- On Windows, when the app-server that owned a Runtime has died, the next
  start now replaces it automatically, as on macOS and Linux. A live owner,
  a reused process ID, or a publication from another user, store or config
  is still refused
  ([#6915](https://github.com/codewhale-hq/Codewhale/issues/6915)).
- `/network allow <host>` and `/network deny <host>` take effect on the next
  tool call without a restart
  ([#6928](https://github.com/codewhale-hq/Codewhale/pull/6928)). Under a
  managed `[network]` overlay or a Fleet `network_access = false`, editing your
  own `[network]` table cannot widen the policy: a denial from either layer
  stands, a deny-by-default authority keeps its own allow list, proxy and
  fake-IP exceptions, a prompt-by-default authority adds your hosts to its own,
  and audit logging stays on if either layer asks for it.
- A workflow's final receipt is no longer dropped when its completion inbox is
  full, and each agent's queue of messages to its parent holds at most 64; a
  send past that returns an error instead of growing without bound
  ([#6560](https://github.com/codewhale-hq/Codewhale/issues/6560)).
- `cargo +<toolchain> build`, `scripts/dev-test.sh` and `scripts/dev-cargo.sh`,
  also through a wrapper, count as heavy commands for resource admission
  ([#6560](https://github.com/codewhale-hq/Codewhale/issues/6560)).
- Sub-agent state is written atomically, with the file and its directory
  flushed before the rename
  ([#6555](https://github.com/codewhale-hq/Codewhale/issues/6555)), and image
  search reads its seed and result bodies through the size cap
  ([#6554](https://github.com/codewhale-hq/Codewhale/issues/6554)).

### Known limits

- From a pre-release security review of the local network surfaces, not yet
  fixed: `codewhale serve --insecure` and `codewhale app-server
  --insecure-no-auth` do not check the `Origin` header, so with either flag
  a page on an allowed development origin (`localhost:3000`, `:1420`) can
  drive the Runtime API; use them only on a machine you trust. The one-time
  `codewhale web` and `--mobile` bootstrap capability passes through the
  browser launcher's arguments, where another local OS user can read it. The
  opt-in control socket (`[control_socket] enabled = true`) does not check
  the connecting user and can be reached from sandboxed commands.
- The sandbox deny-list for the Runtime daemon socket covers its default
  locations as this process sees them. It does not cover a daemon started
  with `--socket-path` or with a different `XDG_RUNTIME_DIR` or
  `CODEWHALE_HOME`; a run directory created after a long-running sandboxed
  command started is not hidden from that command; and on macOS, when the
  workspace is your home directory or another folder above the daemon's
  directory, a sandboxed command can still move that directory out of the
  denied path.
- Ambiguous current-quota 429s without a body retry delay of at most 120 s
  still end the turn; a header alone does not change that classification.
  Explicit exhausted account, billing and subscription limits remain terminal
  regardless of a retry hint. Gemini limits without an accepted body delay are
  not automatically retried
  ([#6923](https://github.com/codewhale-hq/Codewhale/issues/6923)).
- Idle CPU has not been measured on FreeBSD or Linux for this release
  ([#6728](https://github.com/codewhale-hq/Codewhale/issues/6728)).
- Shell commands run by delegated agents appear in `/jobs` and the work dock
  with their owner, not in the agent's own detail view; named terminal
  sessions live in the terminal dock
  ([#6931](https://github.com/codewhale-hq/Codewhale/issues/6931)).
- The pet view chosen with `Ctrl+]` is not saved across restarts and cannot
  be changed inside the `F5` inspector. The browser studio and the macOS
  window are not views in the cycle, and `Ctrl+]` cannot open the work bar
  while the pet main view is showing.
- Computer Use is a preview. Its observation diffs, fresh element targets and
  named action batches were checked against a macOS fixture app only;
  packaged installs, installed-model use and sharing the desktop with a person
  working at the same time have not been qualified.
- The `GET /v1/approvals` `target` and `summary` redaction is heuristic: a
  secret passed as a plain word argument is not recognized, so treat approval
  history as sensitive.

### Maintenance

- 0.10.1 never reached crates.io because the `codewhale-tui` package was over
  the 10 MiB upload limit, so `cargo install codewhale-cli` kept installing
  0.10.0. The package now leaves out test sources, and the release checks
  every package's size before the first upload.
- The README and its 18 translations were rewritten in plain language and
  corrected where they described behaviour wrongly: in Ask, file edits at a
  Git repository's root apply without a prompt, and Ask asks before shell
  commands that are not read-only; `a` at an approval allows similar commands
  for the rest of the conversation; Full Access turns Codewhale's sandbox off;
  and only `AGENTS.md` loads by default, while `CLAUDE.md` and similar files
  need `project_instruction_imports`. The README no longer suggests keeping
  provider keys in a Codewhale account. CONFIGURATION.md and PROVIDERS.md say
  a `[providers.<name>]` table can set `wire = "responses"` or `"anthropic"`
  (Refs #6997). Documentation only.
- The documentation no longer steers new users to Codewhale accounts, account
  key storage or cloud dispatch, which are paused for new users, and the user
  guide says `codewhale dispatch` is not available. The GitHub Action guide
  opens with a bring-your-own-key DeepSeek example. `docs/PROVIDERS.md`
  explains DeepSeek V4.1 Flash (`deepseek-flash`) and no longer says the
  Ollama default is `deepseek-v4-flash`, and the remaining docs say Work
  instead of Act. Documentation only. Refs #6486, #6466.
- Main is mirrored to CNB on every push again, and to GitCode once its token
  is configured.
- Contributor pull requests get fast checks again: formatting, lint, the
  Linux test suite, a Windows build, the npm wrapper smoke and the existing
  issue-link and credit checks. They can merge as themselves without an
  administrator override. Pushes to `main` start no GitHub build or test
  workflow. The manual CI dispatch on a release commit now also runs
  `cargo-deny`, the cargo and npm audits and the OpenHarmony check.
  CONTRIBUTING.md explains each check and what maintainers do with a pull
  request.
- SANDBOX.md and CONFIGURATION.md, in English and Chinese, now state that
  `sandbox_mode` can only narrow the sandbox the permission mode already
  allows, so `danger-full-access` and `external-sandbox` take effect only in
  Full Access (`yolo`). Documentation only; no behavior change. Refs #6992.
- CI and test harness only, no change to the shipped binaries. The
  persistence backlog budget takes five samples and judges enqueue time on the
  fastest one. Linux CI jobs install apt packages through
  `scripts/ci-apt-install.sh`, which bounds every wait and drops an
  unreachable Azure mirror.

### Contributors

- **[Dhruv Singal / @dsingal0](https://github.com/dsingal0)** — added Herdr agent state, session resume commands and pane release ([#7064](https://github.com/codewhale-hq/Codewhale/pull/7064)).
- **[@shenjackyuanjie](https://github.com/shenjackyuanjie)** — diagnosed and fixed the Windows OpenHarmony CMake generator and CLI hashing-module build failures ([#6988](https://github.com/codewhale-hq/Codewhale/issues/6988), [#6989](https://github.com/codewhale-hq/Codewhale/pull/6989)).
- **[@printf033](https://github.com/printf033)** — replaced the SELinux-denied root-directory anchor of confined-file I/O with an `O_PATH` walk (Linux-cfg-gated) and a re-materialized final parent, restoring workflow journal, compaction checkpoint and artifact writes on Android/Termux ([#6983](https://github.com/codewhale-hq/Codewhale/pull/6983)); reported the Android confined-I/O failure with strace evidence and an on-device reproducer ([#6980](https://github.com/codewhale-hq/Codewhale/issues/6980)). Source change; compiled Android and device acceptance remain unqualified.
- **[@aboimpinto](https://github.com/aboimpinto)** — moved config-command parsing and replies onto portable contracts while the host retains effects ([#6973](https://github.com/codewhale-hq/Codewhale/pull/6973)).
- **[@henrikdukefoss](https://github.com/henrikdukefoss)** — added the Standard Compute compatible-host descriptor, with live model discovery and its billing basis kept Unknown ([#6985](https://github.com/codewhale-hq/Codewhale/pull/6985)).
- **[@LIghtJUNction](https://github.com/LIghtJUNction)** — plugin shell install and in-TUI plugin OAuth sign-in ([#6950](https://github.com/codewhale-hq/Codewhale/pull/6950)).
- **[@SparkofSpike](https://github.com/SparkofSpike)** — live network-policy updates and goal milestone hand-back ([#6928](https://github.com/codewhale-hq/Codewhale/pull/6928), [#6930](https://github.com/codewhale-hq/Codewhale/pull/6930)), Windows ampersand classification ([#6929](https://github.com/codewhale-hq/Codewhale/pull/6929)), and a relocated Codewhale home including sub-agent state ([#6947](https://github.com/codewhale-hq/Codewhale/issues/6947), [#6949](https://github.com/codewhale-hq/Codewhale/pull/6949)). Also removed repeated catalog construction and credential-readiness work from the model picker ([#7026](https://github.com/codewhale-hq/Codewhale/pull/7026)), listed what still blocks a session switch ([#6948](https://github.com/codewhale-hq/Codewhale/pull/6948)), and fixed custom relay model discovery ([#7013](https://github.com/codewhale-hq/Codewhale/pull/7013)).
- **[@dajiaohuang](https://github.com/dajiaohuang)** — cache-write token accounting ([#6913](https://github.com/codewhale-hq/Codewhale/pull/6913)).
- **[@gaord](https://github.com/gaord)** — embedder telemetry surface support ([#6916](https://github.com/codewhale-hq/Codewhale/pull/6916)) and the DeepSeek saved-key marker diagnosis and fix ([#6972](https://github.com/codewhale-hq/Codewhale/issues/6972), [#6974](https://github.com/codewhale-hq/Codewhale/pull/6974)). Also gave each Runtime store its own control socket and one driver per workspace ([#6924](https://github.com/codewhale-hq/Codewhale/pull/6924)), and added reading and writing a workspace's project trust through the Runtime API ([#6959](https://github.com/codewhale-hq/Codewhale/pull/6959)).
- **[@Lstarsky0](https://github.com/Lstarsky0)** — localized profile replies ([#6919](https://github.com/codewhale-hq/Codewhale/pull/6919)), workflow gates that block their own role ([#6952](https://github.com/codewhale-hq/Codewhale/pull/6952)), proxy-independent MCP loopback checks ([#6971](https://github.com/codewhale-hq/Codewhale/pull/6971), [#6975](https://github.com/codewhale-hq/Codewhale/pull/6975)), durable steering/child-approval acceptance checks ([#6967](https://github.com/codewhale-hq/Codewhale/pull/6967), [#6966](https://github.com/codewhale-hq/Codewhale/pull/6966)), and an app-server hook log that no longer lands in the project directory ([#6921](https://github.com/codewhale-hq/Codewhale/pull/6921)). Also made feedback truncation readable in ASCII-safe mode, added a statusline scroll rail, and removed duplicate clipped descriptions from split-view hotbar setup ([#7027](https://github.com/codewhale-hq/Codewhale/pull/7027), [#7028](https://github.com/codewhale-hq/Codewhale/pull/7028), [#7029](https://github.com/codewhale-hq/Codewhale/pull/7029)). Kept nested list indentation in rendered markdown, kept a to-do row's status word when its title is long, and put the approval footer's separators between its hints ([#7030](https://github.com/codewhale-hq/Codewhale/pull/7030), [#7033](https://github.com/codewhale-hq/Codewhale/pull/7033), [#7034](https://github.com/codewhale-hq/Codewhale/pull/7034)). Also lined up the provider lists' status column ([#6984](https://github.com/codewhale-hq/Codewhale/pull/6984)), brought the `/provider` description in five language packs up to date ([#6922](https://github.com/codewhale-hq/Codewhale/pull/6922)), said Work in the `/statusline` Mode hint ([#7012](https://github.com/codewhale-hq/Codewhale/pull/7012)) and fitted more `/statusline` items on short terminals ([#7025](https://github.com/codewhale-hq/Codewhale/pull/7025)).
- **[@jayanthvee](https://github.com/jayanthvee)** — Windows npm launcher guidance ([#6906](https://github.com/codewhale-hq/Codewhale/pull/6906)).
- **[@asto18089](https://github.com/asto18089)** — callback-window reference fix for longer browser sign-in waits ([#6865](https://github.com/codewhale-hq/Codewhale/issues/6865)). Also restricted the CNB mirror to the project owner so forks skip it while missing upstream credentials still fail explicitly ([#7016](https://github.com/codewhale-hq/Codewhale/pull/7016), with initial absent-secret handling co-authored by [@zhuowp](https://github.com/zhuowp)).
- **[@BX166](https://github.com/BX166)** — reported three provider failure modes measured on AICraft's own traffic: a cold model that reads as a dead connection, a listed model that fails on every call, and a response cut at the output ceiling that reports `stop` ([#6889](https://github.com/codewhale-hq/Codewhale/issues/6889)).
- **[@harryvizcaino-oss](https://github.com/harryvizcaino-oss)** — reported the invalid Full Access configuration guidance shown to the Paseo ACP client ([#6992](https://github.com/codewhale-hq/Codewhale/issues/6992)).
- **[@rafacouto](https://github.com/rafacouto)** — reported Linux sandbox mount failures for symlinked credential directories and supplied a standalone bubblewrap reproduction ([#7007](https://github.com/codewhale-hq/Codewhale/issues/7007)).
- **[@leoca](https://github.com/leoca)** — fixed the command splitter behind the destructive-command checks so a backslash-escaped quote outside quotes is an ordinary character, as the shell treats it (commit 82a14ee2d1).
- **[@luestr](https://github.com/luestr)** — reported refusals when starting a new session ([#6981](https://github.com/codewhale-hq/Codewhale/issues/6981)) and the `/undo` notice that reported files reverted when only the conversation had been rewound ([#6970](https://github.com/codewhale-hq/Codewhale/issues/6970)), and a session that could not be restored after its provider was deleted ([#6996](https://github.com/codewhale-hq/Codewhale/issues/6996)).
- **[@zhuowp](https://github.com/zhuowp)** — found that the Windows shell's Python UTF-8 default was discarded whenever hook variables were applied, and fixed the merge so it survives while explicit overrides still win ([#7041](https://github.com/codewhale-hq/Codewhale/pull/7041)), and documented the JSONPath subset the `Web` tool's `fields` option accepts ([#7046](https://github.com/codewhale-hq/Codewhale/pull/7046)).
- **[@Asteria1028](https://github.com/Asteria1028)** — asked for `/init` to write `AGENTS.md` in the interface language ([#6964](https://github.com/codewhale-hq/Codewhale/issues/6964)).
- **[@SakuraNeko](https://github.com/SakuraNeko)** — asked for HarmonyOS PC support, which shaped the HarmonyOS install guidance ([#1072](https://github.com/codewhale-hq/Codewhale/issues/1072)).
- **[@8sero](https://github.com/8sero)** — reported the TUI crash in non-Latin-script sessions, with the panic signature that located the byte-index slice ([#7048](https://github.com/codewhale-hq/Codewhale/issues/7048)).
- **[@SergiuSSoluS](https://github.com/SergiuSSoluS)** — reported queued turns being delivered again after a session was restored ([#6978](https://github.com/codewhale-hq/Codewhale/issues/6978)).
- **[@Statter](https://github.com/Statter)** — reported rate-limit retry behavior that informed the bounded current-quota 429 retry fix ([#6923](https://github.com/codewhale-hq/Codewhale/issues/6923)), and black-on-black body text on terminals that do not report their background ([#7043](https://github.com/codewhale-hq/Codewhale/issues/7043)).
- **[@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX)** — reported oversized-session refusals that informed compaction error preservation and size-limit attribution ([#6955](https://github.com/codewhale-hq/Codewhale/issues/6955)), SSE retries capped by the stream-open window ([#7045](https://github.com/codewhale-hq/Codewhale/issues/7045)), and a second session that could not be resumed in a busy workspace ([#7042](https://github.com/codewhale-hq/Codewhale/issues/7042)).

## [0.10.1] - 2026-10-07

### Contributor integration and reliability

- OAuth retry diagnostics omit provider-controlled error fields; account replacement stops before retired Weixin receipts exceed their storage limit, preserving uncertain work for local review.
- Resuming a session through a symlink to the same workspace no longer shows a false workspace-change warning.
- Runtime clients can read one tool call's actual workspace changes and reviewed skill details (thanks @gaord, #6817 and #6869). In-flight snapshot pairs remain pending; missing objects and corrupt repository metadata are distinguished.
- Search accepts valid preferred locales, and image dimensions describe the same bytes sent to the model (thanks @asto18089, #6860 and #6858). Automation deletion keeps its definition until cleanup succeeds, and compaction preserves its original summary anchor (#6864 and #6857).
- Config/status/permission commands share portable contracts while the host retains mutation authority; queue workers acknowledge a scheduled retry for temporary first-claim contention and fail honestly on corruption (thanks @aboimpinto, #6832).
- Indefinite questions, approvals and elevation waits survive the TUI watchdog. Answers get time to resume the current turn; settled requests disappear by identity. Thanks @7jrxt42BxFZo4iAnN4CX for #6872.
- Configured approval expiry belongs to the held Engine request; hiding or covering its card cannot restart the deadline, and a late queued answer cannot approve an expired call.
- Tool discovery keeps the highest-ranked matches when a result batch exceeds the existing cache bounds, preserving search order and the 16 KiB limit (adapted from @AdityaVG13's #6393).
- Model-switch receipts now translate their session-only saving note in every complete locale pack; the three save commands remain directly usable (thanks @Lstarsky0, #6875).
- Route-save receipts and `/workspace` replies are translated in every complete locale pack, the Operate descriptions in fourteen packs match the current English, pt-BR, es-419 and ca regain accents six strings had lost, and long CJK text can be shortened between Han and kana characters (thanks @Lstarsky0, #6884, #6885, #6886, #6888, #6887 and #6882).
- Long sessions keep less in memory: superseded journal entries beyond a retained window move out of the live session into a per-session archive under `sessions/.journal-archive/` (kept until the session is deleted; `/branch` can still restore an archived entry), ended shell operations in the work graph are capped, and session metadata larger than the first read no longer forces a full-file read. Not yet addressed: usage fingerprints in session metadata still grow without a bound, snapshots are still cloned on the UI task, and resume still reads the session file twice (thanks @7jrxt42BxFZo4iAnN4CX, refs #6842).
- Weixin bridge threads belong to the account and chat that created them:
  resuming or listing another chat's thread is refused. An explicit `/new` after
  an account replacement keeps the old account's private receipt and never
  replays its prompts automatically. Replies never reuse another bot account's
  Weixin context token, and `/threads` lists this chat's own older threads even
  when other chats have newer ones.
- Windows messaging bridges retry a briefly locked record replacement
  (EPERM/EACCES/EBUSY) with bounded delays and never delete the previous record
  first.
- The website and README installation guides are generated from one shared
  source, and the critical Simplified Chinese guides were re-reviewed against
  current English.
- A Codewhale sign-in that expired, or an account service that is unreachable,
  no longer blocks turns on your own provider key. The turn uses your local
  settings and Codewhale says once how to restore account preferences.
- `codewhale login` keeps a DeepSeek route you chose, or one with a local key,
  instead of switching it to the managed Codewhale provider.
- The bundled `computer-use` plugin is 0.12.1, reconciled with canonical source
  `724f9c422db1a51880dc81154dae70816c475ed8` while retaining Core's embedding
  manifest and version contract. Its image renderer lock now carries Sharp 0.35.5.
- The bundled first-party catalog pins marketplace revision
  `6512f1dfaa91ee287e9f81ebabaf4909e8a371a3` and lists all 19 reviewed plugins,
  up from 6. Every catalog plugin still installs disabled and untrusted until
  you review it.
- Every committed npm lockfile is audited in CI, including build tooling. The
  VS Code extension packages with `@vscode/vsce` 4 on Node 22 while it still
  compiles and tests on its Node 20 runtime. The website keeps one reviewed,
  hash-verified depth guard for an unpatched `braces` advisory
  (GHSA-vfj7-8cjw-p6xm); its raw audit findings are retained, not hidden.
- Pasting through Windows Terminal (Ctrl+Shift+V) no longer drops emoji and
  other characters outside the Basic Multilingual Plane. Release binaries and source builds carry
  a small patch to crossterm 0.29.0 in `patches/` (the change proposed upstream
  as crossterm-rs/crossterm#1073); a real Windows Terminal paste of 24 Unicode
  lines is now a release gate.
- Experimental extension host: reviewed Native plugins can register avatar
  packs with `ctx.avatars.registerPack` (`/pet avatar [key]`, `/pet action|view
  <name>`). `/plugin import dsh <package-dir>` reviews a DeepSeek Harness
  bundle and now lists the Native host code it contains; `approve <dir>
  <content-hash>` installs it disabled and untrusted. Trusted host plugins stay
  trusted across a restart, enabling a second host plugin activates it without
  `/plugin reload`, and the review no longer crashes the TUI.

Codewhale v0.10.1 focuses on reliability and first-run behavior. Turns that
stall now say so, approvals keep what you approved, plugin suggestions are
quieter, and Fleet runs can be checked before they spend anything.
Scripts that parse `--json` output should read the **Breaking for scripts**
note below before upgrading.

### Added

- `/plugin doctor` reports stale built-in records and snapshots, and
  `/plugin doctor --fix` retires them. A user plugin, a snapshot a running
  process names, and a snapshot inside the grace window are kept. The
  previous `state.json` is kept as `state.json.pre-gc`.
- Reviewed plugins can declare named OpenAI-compatible OAuth routes. The host
  owns PKCE, refresh and credential storage, and checks the review at each
  request ([docs/PLUGIN_PROVIDERS.md](docs/PLUGIN_PROVIDERS.md), #6805).
  The provider capability advances plugin review policy to v5 (v6 with the
  extension host): older receipts require explicit review again.
- OrcaRouter account sign-in uses PKCE and saves the same durable API key as
  manual setup; its live catalog keeps chat-capable rows and stated pricing
  and modality facts (#6867).

- Experimental TypeScript extension host. New in this release and off by
  default: turn it on with `[features] extension_host = true`. A plugin that
  declares a `native` TypeScript or JavaScript entry (the Cordis / DeepSeek
  Harness plugin model) can contribute tools, slash commands, pre-execution
  policy hooks, additive prompt sections, reviewed skill roots and plugin-local
  JSON state. Its code runs in a separate
  Node process, never inside Codewhale (Bun is an opt-in through
  `[extension_host] runtime`), and every call goes through Codewhale's own gate:
  an extension tool is never treated as read-only, so it always meets the
  approval gate (Full Access, Bypass or a session grant for that reviewed plugin
  can satisfy it), a command runs only when you type it, and a plugin must be
  reviewed and enabled first. The host is sandboxed on macOS (Seatbelt) and on
  Linux with bubblewrap, with no direct network and no reads of the protected
  credential locations (Codewhale's secret stores and the Codewhale, Codex and
  DSH homes). A Native extension starts only after that sandbox is verified at
  launch: if bubblewrap is missing or its namespace probe fails, activation is
  refused with the concrete error. Codewhale's own pinned built-in host modules
  keep a diagnosed exception, and every effect still needs a Rust operation
  ticket. On Windows a Native extension starts only in a freshly created Less
  Privileged AppContainer whose only capability is `registryRead` (Winsock
  cannot start without it), after Codewhale checks its token and a real file
  and network probe; otherwise activation is refused.
  Other files you
  can read, such as project `.env` files, stay readable, and plugins sharing the
  host can interfere with each other, so enable only plugins you have reviewed
  ([docs/EXTENSIONS.md](docs/EXTENSIONS.md)).
- Extension slash commands: a plugin registers one with `ctx.commands.register`.
  It runs only when you type it, and it can show text, or submit a prompt as
  your next message that then goes through the ordinary turn and its approvals;
  it cannot call the model or a tool itself. A command cannot take a built-in
  command's name or another plugin's, and a markdown command with the same name
  wins. A command has 30 seconds, and commands are TUI only: the Runtime API
  does not list or run them.
- Native extension authoring now includes policy listeners through
  `ctx.on('tools/pre-execute', ...)`, prompt sections through
  `ctx.prompt.registerSection`, and persistent plugin-local state through
  `ctx.storage`. Listeners may deny, ask, revise input or annotate; Rust
  rechecks revised calls and owns every approval. Prompt sections cannot
  replace the system prompt, and state exposes no session history or secret
  API. These services share the experimental, off-by-default host's reviewed
  owner lifecycle and are withdrawn when their owner unloads or is revoked;
  saved state remains available when the plugin reloads.
- Extension tool input is checked against the JSON Schema the tool registered,
  before an approval card appears and again before the call reaches the host. An
  invalid call comes back to the model as an error naming what to correct, and
  the host never sees it. A schema that cannot be compiled, or that refers
  outside itself with `$ref`, is refused when the tool registers.
- An extension tool can call eligible core tools with `core/call` while the
  ordinary turn is running that extension tool. Rust supplies a temporary
  invocation ticket and still owns planning, hooks, permissions, approval and
  execution. The ticket is bound to the plugin owner, host process and live
  invocation, and expires when that invocation ends or is revoked. Commands,
  timers and plugin startup cannot use this path. Approval grants are scoped
  to the reviewed extension build; a grant to the model does not cover it.
  Shell and network calls require a person's prompt even with a remembered
  grant; a permission mode that cannot present that prompt refuses the call.
  MCP tools, Computer Use, other extensions, agent/workflow launches and
  permission-changing tools remain unavailable through this path. A cancelled
  invocation withdraws its pending approvals instead of deciding them for you.
- Extension host identity is checked at startup: its reported trust tier and
  built-in module digests must match the process Rust launched. Built-in host
  code and third-party plugins have separate process and owner namespaces;
  the table pins the MCP protocol module and the execution harness. The
  optional Host MCP backend uses the official TypeScript SDK for framing,
  with Rust retaining credentials, network/process access, approval and exact
  operation tickets. All 30 existing recorded comparisons pass locally.
  The Rust backend stays the default until platform and rollout gates pass;
  its protocol adapters remain through the compatibility window.
- A plugin can declare several `native` entries (`native.paths`, up to 64). They
  activate in order under one owner, so one disable, review change or crash
  takes all of them down. If one entry fails to activate, only that entry is
  withdrawn: entries that already activated stay registered, and the plugin
  fails only when no entry activates.
- Plugin settings and context: `[plugins."<name>".config]` in your own
  `config.toml` is passed to the plugin's `apply(ctx, config)` and checked
  against its exported `Config` schema; a project's `.codewhale/config.toml`
  cannot set it, a change applies at `/plugin reload`, and `/plugin show` lists
  the keys, never the values. Tools and commands also receive the workspace of
  the session that called them and a private data directory for the plugin under
  `~/.codewhale/extension-host/data/plugins/`; no home, credential or other
  workspace path is passed.
- `codewhale --enable <feature>` and `--disable <feature>` work from the
  `codewhale` command; before, they were rejected. Put the flag before any
  subcommand.
- The extension host bundle carries MIT-licensed code (Cordis, Schemastery and
  others). Its third-party licence notices are generated from what the bundle
  actually contains and written beside the bundle when it is unpacked, and
  `THIRD_PARTY_NOTICES.md` lists the packages.
- Extension host runtime: Bun 1.4.0 or newer is an opt-in; Node stays the default. `[extension_host] runtime = "node" | "bun" | "auto"` chooses: unset means `node` (or `bun` when the table sets only a `bun` path), `bun` runs only Bun, and `auto` prefers a supported Bun and uses Node when none is found or the Bun host fails to start. An explicit choice never falls back, and restarts keep the runtime the session first started on; a runtime binary replaced mid-session is refused. A configured `node` or `bun` path is used as given and fails loudly rather than falling through to `PATH`, and a runtime found on `PATH` inside a `node_modules` directory or the working directory is skipped, not run. `codewhale doctor` and `/plugin` show which runtime runs the host, why, and how its memory is capped. Under Bun the host never auto-installs packages and ignores `.env` and `bunfig.toml` in its data directory. Extensions cannot run native code inside the host on either runtime: `bun:ffi`, `Bun.FFI`, `node:ffi`, the SQLite builtins, `process.dlopen`, `process.execve`, Worker threads and `ShadowRealm` are refused, and the host will not start if one of these restrictions does not hold. Known limit: that lockdown covers the native-code entry points found so far (Bun 1.4, Node 22 and 26); one a newer runtime adds is not covered until it is added. The 1 GiB memory cap uses `RLIMIT_DATA` on Linux, the Job Object on Windows and, for a Bun host, a kernel jetsam limit on macOS; a Node host on macOS is checked at each heartbeat. Bun is qualified on macOS only: the Rust host tests, the memory cap included, have not run a Bun host on Linux or Windows (CI runs them with Node, and the JS host suites under Bun 1.4.0 on Linux). `host/hello` reports the runtime and version that actually run.
- `docs/features.toml` lists every user feature with its status, first
  release, docs page and owning code. A test fails when a `[features]` flag
  and its row disagree, or when a listed docs page or code path is missing.
  The configuration reference now lists the `verify_tool`, `vision_model` and
  `extension_host` flags, and `config.example.toml` lists `code_mode`.
- A reusable GitHub Action runs PR reviews with a configurable model endpoint
  and a checksum-pinned Codewhale binary. It checks the PR's eligibility and
  exact revisions before inference; fork events receive no model key
  ([#6780](https://github.com/codewhale-hq/Codewhale/pull/6780)).
- An optional, off-by-default shadow Decision Gate classifies the first request
  of a turn — tool need, answerability from context, intent — through the
  existing System One client and only logs a typed recommendation; it never
  changes routing or delays the model call. Configure it with
  `SUPERFAST_ENABLED` and `SUPERFAST_PROVIDER` (docs/CONFIGURATION.md)
  ([#6603](https://github.com/codewhale-hq/Codewhale/issues/6603),
  [#6604](https://github.com/codewhale-hq/Codewhale/pull/6604), thanks @Andrea-Bruno).
- `tool_call_after` hooks for shell tools receive `DEEPSEEK_TOOL_EXECUTION_RECEIPT`: the command that actually ran after admission, its working directory, how it ended, and bounded stdout/stderr previews, so a hook can record exactly what executed ([#6689](https://github.com/codewhale-hq/Codewhale/issues/6689), requested by [@wuisabel-gif](https://github.com/wuisabel-gif)).
  Supported settled local shell calls also send a versioned JSON document on
  stdin to foreground or background observers, with session/tool-call IDs,
  nullable exit status and output truncation flags. Existing environment fields
  stay available; unsupported execution paths send no document, and observer
  output cannot change the completed call
  ([#6582](https://github.com/codewhale-hq/Codewhale/issues/6582)).
- Runtime API: turns now record what they produced. Each item and turn
  carries typed artifact references (path, kind, size, revision, and a
  restore point when file-revert would accept one) for files a tool wrote,
  spilled tool output, and media.
  - Once the post-turn snapshot settles, the turn also lists what changed in
    the workspace while it ran, including shell and sub-agent writes. It then
    publishes `turn.artifacts`.
  - `GET /v1/threads/{id}/turns/{turn_id}/artifacts` lists a turn's
    references, and `.../artifacts/{artifact_id}` reads one from the
    workspace, the post-turn snapshot or the session artifact directory.
  - Spills from unbound runtime threads were unreadable before; they are now
    readable.
  - The legacy `artifact_refs` field is now filled with the workspace files a
    tool call wrote, so Preview in current desktop builds shows them
  ([#6653](https://github.com/codewhale-hq/Codewhale/issues/6653)).
- Runtime API: git stage, unstage, discard and commit accept optional
  `expect` preconditions (full HEAD id, an index token, per-file `rev`, or a
  whole-tree `revision`, all read from `GET /v1/git`). When the repository
  changed since the client read it, the write does nothing and answers 409
  `git_state_changed` with the current state, so a Review sheet can no
  longer stage bytes, discard edits or commit an index the user never saw.
  Requests without `expect` behave as before. Path writes now use literal
  pathspecs, as the docs already said, and `files[].path` is
  workspace-relative in a subdirectory workspace. Guards cover executable
  mode, submodule HEAD and changes outside that workspace; oversized or
  budget-limited stat-only revisions cannot authorize a guarded write.
  Status stays best-effort: unreadable paths, symlinked ancestors, special
  files and broken nested repositories withhold only affected row tokens
  and the whole-tree revision. Normal Git filters and untracked settings
  apply, with directory inventories scoped to the rows or paths that need
  them. Untracked workspace files and renames leaving the workspace remain
  visible, and broken HEADs cannot satisfy an unborn-HEAD guard
  ([#6647](https://github.com/codewhale-hq/Codewhale/issues/6647)).
- Runtime API: `POST /v1/threads/{id}/fork-at-turn` forks a thread at a named
  user turn, keeping that turn and every turn before it. The receipt matches
  `/undo` and returns the first dropped prompt so a client can put it back in
  the composer. Naming the turn replaces a client-computed depth, which could
  fork the wrong prefix. The fork leaves the workspace and any running turn
  untouched
  ([#6580](https://github.com/codewhale-hq/Codewhale/pull/6580), thanks @gaord).
- Official model routing: `/router` (also `/model router`) sets up the Auto
  router with presets: Jev (TypeSafe's decision model, via OpenRouter or a
  TypeSafe key), your provider's fast tier, Off, or Custom. Jev and Fast each
  make one test call before you save, the Turn Inspector (Ctrl+Alt+O or
  `/turn inspect`) shows the router's choice, cost and latency, and a failing
  router is shown as failing
  ([#6525](https://github.com/codewhale-hq/Codewhale/issues/6525)).
- ChatGPT sign-in uses Codewhale-owned protected credentials and a model roster
  fetched for the signed-in account. Account, workspace and issuer changes
  cannot reuse another roster; a missing or stale roster offers no models.
  Authentication failures and subscription limits do not silently fall back
  to a paid API route.
- Code mode composes MCP and plugin tools and is on by default:
  `execute_tools` programs can call MCP tools, and each nested call passes the
  same approval gate as a direct call, pausing the program for approval when
  needed. Every nested call keeps its receipt, including calls that finish
  before a deadline, and `[features] code_mode = false` stops offering
  `execute_tools` up front (it stays reachable through tool search).
  `codewhale mcp list`
  and `codewhale doctor` warn when a user MCP server duplicates the built-in
  Computer Use bundle
  ([#6562](https://github.com/codewhale-hq/Codewhale/issues/6562),
  [#6509](https://github.com/codewhale-hq/Codewhale/issues/6509)).
- Tsubasa is a bundled OpenAI-compatible provider row: base
  `https://api.tsubasa.sh/v1`, key `TSUBASA_API_KEY`, model `tsubasa-pro`
  (also `tsubasa-fast`). Its window is 32,768 tokens; set
  `providers.tsubasa.context_window` to match
  ([#6695](https://github.com/codewhale-hq/Codewhale/issues/6695), thanks @cenab).

### Changed

- The pinned prompt header follows the turn at the top of the viewport,
  handing over to the previous prompt as you scroll, and clicking it jumps back
  to the message it names
  ([#6830](https://github.com/codewhale-hq/Codewhale/pull/6830), thanks @SparkofSpike).
- On Windows, every PowerShell command the shell tool starts now passes
  `-ExecutionPolicy Bypass` for that process only, so a local `Restricted` or
  `AllSigned` policy no longer blocks multi-line commands. (`.ps1` script tools
  still start as `powershell -File` without the flag and remain subject to the
  local policy.) A policy set by
  Group Policy still wins and the command is refused with PowerShell's own
  message. Scripts that a command invokes run under the same process-scoped
  setting. To let the machine or user policy apply instead, start Codewhale
  with `CODEWHALE_POWERSHELL_EXECUTION_POLICY=inherit`: it then omits
  `-ExecutionPolicy`, so a `Restricted` or `AllSigned` policy refuses the
  multi-line commands that need a temporary script; any other value keeps
  the default. Not verified on a native Windows machine
  ([#6745](https://github.com/codewhale-hq/Codewhale/issues/6745)).
- The website's not-found page now uses the Codwhale poster and typo joke,
  with English/Chinese recovery links to home and docs
  ([#6419](https://github.com/codewhale-hq/Codewhale/issues/6419),
  [#6420](https://github.com/codewhale-hq/Codewhale/pull/6420)).
- Script tools can no longer approve themselves or replace built-in tools
  (founder decision D4). A `# approval: auto` line in a script under
  `~/.codewhale/tools` (or `[tools].plugin_dir`) is ignored: the tool follows
  the session's approval setting like a script with no `approval:` line, and
  the runtime log and `/plugin tools` name each script that still declares it.
  A `[tools.overrides]` entry of `type = "script"` or `type = "command"` keyed
  by a built-in tool name is refused, and the built-in stays active; a status
  line names the key once per session, and the runtime log records it. `type = "disabled"` still turns a
  built-in off, and script or command overrides under a new name still work.
  To keep a wrapper such as an audited shell, disable the built-in and give
  the wrapper its own name
  ([configuration](docs/CONFIGURATION.md#script-tools-and-overrides)).
- Complete the session slash-command group’s shared command boundary, including
  `/structcopy`, so all seventeen commands can compile independently of the TUI.
  Host operations remain behind capability interfaces; command behavior and
  upstream tool-execution identity safeguards are preserved
  ([#6792](https://github.com/codewhale-hq/Codewhale/issues/6792),
  [#6145](https://github.com/codewhale-hq/Codewhale/issues/6145)).
- The declared minimum Rust version is now 1.89. It said 1.88, which could not
  build Codewhale: a locked dependency (`serde-saphyr`) needs 1.89, the version
  CI's minimum-version job builds. The install guides and the npm wrapper's
  build-from-source hints now say 1.89 too.
- A deferred tool's first call now runs when its arguments already carry every
  required field and no field the schema does not declare, instead of costing a
  retry turn. Malformed calls still get the schema, and approvals, deny lists
  and Plan mode apply first. Argument types are still checked by the tool
  itself. Sub-agents preload tools named in `allowed_tools`
  ([#6494](https://github.com/codewhale-hq/Codewhale/issues/6494),
  [#6437](https://github.com/codewhale-hq/Codewhale/pull/6437)).
- Automatic Git status and review reads need Git 2.31 or newer, because they pin
  Git's runtime configuration overrides. With an older Git they refuse with
  "upgrade Git (2.31 or newer)". This covers the read-only Git tools
  (`git_status`, `git_diff`, `git_log`, `git_show`, `git_blame`, `verify`); Git
  writes you ask for keep their existing behavior
  ([docs/dependency-maintenance.md](docs/dependency-maintenance.md)).

### Fixed

- A failure Codewhale can name is no longer labelled an internal fault. An HTTP
  400/405/409/413/422 rejection, an out-of-credits 402, the context-budget stop
  and a turn's own step or wall-clock ceiling now carry an input or budget
  label, and a bare `ERROR` from a provider is reported as an unreadable error
  instead of a warning. Refs #6843.
- A transient upstream failure reported as an error frame inside a successful
  response is retried within the stream retry budget. When the budget is spent
  the turn fails once with an error card instead of an amber warning that
  promised a retry. Refs #6795.
- Diff lines and tool output wrap at grapheme boundaries, so emoji families,
  skin tones and variation selectors no longer split across lines
  ([#6829](https://github.com/codewhale-hq/Codewhale/pull/6829), thanks @Lstarsky0).
- Twelve translated packs now translate the context inspector's making-room
  and anchors rows, the Ctrl+O hint and the `/turn inspect` and `/advisor`
  descriptions instead of showing English
  ([#6831](https://github.com/codewhale-hq/Codewhale/pull/6831), thanks @Lstarsky0).
- Optional MCP servers can be found before they connect. `tool_search` matches
  the query against configured, enabled server names (or an `mcp_<server>_`
  prefix), connects up to eight matches within the existing boot wait, and
  returns their real tool schemas. Before, a lazily started server exposed no
  tools, so the model could never trigger its connection
  ([#6828](https://github.com/codewhale-hq/Codewhale/issues/6828)). Known limit: a
  query that names neither the server nor `mcp` does not wake it.
  `codewhale mcp connect`, `validate` and `tools` run their own connection and
  do not attach to a running session.
- `/undo` and `/restore <N>` refuse while a turn is running in the workspace,
  instead of rewriting files under it.
- `--resume <id>` after a crash recovers that session's interrupted turn from
  its crash checkpoint, as `--continue` does.
- `/resume <file>` keeps an imported session on the current provider route
  instead of a default one.
- When the stall watchdog recovers a turn, the Engine's turn is ended too, so
  the next message is accepted
  ([#6800](https://github.com/codewhale-hq/Codewhale/issues/6800)).
- A turn you cancel, or one the stall watchdog recovers, releases input at once.
  A message still waiting to reach the engine is abandoned and its unsent text
  returns to the composer, instead of holding input for up to 60 seconds
  ([#6800](https://github.com/codewhale-hq/Codewhale/issues/6800)).
- A transient upstream failure that a gateway reports as an error frame inside
  a successful response ("Provider returned an empty response") is retried
  under the stream retry budget when nothing had streamed; authentication and
  invalid-model frames still fail at once
  ([#6795](https://github.com/codewhale-hq/Codewhale/issues/6795)).
- Long sessions no longer start every turn late. Once a workspace held more
  than 50 undo snapshots (around the sixteenth turn), each new snapshot rebuilt
  the whole snapshot history before the provider request, about 2.8 s per turn
  in a small workspace. Old snapshots are now dropped half a window at a time.
- Resuming a crashed session from inside the TUI recovers its interrupted
  turn too.
- Release builds compile on Rust 1.99.
- TUI undo and retry rewind the Engine conversation and saved session before
  replacement inference. If the conversation or its settings change while
  undo is being prepared, it refuses without overwriting that newer state or
  changing the draft. Retained compaction summaries survive the rewind and
  cannot be selected as editable user prompts
  ([#6788](https://github.com/codewhale-hq/Codewhale/issues/6788)).
- `/edit` replaces the exchange it revises through the same rollback: the old
  prompt and its answer leave the transcript, the model's context and the
  saved session before the edited prompt is sent.
- When the rollback that `/edit` needs is refused, your revised text goes back
  to the composer with edit mode still on, instead of being dropped. Opening
  `/edit` while you are editing a queued follow-up returns that follow-up to the
  queue first.
- A session can still be resumed by its id when a stray copy of its file sits
  in the sessions directory; before, the id was reported as ambiguous.
- Agents follow the Permissions you choose while they run: switching to
  Full Access reaches an agent that is already working, instead of leaving
  it with the Auto-Review guardian that denied it. Tightening reaches it too.
  An agent's answer to an approval prompt is delivered while the main
  session is busy, and a forced delete inside the workspace is no longer
  treated as a catastrophic system delete. On Linux, Full Access switched on
  at runtime cannot lift the kernel no-new-privileges flag set at startup,
  so `sudo` and setuid helpers still fail; start with
  `sandbox_mode = "danger-full-access"` or `CODEWHALE_NO_NEW_PRIVS=0` if
  agents need them ([#6787](https://github.com/codewhale-hq/Codewhale/issues/6787)).
- Stream limits and transport settings share a typed `[stream]` configuration
  table, including retry budgets, TCP keepalive and HTTP/2 keepalive. Explicit
  values take precedence over legacy `[tui]` aliases; omitted values preserve
  existing defaults and environment behavior. A configured HTTP/1 pin stays
  pinned during recovery. `/config stream_chunk_timeout_secs ... --save`
  updates the canonical setting so it survives reopening a configuration
  that already had a timeout. Transport changes apply when a client is built
  ([#6700](https://github.com/codewhale-hq/Codewhale/issues/6700)).
- Switching providers keeps a model set only in the root `default_text_model`
  with the provider it belongs to. Switching away and back (`/provider` in the
  TUI, or the desktop app's model chip) used to land on the provider's catalog
  default such as `gpt-5.6`, and a pass-through provider switched to in between
  inherited the other provider's model, or a stale legacy root `model` that the
  root default had been shadowing
  ([#6693](https://github.com/codewhale-hq/Codewhale/pull/6693)).
- A turn no longer stops after an hour of work. The cumulative per-turn wall
  clock is unlimited by default, like model steps; set
  `[tui].turn_wall_clock_secs` to cap it.
- OpenRouter turns are priced again instead of always showing "rate
  unavailable". The model-list refresh no longer fails as a whole on one bad
  row: `~` "latest" aliases are dropped, routers that publish a `-1`
  variable price are listed without a rate, and other malformed rows are
  skipped and counted. Main interactive turns now honor a `[[custom_models]]`
  rate the same way background work does, a declaration without rates no
  longer hides the catalog price, and an explicit declared rate prices a
  vendor-pinned OpenRouter route
  ([#6690](https://github.com/codewhale-hq/Codewhale/issues/6690)).
- `codewhale exec` can take prompts past the OS argument limit (~128 KiB on
  Linux, where larger prompts failed with `Argument list too long` before
  Codewhale started): `--prompt-file <PATH>` reads the prompt from a file, and
  `--prompt-file -` reads it from stdin; a positional `-` stays literal text
  ([#6688](https://github.com/codewhale-hq/Codewhale/issues/6688)).
- Keep reasoning effort labels, including `xhigh` and `ultra`, visible beside
  short model names in the 80-column terminal footer.
- First-run TUI startup keeps explicitly configured providers, models and
  endpoints (including environment overrides and a legacy top-level
  `base_url`), even with a missing key, instead of adopting a detected local
  Ollama model. The `default_text_model` line written into the generated
  first-launch config is not treated as a choice, so starting Ollama after the
  first launch is still detected. Usable configured routes skip the provider
  picker and record the provider step as configured, without claiming a
  successful check; missing-key recovery focuses the configured provider even
  on a fresh home. Switching from that recovery picker (or after Esc) to a
  provider that has its key clears the launch "needs a key" state, so the
  footer names the route instead of "model not connected" and a detected local
  Ollama can no longer take over the provider just chosen. Empty sessions no
  longer show a full context window from the startup prompt; a submitted first
  turn or reported usage still shows real pressure.
- `/trust on|off` changes file-tool trust for this session. Add `--save` to
  persist workspace trust for project skills, commands, hooks, MCP servers,
  and project context. Skipped-skill notices stay out of conversation titles
  and user bubbles, and trust changes append a correction to the model's history.
- Stored-secret cleanup skips busy Runtime stores and reports unreadable paths
  while continuing through other files. Configured storage roots may be symlinks;
  discovered symlinks are not followed. Cleanup also masks current configured
  credentials, and doctor's bounded scan reserves capacity for saved transcripts
  and checkpoints separately from Runtime receipts.
- Hooks: `tool_call_after` and `on_error` now get a shell command's exit code
  in `DEEPSEEK_TOOL_EXIT_CODE` on Runtime API threads as well as in the TUI,
  and for a failing command as well as a passing one, so `exit_code`
  conditions match. The Runtime API path passed no exit code at all, and a
  command that exited nonzero, timed out, or was killed reached hooks with no
  exit code on either surface. The new `DEEPSEEK_TOOL_STATUS` says how the
  command ended (`completed`, `failed`, `timed_out`, `killed`)
  ([#6582](https://github.com/codewhale-hq/Codewhale/issues/6582)).
- Scrolling a long transcript repaints the reasoning reveal hint in place
  instead of rebuilding the transcript tail. Wheel and scrollbar input use
  interactive frame pacing, collapsed tool groups reuse cached summaries, and
  height-only resizes keep wrapped history. Width changes still rewrap content,
  and other per-frame work still grows with session length
  ([#6652](https://github.com/codewhale-hq/Codewhale/issues/6652)).
- A settled transcript frame reuses its existing render plan instead of
  rebuilding or moving unchanged history on every poll. New output, selection,
  resize and other real changes still invalidate the affected work
  ([#6652](https://github.com/codewhale-hq/Codewhale/issues/6652)).
- Workflow progress rows and working, verification and translation indicators
  use the pinned Codewhale terminal component kit. Quiet and reduced-motion
  working/verification indicators hold its semantic current-work mark. Working
  and verification keep their existing delay and cadence, while translation
  uses the same earned marker and five-frame-per-second cadence. The Engine
  still supplies workflow state, clocks, localized text, custom themes and
  terminal adaptation. The composer, transcript viewports, dock tabs,
  posture/metrics rows, pending-input cards, approval band, Ocean background
  and the whale's Braille raster now also render through the pinned kit.
- Calm transcript previews keep the latest three rows of live thought and a
  single duration header when it settles. Successful tool headers are quieter;
  failed generic and MCP calls keep a bounded head-and-tail excerpt, with full
  output available in details. Existing collapsed groups show their hidden
  count and reveal cue, and explicit thought expansion stays available.
- Composer history preserves multiline entries and literal quoted text while
  retaining the old history file during migration. An oversized message stays
  in the composer if its paste file cannot be saved, with a localized notice;
  mouse placement and quoted file mentions handle multibyte text and spaces
  ([#6776](https://github.com/codewhale-hq/Codewhale/pull/6776)).
- The notice for an oversized message that cannot be saved as a paste file is
  now a short line that fits the footer ("Not sent: over N characters; paste
  file not saved."), in every supported language. The full reason, including the
  write error, goes to the transcript once.
- Model-facing guidance names callable tools and explains discovery before a
  deferred read. The stopship workflow's scout activates the deferred
  `grep_files` with one required `tool_search` call, then gathers bounded
  `grep_files` evidence from the current workflow source paths
  ([#6747](https://github.com/codewhale-hq/Codewhale/issues/6747)).
- Simplified and Traditional Chinese permission, provider and session wording
  now follows the current behavior. Chinese guides correct hook receipts,
  trusted skills, MCP startup and Windows limitations, preserving the
  contributor translations and a shared glossary.
- Unknown website locale segments, including dotted missing paths, return a
  real 404 with noindex metadata and no home-page canonical URL. The existing
  layout guards now have regression coverage across all registered locales
  ([#6786](https://github.com/codewhale-hq/Codewhale/pull/6786)).
- The terminal caret no longer blinks at the hidden composer while a picker,
  settings screen or other view covers it; it returns when the view closes
  ([#6545](https://github.com/codewhale-hq/Codewhale/issues/6545)).
- On Linux and macOS, a `background: true` shell's process group is now
  stopped when the TUI dies without cleaning up (SIGKILL, a crash, or the
  signal exit path). The shell and the processes it started used to keep
  running as orphans. Processes that move to their own process group or
  session, staged services you choose to keep, and `tty: true` background
  shells are not covered. Under the bwrap sandbox, the sandboxed command
  now also exits when bwrap does
  ([#6654](https://github.com/codewhale-hq/Codewhale/issues/6654)).
- Idle task workers stop periodically reloading a settled, unchanged empty
  queue, and task listings reuse an unchanged store snapshot. New queue writes
  and local notifications still wake workers; recent or unreadable metadata and
  failed claims keep bounded retries. This reduces repeated disk work when
  several TUIs share a data directory without changing task ownership or
  cancellation ([#6573](https://github.com/codewhale-hq/Codewhale/issues/6573),
  [#6728](https://github.com/codewhale-hq/Codewhale/issues/6728)).
- Idle task workers check the queue file's metadata about once a second instead
  of five times a second, and no longer reloads the store when nothing changed.
  An in-process notification still wakes a worker at once; a
  write by another Codewhale process that shares the data directory is noticed
  within about a second instead of about 200 ms. A worker with pending work, a
  retry deadline or a failed claim keeps the short interval
  ([#6728](https://github.com/codewhale-hq/Codewhale/issues/6728),
  [#6573](https://github.com/codewhale-hq/Codewhale/issues/6573)).
- After five seconds without session activity, the UI loop polls every 250 ms
  instead of 48 ms and the automation-panel scan backs off to 15 seconds. After
  thirty quiet seconds, the Git probe runs one `git status` every 15 seconds
  instead of the full probe every two seconds, unless the Git panel is showing.
  User input and engine events restore the active cadence. This reduces idle
  work; it does not remove every cost that grows with session history
  ([#6728](https://github.com/codewhale-hq/Codewhale/issues/6728)).
- When the task store is busy, the message now names the process that holds its
  lock and how long it has held it ("lock held by pid 1234 for 12s"), when that
  can be read. A repeated "Task claim unavailable" error is logged once per
  episode, then at debug level
  ([#6573](https://github.com/codewhale-hq/Codewhale/issues/6573)).
- On Windows, Fleet can read a running worker's log while its writer holds the
  file open, and task-store contention can still read the lock-holder record.
  These paths previously failed because of whole-file sharing and locking.
- File writes, including legacy `File` and `write_file` calls, stop if the
  original contents cannot be read; legacy writers also reject non-UTF-8
  originals, keeping undo and diffs from recording an empty original file.
- Resuming a session preserves user messages that quote a compaction marker.
- Requirements allow-lists now check unset approval and sandbox defaults,
  accept equivalent approval aliases, and lock permission posture when sandbox
  modes are constrained so saved Full Access and YOLO cannot bypass them.
- Logout completes xAI OAuth revocation and attempts every credential deletion
  before reporting remaining credentials with a non-zero exit status.
- ChatGPT and xAI sign-in now show the account the selected route actually
  uses, and sign-in names the account it replaces. `/auth chatgpt` and
  `/auth xai-device` switch the running session; signing in from a separate
  shell requires restarting an already-open session. Subscription-limit errors
  name the account that made the request and explain how to switch, without
  printing credentials ([#6715](https://github.com/codewhale-hq/Codewhale/pull/6715)).
- `doctor --fix` keeps temporary files modified within the last hour.
- Provider streams stop with a clear error if an SSE line exceeds 8 MiB.
- Recursive `rlm_query` turns inherit the parent's remaining deadline,
  bounded by the existing child budget, including asynchronous lock waits,
  startup, model requests and Python evaluation. Expired work is refused before
  dispatch; a timeout returns the last response with an incomplete-result error.
  Nested code and status receipts accompany the enclosing tool result on success
  or failure and survive its session save/reopen. In-flight receipts still need
  that result to be handed back before they become durable
  ([#6511](https://github.com/codewhale-hq/Codewhale/issues/6511)).
- The TUI keeps redrawing while its terminal is unfocused. v0.10.0 held
  every frame on focus loss, so on Windows Terminal, macOS and other
  terminals a window sitting behind another one looked frozen until you
  clicked back into it. Frames are now held only on GTK/VTE terminals, which
  replay the damage themselves when they return. That hold was added for the
  MATE flicker in [#6311](https://github.com/codewhale-hq/Codewhale/issues/6311)
  ([#6651](https://github.com/codewhale-hq/Codewhale/issues/6651)).
- TUI `/undo` now restores only the files the undone tool call or turn
  changed, and refuses, changing nothing, when one of them changed since.
  Before, it checked out the whole snapshot tree, which also reverted later
  edits to other files. It also finds restore points older than the newest
  100 snapshots, and a forked session can undo the turns it inherited. It
  waits for a post-turn snapshot that is still being written, leaves a
  changed symlink or other non-regular path in place (and says so) instead
  of refusing the whole undo, and writes nothing to the snapshot store when
  it refuses outside trusted mode
  ([#6644](https://github.com/codewhale-hq/Codewhale/issues/6644)).
- On a fixed model, each Ctrl+T press now moves to a different thinking
  tier. Ctrl+T and the `/model` picker could list tiers the route treats as
  the same one — DeepSeek's `medium` is `high`, and Z.ai GLM-5.2's `low` is
  `high` — so some presses changed nothing. They now share one list per
  route with one entry per effective tier. Under Auto model routing, Ctrl+T
  walks the picker's Auto list instead of a longer private one; the tier is
  still settled when the turn is routed, so two neighbouring choices can
  land on the same tier. DeepSeek now reports `minimal`, `xhigh` and `ultra`
  as the `low`, `high` and `max` it sends, in `/status`, receipts and
  `/effort`, and Kimi Code K3 no longer offers `off`, which it always ran as
  `low` ([#6650](https://github.com/codewhale-hq/Codewhale/issues/6650)).
- A top-level `base_url` or `api_key` in `config.toml` now means one thing
  everywhere. Every reader used its own rule for which routes inherited it,
  which is how a DeepSeek endpoint became the Xiaomi MiMo route's and failed
  with DeepSeek's 401. Old files keep working: the keys are read as
  `[providers.deepseek]` (or the vendor whose official host they name), the
  next save moves them there with a one-time backup and a one-line note, and
  a value that disagrees with its table is left for `codewhale config migrate
  --prefer` to settle. `codewhale config doctor` shows what is in use
  ([#6394](https://github.com/codewhale-hq/Codewhale/issues/6394)).
- Setting up a bundled OpenAI-compatible host from `/provider` now shows
  that host's key console, docs link and guidance on the setup form, the same
  way the built-in providers' key entry does; before, the descriptor file
  carried them and nothing read them. AICraft gains all three
  ([#6616](https://github.com/codewhale-hq/Codewhale/issues/6616), thanks @BX166).
- Runtime API undo now restores the files of the turns it undoes, for every
  kind of thread. Before, a new thread's turns were not linked to their
  workspace snapshots, so `patch-undo` returned `201` and rewound the
  conversation but left the files changed, and `file-revert` refused. Each
  turn record now lists its snapshots in `workspace_snapshots`, the engine runs
  under the thread's own id across restarts, and a fork owns the turns it
  inherited. `patch-undo` restores only the files the undone turns changed,
  including every write in a turn, and leaves later edits by the user or
  another thread alone. Every tool call that may write is bounded by its own
  snapshots, so a file another thread or an editor changed while the turn ran
  is never reverted as the turn's, and a turn's restore points survive the
  snapshot count cap. When it cannot restore files (including a write to a
  gitignored path) it now refuses with `409` and an `error.code` instead of
  returning `201`. A nameless `PUT /v1/sessions` updates the document the
  thread is bound to
  ([#6621](https://github.com/codewhale-hq/Codewhale/issues/6621)).
- A Runtime thread that is not bound to a saved session keeps one engine
  session id, its own thread id, across its first turn, eviction and
  restarts. Before, each engine spawn generated a new id, so the thread's
  tool-output spills, snapshot tags and shell jobs were scattered across a
  different `sessions/<id>/` per spawn
  ([#6659](https://github.com/codewhale-hq/Codewhale/issues/6659)).
- Saved sessions no longer go orphaned, and existing orphans are repaired at
  launch. Deleting a session now sets aside the Runtime store it was actually
  bound to, and switching a conversation to another host's store sets aside the
  store it left, unless another session still uses that store or it holds
  work. Exporting a thread (`POST /v1/sessions`) updates the thread's own
  document instead of creating a new one each time. A thread whose document was
  appended to elsewhere keeps loading. A thread whose document was deleted or
  rewritten loads from its own turns instead of failing, and threads write
  their files under the session they belong to. Each launch and `codewhale
  serve` repairs the store in the background: a store holding threads with no
  session gets a "Recovered:" session for each thread, and unreadable
  documents, unused empty stores and old files no session names move to
  `sessions/.set-aside/` with a manifest. Nothing is deleted. `codewhale doctor`
  reports the last repair, and `codewhale doctor --repair-sessions [--dry-run]`
  runs one now. `PUT` and `DELETE /v1/sessions` refuse a session that another
  Codewhale process has open
  ([#6144](https://github.com/codewhale-hq/Codewhale/issues/6144)).
- Runtime API: the thread event stream now ends with a typed `stream.end`
  frame (reason and resume cursor) whenever the server closes it, including
  on shutdown, so clients can tell a Runtime error from a dropped connection
  and resume from the right event. A replay worker crash no longer ends
  history early and skips events without a detectable gap, and the mobile
  page resumes from its last event instead of replaying from zero, with stream
  statuses in the configured UI language. Cross-origin clients can read the
  stream-end and replay-progress capability headers, and the SDK exports
  `isThreadStreamEnd` for TypeScript narrowing.
- `codewhale exec --auto` no longer exits 141 with no output when a child
  it writes to, such as a stdio MCP server, closes its pipe early. Headless
  exec now ignores SIGPIPE while it runs, as the interactive TUI already did,
  and `exec ... | head` still ends quietly. One-shot `codewhale exec` no
  longer prints DeepSeek's raw `<｜｜DSML｜｜ calls>` tool-call markup as its
  answer: the markup is removed, and an answer that was only a tool call
  fails at once with the reason and a pointer to `--auto`, instead of asking
  the model again and blaming an incomplete provider response.
- Resuming a session keeps its "Resumed:" confirmation on screen instead of
  replacing it with "Make room automatically: on" when nothing was switched.
- Tool output is no longer cut off where you can't get it back. Search
  answers, test runs, git, verifier and web results reach the model whole up
  to one budget sized to the model's context window, and anything beyond it
  can be read back with `retrieve_tool_result`, including read-only tools
  executed alone or in parallel. Restored raw results use the
  active route's same inline budget; existing recovery receipts stay intact.
  Tiny budgets use a compact retrieval reference instead of a long artifact
  path and instructions; a complete reference is kept even when it alone
  exceeds the allowance.
  Native search now asks for answers up to 8,192 tokens (was 2,048–4,096)
  and waits long enough for
  them to arrive, and an answer the provider still cuts short is marked as
  cut ([#6508](https://github.com/codewhale-hq/Codewhale/issues/6508)).
- The installation page is generated from `docs/INSTALL.md`, so the website
  and the guide can no longer disagree; broken anchors and unsafe links fail
  the build ([#6450](https://github.com/codewhale-hq/Codewhale/pull/6450)).
- `codewhale config set` refuses a value of the wrong type for a known setting
  (a word for an on/off switch, text for a number, a choice outside the list)
  instead of saving it ([#6568](https://github.com/codewhale-hq/Codewhale/pull/6568),
  thanks @dajiaohuang).
- Receipts: `/receipts`, `codewhale receipts [ID|--last] [--format md|json]`,
  and `GET /v1/threads/{id}/receipt` (plus a per-turn form) list what a session
  did, one line per action: files changed with line counts, commands with exit
  codes, web and MCP calls, agents, approvals and who gave them, and failures.
  They also count what ran without asking and name the posture each turn ran
  under, read from the turn's own record. A call Codewhale blocked before it
  started (Auto-Review or guardian, a tool policy, a refused sandbox
  escalation, invalid input, a missing tool) is listed as blocked, with the
  reason, and is not counted as run or as ran without asking. Only
  Codewhale's own refusal text counts: an MCP server, a fetched page, or a
  program cannot make a call that ran read as blocked. A terminal
  session's receipt also lists the files a command changed in each turn,
  from the workspace snapshots taken before and after it (not ignored files
  or anything outside the workspace), with control characters in paths
  escaped so a file name cannot forge a receipt line. All three read the
  records Codewhale already keeps and say what those records do not hold
  ([docs/RECEIPTS.md](docs/RECEIPTS.md)). `audit.log` is not that record: it
  logs security events, and it logs an approval only when one is requested,
  which under Full Access is almost never.
- Approvals now record who decided: you, a session rule, or the posture. An
  automatic approval used to be saved exactly like one you gave, and an app
  approval that expired was saved as your denial. `GET /v1/approvals` now
  returns `decided_by`.
- Network audit lines now go to the same `audit.log` as every other audit
  event (`$CODEWHALE_HOME` included), and test runs no longer append to your
  real one.
- In the terminal UI, Auto-Review verdicts now reach `audit.log`, as
  `/permissions` said they did; before, they were written only when
  `CODEWHALE_TOOL_AUDIT_LOG` was set. Headless `exec` and Runtime API sessions
  do not write them yet.
- A turn that stops producing output now reports itself: the turn loop records
  its phase and last progress, and an overdue phase surfaces instead of
  hanging silently until the stream idle timeout. A delegated agent's final result is
  never dropped when the host is busy, so a finished child no longer leaves a
  ghost Running row behind ([#6184](https://github.com/codewhale-hq/Codewhale/issues/6184)).
- Git commands run by tools never stop to ask for a password, passphrase or
  host-key confirmation inside the terminal, and `git_fetch` has a timeout
  ([#6184](https://github.com/codewhale-hq/Codewhale/issues/6184)).
- A provider response that ends cleanly with no text and no tool call is
  retried before the turn fails, and the failure names how many retries ran
  ([#6310](https://github.com/codewhale-hq/Codewhale/issues/6310)).
- The context meter, the point where Codewhale makes room, preflight,
  `/context` and turn receipts show one pressure number instead of disagreeing
  ([#6407](https://github.com/codewhale-hq/Codewhale/pull/6407)).
- When Codewhale makes room, the note it leaves for the next turn is written in
  its own words, under fixed headings: the objective, the user's corrections,
  permissions and limits, changed files, what is still running and the checks
  left. A message that quotes the note's opening words now stays in the
  conversation instead of being dropped. If the summary request itself is too
  large, older history is dropped but the previous note is kept, and making
  room stops rather than write a new note without it.
- Continuing a conversation that is already open no longer adds a second
  thread, and a fork keeps its own session file, so autosave on one side no
  longer leaves the other unloadable
  ([#6406](https://github.com/codewhale-hq/Codewhale/pull/6406), thanks @gaord).
- Upgrading Codewhale no longer turns off the built-in Computer Use. Each build
  writes the built-in bundle to its own directory, so an upgrade used to present
  it as never reviewed and disabled. Now the review and enablement carry to the
  new build when its capabilities are unchanged. Changed capabilities show
  `capabilities-changed` and wait for review, and a revoked trust never carries
  ([#6303](https://github.com/codewhale-hq/Codewhale/issues/6303)).
- "Allow for this conversation" records a grant for that tool and argument
  class instead of switching the whole thread to Full Access, so the call you
  just approved is no longer failed by a Permissions change. An approval
  also survives a Permissions change that only widens what is allowed, grants
  end when a thread is archived or deleted, and `web.run` open grants are
  scoped by host. Full Access covers MCP tools that declare themselves destructive in
  every host, including `codewhale exec`
  ([#3866](https://github.com/codewhale-hq/Codewhale/issues/3866)).
- `web.run` retries a refused page once with a browser user agent, and one
  site's failure no longer fails the whole call or drops its search results.
- Web search no longer stops when DuckDuckGo cannot be reached. After a
  connection error, timeout or non-2xx answer, the search tries Bing before
  giving up, and the result says it used Bing. A DuckDuckGo that hangs no longer
  uses up the whole time budget: when Bing may follow, DuckDuckGo gets 60% of it
  and Bing the rest. This also covers the DuckDuckGo step after a configured API
  provider. A custom `search_base_url` still has no public fallback and keeps
  the full budget. Bing sees the query only after DuckDuckGo has failed or
  returned nothing it could read
  ([#6746](https://github.com/codewhale-hq/Codewhale/issues/6746)).
- Hooks treat `bash`, `Bash` and `exec_shell` as one tool in `tool_name`
  conditions, so the documented example fires.
- macOS no longer reports Codewhale's ordinary heap as GPU (IOAccelerator)
  memory.
- Code highlighting uses less memory, and long transcripts, the pager and the
  session picker do less work on the event loop; session previews load in the
  background ([#6014](https://github.com/codewhale-hq/Codewhale/issues/6014)).
- The composer's send cue follows the draft, not a paste in progress
  ([#6397](https://github.com/codewhale-hq/Codewhale/issues/6397)).
- Voice status is localized, ASCII-mode markers are distinct, and the cursor
  honours `NO_COLOR` ([#5846](https://github.com/codewhale-hq/Codewhale/issues/5846)).
- `/cache`, `/stash`, `/config`, session prune, `metrics --since` and the
  `lane start`/`lane stop --json` flags handle their edge cases.
- Plain `codewhale exec` (no `--auto`) runs one Engine turn with the same
  system prompt as every other run, so `--json` no longer changes the model's
  instructions. It offers no tools unless a flag grants them (`--auto`,
  `--yolo`, `--allowed-tools`, or resuming a session): `--max-turns`,
  `--disallowed-tools`, `--append-system-prompt`, `--sandbox` and
  `--output-format stream-json` no longer turn a chat call into a tool-using
  agent, and tool-only flags passed without a grant print a warning. A reply
  cut off at the provider's output limit is continued instead of failing the
  run, for at most 8 model steps unless `--max-turns` sets another limit.
  Breaking for scripts: the `--json` one-shot receipt no longer has
  `stop_reason`, adds the agent receipt's fields (`prompt`, `tools`,
  `outcomes`, `status`, `termination_reason`, `error_category`), and leaves
  out `usage` when the turn never settled
  ([#6510](https://github.com/codewhale-hq/Codewhale/issues/6510)).
- `codewhale review` of a plain diff uses the same review prompt as
  `review --pr` and prints the structured review as Markdown, or the model's
  prose when it ignores the JSON format
  ([#6510](https://github.com/codewhale-hq/Codewhale/issues/6510)).
- A recursive `rlm_query` that runs out of rounds returns its last answer
  marked `[rlm_query incomplete: …]` instead of an empty string, its model
  calls appear in the parent turn's record, and its history is no longer
  trimmed ([#6511](https://github.com/codewhale-hq/Codewhale/issues/6511)).
- Starting without a network connection no longer drops images you attach to a
  model that accepts them. The offline model list lagged behind providers and
  listed Claude and others as text-only; it can now only say a model takes
  images, never that it refuses them, and a provider that does refuse gets one
  resend without the image and a message saying so
  ([#6396](https://github.com/codewhale-hq/Codewhale/issues/6396)).
- Model prices that a flat rate would get wrong now show as unknown after the
  model list refreshes online, as they already did offline: DeepSeek (priced by
  time of day, or from Codewhale's reviewed table on hosted providers), Grok and MiniMax M3 (rates rise on long prompts), Xiaomi MiMo
  (pay-as-you-go and Token Plan keys look the same), GLM-5.3 and the Alibaba
  Model Studio plans (quota or credits, not per-token) and StepFun. DeepSeek's output limit stays at its
  published 384K instead of the refreshed 393,216, and the reasoning controls
  Codewhale records for Grok, MiniMax, Qwen 3.8 Max, Muse Spark and Step 3.5
  (defaults, always-on thinking, extra effort tiers) survive the refresh.
  Committed corrections now fail at load if their provider or model is missing
  from the bundled seed; partial live refreshes may still omit those rows
  ([#6396](https://github.com/codewhale-hq/Codewhale/issues/6396)).
- The offline model list is now generated from Models.dev instead of edited by
  hand, so a fresh install without network sees the same limits, image
  support and reasoning controls as an online one. Claude, GPT-5.5, Kimi and
  several OpenRouter models now show image input offline, and a model whose
  catalog row offers an on/off switch next to its effort tiers keeps Off in
  `/effort` and Ctrl+T instead of rounding it up
  ([#6396](https://github.com/codewhale-hq/Codewhale/issues/6396),
  [#6612](https://github.com/codewhale-hq/Codewhale/pull/6612)).
- Cost estimates for GPT-5.6 and GPT-5.6 Sol use OpenAI's current rates of
  $4 input, $0.40 cached input and $20 output per million tokens. They were
  still at the older $5, $0.50 and $30
  ([#6396](https://github.com/codewhale-hq/Codewhale/issues/6396)).
- `codewhale integrations dsh` now reads current DeepSeek Harness prerelease
  versions such as `0.1.7-alpha.2` as semver. They were reported as `offline`
  and refused; they now show as `stale-version` (launchable once connected,
  clearly unverified). Only `0.1.0-rc.6` is still the verified version, and text
  that is not a version is still `offline`.
- Rule and chain-segment source labels in the project instructions the model
  receives (`<project_rule source=...>` and the scoped-instructions comments)
  are repo-relative instead of absolute. Moving or recasing a checkout no longer
  changes the pinned system prompt prefix or adds a spurious context update
  ([#6739](https://github.com/codewhale-hq/Codewhale/pull/6739), thanks @asto18089).

### Security

- On Windows, a broad Node kill (`Stop-Process -Name node`,
  `Get-Process node | Stop-Process`, `taskkill /IM node.exe`, and wrapped,
  aliased or nested-shell forms) is held by a built-in safety floor: it is
  refused in Full Access, Auto-Review and Never, and asks in other modes. With
  the npm launcher such a command ended this and every other npm-launched
  Codewhale session without cleanup. Stopping a server by PID or port still
  works, and the Windows installer and archives have no Node launcher
  ([#6827](https://github.com/codewhale-hq/Codewhale/issues/6827), thanks @jayanthvee).
- `code_execution` and `js_execution` now start their Python and Node
  interpreters through the same permission-aware launcher as other commands, so
  the session's execution policy applies to them. Before, an approved call ran
  the interpreter directly, and its working directory was the only boundary
  ([#6820](https://github.com/codewhale-hq/Codewhale/pull/6820), thanks @Guan0923).
- A saved task without an `auto_approve` field is no longer treated as
  auto-approved. Updates accept HTTPS URLs only from the release-host
  allow-list, and the npm release-asset check bounds every request.
- Workspace profile and skill discovery, pasted-image and screenshot writes,
  configuration redaction receipts and legacy configuration migration reject
  linked paths where they could redirect access outside their intended roots.
  Additional `.codewhale` writers use the existing confined filesystem helpers.
  The VS Code file opener checks the file's real path, and PowerShell temporary
  scripts receive unpredictable names and owner-only permissions.
- Update development tooling to Undici 7.29.1 or newer for
  [GHSA-w293-vg96-wgc3](https://github.com/advisories/GHSA-w293-vg96-wgc3),
  brace-expansion 1.1.21/5.0.12 for
  [GHSA-q2hr-2g5m-vwhr](https://github.com/advisories/GHSA-q2hr-2g5m-vwhr),
  and the VS Code extension's markdown-it to 14.3.2 for
  [GHSA-253c-mchw-3w2r](https://github.com/advisories/GHSA-253c-mchw-3w2r).
- Harden local runtime browser sessions, fleet SSH trust, agent continuation
  ownership, task gate approval, plugin tool registration, bridge action tokens,
  and release metadata credential forwarding. Browser sessions recover across
  reloads and new tabs, and stream tickets retry after transient failures.
  Fleet SSH known-host checks support OpenSSH 7.x and later. SSH host configs
  using `host_key_fingerprint` must migrate to `known_hosts` with verified host
  keys; the unsupported fingerprint field is now refused when an SSH worker
  starts, before any connection is made, instead of being silently ignored.
- Harden workspace instruction, note, and anchor file access with shared
  no-follow reads and writes. Compaction loads pinned anchors only from
  trusted workspaces. Validate registry skill names before selecting cache paths.
- Tighten approval, execution and endpoint boundaries. Computer control
  consent and script calls need an exact decision a person gave on that call's
  own approval card. Automatic Git status and review reads go through the
  sanitized review command and stay pinned to the checked Git executable.
  Config backups, config dumps, MCP listings and notification payloads share
  one sensitive-key vocabulary; structured exports now also redact keys ending
  in `key`. Python a child model writes during a recursive `rlm` call is
  admitted round by round like an inline `repl` block, and Python kernels are
  discarded when permissions narrow. Gate commands and the cargo test runner
  start inside the session's shell sandbox. Mutable session artifacts are
  written and read through pinned session-relative paths. The stdio bridge's
  Runtime child chooses and reports its own loopback port.
- Chat bridges (Feishu, Telegram, WeCom, Weixin) accept an approval decision
  only from the person who started that turn, for the Runtime's current
  pending approval. After upgrading, approvals for turns that were already
  running are decided from the TUI, and WeCom `/allow` no longer takes
  `remember`.
- More file and network paths are confined. A task or automation created by a
  session without full shell access no longer inherits the host's shell default.
  The commit planner, oversized-paste backup and project harness notes do not
  read or write through links that leave the workspace. On Unix, audit and
  approval logs are created owner-only and are not opened through a link;
  Windows is unchanged. Lane ids must be plain names. A session file is refused
  when it records a different session id than its name. The updater does not
  follow a redirect from HTTPS to plain HTTP and stops reading a response larger
  than 512 MB.
- Nothing is written through a `.codewhale` that is a link. The workflow run
  journal no longer creates `.codewhale/` or its ledger when it is opened, only
  when the first record is written, and reads and appends through the same
  confined helpers as other state. The sub-agent coordination lock refuses a
  linked `.codewhale` or `state` directory before it creates anything.
- On Unix, the runtime log is created owner-only and is not opened through a
  link; an existing log from an earlier version is tightened. The
  `.reconcile.lock` and `current.json.lock` lock files are created owner-only
  too.
- Inline ```` ```repl ```` blocks in a reply now follow the same rules as the
  `code_execution` tool. They never run in Plan mode or when
  `code_execution` is not on the turn's tool surface, and they are admitted
  like a `code_execution` call with the same code: before-tool hooks,
  disallowed-tool rules, Auto-Review (including its reviewer) and repository
  law all apply, then the same approval under the session's permission
  posture (a blocked, denied or unanswerable call skips them with a visible
  note). Only a fence that opens its own line counts, here and in the `rlm`
  tool's child rounds, so a reply that mentions a fence in prose runs nothing.
  An `rlm(...)` call from a fence gets a one-shot child answer rather than a
  child that runs its own code. The docs no longer describe the REPL kernel
  as sandboxed.
- `codewhale serve --mcp` now exposes only read-only tools by default
  (`file_read`, `search`). Tools that write files or run commands are
  neither listed nor run unless the operator sets `require_approval = false`
  in the MCP server config; a client's own `approved` flag no longer counts
  as approval. At startup the server names on stderr each configured tool it
  withholds and the setting that allows it.
- A `Bash` entry in the disallowed tools now also blocks `start_mcp_server`
  and `start_registry_mcp_server`, which launch local processes.
- An MCP tool call whose connection closes before it answers is no longer
  sent again on a new connection, since the server may already have run it.
  The same holds for a server error reply that mentions an expired or invalid
  session. The call reports an unknown outcome and the next call reconnects.
  Only a call the HTTP transport turned away for a stale session, before the
  server handled it, is still retried once.
- Durable tasks and scheduled automations created by the agent no longer
  carry more authority than the session that created them: requested
  `auto_approve`, `trust_mode` and `allow_shell` are capped at what that
  session holds, a task's workspace and an automation's directories must be
  reachable from the session, and a task's turn runs under the posture pinned
  when it was created instead of re-deriving one from the legacy bit or a
  legacy mode alias.
- The approval card for creating a task or creating/updating an automation
  now lists the requested trust mode, shell, auto-approve, mode and
  workspace as labeled lines.
- "Approve for session" on a shell command now covers only a simple, known
  command family (`git status` still covers `git status -s`). Compound,
  wrapper, interpreter, unrecognised and option-configured commands are
  granted as the exact command, and interact/wait calls on a running shell as
  the exact call.
- Workflow plan approval flags shell, network and file-write capability for
  the `Bash`, `Web` and `File` tool families regardless of letter case.
- An agent session can no longer update, resume or run an automation whose
  stored `auto_approve`, `trust_mode` or `allow_shell` is more than the
  session holds, unless the same update lowers those fields.
- The approval summary every Runtime client receives for task and
  automation create/update now names the requested trust mode, shell,
  auto-approve, mode and workspace, from the same fields the TUI card shows.
- A shell session grant keeps its command family only when every option is a
  known value-free option such as `--release` or `--porcelain`; other options,
  in any spelling, grant the exact command. Families whose arguments are what
  runs or is installed (`go run`, `deno run`, `cargo run`, `make`,
  `git bisect`, `git submodule`, package installs) grant the exact command.
- Workflow plan approval recognises tool names in any quote style and with a
  pattern suffix (`'Web'`, `` `File` ``, `Web(*)`), and flags `rlm`, Git and
  GitHub, computer and browser control, and task/automation tools with the
  capabilities they carry.
- Model-run code no longer inherits provider credentials or other secrets
  from Codewhale's environment. Python `code_execution` (and every other
  Python runner), `gate_run` task gates, custom and completion verifier gates,
  persistent `terminal` sessions, and `run_tests` now start from the same
  scrubbed child environment as `exec_shell`; variables a gate declares are
  still passed through. `gate_run` also runs `/bin/sh -c` instead of a login
  shell, so profile files cannot re-export what was removed.
- A `workflow` start with `verify: true` now needs approval even for a
  read-only plan, because the completion gates run workspace build and test
  scripts.
- Git commands no longer hand provider credentials to programs that a
  workspace's git config can start (`core.fsmonitor`, hooks, filters) when
  they run through Codewhale's shared git helper: those start from the scrubbed
  environment plus the ssh agent, global config location and author identity.
  Sub-agent worktree provisioning and delivery do not use it yet. The read-only `git_status`,
  `git_diff`, history and `verify` tools also disable the workspace's
  fsmonitor, hooks and clean/process filters.
- Language servers started for post-edit diagnostics, and every Python and
  Node command constructor, start from the scrubbed child environment.
- Proxy URLs passed to model-run children (`HTTP_PROXY`, `HTTPS_PROXY`,
  `ALL_PROXY`, `FTP_PROXY`, `CARGO_HTTP_PROXY`) keep their host and port but
  lose any `user:password@` part.
- Behaviour change: the scrubbed child environment now keeps non-secret build
  configuration — `CARGO_*` (except registry and token-like keys),
  `RUSTFLAGS`, `RUST_LOG`, `RUST_BACKTRACE`, `VIRTUAL_ENV`, `JAVA_HOME`, Go
  paths, `NVM_*`/`NODE_OPTIONS` and CA-bundle variables — so `run_tests` and
  gates keep the user's target dir, job limit and toolchain. Connection
  strings such as `DATABASE_URL` are still dropped; set them in the project's
  own config, or wrap the command in a script that sets them, when a build
  needs them.
- Deny rules in the permission settings now hold for these ways of hiding a
  command word until the shell runs it: a variable (`$v`), a substitution, a
  glob or brace list, escaped ANSI-C quoting, or a shell reading its script
  from a pipe, here-string or process
  substitution. Rules in a separate `execpolicy.toml` file are applied when
  the command runs, so there such a command is refused at run time rather than
  before an approval prompt. While any deny rule is configured in the permission
  settings, such a command is refused instead of being checked against text
  the shell will rewrite (an
  approval-always policy asks instead). This also applies to common forms such
  as `source "$HOME/.cargo/env"`, `eval "$(pyenv init -)"` and `$PYTHON -m
  pytest`; name the command directly to run it. The same holds when the text
  does not parse cleanly (an unterminated quote, substitution or heredoc, a
  `case` inside `$( … )`) or when a parse budget runs out. Commands after
  `if`, `then`, `while`, `do`, `!` and similar words, `function f { … }`
  bodies, and `find -exec` payloads are now checked like any other command.
- Wrapper commands are unwrapped by their real option grammar, so
  `chroot DIR cmd`, `sudo --user NAME cmd` and `timeout -s SIG N cmd` expose
  `cmd` (and any `-c` payload) to deny rules. Options missing from a wrapper's
  table are read both with and without a value, BSD and macOS options are
  covered (`env -P`, `xargs -J`, `chroot -u`), and more wrappers are recognized
  (`caffeinate`, `arch`, `sandbox-exec`, `nsenter`, `unshare`, `runuser`,
  `flock`, `watch`, `wsl`, `noglob`, `nocorrect`), including `.exe` spellings.
  Code passed as a string to `trap`, `su -c`, `flock -c`, `script -c`,
  `watch`, `cmd /c` and PowerShell `-Command` is checked as a command line.
- `(( … ))` arithmetic no longer reads `<<` as a heredoc that hides the lines
  after it, and an `xargs` or `find -exec` replacement string used as the
  command or as shell code (`xargs -I{} sh -c {}`) counts as known only at run
  time.
- `task_shell_start` and task gate commands are now checked against shell deny
  and ask rules, like any other shell command.
- An "approve for session" grant for a shell command covers only flag variants
  of that command as written; a command with options before the subcommand,
  a chain, or nested code matches only an identical repeat.
- The read-only shell surface for sub-agents rejects a word that starts with
  an unquoted `*`, whose matches could be read as options; quote the pattern
  or give it a path prefix (`src/*.rs`).
- A trusted or allow prefix such as `git status` no longer covers options
  placed before the subcommand (`git -c key=value status`,
  `git --exec-path=… status`), nor a command that runs nested code or whose
  command word is resolved at run time. Such commands ask instead. Typed deny
  rules also match a path-qualified command word (`/bin/rm`).
- Commands containing parentheses are no longer auto-approved as parallel
  read-only commands, since some shells treat them as glob qualifiers or
  command substitution.
- Sub-agent worktrees stay under the per-repo `.codewhale-worktrees/<repo>/`
  root: an absolute `worktree_path` is now held to the same containment as a
  relative one, with symlinks resolved before the check. Any start that asks
  for a worktree keeps the approval card, even for a read-only role. A
  `worktree_base` starting with `-` is refused, and `git worktree add` now
  receives its path and base after `--`.
- Fleet and reasoning-router names must be plain file names (optionally
  `origin/name`); a name with path separators or `..` is refused before any
  file is looked up, through one shared check in the workflow crate.
- `pandoc_convert` and `image_ocr` apply the same read deny-list and
  credential-store checks as `read`, through one shared helper, and pandoc
  always runs with `--sandbox`. This needs pandoc 2.15 or newer; an older
  pandoc gets an upgrade message instead of a conversion.
- Computer Use: screenshot and zoom output paths must be `.png`/`.jpg`/`.jpeg`
  files inside the recordings directory, and zoom always crops the last
  captured raster instead of a caller-named source file.
- Skill registry sync refuses an index key that is not a single path-safe
  name before it is used as a cache directory, the same check an installed
  skill name already gets.
- A project's `.codewhale/config.toml` can no longer set `notes_path`; it is
  ignored with the other user-only keys. The `note` tool and `/note` refuse a
  notes file that is a symlink or whose directory resolves outside the
  workspace, and a note is flushed to disk before the tool reports success.
- Diffs and shows that read repository content (`codewhale review`, the
  `git_diff`/`git_show` tools, verification, delivery, task attempt records,
  `@diff` and the runtime API diff routes) share one flag set: no external
  diff, no textconv, and submodules compared by commit only, so a submodule's
  configured filters and diff drivers never run. Reads of the working tree
  (`git_diff`, `git_show`, `git_blame`, commit planning, verification, task
  attempt records, `@diff`/`@git`) also run through the hardened review
  command, so the repository's clean filters do not run either. `git_blame`
  and read-only shell `git blame` skip textconv, and read-only shell `git`
  reads neutralize the repository's clean filters.
- `git_fetch` refuses refspecs that would write a local branch or tag: a
  `src:dst` destination must be under `refs/remotes/`, and the two-word
  `tag <name>` form is rejected.
- Opening a URL on Windows goes through the URL protocol handler instead of
  `cmd /C start`, so characters in the URL are not interpreted by the shell.
- Skill downloads and the skills registry index are read through a streaming
  size cap shared with the MCP HTTP transport, instead of buffering the whole
  body before checking its size.
- Durable runtime thread, turn and item ids carry a full UUID instead of 32
  random bits, so two records can no longer collide and overwrite each other.

### Removed

- Flags, settings and tool parameters that did nothing are gone
  ([#6516](https://github.com/codewhale-hq/Codewhale/issues/6516)). `--output-mode`
  is hidden. It is still accepted, prints a warning, and is ignored.
- The dispatcher no longer exports `DEEPSEEK_*` copies of its `CODEWHALE_*`
  variables. A `DEEPSEEK_*` variable you set yourself is still read.
- `lane start` and `workflow run --runtime vm|ci` are rejected before a lane
  is created. Older lane records for those runtimes still load.
- The control socket's `relaunch` verb is removed; it always returned an
  error.
- The `speech` tool drops `stream`. `stream=true` used to fail; it is now
  ignored, a complete audio file is written, and the result no longer carries
  `"stream": false`. The `finance` tool drops `market`, and a call that still
  passes it has it ignored.
- `[context].enabled`, the seam-manager keys and
  `tui.terminal_probe_timeout_ms` no longer load; old configs that carry
  them still start. The `[workshop]` docs now describe bounded spillover
  instead of a synthesis sub-agent.
- About 2,650 lines of workflow code that nothing ran are deleted: the replay
  executor, the review-repair loop and experimental search. The
  `replay_diverged` status they produced goes with them. The isolated
  Runtime Chat prompt and the legacy YOLO alias list each have one owner now
  ([#6517](https://github.com/codewhale-hq/Codewhale/issues/6517)).

### Experience

- Typing a first message with no model connected leaves a line in the
  transcript that says the message was not sent and opens the provider picker.
- First run picks a chat-capable Ollama model instead of the alphabetically
  first tag, and says plainly when no model is available yet.
- `codewhale doctor` leads and ends with one verdict and the next step, and
  gives the update command for how you actually installed Codewhale.
  Command-line usage and errors say `codewhale`.
- The approval card leads with a plain summary of the action, such as
  "Run `cargo test`", and shows workspace-relative paths. The footer labels
  its values.
- `/status` warns when the session's pinned model is no longer in its
  provider's live model list
  ([#6035](https://github.com/codewhale-hq/Codewhale/issues/6035)).
- Error messages give one true sentence and one next step. The TUI's English
  copy says agent, Fleet, Permissions and Work consistently, help lists one
  summary per row, provider rows without a key say "needs key", `/setup` says
  what it sets up, and the pet tank rests when it is offline.
- ACP clients can see the Permissions setting the server started with,
  including Full Access and how to turn it on, but cannot select it
  ([#6310](https://github.com/codewhale-hq/Codewhale/issues/6310)).
- `GET /v1/commands` tells clients each command's argument shape, so they do
  not re-derive composer behaviour from the usage string
  ([#6230](https://github.com/codewhale-hq/Codewhale/issues/6230)).

### Fleet and agents

- `codewhale fleet run <spec> --check` runs every validation a real run would
  and stops there: nothing is created, launched or spent.
- A queued agent says why it is waiting, for example when launches are
  throttled after provider rate limits, and when it stops waiting
  ([#6277](https://github.com/codewhale-hq/Codewhale/issues/6277)).
- Read-only agents can run chained inspection commands (a leading `cd`,
  `&&`, `;`, `echo` separators, `2>/dev/null`), and a refused command now
  names the rule it broke and what to do instead. Durable Fleet workers
  accept the same read-only commands as in-session agents. An agent's time
  budget starts when it launches, and a queued agent that never gets a slot
  says it never started
  ([#6015](https://github.com/codewhale-hq/Codewhale/issues/6015)).
- Stopping an agent that writes files keeps and names the work it had
  changed, as a budget stop already did
  ([#5529](https://github.com/codewhale-hq/Codewhale/issues/5529)).
- `workflow(fleet:)` runs Fleets saved from the Fleet UI, and finds
  workspace Fleets under `.codewhale/fleets`.
- The runtime API can stop a delegated agent run from the desktop.
- A finished agent's answer is no longer cut off. Its row and its completion
  notification show the first sentence of its result instead of a
  `## Summary` heading or its last tool, and opening the agent shows the whole
  result, or the full reason it stopped, even when no transcript was captured.
  Each agent also has one name: a workflow task's label or its dispatch name
  appears on the rows, the notification and the runtime API alike, never its
  internal id ([#6565](https://github.com/codewhale-hq/Codewhale/issues/6565)).
- The mobile page shows the thread's agents: a strip naming each one, its
  state, and what it is doing or what it found, rebuilt when the page
  reconnects. Sub-agent prompt caching now counts toward the session, including
  cache-write-only reports. PRICE and `/cache` show the parent, agents and
  combined hit rates, each labelled and weighted by all input tokens,
  including cache writes,
  and the footer `cache N%` still means this conversation's own requests
  ([#6565](https://github.com/codewhale-hq/Codewhale/issues/6565)).
- The dock's GIT, FILES and NOTES views are real. GIT shows the branch and
  where it stands against its upstream, the changes (with their paths one
  Enter away), linked worktrees and the last five commits, and it keeps
  updating during a turn while it is open. It says "not a git repository"
  only when that is true, reports failed status probes in the view and composer
  instead of claiming a clean tree, counts every unmerged path as a conflict, and only
  says there are more changed paths when the list is capped. FILES lists the
  files this session edited, including writes without diff receipts, and the
  files it read, with every unique path retained beyond the activity summary's
  twelve-path preview. FILES and its badge refresh from the current session
  even before TASKS opens. Edits with receipts show their size and open their diff.
  NOTES lists your `/note` notes. The git
  badge, the Git view and the model's git line now share one
  `git status --porcelain=v2` call, so there are fewer git processes than
  before ([#6565](https://github.com/codewhale-hq/Codewhale/issues/6565)).
- Background work tells you when it ends, even between refreshes. Batched
  shell notices cover explicitly backgrounded or detached commands; foreground
  results and old completions from before this TUI session stay quiet.
  Switching sessions does not repeat a completion notice. Batched
  notices count completed, failed and stopped work separately; shell commands,
  task prompts and errors stay in the app, away from lock-screen notifications.
  A running dev server no longer holds the notice back. Failed, killed and
  timed-out shells retain their outcomes, and the last eight finished shells
  stay listed per session. Finished tasks no longer look live or reopen the
  dock. Background labels follow the UI language, long agent previews keep
  their full-result pointer, and the quiet indicator uses the engine's clock
  and limit without marking an active tool as quiet
  ([#6565](https://github.com/codewhale-hq/Codewhale/issues/6565)).

### Plugins

- Codewhale no longer appends plugin recommendations to your messages to the
  model. Suggestions appear in one place, follow one switch and one budget,
  and never advertise built-in plugins, generic words or plugins for another
  operating system.
- `/plugin dismissals` lists the plugins suggestions skip, and
  `/plugin dismissals reset [<name>]` brings them back.
- Tools from reviewed plugins that declare themselves read-only no longer ask
  for approval on every call.
- The bundled Computer Use plugin is 0.12.0, the published upstream release
  `8435692` ([#6303](https://github.com/codewhale-hq/Codewhale/issues/6303),
  [#5856](https://github.com/codewhale-hq/Codewhale/issues/5856)). On macOS the agent
  uses its own pointer and never drives your cursor. `app_script` refuses shell
  escapes. Clicks on irreversible actions such as
  pay, send or delete need confirmation. Consent decisions cannot ride inside
  `run_actions` or trajectory replay, and trajectories redact secure fields.
  Also new: a shared-computer control lease that pauses agent input while a
  person drives, and a browser attach mode for a shared Chromium. The vendored
  README no longer claims delegated agents share the Computer Use session; they
  never receive its tools.
- The bundled first-party catalog pins marketplace revision
  `ae3dd2255a9a266365c6125a084f511eb26bc04d`. It lists Computer Use 0.12.0 and
  adds Codewhale for Chrome (Chromewhale) 0.3.0 as a developer preview: you
  load its Chrome extension unpacked, and like every catalog plugin it installs
  disabled and untrusted until you review it.

### Release reliability

- Upload the complete release into a private draft, verify every asset's size
  and SHA-256 digest, then publish. An interrupted retry cannot reuse stale
  same-size bytes. CNB and GHCR version tags follow canonical publication.
- Ubuntu Lighthouse bootstrap requires trusted SSH source CIDRs or an explicit
  public-SSH opt-in before changing the host; malformed IPv6 and broad default
  networks are refused.

### CI

- State-touching command and session tests seal `HOME`, `USERPROFILE` and
  `CODEWHALE_HOME` onto temporary directories. Unsealed session, snapshot,
  artifact, composer-history, audit and built-in-plugin storage resolves into
  an isolated test root; unrelated worker threads cannot borrow another test's
  home seal. A child-process sentinel checks that known command-dispatch and
  session cases leave their ambient home unchanged.
- Fork pull requests stay under the macOS runner limit and the Actions cache
  stays under its cap.
- Release candidates and releases share one parity gate, and a release tag
  without a release-candidate receipt is refused.
- Budget ratchets block same-repository pull requests unless the pull request
  updates the budget with a receipt.
- A CodeQL advanced-setup workflow is ready for when the repository switches
  from default setup.

### Contributors

- **[@AdityaVG13](https://github.com/AdityaVG13)** — supplied the discovery-cache priority correction adapted from [#6393](https://github.com/codewhale-hq/Codewhale/pull/6393), keeping highest-ranked tools through cache overflow. Its broader echo and fork-inheritance draft remains open.
- **[@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX)** — reported indefinite questions cancelled by the TUI watchdog and supplied the timer evidence ([#6872](https://github.com/codewhale-hq/Codewhale/issues/6872)).

- **[@hodeswildsmith455-boop](https://github.com/hodeswildsmith455-boop)** — added OrcaRouter account sign-in with PKCE and its live chat catalog ([#6867](https://github.com/codewhale-hq/Codewhale/pull/6867)).
- **[@LIghtJUNction](https://github.com/LIghtJUNction)** — added reviewed plugin-provided AI routes with host-owned OAuth PKCE credentials and request-time authority checks ([#6805](https://github.com/codewhale-hq/Codewhale/pull/6805)).

Contributors and issue reporters are credited below, including
@cenab's provider report.

- **[@Guan0923](https://github.com/Guan0923)** — accepted case-insensitive HTTP(S) schemes in `config doctor` without rewriting the configured URL ([#6819](https://github.com/codewhale-hq/Codewhale/pull/6819)), and routed the Python and JavaScript execution tools through the session's execution policy ([#6820](https://github.com/codewhale-hq/Codewhale/pull/6820)).
- **[@harryvgiunta](https://github.com/harryvgiunta)** — added Yolo-Auto as a bundled OpenAI-compatible host, starting on the vendor's recommended `qwen3.8-flash` model ([#6408](https://github.com/codewhale-hq/Codewhale/pull/6408)).
- **[@asto18089](https://github.com/asto18089)** — contributed the integrated runtime liveness, context, search, JavaScript execution, stopship scout and pet repairs, preserving their original contributor commits ([#6799](https://github.com/codewhale-hq/Codewhale/pull/6799)); made context rule and chain-segment source labels repository-relative ([#6739](https://github.com/codewhale-hq/Codewhale/pull/6739)).
- **[@qiuYliangM](https://github.com/qiuYliangM)** — made provider-bound project instruction and constitution labels stable across directory moves and kept their absolute paths in operator reports ([#6799](https://github.com/codewhale-hq/Codewhale/pull/6799)).
- **[@zhuowp](https://github.com/zhuowp)** — supplied the process-scoped PowerShell execution-policy repair adapted for Codewhale, preserving machine and user Group Policy precedence ([#6745](https://github.com/codewhale-hq/Codewhale/issues/6745)).
- **[@Andrea-Bruno](https://github.com/Andrea-Bruno)** — designed the Superfast Decision Gate and contributed its off-by-default shadow classifier ([#6604](https://github.com/codewhale-hq/Codewhale/pull/6604), [#6603](https://github.com/codewhale-hq/Codewhale/issues/6603)).
- **[@aiapienthusiast](https://github.com/aiapienthusiast)** — added Cheaper Inference to the bundled provider catalog ([#6761](https://github.com/codewhale-hq/Codewhale/pull/6761)).
- **[@gaord](https://github.com/gaord)** — let a client fork a thread at a named turn ([#6580](https://github.com/codewhale-hq/Codewhale/pull/6580)), let undo roll back files for the turn it is undoing ([#6483](https://github.com/codewhale-hq/Codewhale/pull/6483)), stopped resume and fork from duplicating threads and sessions ([#6406](https://github.com/codewhale-hq/Codewhale/pull/6406)), exposed user-defined provider routes to native clients ([#6404](https://github.com/codewhale-hq/Codewhale/pull/6404)), and kept a fork going when a turn lost its tool call ([#6664](https://github.com/codewhale-hq/Codewhale/pull/6664)).
- **[@Lstarsky0](https://github.com/Lstarsky0)** — moved the docs/work, legal, digest and FAQ pages onto the dictionary spine ([#6405](https://github.com/codewhale-hq/Codewhale/pull/6405), [#6417](https://github.com/codewhale-hq/Codewhale/pull/6417), [#6499](https://github.com/codewhale-hq/Codewhale/pull/6499), [#6574](https://github.com/codewhale-hq/Codewhale/pull/6574)), tightened the Chinese-branching ceiling to 18 ([#6403](https://github.com/codewhale-hq/Codewhale/pull/6403)), and made Fleet publish without a two-link window ([#6431](https://github.com/codewhale-hq/Codewhale/pull/6431)). Also moved the constitution page onto the dictionary spine and kept its install link in the selected locale ([#6733](https://github.com/codewhale-hq/Codewhale/pull/6733)), wrapped diff and tool output at grapheme boundaries ([#6829](https://github.com/codewhale-hq/Codewhale/pull/6829)), and translated the context inspector rows twelve packs still shipped in English ([#6831](https://github.com/codewhale-hq/Codewhale/pull/6831)). Translated the session-only note after model switches across the complete TUI locale packs ([#6875](https://github.com/codewhale-hq/Codewhale/pull/6875)). Translated the route-save receipts ([#6884](https://github.com/codewhale-hq/Codewhale/pull/6884)) and `/workspace` replies ([#6885](https://github.com/codewhale-hq/Codewhale/pull/6885)), brought the Operate descriptions in fourteen packs up to date ([#6886](https://github.com/codewhale-hq/Codewhale/pull/6886)), restored lost accents in pt-BR, es-419 and ca ([#6888](https://github.com/codewhale-hq/Codewhale/pull/6888)), let `semantic_truncate` cut between Han and kana ([#6887](https://github.com/codewhale-hq/Codewhale/pull/6887)), and removed the unused session-only route-save choice ([#6882](https://github.com/codewhale-hq/Codewhale/pull/6882)).
- **[@aboimpinto](https://github.com/aboimpinto)** — restored a green Linux full-workspace test gate without loosening any test, twice ([#6581](https://github.com/codewhale-hq/Codewhale/pull/6581), [#6666](https://github.com/codewhale-hq/Codewhale/pull/6666)). Completed the seventeen-command portable session group, including `/structcopy` ([#6793](https://github.com/codewhale-hq/Codewhale/pull/6793)).
- **[@dajiaohuang](https://github.com/dajiaohuang)** — `codewhale config set` checks a known setting's value against its schema type before saving it ([#6568](https://github.com/codewhale-hq/Codewhale/pull/6568)).
- **[@jayanthvee](https://github.com/jayanthvee)** — reported and diagnosed that killing the npm launcher's `node.exe` ends Windows sessions without cleanup, with reproductions and fix directions ([#6827](https://github.com/codewhale-hq/Codewhale/issues/6827)).
- **[@cenab](https://github.com/cenab)** — requested the Tsubasa provider row and supplied its endpoint, key and model values ([#6695](https://github.com/codewhale-hq/Codewhale/issues/6695)).
- **[@BX166](https://github.com/BX166)** — reported the AICraft provider row missing its key console, docs link and guidance, and supplied the values ([#6616](https://github.com/codewhale-hq/Codewhale/issues/6616)).
- **[@Water-Run](https://github.com/Water-Run)** — ingested namespaced model-only catalog entries so models present only in the canonical `models` map reach the offering list ([#6400](https://github.com/codewhale-hq/Codewhale/pull/6400)), and retired the blanket dead-code allowance with its unused feature stages, tightening the budget to match ([#6402](https://github.com/codewhale-hq/Codewhale/pull/6402)).
- **[@wuisabel-gif](https://github.com/wuisabel-gif)** — designed the `tool_call_after` execution-receipt contract and its tests on a reference branch, which landed re-implemented on the current hook seam ([#6689](https://github.com/codewhale-hq/Codewhale/issues/6689), [#6713](https://github.com/codewhale-hq/Codewhale/pull/6713)).
- **[@SparkofSpike](https://github.com/SparkofSpike)** — let making room survive a provider request-body limit (HTTP 413) by shrinking, then replacing, inline images for that one summary pass ([#6642](https://github.com/codewhale-hq/Codewhale/pull/6642)). Translated seventeen Tier-2 guides and thirteen developer and internal docs into Simplified Chinese, and connected the localized documentation ([#6662](https://github.com/codewhale-hq/Codewhale/pull/6662), [#6663](https://github.com/codewhale-hq/Codewhale/pull/6663)); added regression coverage for rejecting unknown website locales before dictionary lookup ([#6786](https://github.com/codewhale-hq/Codewhale/pull/6786)); made the pinned prompt header follow the viewport's turn and jump on click ([#6830](https://github.com/codewhale-hq/Codewhale/pull/6830)).

## [0.10.0] - 2026-09-22

Codewhale v0.10.0 brings a redesigned terminal workbench, clearer settings, and
more reliable session and runtime behavior. It supersedes the unpublished
v0.9.14 candidate.

### Contributors

- **[@AdityaVG13](https://github.com/AdityaVG13)** — fixed composer wrapping, tab/caret placement, pasted and editor-returned draft history, painted-column transcript copying, explicit terminal foregrounds, headless user-input tool availability, and engine synchronization after importing foreign sessions ([#6369](https://github.com/codewhale-hq/Codewhale/pull/6369), [#6363](https://github.com/codewhale-hq/Codewhale/pull/6363), [#6365](https://github.com/codewhale-hq/Codewhale/pull/6365)).
- **[@aboimpinto](https://github.com/aboimpinto)** — moved the TUI session-export slice onto shared command contracts (FEAT-025): a session-export contract facet with one shared sanitizer, `/export` routed through the facet, pinned with baseline-captured goldens and gates ([#6096](https://github.com/codewhale-hq/Codewhale/pull/6096)).
- **[@BX166](https://github.com/BX166)** — contributed the AICraft provider template and its documentation ([#6171](https://github.com/codewhale-hq/Codewhale/pull/6171)). It was closed unmerged, but it is what surfaced the decision to stop special-casing named OpenAI-compatible hosts ([#6289](https://github.com/codewhale-hq/Codewhale/issues/6289)).
- **[@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX)** — reported the session-retention defects behind archive-past-the-cap and empty-session cap occupancy ([#6136](https://github.com/codewhale-hq/Codewhale/issues/6136), [#6137](https://github.com/codewhale-hq/Codewhale/issues/6137)), the resume-failure design behind durable transcript errors ([#6138](https://github.com/codewhale-hq/Codewhale/issues/6138)), and the gaps behind the opt-in approval timeout ([#6101](https://github.com/codewhale-hq/Codewhale/issues/6101)), `codewhale exec --hooks` ([#6099](https://github.com/codewhale-hq/Codewhale/issues/6099)), Markdown drag-copy ([#6156](https://github.com/codewhale-hq/Codewhale/issues/6156)), and the browsable, current-aware session picker ([#6014](https://github.com/codewhale-hq/Codewhale/issues/6014)); the goal token-budget hard stop ([#6013](https://github.com/codewhale-hq/Codewhale/issues/6013)) and the fleet no-progress guard shared with child workers ([#6015](https://github.com/codewhale-hq/Codewhale/issues/6015)) landed as first slices of two larger proposals, and the runtime-store session refusal ([#6207](https://github.com/codewhale-hq/Codewhale/issues/6207)).
- **[@Lstarsky0](https://github.com/Lstarsky0)** — reported TUI tests reading machine state instead of hermetic fixtures; the `lock_test_env` remedy from that report shaped two more hermetic fixes, for the shared UI fixtures and the compaction budget test ([#5359](https://github.com/codewhale-hq/Codewhale/issues/5359)).
- **[@Lujc0523](https://github.com/Lujc0523)** — reported `/hooks edit` splitting keystrokes between the editor and the composer, fixed by pausing the TUI input pump inside the editor handoff ([#6165](https://github.com/codewhale-hq/Codewhale/issues/6165)).
- **[@Statter](https://github.com/Statter)** — reported the Gemini `/models` failure that now surfaces the provider's reason instead of an empty error ([#6173](https://github.com/codewhale-hq/Codewhale/issues/6173)).
- **[@sequico](https://github.com/sequico)** — reported the ACP `session/new` ids that `session/load` could not resolve, fixed by minting resolvable session ids ([#6174](https://github.com/codewhale-hq/Codewhale/issues/6174)).
- **[@bevis-wong](https://github.com/bevis-wong)** — reported the mid-run engine freeze behind the bounded turn-end foreground-child join, and the resume path that re-ran identical tool-call repair on every load instead of persisting it ([#6184](https://github.com/codewhale-hq/Codewhale/issues/6184), [#6185](https://github.com/codewhale-hq/Codewhale/issues/6185)).
- **[@gaord](https://github.com/gaord)** — recorded the mode each turn ran in ([#6321](https://github.com/codewhale-hq/Codewhale/pull/6321), harvested), stated the approval posture a task thread starts on ([#6386](https://github.com/codewhale-hq/Codewhale/pull/6386)), and rebuilt the runtime-API thread summary in one store pass ([#6376](https://github.com/codewhale-hq/Codewhale/pull/6376)).
- **[@zhuowp](https://github.com/zhuowp)** — preserved chat roles across compaction, protected user turns on recompaction, and kept the operate contract intact ([#6286](https://github.com/codewhale-hq/Codewhale/pull/6286)).
- **[@h3c-hexin](https://github.com/h3c-hexin)** — rate-limit-adaptive subagent launch scheduling: the `DynamicGate` that replaces fixed spawn pacing under provider throttling ([#6055](https://github.com/codewhale-hq/Codewhale/pull/6055), harvested).
- **[@asto18089](https://github.com/asto18089)** — co-authored the rate-limit-adaptive launch scheduling work ([#6055](https://github.com/codewhale-hq/Codewhale/pull/6055)).
- **[@yrk111222](https://github.com/yrk111222)** — ModelScope provider support, landed through the shared `ChildGrant` fleet authority ([#6299](https://github.com/codewhale-hq/Codewhale/pull/6299), harvested).
- **[@xiechimon](https://github.com/xiechimon)** — capped child tool results at capture time rather than at render ([#6294](https://github.com/codewhale-hq/Codewhale/pull/6294), harvested).
- **[@VincentCorleone](https://github.com/VincentCorleone)** — defined and implemented the weixin-bridge Quick Start so a first run works from the README alone ([#6170](https://github.com/codewhale-hq/Codewhale/pull/6170), harvested).
- **[@Serendo](https://github.com/Serendo)** — fixed the `/config` theme editor exiting the panel on an arrow key ([#6336](https://github.com/codewhale-hq/Codewhale/pull/6336)).
- **[@yetuge](https://github.com/yetuge)** — dropped the retired `token_budget` field from the subagent documentation ([#6335](https://github.com/codewhale-hq/Codewhale/pull/6335)).
- **[@Water-Run](https://github.com/Water-Run)** — translated the local browser client guide into Simplified Chinese ([#6401](https://github.com/codewhale-hq/Codewhale/pull/6401)). Water-Run's catalog and dead-code work (#6400, #6402) landed after the v0.10.0 tag and ships in v0.10.1.
### Security
- Children never inherit desktop or computer-control tools. Desktop control is
  the most machine-wide capability in the catalog, and a verifier child
  inherited it by default: on 2026-09-17 one opened the host Terminal and typed
  a blocked shell command into the user's live session. A family classifier now
  removes those tools when a child's registry is built, so they are neither
  eager nor searchable, and `execute_full` refuses the family at dispatch for
  every child role — visibility is a grant, and hiding is not the only defense
  (#6296).
- Runtimes can be held to an organization's plugin allowlist. A managed policy
  document (`managed-policy.json` beside `state.json`, or
  `CODEWHALE_MANAGED_POLICY_PATH`) lists the plugin ids a Runtime may run,
  with an `allow_unlisted` flag and a schema version checked exactly like
  `PluginStateFile`. Enforcement sits inside `apply_state`, so a plugin
  enabled before the policy arrived — or hand-edited to `enabled: true` —
  never comes back enabled, and `enable()` re-reads the document so a policy
  landing after discovery refuses with a reason that names it. A malformed
  document fails closed rather than degrading to unenforced. With no policy
  present, behaviour is bit-for-bit what it was. This is the enforcement
  primitive only; the authority that decides the allowlist is still local,
  so it binds a cooperating Runtime, not a hostile one.

- Approving an `apply_patch` "for the session" is now scoped to the file you
  approved. The grouping key that scopes a session grant was built by a second,
  weaker patch parser that read only `+++ b/` headers and the `replace` array:
  it saw no target at all for the documented `apply_patch{path, patch}`
  override, for `--no-prefix` diffs, or for delete-only diffs, and collapsed
  every one of them to a single shared key. One approval therefore pre-approved
  every later patch of that shape, to any file, with no card and no notice. The
  key now comes from the same resolver the executor and the permission path
  already use, and an input that cannot be resolved gets its own key rather
  than a shared one (#6247).

### Added
- The statusline's performance readings survive compact mode and are separately
  configurable. Measured TTFT and average output rate are kept when space
  allows, shedding help text and secondary counts first; the existing metrics
  and statusline settings gain individual toggles with a migration that
  preserves a legacy single setting, and the picker takes mouse selection and
  scrolling.
- Tasks can be given their own run name. `NewTaskRequest`, `TaskRecord` and
  `TaskSummary` carry an optional `name`, stored as given and omitted when
  absent, so queues still fall back to prompt-derived titles; a run started by
  an automation inherits the automation's name. The `tasks` tool's schema
  extends backward-compatibly and legacy records decode through serde defaults
  (APPS-153).
- The offline catalog seeds Xiaomi's MiMo 2.6 family — `xiaomi/mimo-v2.6-pro`
  and `xiaomi/mimo-v2.6-flash` — so a first boot without network no longer shows
  the 2.5 generation. `DEFAULT_XIAOMI_MIMO_MODEL` stays on `mimo-v2.5-pro`, and
  the rows carry no price because the published rates cover only `sk-` keys.
- Native memory is a reviewed store, not a model-writable file. `codewhale-memory`
  backs the TUI with SQLite as the authority instead of Markdown, and the
  `remember` tool now only *proposes* candidates — a model can no longer write
  an active memory. `/memory` and the Runtime API commit through
  `remember_reviewed`, and a Context Lens surface (`/v1/memory/lens`,
  `/lens/actions`, `/events`) shows what was kept and why.
- Code mode (Experimental, default off): `execute_tools` runs a JavaScript
  program against a QuickJS host surface so a model can express several tool
  calls as one program. Nested calls must be read-only and auto-approved; the
  tool is hidden in Plan and refused under worker authority. Enable with
  `[features] code_mode`.
- Two new built-in providers: **ZenMux** (`ZENMUX_API_KEY`) and **CSDN 星图**
  (`CSDN_API_KEY`, Coding Plan quota billing), each with its own key slot,
  bootstrap model and catalog rows.
- The Runtime API gained the surface a native client actually needs: jobs with
  stdin, kill and cursor reads; context, secrets, git, diagnostics, targets,
  LSP and voice routes; `GET /v1/commands` for the slash-command catalog;
  `GET /v1/workspace/instructions`; account-wide `GET /v1/approvals`; plan and
  to-do inventory; `/v1/settings/schema`, with `POST /v1/config` now persisting
  every declared `settings.toml` key rather than a curated allowlist; PTY byte
  replay, resize and exit; and tool images as session artifacts.
- Codewhale holds the host's idle-sleep assertion while a turn is in flight
  (`caffeinate -i` on macOS, `systemd-inhibit` on Linux), so an unattended
  machine no longer sleeps mid-run. You will see one child process per turn.
- Skills are reachable in one call. The pinned `## Skills` index told the model
  to call `load_skill`, but the tool was deferred behind `tool_search`, so it
  was never in the tool array that instruction was printed beside: using a
  skill cost a discovery hop, a `name="list"` round trip, and a
  `change:tool_surface` re-pin of the whole cached prefix. `load_skill` is now
  eager for the parent and for children — +244B of pinned catalog, measured,
  against a re-prefill avoided every time a skill is used — and it takes a
  `query` that searches names and descriptions, so a truncated index no longer
  forces pulling the whole catalogue to find one skill. The usage line now says
  to load the matching skill by name before starting the work.
- A fast lane the router cannot serve now says so. `provider_router_candidates`
  answers `cheap: None` for any pair its tables do not know, and a
  `Faster`/`Auto` child on such a pair used to run at the parent's model and
  price with no receipt and no way to tell "single tier by design" from
  misconfiguration. The fallback stays — the router must not invent a model —
  but the spawn receipt now carries a `fallback_note` naming the unserved lane,
  the same field the pinned-provider fallback already uses. `Inherit` and
  served lanes stay quiet: this reports a fallback, it does not nag.

- The runtime API tells a replayed submission apart from a new admission:
  `POST /v1/threads/{id}/turns` answers `200` with `idempotent_replay: true`
  when the operation key was already used, and `201` for a fresh admission, so a
  client that retries after a dropped response can no longer create a second
  turn. The flag is absent on a fresh admission, so responses existing clients
  already parse are unchanged (#76).
- Event streams resume where they left off: journal frames carry their durable
  `seq` as the SSE event `id:`, `Last-Event-ID` is honoured as the cursor when
  no explicit `since_seq` is asked for, and `RuntimeCapabilities` advertises
  `event_stream_resume` so a client can gate its reconnect controls on the
  capability instead of discovering it from a missing id (#76).

- TTFT and average output rate stay visible in the compact working footer when
  space allows. `/statusline` now controls them separately; existing
  `session_metrics` settings still work.
- StepFun’s current coding catalog includes Step 5 Preview, Step 3.7 Flash,
  Step 3.5 Flash and its 2603 version, with published reasoning controls and
  PAYG rates. Existing Step Plan routing remains subscription-based.

- `read` responses now always report the file's byte size, line count, and
  whether output was truncated, and truncation footers name the total size
  alongside the continuation offset — so paging through a large file is
  deliberate instead of a surprise (#6283).
- File edits are parse-gated before the write lands: Rust goes through
  `syn::parse_file` for a grammar-exact `line:column`, and `.toml` / `.json`
  through the parsers already vendored. An edit is refused only when the file
  parsed *before* and would not parse *after* — repairing an already-broken
  file is the commonest reason to edit source at all, so pre-existing breakage
  and new files fail open. The check precedes the write, so a rejection leaves
  the file untouched and `apply_patch` cannot half-apply (#6204, #6206, #6151).
- Rust files that were already `rustfmt`-clean are re-normalized after an edit,
  so the next patch's anchors still match. Hand-formatted files are never
  rewritten, and every failure path skips and lets the edit land (#6205, #6151).
- Native clients can finish provider setup without dropping to the CLI:
  `DELETE /v1/providers/{id}/key` clears a Codewhale-owned credential through
  the same shared owner as `codewhale auth clear`, and `GET /v1/providers`
  now carries `credentialSource` / `credentialWritable` (plus a reason) so a
  client disables its control with a truthful explanation instead of letting
  a write fail late. A credential Codewhale does not own — a literal key in a
  config file, or an active external consent — refuses both verbs with `409`
  rather than appearing to succeed against a source that still wins at
  request time (#6179).
- The interactive approval card can be bounded: `[approval] timeout_seconds`
  resolves an unanswered card to **deny** when the window elapses — the same
  fail-closed decision the external approval path takes — and the transcript
  says the bound denied the call, not the operator. Omitted or `0` keeps
  today's unbounded wait, so nothing changes unless you opt in (#6101).
- Transcript drag selection copies Markdown source by default: every cell the
  selection touches serializes through the same canonical path `Ctrl-Y` and
  `/copy` use, joined with blank lines, and the toast names the copied cell
  count. A selection that does not cover every touched cell end to end copies
  the exact rendered fragment instead: rounding a pinpoint selection out to
  whole cells meant copying an entire model message (#6228).
  `tui.selection_copy_markdown = false` keeps the rendered-text payload
  (#6156).
- The Runtime API serves the workspace files a native client browses and edits:
  `GET /v1/workspace/files` lists one directory, `GET /v1/workspace/files/read`
  returns a bounded byte window with a whole-file SHA-256 revision, and
  `PUT /v1/workspace/files` writes atomically through the confined opener with
  revision-checked overwrites (409 on drift). `.git` is never served and
  symlinks are never followed. A saved session's oversized tool outputs are
  served as artifacts at `GET /v1/sessions/{id}/artifacts` and
  `GET /v1/sessions/{id}/artifacts/{artifact_id}`. (#6163)
- A session that ended mid-turn is no longer invisible to the model. The newest
  workspace-scoped session still holding a crash-recovery checkpoint is
  surfaced as a one-line `## Prior Session` notice in the session-pinned prompt
  prefix — metadata reads only, excluding the live session and any session this
  process instance created. Clean sessions get no block, so their prefix bytes
  are unchanged. Two bounded read-only tools, `session_search` and
  `session_get`, give the model workspace-scoped recall over the same store
  (one-line summaries and an 8-message tail, labeled untrusted user data, read
  on the blocking pool). Resuming stays the user's decision: the hint tells the
  model to offer a continuation, never to silently take one (#5715).
- `codewhale exec --hooks` opts a headless run into the same `HookExecutor` the
  TUI builds — global config, reviewed plugin snapshots, and trusted project
  `hooks.toml`. Headless runs previously fired no hooks at all. `tool_call_before`
  can still deny and `shell_env` still applies; a hook `ask` resolves
  fail-closed without a terminal. Fleet worker subprocesses never opt in, and
  `permissions.toml` typed rules are unchanged (#6099).
- `codewhale doctor` flags fleet and profile model pins that the provider's own
  roster no longer offers. A pin is reported only when a *fresh* cached live
  roster for that exact route exists and omits it — stale, failed, or absent
  rosters prove nothing and are counted as `unverifiable` rather than raising a
  false warning. Each row names the route and every owner of the pin; the pin
  is surfaced, never rewritten (#6035).
- Background-capable clients can enumerate owned work and watch TUI-visible
  conditions: `GET /v1/threads/running` lists threads with queued or
  in-progress turns in one call (one turns scan grouped by thread), and
  `GET /v1/threads/{id}/notices` serves active `subagent-terminal`,
  `elevation-needed`, and `model-notify` notices with thread/turn identity,
  cleared by ack or — for elevation — when the tool call completes (#6180,
  #3757).
- Sub-agent launches adapt to provider throttling: a `DynamicGate` replaces
  the fixed semaphore so launch capacity adjusts at runtime, and a
  `RateLimitGovernor` halves capacity on 429 pressure, pauses admissions
  past the threshold, and recovers additively; 429 retries honor
  `Retry-After` with jittered backoff, and quota exhaustion keeps the
  failure path (#6055).
- Turns record the mode they ran in, so mixed-mode sessions stay legible
  after the fact (#6321).
- Shell spawning refuses NUL bytes in command and cwd before spawn, and
  sub-agent runs fall back loudly past credentialless profile provider
  pins instead of misrouting silently (#5529, #6318, #6320).
- Children land past a per-step context bound instead of burning
  quadratically, and status rows surface live declared-vs-observed writes
  (#6189, #6194).
- Queued Agent Mail can be cancelled before delivery, and the TUI
  suspend/resume handshake restores on stop and rebuilds on continue
  (#6176, #6169).
- MCP connections are supervised: dead servers are probed and reconnected
  with transitions reported, and a failed reconnect keeps the last-good
  catalog instead of dropping tools (#6187, #6142).
- Web search autodetects Tavily from `TAVILY_API_KEY` (Firecrawl stays the
  default), fleet refusals name the alternative, and verification runs on
  a bounded Git fetch plus a `merge_tree` verify surface (#6298, #6296).
- Fleet authority projects through one `ChildGrant`, and ModelScope joins
  the built-in providers (#5633, #6299).
- Child tool results are capped at capture time, and run
  tests/verifiers accept a bounded cwd (#6282, #6294, #6296).

### Changed
- SearXNG results rank by the score the instance returns rather than by arrival
  order. Integers, floats and numeric strings are accepted; anything else,
  including NaN and infinity, becomes 0.0, and rows are stable-sorted descending
  before the result cap, so equal scores keep instance order. The docs now spell
  out the self-hosting requirement: the separate process must expose
  `search.formats: [json]` — an HTML-only instance answers 403 — and bind to
  loopback or a policy-allowed host, with no default instance discovered.
- The bundled skills move to a new generation. social-media and health leave the
  shipped pack (phone-export workflows rather than everyday skills), feedback
  moves to `docs/skills/` beside contributor onboarding, and the exact earlier
  body is retained so only unmodified shipped skills upgrade — a skill you have
  edited is left in place. Google OAuth scopes and client setup, Photos exports,
  forgetting limits, Spotify playback and plugin reload guidance were corrected
  in the same pass.
- `auto` is a declared default, not a guess about your wording. Reasoning
  effort no longer maps request vocabulary to tiers (debug/error to Max, search
  to Low) and Auto routing no longer infers cheap-versus-big from phrasing:
  both resolve the configured default, with `[auto] cost_saving` as the
  explicit opt-in. The same prompt now costs the same thing twice.
- A workflow's shared token budget is opt-in. `[workflow] default_token_budget`
  applied a silent 120,000-token cap across a run and all of its children, and
  a fan-out died at the limit with no hand-back; the default is now 0, meaning
  no shared cap.
- The shipped `deepseek-flash` route speaks the Responses endpoint, and `xhigh`
  effort maps to `high` per the vendor's own table.
- Streamed text is paced at a steady rate rather than inheriting the provider's
  SSE chunking, so output reveals at a readable beat instead of in bursts.
- Broadening shell access for a conversation now requires an idle conversation
  and rejects a stale-workspace check before it commits. Engines advertise a
  `thread_shell_consent` capability, so an older Engine reads as unsupported to
  a native consent client instead of silently accepting.
- One base prompt now serves every host. `HEADLESS_BASE_PROMPT` was a second
  hand-maintained rendering of the same constitution — the drift pattern this
  repo forbids by convention — so headless runs compose the same `BASE_PROMPT`
  plus language and output layers that interactive runs do, skipping only host
  chrome (execution profile, authority recap). Headless and interactive can no
  longer disagree about what the agent is.
- `BASE_PROMPT` gains a **Bearing** article, which changes how the agent talks
  to you: the user is a peer who gets honesty rather than deference, a blocking
  gate is named plainly instead of dressed up as refusal, bad code is called
  bad, a crude request is carried out without a lecture, and an apology appears
  only when there is something to apologize for — not as punctuation. It also
  states that the request is the whole mandate, so the scope law opens with
  what is yours to do before it reaches the edge. Every pinned kernel invariant
  survives verbatim.
- The ocean reads as animals rather than a mechanism. The school used to
  translate as one rigid body — bob phase and tail pose were staggered per
  fish, but horizontal position was locked to an exact wedge offset — so each
  fish now eases a dot fore and aft of its slot on its own slow period, and the
  formation breathes while it travels. Bubble emission and the per-animal
  periods are hash-jittered instead of sharing one clock. Amplitude stays an
  order of magnitude under the crossing speed, so no fish travels against the
  school and `facing == velocity` still holds by construction. The species list
  is unchanged.

- Extensions keeps the exact-content plugin review on the panel: confirming
  a bundle's digest re-reads the inventory, so the row you just reviewed
  reports its new trust state and offers Enable instead of leaving you in
  the transcript with a stale "not reviewed" row.
- Underwater motion ticks at the cadence the frame limiter actually draws
  (the atmosphere interval while only the water moves, the authored 80 ms
  ocean cadence inside the interactive cap while a turn streams), and the
  event loop wakes exactly for the next tick instead of on the next idle
  poll. Idle water no longer requests frames it cannot draw or quantizes its
  cadence to the poll interval; reduced motion, Ghostty, tmux and the
  six-second idle settle are unchanged.
- The launcher keeps the Codewhale mark while balancing its layout above the
  composer. A single cursor identifies the selected action; MCP faults retain
  their warning color even in compact terminals. Recent-session counts now
  read correctly for a single message.
- Model and provider settings use quieter selection surfaces, one focused
  cursor, clearer missing-key warnings, compact output limits, and less
  repetitive credential detail. Plugin actions use plain labels.

- The terminal opens on **Shoreline**, the same palette the GPUI client already
  uses: warm charcoal field `#211F23`, a raised plate for panels and the
  composer, one blue for action and selection `#90B9FF`, and the whale's ivory
  `#F2ECE5` for body text, with 4.5:1 floors on every muted step. The old
  saturated navy gradient is not gone — it is a named `underwater` theme, and
  after review it is once again what a fresh 0.10.0 install opens on
  (`DEFAULT_TUI_THEME`); Shoreline is one `/theme` away. Existing installs keep
  whatever theme they have saved (#6222).

- Menu navigation is starting to mean the same thing everywhere. `menu_style`
  already single-sourced how a selected row *looks*; what a key *does* was still
  reinvented per surface — `h`/`l` in the provider picker against `Left`/`Right`
  in the model picker one screen later, `Home`/`End` in one of seven pickers, and
  no paging at all in Fleet's detail view. `list_nav`, which already owned the
  wrap arithmetic, now owns the vocabulary too: one vertical axis, one
  horizontal axis, and two entry points so a picker with a live filter never has
  a letter stolen out of its query. Fleet's detail view adopts it first and
  gains PageUp/PageDown and Home/End in both its lists (#6290).

- Reviewed plugin bundles are no longer re-hashed four times per MCP dispatch.
  `verify_plugin_authority` walks and hashes both the reviewed source and the
  runtime snapshot, and four separate authority checks ran per `tools/call` —
  eight tree walks. Three of them sat one statement after a
  `validate_before_use` on the same source, so `is_ready` re-verified what had
  just been verified; readiness and authority are now separate, and only the
  callers with no preceding check still pay for both. The tool catalog is built
  once per turn instead of twice, which also removes a case where the two
  assemblies could disagree if authority drifted between them. The digest is
  deliberately **not** cached on `(path, mtime, len)`: the reviewed tree is
  user-writable and `utimensat(2)` lets a same-uid process restore an mtime
  after an equal-length rewrite, so a stat-keyed cache would serve a pre-tamper
  digest (#6209).
- A sub-agent's completion is read from the manager once instead of polled. The
  workflow pump re-read it up to fifty times, sleeping 20ms between attempts,
  waiting for a terminal status that was already committed — every publisher
  commits the status inside the same `&mut self` call that wakes the pump, so
  the write guard spans both and the first read always sees it. A child the
  manager had no record of cost a full second of head-of-line blocking before
  failing; it now fails immediately, and says what actually happened instead of
  claiming the child "did not report a terminal status within 1s" (#6211).

- MCP protocol negotiation: every surface advertised the original 2024-11-05
  revision and the stdio client required an exact match, so newer servers
  could not connect. The server and both clients now advertise 2025-06-18
  and negotiate over the supported set (2025-06-18, 2025-03-26, 2024-11-05)
  — the server echoes the client's revision when it is supported and answers
  with the latest otherwise, the stdio client accepts any supported revision,
  and streamable HTTP sends the required `MCP-Protocol-Version` header on
  every post-initialize request (#6280, first half).
- Configured MCP servers now connect lazily instead of all at session boot. The
  pool owns a `connecting` set marked at spawn and cleared on resolution or
  abort, so "connecting" is no longer inferred as enabled-minus-connected. The
  boot pass scopes to the eager set — `required` servers plus those covered by
  `tools.always_load` / `allowed_tools` — and a turn naming an unstarted server
  spawns its connects alongside, under the existing five-second deadline. A
  configured-but-unstarted server now reads as configured on every surface
  (session-boot rows, Extensions tab, launch card), never as connecting.
  `docs/MCP.md` documents the lifecycle (#6033).
- The launch card's MCP problems row runs its own remedy. It already printed
  `/mcp login <name>` or `/mcp`; it now joins the shared paint/click/keyboard
  ordering, so Up/Down lands on it and Enter or a click types the printed
  command into the composer for you to send. Typing beats copying: no clipboard
  dependency over SSH, and you see the command before a second Enter runs it
  (#6085).

- Computer Use is the only computer-use product in Extensions and
  `/mcp recommendations`. Cua is no longer suggested as a parallel
  desktop-control MCP; enable the first-party `computer-use` plugin
  instead. The bundled plugin is 0.11.2 — macOS beta, with the Windows and
  Linux backends experimental and source-only. It carries the per-app consent
  ledger, background-by-default control, and a focus lease that refuses rather
  than stealing the foreground, alongside `get_app_state`, `focus`/`get_value`
  and `stop_computer_control`. Shared-desktop pointer gestures stay gated, and
  arbitrary background dragging remains unavailable.
- The bundled first-party catalog pins marketplace revision
  `d8640b17f27542e7122c76368724196f92a0af61`, so installing Computer Use from
  the Extensions listing fetches the same 0.11.2 source the binary already
  carries.
- Materializing is not enabling: the built-in bundle is written under
  `$CODEWHALE_HOME/builtin-plugins` on first run but stays `NeverReviewed`,
  so Computer Use is never switched on without an explicit capability review.

### Removed

- The host no longer parses prose into goals. Ten phrasings and a clause
  allow-list ("make it your /goal to …") were turned into durable goals before
  the provider call; prose now reaches the model, which calls `create_goal` when
  a goal is useful. The deterministic path — a leading `/goals <objective>` — is
  unchanged.

### Fixed
- A thinking fold is an absolute choice again. The stored bit was relative to the
  display preference (`folded ^ !(verbose || thinking_default_expanded)`), so
  every recorded choice flipped meaning the moment a preference changed: turning
  `thinking_default_expanded` on closed a block the reader had explicitly
  expanded (#5847). An explicit tri-state intent now records Expanded or
  Collapsed outright, and the absence of an entry means untouched, so the
  preference baseline decides that cell's default. Space still toggles, and an
  untouched cell still follows `verbose || thinking_default_expanded`.
- A terminal byte-stream cursor past the head is clamped instead of echoed back.
  `read_since` returned a future cursor as `next_cursor`, so a client that
  continued from it skipped every byte the stream produced before reaching that
  position — permanently. The start position now clamps to `total`: a future
  cursor reads nothing, is not a gap, and hands back the head.
- Language-server startup is bounded and a failed transport now terminates. The
  client waits for successful initialization before sending notifications,
  drains stderr without buffering it, bounds request queueing and replies, caps
  protocol frames, and fails pending requests when the child transport dies.
- Input no longer freezes for the rest of a turn when the engine's 32-slot op
  mailbox is full. The remaining input-path sends no longer await: droppable ops
  whose rejection is reported and retryable use `try_send` (CancelSubAgent,
  PreviewOutboundRequest, bang shell input, PurgeContext, and the single-op
  settings updates), ops that must land once the UI changed reserve first, and
  `ChangeMode` publishes its live authority even on a full channel. Must-deliver
  ordered transitions still await, and say why at `EngineHandle::send` (#6150).
- The pet's whale is one body again. The same authored point set is checked in
  three copies plus four fixtures, and the Rust and TypeScript cores disagreed
  on particle positions from frame 0 while agreeing on every channel and
  constant — so the v1 fixtures had never matched what Rust produced and the
  conformance job had never passed. The bodies and the fixtures are reconciled
  and that check now runs green.
- The context meter and the auto-compact gate share one honest estimator. The
  status bar inflated `ctx %` by about half and disagreed with the gate, so
  "ctx 82%" could sit beside a `/compact` that refused to run; displayed
  percentages now read materially lower because they are correct (#6297).
- A steer the engine never accepted is queued for the next turn instead of
  being shown as held and then silently dropped with no turn and no answer
  (#6297).
- Every `reqwest` client routes through `codewhale_release::tls`. A bare
  `Client::builder()` panics under rustls with no installed provider; 17 call
  sites were swept.
- The bundled OpenAI-compatible hosts have their `/provider` rows back.
  Retiring the `ProviderSetupTemplate` layer moved SenseNova, Baseten, Groq,
  Cerebras, DashScope and Command Code into `provider_descriptors.json` and
  then wired that file to nothing, so six vendors silently lost their picker
  rows; AICraft never had one. Each descriptor is a row again, built through
  the same named-custom-provider builder a configured host uses, so endpoint,
  bootstrap model and "missing `<ENV>`" reporting all come from one place. A
  descriptor whose id or alias already names a `[providers.*]` entry is
  dropped, so a configured row stays the only one. These rows are an
  invitation, not a route: they are not `is_configured`, and only the form's
  submit writes anything (#6289).
- A StepFun Step Plan subscription reaches its own catalog. A subscriber's
  `base_url` is `https://api.stepfun.ai/step_plan/v1`, but only the
  pay-as-you-go `/v1` host was recognised as official, so the Step Plan host
  read as a custom endpoint, the catalog was withheld, and the picker showed
  `0 bundled` and a guessed context window for a route whose console
  advertises `step-5-preview` at 1M context. The model was in the seed the
  whole time. All four StepFun hosts — global (.ai) and China (.com), each
  with a `/v1` and a `/step_plan/v1` surface — are now recognised; a host
  StepFun does not own stays custom and keyless, since this predicate also
  scopes credentials.
- The send cue stopped strobing while you type. `[↵]` flickered between dim
  `[·]` and bold blue once per character at an ordinary typing pace. The cue
  was not lying — Enter really does insert a newline during the ~120 ms
  paste-safety window, which every keystroke re-armed — but that window only
  exists for terminals that deliver a paste as a burst of ordinary keystrokes.
  Ghostty, iTerm2, WezTerm, Windows Terminal and Terminal.app now skip the
  heuristic from the first keystroke instead of waiting for proof by paste.
- Shift+Tab sets the permission posture in Plan. Tab cycles the mode and
  Shift+Tab cycles Ask/Auto-Review/Full Access, but Plan refused the second
  one outright, so the key silently did nothing there and the two axes read as
  welded together. Plan's read-only guarantee comes from the mode, not the
  posture — `authority` maps `(Plan, _, Bypass)` to `SandboxPolicy::ReadOnly`
  and `tool_catalog` gates every write tool on `mode != Plan` — so the cycle
  now moves the durable Act/Operate baseline while Plan's live policy stays
  `Suggest`, and a toast says the posture lands when the mode leaves Plan.
- A steer delivered mid-turn now clears its pending card. The transcript
  showed the message and the model answered it, while the "sending into this
  turn" card still listed it as pending: `turn_loop` commits a steer trimmed,
  but the UI handed the engine the untrimmed text and kept that same copy for
  matching, so a composer newline made the two differ by whitespace alone and
  the steer was never promoted to a transcript cell. The text is trimmed once
  at the source that feeds both, so they are the same string by construction;
  the match stays an exact `==`.

- A Xiaomi MiMo key no longer fails verification with another vendor's 401.
  The legacy top-level `base_url` is a DeepSeek field, and a route without an
  endpoint of its own inherited it — so a config carrying
  `base_url = "https://api.deepseek.com"` made that host the MiMo route's
  endpoint. The custom-endpoint guard correctly withheld the MiMo credential
  from a host the route does not own, and the setup wizard's probe, which
  bypassed the guard, sent the key as `api-key:` — a header DeepSeek ignores.
  The result was `HTTP 401 Unauthorized: Authentication Fails (governor)`,
  DeepSeek's *unauthenticated* 401, shown to someone who believed they were
  testing their own key. Every layer that reads the root now inherits it only
  when the URL belongs to that provider's own official endpoint family;
  DeepSeek, which owns the field, is unchanged, and any other host is still
  expressible on `[providers.xiaomi_mimo] base_url`. Key verification
  failures now also name the endpoint that was probed, so a wrong endpoint
  reads as a wrong endpoint instead of a bad key.
- The Extensions panel can act on the rows it shows. Every plugin now carries
  its on/off switch — Space, or `e` — including one that has never been
  reviewed: `/plugin enable` already routes an unreviewed bundle into the
  exact-capability review and only flips the switch once you confirm the
  digest, so withholding the control bought no safety and left the shipped
  `computer-use` bundle reading `disabled` with nothing that could enable it.
- The panel stopped saying "untrusted". A bundle that is waiting on its
  capability review now reads `needs review` — `off · needs review` when the
  switch is off too — and its detail line says what Codewhale is withholding
  and which key ends the wait, instead of restating an internal pair of
  booleans. Enter's verb on that row is `review`, not `inspect`.
- MCP servers say where they live, and mutations write there. Each row is
  labelled `global`, `project`, or `plugin: <name>`. Enabling, disabling or
  removing a workspace-scoped server previously edited the user's global file
  and failed with "MCP server '<name>' not found" on a row the panel had just
  offered; the write now lands in the file that declares the server, and a
  plugin-contributed server says it is switched off by disabling its plugin.
- The permanent "Plugins · Problems: N" footer chip is gone. It could not be
  acted on from the footer, and its count and the Plugins tab disagreed by
  construction — the chip counted bundles waiting on a review while the tab's
  Problems group lists only registry-level diagnostics, so the rows behind the
  number were never the rows you found. A bundle waiting on a review is a row
  with an action, and `/plugins` states it per bundle next to the key that
  resolves it.
- The Extensions marketplace no longer advertises what it cannot install.
  Browser Use and the sandbox runtime were pinned rows whose only possible
  action was `unavailable`; they are removed, along with the browser-driver
  and sandbox-runtime component vocabulary that existed solely to describe
  them.

- Configuration parsing keeps the parsed base config boxed, so loading a
  profile no longer carries the full `Config` by value through the
  deserializer and overflows a default 2 MiB test-thread stack; the
  runtime-store binding test that also overflowed is split into phases and
  pinned to that budget so CI's larger stack cannot mask a regression
  ([#6362](https://github.com/codewhale-hq/Codewhale/issues/6362)).
- Stopping a turn revokes its pending approvals. A late approval cannot resume
  the cancelled action or save an automatic approval for later turns.
- Expanding and collapsing selected reasoning now matches its rendered state
  when verbose mode and the default-expansion preference are both enabled.

- Branch navigation preserves sibling histories, stable entry IDs and timestamps
  through autosave, resume and forks, and synchronizes the selected branch into
  the live engine. Thanks to @7jrxt42BxFZo4iAnN4CX for the report (#6367).
- Compaction now writes local diagnostic records for completed passes and
  automatic refusals. `codewhale metrics` reports them with summarizer token
  usage; text-mode exec retains its session after attempting compaction.
  Historical artifacts are not backfilled. Thanks to @7jrxt42BxFZo4iAnN4CX
  for identifying the missing producer (#6368).
- The opening workbench retains the canonical Codewhale mark in a responsive
  header while keeping recent-session titles full-width and actions clickable.
- `serve --acp` no longer ignores the approval posture. The ACP adapter
  hardcoded `ApprovalMode::Suggest`, so `--yolo` (and any configured
  `approval_policy`) never reached admission: every mutating tool parked
  behind a permission request no unattended client answers, and sessions
  executed zero tools. Posture now derives from server config — `--yolo`
  pre-approves prompts and flows into the sandbox policy — while hard blocks
  (safety floor, repo law, reviewer consult) and the Plan read-only guardrail
  stay intact (#6337).
- Plain agent spawns could not resolve. `built_in_members()` seeded both
  `general` and `worker`, and the role parse boundary migrates `worker` to
  `general`, so both canonicalized to the same role — and `role:general`, the
  selector the roster advertises for the default posture, matched two members
  and raised `Ambiguous` every time, permanently. The duplicate built-in is
  gone. The legacy name still resolves: `general`, `member:general`,
  `role:general` and `default` all land on the `worker` posture through the
  identity selector rather than through a second member, which is what allowed
  the duplicate to be removed (#6244).
- Clicking a `path:line` in tool output no longer spawns `$EDITOR` detached
  while the TUI still owns the terminal, and no longer spawns one editor per
  matching line. The launch goes through the single terminal-handoff path, and
  a click is one request to open one file (#6235).
- A write-scope contention refusal now names a remedy that works. The `agent`
  tool's description claimed `release` was "the remediation a write-scope
  contention refusal names"; the refusal did not name it, and pointing back at
  it would have been worse, because `release` only clears claims whose owner is
  no longer running while a contention refusal names a live one. The refusal
  itself now says to wait for that owner to settle or cancel it (#6272).
- The session picker no longer refuses a saved session whose Runtime store
  exists but holds nothing. A force-quit leaves the store on disk, ownerless
  and empty, and the switch path refused it because recovery only covered a
  *missing* store. A switch now also adopts a store that is provably empty
  (every work directory, plus the event sequence that remembers pruned
  appends) *and* provably unheld (the process-owner lock, which a live
  manager holds from open to close), with no automation pinned to its
  execution scope — and the save gate treats that shape as abandonable too,
  so the repaired binding persists. The first fix was reverted on a race
  (emptiness without liveness); this reland checks the lock first (#6207).
- Double-tap Enter now sends every queued follow-up into the running turn,
  oldest first. The second Enter used to steer only the most recent message
  and leave older ones queued; a failed steer restores the failed message
  plus everything unattempted in original order, so nothing is lost or
  reordered.
- Only the most recently sent prompt carries the elevated-surface background
  now; every older prompt renders on the bare ground. The fill used to sit
  behind every user row (striping), then behind none; newest-only keeps the
  eye on the turn in play. Sending a new prompt moves the highlight and
  un-highlights its predecessor.
- Diff rows tint whole: added/deleted line numbers now share the row's green
  / red background instead of sitting bare next to a painted body. Context
  rows stay on the bare ground.
- MCP connections are supervised now: a background task notices a dead
  server within one sweep, reconnects on the existing backoff ladder, and
  reports each transition, so Extensions rows flip with liveness instead
  of parking on stale-ready or a silent [reconnect]. Five consecutive
  failures park the server with a notice naming `/mcp retry`; an explicit
  retry or a fresh connection resumes watching. Tool calls also retry
  once across a dead pipe/socket (not just stale sessions), and a
  reconnect that fails reports both errors instead of swallowing the
  original (#6187; `list_changed` catalog refresh stays open).

- A steer the engine never delivered is no longer reported as sent. The runtime
  API persisted the steer item as already-`Completed` and emitted
  `turn.steered` + `item.completed` the moment the text entered the engine's
  mailbox — before the engine decided anything. The engine discards a steer
  whose turn has moved on, and an interrupted or failed turn drops whatever it
  had queued, so a GUI could show "Guidance sent", clear the composer, and lose
  the user's words. The engine now returns a verdict for every steer on every
  exit path, the item settles `completed` or `canceled` to match, a dropped
  steer emits `turn.steer_dropped` and answers `409` so a client can resend,
  and `steer_count` counts steers the model actually received (#6276).
- `<recommended_plugins>` suggestions stop nagging: a plugin id is now
  injected at most once per engine lifetime, and a plugin whose name a
  loaded skill already covers is never suggested — the local skill owns
  the domain, so the nudge was noise. Dismissals still apply, and the
  fragment stays append-only on the user turn (#6274).
- A canceled automation run now settles with a transcript receipt that names
  the cancellation (by request, cancel timeout, or shutdown) instead of
  vanishing from the live band silently. The receipt wears attention ink and
  never lights the failure demand; the run record keeps the cancellation
  reason as its error detail. (#6162)
- A failed workflow run no longer settles silently: its terminal failure
  raises a sticky error toast naming the cause (dispatch, schema, or script
  errors), alongside the existing panel state (#5528).
- MCP OAuth re-login now forces the provider's consent screen: logout only
  clears the local token, so without a prompt the provider silently
  re-granted the same account/workspace and a re-login could never change
  it. `/mcp logout` and `codewhale mcp logout` also say plainly that they
  clear local credentials only (#6040).
- Session retention no longer deletes transcripts once the store reaches the
  cap: the oldest active session is archived — still openable from the
  picker's archived view — instead of being unlinked, and archived records
  sit outside the cap until they are pruned (#6136).
- Empty auto-created "New Session" stubs are capped separately (the ten
  newest are kept) and can no longer occupy a real transcript's slot in the
  session cap (#6137).
- A failed resume or session load is now a durable transcript error instead
  of a status line the next footer update replaces, so a resume that cannot
  restore its target no longer looks like a silent new session (#6138).
- Compaction no longer retains a tool result whose tool call was summarized
  away: an older turn that mixes text with a tool result keeps its text and
  drops the orphaned result blocks, which providers reject outright (#6119).
- Automation runs that need a tool approval no longer die as silent
  idle-timeout cancels: a pending approval suspends the idle watchdog for its
  decision window, and an unanswered window settles the run Failed with the
  recorded reason instead of a silent Canceled (#6118).
- `/mcp` no longer freezes the console while a turn is running: the panel
  opens immediately from the last known MCP snapshot with a receipt naming
  the wait, and live-pool mutations say their refresh is deferred instead of
  parking the UI event loop behind the running turn (#6159).
- MCP OAuth login no longer fails with "Authorization server response missing
  required issuer" against servers that implement RFC 9207, such as
  Cloudflare's `mcp.cloudflare.com`. The local callback listener now keeps the
  `iss` parameter from the redirect and hands it to the token exchange so the
  callback binds to the discovered issuer; servers that do not send `iss`
  keep working unchanged. (#6157)

## [0.9.13] - 2026-09-13

Codewhale v0.9.13 addresses integrity issues in 0.9.12:
multiline paste is one paste again, truncated tool arguments can no longer execute, strict
ACP clients connect again, concurrent instances stop destroying each
other's queued text, and the Computer Use bundle includes plugin 0.3.1
with an accessibility-first pointer that no longer steals focus. DeepSeek V4.1 Flash
(`deepseek-flash`) is the default DeepSeek model, reasoning-capable routes
keep reasoning out of the answer even when a model id carries no version
number, and `/mcp reload` no longer freezes the interface while servers
reconnect. The Codewhale pet arrives with `/pet`: a full-screen habitat that
shows what the Engine is doing and reveals the answer when it is done.

### Added

- `/pet` turns the terminal over to the Codewhale pet. `/pet on` (or bare
  `/pet`) gives the habitat the whole content viewport now and on every
  accepted turn, reveals the actual answer or error when the turn completes,
  and Escape returns to the composer without cancelling anything. `/pet off`
  closes the view and stops automatic entry while the durable companion keeps
  the pet alive; `/pet appearance|window|source|sound|export|status` address
  the shared companion. The pet no longer lives in the workbar: the Watch
  panel and `/workbar watch …` are gone (#6109, #6110).
- Codewhale Computer Use 0.3.1 ships as its own notarized Mac app. Download
  the disk image from [codewhale.net/computer-use](https://codewhale.net/computer-use)
  or the [v0.3.1 release](https://github.com/Hmbown/codewhale-cu-plugin/releases/tag/v0.3.1)
  (`Codewhale-Computer-Use-0.3.1-macos-universal.dmg`, drag into
  Applications; the ZIP stays for the in-app updater). The bundled plugin and
  the first-party marketplace pin the same 0.3.1 sources, so the app, the
  `computer-use` plugin and `/mcp` see one implementation.

### Fixed

- The website's Computer Use download page resolves its state without the
  GitHub API (using `GITHUB_TOKEN` only when bound), and every page regenerates
  on the Worker again: the Open Graph image route read brand SVGs at import
  time, which the Workers runtime cannot do, so codewhale.net had been serving
  its build-time snapshot.
- Operate can run structured workflows directly, with named phases, model
  assignments from Fleet, prerequisite results and shared budgets. Independent
  steps run together; dependent work waits for its required results and gates.
  Detached runs return their outcome to the owning conversation, and headless
  sessions stay alive between phases until the final handback is consumed.
- Computer Use 0.3.1: mouse actions no longer steal focus or reclaim the
  foreground when the user switches apps mid-action; background typing,
  scrolling and selection use semantic input, and screenshots stay scoped to
  the targeted app. The bundled plugin and the first-party marketplace pin
  carry the same 0.3.1 sources. A registered macOS helper stays in charge of
  input through its Pause and Stop controls; an unavailable registered helper
  produces an error instead of silently bypassing those controls.
- The Fleet editor uses the standard model picker to manage sub-agent model
  and thinking assignments. Enter edits the selected row without changing the
  running session's model. Unconfigured providers are refused, failed saves
  retain the previous assignment, and a changed or removed team file must be
  reopened before a pick can overwrite it.
- The provider catalog includes Baseten and the other compatible-provider
  templates as selectable rows, opening their existing prefilled setup forms.
  DeepSeek routes with clock-based pricing show the current peak or off-peak
  tier beside session cost, with translated labels.
- Extensions, teams, workflows and automations support mouse-wheel scrolling.
  Plugin and MCP rows have keyboard enable/disable controls and two-step
  removal; MCP OAuth can retry with narrower scopes after a scope rejection.
- Healthy sub-agents continue after an ordinary parent reply. Headless runs
  keep the existing Engine alive for child results within the run deadline.
  Explicit cancellation remains authoritative when result queues are full or
  a completion starts a followup turn.
- Sub-agent followup supports multiple targets and all parked children, keeps
  old IDs connected to their current continuation, and saves continuation
  identity before starting work. Repeated followup does not fork duplicates.
- Sub-agents validate declared output files and distinguish real edit claims
  from file citations and unrelated workspace changes. Disjoint file claims
  can run together; overlapping writers receive the actual conflict and remedies.
  Explicit read-only shell analysis requires an enforcing native sandbox and
  refuses execution when that protection is unavailable.
- Delegation depth stays absolute through saved profiles, nested workers and
  continuations. Per-call token, step and time limits narrow inherited limits;
  continuation retains ancestor usage and deadlines. Workers reserve room for
  one tools-disabled partial report inside those limits, then run the declared-
  output checks. Missing usage or unavailable reporting room produces an
  explicit fallback; partial work is never marked complete.
- Agent rosters and detail pages have bounded output, visible continuation and
  descendant relationships, and usable handles for full diagnostic evidence.
  Completion receipts include measured worker and descendant token usage,
  count each continuation once, and distinguish unreported usage from zero.
- Localization and native helper builds resolve the active checkout when the
  build script runs, so a shared Cargo target keeps working after a worktree
  moves or is removed.
- Selecting a saved agent profile that is malformed, unreadable or duplicated
  now fails before any child request, including when its name matches a
  built-in role; the parent's default route is never substituted silently.
  `agent(action: "roster")` lists affected profile identities and paths, Fleet
  run creation performs the same check, and `docs/SUBAGENTS.md` documents the
  valid personal profile format with `[permissions]` (#6117, thanks
  @Gabriel-Degret).
- Interactive startup no longer mistakes worker scheduling delays for an
  unresponsive terminal. Terminal ownership checks and shutdown cleanup remain
  enforced (#5929).
- Interrupted conversations whose saved runtime store is missing recover into a
  fresh scope without restoring old tasks or approvals. Stale session saves
  cannot resurrect the broken binding (#6102).
- Permission checks distinguish literal heredoc data from executable commands,
  including substitutions and shell stdin (#6098).
- Automatic compaction runs quietly from live context pressure, preserving the
  current task and recent tool exchanges while keeping the system/tool prefix
  stable. Original history and the handoff are saved before context replacement;
  failed or canceled compaction retains the conversation (#5620, #6047).
- Custom and gateway providers can override context limits for each exact model,
  so switching models also switches the meter and compaction budget (#6108).
- Plugin suggestions explain their matching term and remember explicit dismissals
  across restarts. Generic words and repository-host domains no longer trigger
  unrelated installation prompts (#6031).
- Plugin trust and automation deletion have keyboard and mouse confirmation
  controls bound to the exact reviewed content; users can still copy the command
  and changed content requires a fresh review (#6039).
- The model-facing MCP start tool can reconnect an existing configured name after
  login without changing its credential key or restarting healthy siblings (#6030).
  A decreasing token-expiry countdown no longer makes a revoked credential look
  like a new login from another session.
- Gemini setup uses the official endpoint's supported reasoning-effort field,
  avoiding the rejected top-level Google thinking object. Gemini 2.5 and 3 keep
  their supported effort ranges; signed tool history still survives reasoning
  changes and restart (#6018, thanks @vmakarov-uk).
- Missed automation occurrences coalesce without overlapping a running job;
  restart reconciles durable receipts without replaying accepted work. Damaged
  neighboring records are isolated while preserving their original bytes.
- The bundled first-party marketplace lists the actual plugin bundles and uses
  the existing install, review, trust and update paths. A read-only connection
  check verifies catalog and skill mirrors on changes and weekly. Already present
  bundles lead to their local review and management controls; catalog installs
  refuse name collisions before downloading, without overwriting or granting trust.
- Windows deny checks preserve native path separators while retaining the
  conservative POSIX scan for shell wrappers and substitutions.
- The config example agrees with the telemetry disclosure: usage analytics are
  optional and enabled by default; local diagnostics do not require telemetry (#6011).

- Sub-agents enforce the session's typed shell and file deny rules, including
  Full Access, delegated edits, and policy updates after a child starts (#6097).
- Live permission edits reach running engine clones atomically. Deny rules
  support token wildcards and Windows command spellings while keeping POSIX
  arguments literal (#6054, thanks @h3c-hexin and @asto18089).
- Tool-result images use the existing typed inline path and are fully decoded
  under size and allocation limits before admission or provider projection.
  Invalid images keep a visible omission receipt alongside the text result
  (adapted from #6053, thanks @h3c-hexin and @asto18089).

- A lone `y`, `Y`, or `r` remains composer input after selecting transcript
  text. Clicking the composer releases transcript and dock focus.
- The Agents register updates from live worker events while the parent is
  busy, including when the register opened before the workers spawned.
- Ghostty no longer shows a second graphical whale over the launch mark.
  The selected model stays visible before the first message; unused session
  metrics stay quiet. Scheduled counts open `/automation` directly.
- Marketplace installation accepts compatible Claude plugin bundles and roots
  their relative sources outside `.claude-plugin`; unsupported components fail
  explicitly. Native trust and enablement review still applies.
- Config table and nested reads work consistently and redact credentials.
  Unsupported dotted writes fail without changing the file, and `config doctor`
  no longer labels runtime settings as never applied (#6083).

- Esc during a worker fanout keeps the parent stopped when cancelled workers
  finish. Their receipts remain available for the next explicit user turn.
- Undo preserves messages even when older state lacks a timestamp. Session
  journal entries retain their append-time stamps when saved again.
- Extension actions refresh in place, and inspection output uses the text
  pager. The empty launch shell hides unused metrics and keeps recovery hints
  readable when several MCP servers need attention.
- The large-output router defaults to bounded spillover; adaptive routing
  remains opt-in through `CODEWHALE_ADAPTIVE_OUTPUT_ROUTING=1`.
- Direct composer paste (`Ctrl-V`) preserves rich clipboard headings, lists,
  links, tables and code as Markdown, with plain-text fallback. Whole-answer
  copy preserves authored Markdown without terminal wrapping; settings fields
  still paste literal text.
- The embedded Computer Use bundle includes the marketplace's JPEG capture
  and bounded-payload fixes, so new built-in installations receive them too.
- A provider's missing-`thought_signature` HTTP 400 now explains how to recover:
  use the built-in Google provider and start a new session, or verify the
  gateway's signature handling. Working gateways are not blocked by a broader
  preflight check (#6048, #6081, thanks @nightt5879).
- Chinese documentation links resolve to the contributor guide and Windows
  screenshots from their translated paths (#6080, thanks @c020627).
- GLM-5.3 reasoning controls follow the forced-thinking contract on Z.ai and
  BigModel routes, including low effort when a prior configuration requested
  thinking off (#6051, thanks @h3c-hexin and @asto18089).
- Finance calls respect the session network policy, and model-facing shell,
  verifier, notification and Fleet guidance matches executable contracts
  (#6052, thanks @h3c-hexin and @asto18089).
- The sandbox-elevation prompt shows every option, `Abort` included. The card
  was a fixed 22 rows centred on the frame; inside its border and padding that
  left at most 18 usable rows against 20 to 23 rows of content, with no scroll
  rail and no truncation hint. The safe exit — the one choice that grants
  nothing — was painted past the bottom edge at every terminal size. The card
  is measured from its content now and reserves the option rows before the
  denial detail, which is what shortens; below roughly 60x24 the per-option
  descriptions shed and every choice keeps its row. Option hitboxes were also
  counted in unwrapped source lines, so a description that wrapped put every
  hitbox below it out of step and a click committed a different choice than the
  one under the pointer.
- `d` in the Hotbar setup modal asks before it clears every slot. It persisted
  `hotbar = []` on the first keystroke, in a view that takes bare letters as its
  filter — the destructive key and the search key were the same press. It arms a
  confirmation that owns every key until answered, and the prompt takes the
  intro's place in the header so it cannot be the line that falls off a
  five-row budget.
- Failure red means failure again. The metrics line painted the context reading
  in the error colour from 80 %, while the posture bar one row above called the
  identical threshold Attention; the workflow panel painted a `Waiting` row like
  a crashed one, though its own `is_running` counts Waiting as healthy; and the
  work surface spent `error_fg` on to-dos that were merely waiting, blocked or
  stale, and on the routine approach to auto-compaction. `WorkTone` has a real
  `Failure` variant now, and a guard test holds the reservation across every
  selectable theme rather than the default alone.
- The command palette runs the row you highlighted. `refilter` clamped the
  selection index but never re-anchored it, and every keystroke re-sorts the
  list, so refining a query could move the highlight to an unrelated entry that
  Enter then ran. Long labels also overran their column and pushed the
  description off the card, because the padding never truncated and the capacity
  was measured against the popup rather than the content area.
- The work surface's first `Down` reaches the first row. Nothing is selected
  when the dock opens, and that resolved to "row 0 is selected", so the first
  press moved to row 1 and row 0 could not be reached by pressing Down at all.
- Auto-compact could not fire mid-turn. The gate read `max(last billed
  prompt, /4 estimate of the whole list)`, so as soon as the estimator
  undercounted the full list below the last bill, every tool result appended
  after that prompt was invisible to it, and a long turn could exhaust the
  context window with nothing compacted. It now reads live tokens — the
  billed prompt plus the growth since it, watermarked when the parent usage
  is recorded — and is still evaluated at the pre-request boundary after
  tools complete, never mid-tool-call.
- Esc or Ctrl+C during a compaction that is serving an in-flight turn now
  stops the turn. It previously cancelled only the compaction pass, so the
  turn resumed against the context that had just failed to shrink. A manual
  `/compact` with no request in flight still cancels only the pass.
- The `request_user_input` dialog is a bottom-anchored sheet instead of a
  centered 22-row overlay. It leaves the transcript visible above it, grows
  with its content, and scrolls internally so the highlighted option and the
  custom response being typed stay on screen at 141x38 and 80x24. Left arrow
  or `h` goes back to the previous question; Esc still cancels the whole
  request. PageUp/PageDown, Home/End and modified arrows now review the
  transcript while the sheet stays open; the mouse wheel scrolls the surface
  under the pointer. Wheel browsing preserves the answer, and option navigation
  or typing restores the focused content to view. The transcript viewport ends
  above question and approval prompts, so End keeps the newest rows visible.
  Documented in GUIDE.md and KEYBINDINGS.md (#6045).
- `/mcp reload` no longer freezes the interface. The reload was awaiting the
  whole reconnect batch on the TUI event loop; it now joins the same
  supervised background pass the session boot uses, the status chip counts
  the batch down live, and the finished receipt arrives as an event. With
  23 configured servers (11 live, 10 awaiting auth, 2 failing) the first
  echoed keystroke after a reload lands in ~5 s instead of ~42 s (#5974).
- The posture bar no longer states the same duration twice on a first turn
  (#6041).
- Reasoning-capable models whose id carries no version substring
  (`deepseek-flash`) keep `reasoning_content` in the thinking block instead
  of the answer text. The gate only ever matched the literal `deepseek-v4`
  version string, so it now consults the model catalog as well; the older
  literal arms remain for the V4 aliases they were written for (#6044).
- `codewhale model resolve` accepts a provider's declared default even when
  its registry row is missing — `deepseek-flash` failed resolution against
  the provider that declares it as default — and a test now resolves every
  provider's `DEFAULT_*_MODEL` for its own provider (#6043).
- A configured `default_text_model` is honored when a new thread's route is
  resolved. That path consulted only the provider's catalog default, so a
  config naming one model silently created threads on another, and the
  unset default disagreed with the shipped one; the active provider's
  configured default now wins, matching `provider_default_model`, and both
  unset defaults name `deepseek-flash` (#6043).
- Markdown `_italic_` requires both delimiters to be flanking per CommonMark,
  so math subscripts no longer italicize the prose between them
  (`[t_, b_p]. Actually — hold on, do we even tile all the way from t_?`
  rendered 60 characters italic) (#6042).
- An MCP server configured for OAuth that answers 401 before its first login
  now points at `/mcp login <name>` in the failure hint instead of a bearer
  token that does not exist (#6030).
- Cancelling a foreground shell wait stops its owned process group even when
  the tool future is dropped. Explicitly backgrounded jobs retain their
  ownership. Interrupted tool receipts distinguish work that started from
  calls skipped before execution, and returned tool failures remain errors in
  the next model request.
- Saved Fleet model identifiers retain exact spelling through selection,
  role pins, and roster changes, so changing one saved model does not modify
  another identifier that differs only in letter case.
- Chat wrapping reserves its scrollbar gutter consistently, keeping long
  identifiers readable when the viewport changes.
- The Engine keeps large send-message futures off the event loop's stack,
  preventing stack exhaustion when a restored session starts a provider turn.
- New, imported, and live session titles skip runtime handoffs and use the
  first real user prompt. Explicitly renamed titles retain priority
  (#6012, thanks @SparkofSpike).
- UI dispatch acceptance now precedes Engine execution, so a delayed acceptance
  callback cannot overwrite a turn that has already started or completed.
  Cancelling before acceptance preserves the prompt and leaves the next
  dispatch usable.
- Bottom-chrome effort is omitted when the route cannot prove an effective
  tier; `/status` retains the full explanation. Cost remains visible when
  known, and `cost: unknown` remains on metered routes lacking a reading (#5950).

- Pasting multiline text is one paste again. 0.9.12 gated the
  paste-burst heuristic off whenever bracketed paste was *requested*, but
  a terminal can accept `EnableBracketedPaste` and still deliver a paste
  as individual keystrokes — on those terminals (observed on Windows 11)
  every pasted line was submitted as its own message. The heuristic is
  again armed whenever `tui.paste_burst_detection` is on, and the
  existing `bracketed_paste_seen` guard still disarms it for the rest of
  the session once a real `Event::Paste` arrives, so fast typing on
  terminals with working bracketed paste is unaffected (#5981, thanks
  @nsfoxer).
- `serve --acp` no longer breaks strict JetBrains clients: the
  `initialize` response advertised `sessionCapabilities.list` as a
  boolean and carried an undefined nested `load` capability; it now
  sends `{"list": {}}` with no `load` key, per the ACP schema (#5969,
  reported by @Lujc0523).
- Concurrent Codewhale instances no longer destroy each other's queued,
  unsent text. The offline input queue was one global file that boot
  cleared on session-id mismatch, so a second instance deleted the
  first's parked messages. Queues are now keyed per session (mirroring
  per-session checkpoints), an existing global file is adopted by its
  owning session rather than discarded, and the adoption race between
  two instances of the same session tolerates the loser's cleanup.
- A tool call truncated at the provider's output limit can no longer be
  repaired into valid JSON and executed: repairs that had to synthesize
  structure (append or discard closers) are routed to the existing
  malformed-arguments path so the model is asked to re-issue — including
  when the stream is cut before the closing content-block event (#5986).
- `codewhale metrics` reads Codewhale's own receipts again: the
  deepseek-home fallback resolved `$HOME/.deepseek` unconditionally, so
  the rollup reported all zeros from a directory nothing has written
  since 2024. The Codewhale audit log is primary, with a checked legacy
  fallback.
- The goal-continuation loop's promised stall bound actually bounds
  stalls now, and undeclared fleet role names fail closed to read-only
  `explore` in both fleet drivers instead of resolving to write-capable
  customs in one and not the other.
- `allow_insecure_http = true` under a `[providers.<name>]` table works
  again. 0.9.12 tightened plain-HTTP base URL handling in a way that
  silently dropped the per-provider key, leaving the process-wide env
  var as the only opt-in — LAN llama.cpp and internal-gateway users
  had to export `CODEWHALE_ALLOW_INSECURE_HTTP=1` to connect at all.
  The key is honored again (parsed, settable and unsettable through
  `codewhale config set providers.<name>.allow_insecure_http`, and
  listed in the custom-provider field hint), it stays distinct from
  `insecure_skip_tls_verify`, and the refusal message now leads with
  the config key. Loopback hosts remain auto-allowed and telemetry
  endpoint validation deliberately still consults neither switch
  (#5991, thanks @Gabriel-Degret).
- A Fleet task that selects a roster member with `worker.agent_profile` now
  runs with that member's posture. The launch-time resolver only consulted the
  resolved member when the legacy `worker.role` label was absent, so a task
  labelled `manager` that selected `member:reviewer` ran as a write-capable
  manager instead of a reviewer and was never leased. The member's canonical
  slot now wins whenever one resolved; the label remains the posture only when
  no member resolved at all. To keep the fix from widening authority in the
  mirror case (a read-only label on a write-capable member), a spec whose
  `worker.role` names a different posture than the selected member's role is
  rejected at run creation with a message naming both postures; casing and
  legacy aliases of the member's own role are still accepted (#5945, thanks
  @gaord).
- A queued message keeps one transcript entry from queue through steer to
  dispatch. It no longer reads as delivered while it is still pending, and the
  second Enter the strip prompts for no longer paints a duplicate bubble.
- The Tasks rail panel no longer swallows the first keystroke of typed input:
  bare `y`/`Y` yank only when the work surface holds keyboard focus, so a
  message that starts with "yes" stays intact (#2000).
- `wait` results reach the parent intact. The parent-context summarizer
  projected every `agent` tool result through the sub-agent snapshot renderer,
  which replaced a wait envelope's `settled`, `still_running`, `timed_out`,
  `waited_ms`, and `note` with `unknown (agent) status=unknown`. Only
  snapshot-shaped results are summarized now.
- A sub-agent's final summary uses the same adaptive tool-result budget as
  every other tool result (`tool_result_max_bytes`, 12k floor, 2 MiB ceiling)
  instead of a hardcoded 12k/4k/4k copy that cut a 12,001-character report to
  8,000.
- The metrics line no longer carries a permanent `/help` hint. The route still
  appears until its binding has been used and then retires with the other
  footer hints, so the row stays quiet once help is learned.
- `request_user_input`'s description names when asking is the right move
  (ambiguous scope, an irreversible or expensive choice, a missing preference)
  and when it is not, so the model stops guessing at discoverable facts.
- `config.example.toml` states the real search default (keyless Firecrawl, not
  DuckDuckGo) and the preferred `CODEWHALE_SEARCH_*` environment names.
- Startup type-ahead is preserved whole, and a slash command interrupted by
  startup keystrokes is no longer re-read as prose and sent to the model
  (#5925).
- The model picker renders a large catalog without lag and supports per-column
  sort and mouse selection (#5975).
- Session metrics report effective request throughput from provider receipts
  instead of a live estimate divided by the whole turn, and cost stays honest
  when a route has no price reading (#5976, #5977).
- An offline-queue submit delivered as late raw keystrokes no longer wedges the
  composer behind stacked session notices (#5999).
- Fleet setup with a model filter that matches nothing renders a hint instead
  of panicking (#5953), and shortlist enrollment plus authoritative role pins
  are honored on dispatch (#5915).
- A mid-turn MCP catalog refresh keeps the tool pool deferred and the active
  set narrow (#5939).
- Computer Use on macOS verifies application activation before sending
  keystrokes and guards input by the frontmost app (#5927).
- Onboarding tests isolate `CODEWHALE_HOME`, so a fixture provider can no
  longer leak into the real setup state (#5932).
- Snapshot availability is retained with one warning per session, and a
  diverged engine session id is a visible notice rather than a log line
  (#5930).

### Changed

- How long Codewhale waits for a human is configurable. `[tools]
  user_input_timeout_seconds` governs the wait for an approval decision or a
  `request_user_input` answer; it was a hardcoded 300 seconds, which silently
  cancelled the work of anyone who stepped away mid-task. An explicit `0`
  waits indefinitely, the value is clamped to 24 hours, and omitting the key
  keeps the previous 300-second default. Documented in
  `docs/CONFIGURATION.md` ([#6003](https://github.com/codewhale-hq/Codewhale/issues/6003)).
- `docs/PROVIDERS.md` lists every beginner setup template, not the four it
  happened to mention when the page was written. Baseten, Groq, Cerebras and
  Command Code have shipped as supported OpenAI-compatible hosts for a while
  and appeared nowhere in the provider documentation, which reads from outside
  exactly like not supporting them. The page now carries the full table —
  host, default model and key env for each — and states the rule it follows:
  a plain Chat Completions backend is a template row, while `ProviderKind` is
  reserved for distinct wires. A test now fails if a shipped template is
  missing from that page.
- Reasoning capability for the Kimi coding routes and the qwen3.x Model Studio
  deep-thinking ids is catalog data now rather than hardcoded match arms, and
  `model_reasoning_capability` reports a model nothing knows about as unknown
  instead of silently not reasoning-capable. `model_supports_reasoning` keeps
  its `bool` shape for existing callers, where unknown still reads as false.
  The ids that have no cited source yet keep their literal arms (#6032).
- The website uses Shannon Sans with versioned local font assets and retained
  serif, monospace, and language fallbacks. Terminal fonts are unchanged.
- `codewhale metrics` reports recorded model requests and stream recovery
  separately from provider-reported token usage, with coverage for missing
  and duplicate receipts. Status messages and cumulative snapshots do not
  add requests or count tokens again.
- Runtime turn receipts retain the Engine's terminal model-request, stream-retry,
  and resume counters separately from displayed status and provider-reported
  usage. These counters do not count HTTP retries inside a provider client or
  establish provider billing.
- Initial tool definitions no longer repeat shell interpreter guidance and
  agent lifecycle/scope instructions in multiple description fields. Parameter
  schemas, approval rules and dispatch behavior are preserved. This reduces
  prompt schema size; it does not establish a provider billing regression.

- The built-in Computer Use plugin bundle is refreshed to the standalone
  plugin's 0.2.1 runtime (vendored from `Hmbown/codewhale-cu-plugin`
  at `724ad258`): the native macOS accessibility backend with an
  a11y-first pointer strategy (covered points are refused, previews are
  drawn), the permission-owning desktop-app socket transport, remote
  computers over ssh and HarmonyOS HDC with contained temp handling,
  truthful win32 PowerShell failure reporting, and the shared
  allow-listed request handler for the app socket and ssh agent.
  The bundle retains the hardening port from
  [standalone plugin PR #12](https://github.com/Hmbown/codewhale-cu-plugin/pull/12).
  Single left clicks on macOS element targets now revalidate and press
  the observed element directly, without substituting a point hit-test
  or raw-pointer fallback. Explicit event clicks retain the app-ownership
  guard; a sent press still requires visual verification. Background mode
  permits application-bound keys and accessibility actions while refusing
  shared-pointer gestures; it does not provide an isolated desktop. The
  embed list gained the five new runtime files, and a consistency test
  now pins the embed list to the vendored tree so the bundle cannot rot
  silently again. Because the bundle's content hash changes, Computer
  Use deactivates and asks for a fresh review after upgrading — that is
  the designed fail-closed path for a desktop-driving plugin. The
  current macOS source candidate also embeds the compiled native helper,
  so its bundled server can run directly without a separate Computer Use
  app or a compiler on the user's machine. Accessibility and Screen
  Recording permissions belong to the hosting app or terminal and remain
  user-controlled. The CLI's Computer Use server requires Node.js 20 or newer. These are source
  candidate changes; they do not establish published-package or platform
  qualification. See the [included plugin guide](crates/tui/plugins/computer-use/README.md)
  for platform requirements and limitations.
- `/statusline` drives the bottom chrome again. Since the 0.9.12 shell
  redesign the posture bar and the metrics line were built independently of
  `tui.status_items`, so every toggle in the picker except the balance fetch
  was decoration. Each remaining item now shows or hides exactly one thing:
  `model`, `context_percent`, `cost`, `balance`, `cache`, `tokens` and
  `session_metrics` are metrics-line segments, and `mode` is the posture
  bar's plan/act/operate chip. The `status`, `agents`, `reasoning_replay`,
  `prefix_stability`, `git_branch`, `last_tool_elapsed` and `rate_limit`
  items drove nothing and are retired; an existing `config.toml` still loads
  and those keys are ignored (#5950, #5962).
- The context reading is back on screen at every fullness. 0.9.12 painted
  `ctx NN%` only from 50% up, which left most of a session with no context
  signal at all; it now paints from 0% and keeps its warning colour from 80%
  up (#5950).
- A child agent parked because its parent's turn ended is shown as `parked`
  in the Agents panel, the sidebar and Agent Details, with `resume_from` /
  `cancel` as the recovery, instead of wearing the same "waiting for input"
  label as a child that asked a question. Parked work sorts below live and
  answerable work and no longer inflates the `blocked` chip; the receipts
  roster and the wire `state` gain `parked` (#5906, #5921).

- `codewhale account keys set|remove|list` no longer carry a hardcoded
  eight-provider list. Provider ids come from the control plane's public
  catalog (`GET /api/model-providers`), are validated locally against
  `^[a-z0-9][a-z0-9-]{0,63}$` before they reach a URL path, and `list` shows
  every catalog provider with its label and stored-key state. `--from-local`
  maps a catalog row onto the local runtime provider through the catalog's own
  `runtimeProvider` field, so a newly supported provider needs no CLI release.

- `/mcp` lists the servers that need a login first, as their own
  `Needs login` group above `Needs attention`, and opens with the cursor
  already on the first such row so the Enter the screen advertises runs
  `/mcp login <server>` straight away; translated in all 15 packs. A
  snapshot test pins the footer shape the chip landed with (`MCP · N
  connected · N ◆ auth required · N failed`) so an expired login never
  regresses into the failed count (#5926).

### Fixed

- Five of the load-flaky tests tracked in #5929 no longer depend on shared
  state or live local daemons. Background-hook capture tests wait for the
  capture file to hold bytes instead of merely existing (the shell's `>`
  redirection creates the file empty before `cat` writes, which read as
  `valid JSON: EOF` under load); the session-picker acceptance test drives
  the real picker over a private store instead of a process-global
  `CODEWHALE_HOME` redirect that concurrent tests could observe mid-flight;
  the DeepSeek-Anthropic translate test holds the test env barrier so its
  request-time and assertion-time `max_tokens` reads cannot straddle another
  test's `CODEWHALE_MAX_OUTPUT_TOKENS` override; the unit-test binary no
  longer probes a real local Ollama daemon (`127.0.0.1:11434`) from the
  fire-and-forget provider catalog refresh, whose merged tags could flip
  another test's live-snapshot assertions; and the tmux clipboard test's
  attach/OSC 52 wait bounds tolerate a fully loaded machine (3s -> 30s)
  without changing what they verify (#5929).
- The posture bar states how long the session has been working and how long
  the current turn has run, distinguishing actively working from waiting on
  a tool, a sub-agent or the operator; the 0.9.12 shell had dropped the overall
  working-time indicator from the place a glancing user checks (#5914).
- A background runtime turn whose own store record could not be read, parsed
  or written (`Failed to read turn …`, `Failed to read item …`) was only a log
  line. The runtime now publishes a `runtime.store_failure` event naming the
  file, the root cause and the next action (move the file aside, or check free
  space and permissions); the TUI shows it as a warning toast and a transcript
  line, the task timeline records it, and the runtime API streams it. A turn
  whose own record is unreadable or unwritable is reported as terminal, so its
  task fails at once instead of idling out (#5931).

- An MCP token refresh that fails to parse the provider's answer keeps the
  endpoint's receipt — status line, content type, and a 200-byte excerpt
  with every credential-shaped value (`access_token`, `refresh_token`,
  `client_secret`, `id_token`, bearer schemes) masked before the cut —
  instead of rmcp's bare `Failed to parse server response`, so a provider
  outage answering an HTML 502 reads differently from a parser defect, and
  the login remedy stays named (#5926; remedy wording landed in #5959).

### Added

- `POST /v1/threads/{id}/file-revert` restores exactly one file from the
  exact `tool:`/`pre-turn:` snapshot the client selected, checking the
  reviewed file hash before and after the mandatory safety snapshot. Literal
  file names, regular files only, thread trust and active-turn admission are
  enforced, and `patch-undo` no longer forks a conversation whose file
  rollback failed (#6111, thanks @gaord; engine half of
  HengQuWorld/CodeWhale-VSCode#3).
- Authenticated Runtime API workspace file suggestions reuse TUI `@file`
  matching and discovery, with bounded queries/results and workspace-contained
  relative paths only (`GET /v1/workspace/files/search`, #6095, #6120, thanks @wuisabel-gif; reported by @LmeSzinc). Shared discovery
  now honors disabled symlink following for AI-tool directory scan roots too.
- Serply is available as an opt-in `[search]` provider for the Web tool
  (`provider = "serply"`, key from `[search] api_key` or `SERPLY_API_KEY`).
  Preflight fails closed without a key; Firecrawl remains the default and
  existing configurations are unchanged (#6100, thanks @googio).
- Linux terminals: finishing a transcript or composer mouse selection copies
  the text to the PRIMARY selection without touching the regular clipboard, and
  middle-click inside the composer pastes PRIMARY at the pointer without
  submitting. Native X11 and Wayland data control are used through one bounded
  background worker; SSH sessions without a forwarded display keep their
  terminal's own selection behavior (#6116, thanks @dmt4).
- `codewhale sessions export <id-or-unique-prefix>` saves a `.tar.xz` archive
  with the durable record, portable session container, manifest and artifacts.
  Prefix exports preserve unfinished tool calls; confined reads reject linked
  artifact roots, and existing outputs require `--force`. Archives retain
  unredacted content; `/load` opens the extracted record without installing
  extracted artifacts (#6056, thanks @h3c-hexin and @asto18089).

- `deepseek-flash` (DeepSeek V4.1 Flash: 1M-token context,
  reasoning and tool calls) joins the catalog as DeepSeek's declared default,
  and the offline catalog seed matches it; the DeepSeek Pro listing no longer
  overstates the published price (#6025).
- DeepSeek's September 11 reversal is reflected in provider notices and cost
  estimates: V4 Pro remains available after September 14 at Pro rates. Explicit
  Pro selections remain unchanged; Flash remains the default (#6025, thanks @ronohara).
- Native plugin authoring guides now cover English and Chinese. The explicit
  offline converter supports selected portable Skills and static Streamable
  HTTP MCP declarations from OpenCode and DSH. Unsupported executable hooks,
  automatic OAuth and policy-bearing configurations are refused; generated
  bundles still require native installation, review and trust. Legacy SSE
  fallback is not reproduced (#5827, requested by @giancarlocp).

- Signed cloud model facts can refresh provider capabilities and prices while
  preserving verified cached data when a refresh fails. A dispatched request
  keeps its selected price snapshot so later catalog updates cannot change its
  recorded cost (#5752).
- Saved sessions preserve exact provider routes. Auxiliary model calls settle
  their usage once against the route and price snapshot that executed them,
  including recovery, rather than resolving a new price at completion
  (#5726, #5848).
- `[tui].posture_bar` and `[tui].metrics_line` accept `full`, `compact`, or
  `hidden`, also available through `/config`. Compact preserves the existing
  rows' essential fields; hidden returns their space to the transcript (#5973).
- Optional model-bound tool-output redaction opt-out, with two explicit startup
  confirmations and a receipt bound to the readable config contents and
  modification time. Unconfirmed requests keep masking enabled; routing and
  stored goal summaries remain redacted (#5982, thanks @SparkofSpike).

- The `rusty-alloc` cargo feature on `codewhale-tui` and `codewhale-cli`
  opts the binaries into the `rusty_alloc` global allocator (the mimalloc
  v2.4.5 architecture remade in pure Rust — no C compiler or build script
  on that path) instead of the default mimalloc. It is off by default and
  the default build is unchanged; build with
  `cargo build -p codewhale-tui --features rusty-alloc` (#5872).
- The `/theme` picker now discovers valid user-authored `custom:<name>`
  overlays, previews their colors, highlights the active overlay, and preserves
  it when the picker is opened and committed without navigation (#5901).
- Compaction has two standing knobs next to `[context]` in config.toml:
  `[compaction] summary_instructions` (appended to the summarizer prompt on
  every manual and automatic pass; `/compact <focus>` still composes after
  it) and `[compaction] retained_user_message_tokens` (default 20 000,
  clamped 2 000..=200 000) for the verbatim user-message budget. Both are
  absent by default and absent means the pre-existing behavior. The
  `/compact` receipt names the effective budget and whether operator
  instructions applied (#5956).
- `[tools] user_input_max_questions` (default 6, 1..=10) and
  `[tools] user_input_max_options` (default 4, 2..=10) replace the hard-coded
  `request_user_input` limits; the validator, the tool schema and its
  description read one value, spawned children inherit the parent's ceilings,
  and a rejected payload names the ceiling it hit and the key to raise (#5949).
- The slash menu shows a command's usage line and its subcommands as soon as
  a space is typed after the verb, filtered by what follows, so Tab completes
  `/workspace wor` to `/workspace worktrees`; `/help` states the focused
  command's usage in its detail slot (#5952).
- The three `/fleet` views (roster, live workers, saved teams) are one
  back-navigable stack: `Esc` in workers or saved teams returns to the roster
  with its cursor intact and still closes the window at the root or on direct
  entry; the `Esc` footer hint says `back` or `close` accordingly (#5954).
- `/fleet` presents its prioritized core (`members`, `setup`, `teams`,
  `workers`, `help`); every other verb stays dispatchable and is documented
  under explicit groups in `/fleet help`. The roster no longer shows the
  untouched built-in `general` alias next to `worker` (#5888).
- `codewhale` provider: account-backed model access over the provider keys a
  customer connected to their Codewhale account. One base URL
  (`https://api.codewhale.net/v1`, overridable with `CODEWHALE_API_BASE`;
  HTTPS required except on loopback), one `cwc_key_…` account API key with the
  `models:infer` scope (`CODEWHALE_API_KEY`), and a per-model wire chosen from
  the account's authenticated `GET /v1/models`: ids are `provider/model` and
  each row states `chat-completions` (`/v1/chat/completions`) or
  `anthropic-messages` (`/v1/messages`). Both protocols authenticate with
  `Authorization: Bearer`, never `x-api-key`. The key is read from
  `CODEWHALE_API_KEY`, the `codewhale` secret-store slot, or
  `[providers.codewhale] api_key` / `api_key_env`, and a missing key fails
  before any request instead of dispatching unauthenticated. If the catalog
  cannot be fetched the route falls back to three bootstrap ids and says so.
- `codewhale account api-keys create --scope` now accepts `models:infer`
  alongside `account:read` and `agent:run`, and an omitted `--scope` sends all
  three explicitly. `--use` saves the new secret as this machine's local
  `codewhale` provider credential in the same secret store `codewhale auth`
  uses; nothing is uploaded.
- `Git` grows a `commit_plan` action: a propose-only planner that splits the
  working tree into ordered atomic commits (#3999). It groups whole files —
  lock files ride with their manifest, tests ride with the source they name —
  orders the groups so a commit that defines a symbol lands before the commit
  that uses it, and refuses the whole plan when that dependency graph has a
  cycle. It reads `git diff HEAD` plus the untracked-file list and writes
  nothing: no `git add -N`, no `git apply --cached`, no `git commit`, so
  staging and committing stay with the ordinary `git add` / `git commit` shell
  path where the approval gate already applies. Thanks
  [@goransh-walia](https://github.com/goransh-walia) for the original
  implementation (PR #5870, fixes #3999).

### Contributors

- **[@LmeSzinc](https://github.com/LmeSzinc)** — requested Runtime API access to the TUI's fuzzy file search ([#6095](https://github.com/codewhale-hq/Codewhale/issues/6095)).
- **[@googio](https://github.com/googio)** — added the Serply web-search provider ([#6100](https://github.com/codewhale-hq/Codewhale/pull/6100)).
- **[@dmt4](https://github.com/dmt4)** — requested Linux copy-on-select and middle-click paste ([#6116](https://github.com/codewhale-hq/Codewhale/issues/6116)).
- **[@Gabriel-Degret](https://github.com/Gabriel-Degret)** — reported that saved agent profiles were silently ignored when spawning sub-agents ([#6117](https://github.com/codewhale-hq/Codewhale/issues/6117)).
- @nightt5879 — Gemini signature recovery guidance and transport regressions (#6081).
- @c020627 — Chinese documentation link repairs (#6080).
- @h3c-hexin and @asto18089 — GLM-5.3 reasoning controls and tool-gating/documentation fixes (#6051, #6052).
- @Hmbown — dependency updates (#6057) and the Gemini signature recovery report (#6048).
- **[@gaord](https://github.com/gaord)** — contributed the file-scoped restore endpoint and the trust-gated whole-tree rollback ([#6111](https://github.com/codewhale-hq/Codewhale/pull/6111)), Fleet schema inspection, role precedence and worker deliverable receipts, and linked the community VS Code frontend ([#5944](https://github.com/codewhale-hq/Codewhale/pull/5944), [#5945](https://github.com/codewhale-hq/Codewhale/pull/5945), [#5946](https://github.com/codewhale-hq/Codewhale/pull/5946), [#5992](https://github.com/codewhale-hq/Codewhale/pull/5992)).
- **[@goransh-walia](https://github.com/goransh-walia)** — contributed the propose-only commit-planning rework ([#5870](https://github.com/codewhale-hq/Codewhale/pull/5870)).
- **[@7jrxt42BxFZo4iAnN4CX](https://github.com/7jrxt42BxFZo4iAnN4CX)** — documented turn budgets and goal configuration, and reported gaps in command discovery, Fleet navigation, human waits, state hooks, history and provider routing ([#5996](https://github.com/codewhale-hq/Codewhale/pull/5996), [#5952](https://github.com/codewhale-hq/Codewhale/issues/5952), [#5954](https://github.com/codewhale-hq/Codewhale/issues/5954), [#6003](https://github.com/codewhale-hq/Codewhale/issues/6003), [#6004](https://github.com/codewhale-hq/Codewhale/issues/6004), [#6006](https://github.com/codewhale-hq/Codewhale/issues/6006), [#6007](https://github.com/codewhale-hq/Codewhale/issues/6007)).
- **[@SparkofSpike](https://github.com/SparkofSpike)** — contributed two-stage consent for opting out of model-bound credential redaction ([#5982](https://github.com/codewhale-hq/Codewhale/pull/5982)).
- **[@aboimpinto](https://github.com/aboimpinto)** — moved session lifecycle and session-control commands onto shared command contracts ([#5902](https://github.com/codewhale-hq/Codewhale/pull/5902), [#5951](https://github.com/codewhale-hq/Codewhale/pull/5951)).
- **[@EvanProgramming](https://github.com/EvanProgramming)** — reported Windows input and CRLF-write defects, and contributed CRLF preservation and an injectable Windows input runner ([#5908](https://github.com/codewhale-hq/Codewhale/issues/5908), [#5909](https://github.com/codewhale-hq/Codewhale/issues/5909), [#5910](https://github.com/codewhale-hq/Codewhale/pull/5910), [#5911](https://github.com/codewhale-hq/Codewhale/pull/5911), [#5912](https://github.com/codewhale-hq/Codewhale/pull/5912)).
- **[@wuisabel-gif](https://github.com/wuisabel-gif)** — exposed workspace file suggestions through the Runtime API ([#6120](https://github.com/codewhale-hq/Codewhale/pull/6120)) and added custom-theme discovery, preview and selection in the theme picker ([#5907](https://github.com/codewhale-hq/Codewhale/pull/5907)).
- **[@zhuowp](https://github.com/zhuowp)** — matched model-visible shell guidance to the interpreter selected for execution ([#5900](https://github.com/codewhale-hq/Codewhale/pull/5900)).
- **[@nsfoxer](https://github.com/nsfoxer)** — reported the multiline-paste regression and incomplete provider model lists ([#5981](https://github.com/codewhale-hq/Codewhale/issues/5981), [#6009](https://github.com/codewhale-hq/Codewhale/issues/6009)).
- **[@Nefelibata1024](https://github.com/Nefelibata1024)** — confirmed the multiline-paste regression's impact ([#5981](https://github.com/codewhale-hq/Codewhale/issues/5981)).
- **[@Gabriel-Degret](https://github.com/Gabriel-Degret)** — reported the loss of the allow_insecure_http provider setting ([#5991](https://github.com/codewhale-hq/Codewhale/issues/5991)).
- **[@Lujc0523](https://github.com/Lujc0523)** — reported the ACP initialize schema violation affecting strict IDE clients ([#5969](https://github.com/codewhale-hq/Codewhale/issues/5969)).
- **[@mo-vic](https://github.com/mo-vic)** — proposed storing evicted context on disk so it can be retrieved later ([#6008](https://github.com/codewhale-hq/Codewhale/issues/6008)).
- **[@giancarlocp](https://github.com/giancarlocp)** — requested a plugin authoring guide and OpenCode plugin conversion ([#5827](https://github.com/codewhale-hq/Codewhale/discussions/5827)).
- **[@hxfhd](https://github.com/hxfhd)** — supplied a Windows reproduction of a turn stopping before its stated next tool action ([#6010](https://github.com/codewhale-hq/Codewhale/discussions/6010)).

### Notes

- **DeepSeek V4 Pro continues after September 14.** The vendor reversed its
  earlier retirement notice. Codewhale preserves Pro selections and Pro pricing;
  `deepseek-flash` remains the default for new direct DeepSeek configurations.
- Upgrading from 0.9.12 with Computer Use trusted and enabled: the
  bundle's content hash changes with the 0.2.1 refresh, so the plugin
  deactivates and asks for a fresh review — that is the designed
  fail-closed path for a desktop-driving plugin. Re-trust it from the
  Plugins page.
- The multiline-paste fix restores v9.11 behavior on terminals that
  accept `EnableBracketedPaste` but deliver pastes as keystrokes
  (reported on Windows 11 / PowerShell). Verified at the input-contract
  level and in CI; a manual paste check on a real Windows terminal is
  still welcome — please comment on #5981 with your terminal if anything
  still misbehaves.

## [0.9.12] - 2026-09-03

Codewhale v0.9.12 puts computer use in the binary, opens two new routes —
Alibaba Model Studio through the data-driven provider table and Concentrate
as an opt-in BYOK Responses gateway — and adds cloud dispatch plus a
config-gated per-session control socket. The shell is the other half of the
release: a new launch card, the work surface docked under the composer, one
focus owner for Tab, tool cells that carry their own state, and `fleet` as
the public word for the live collective. The complete item-level change
record is retained below the categorized release highlights.

### Added

- Computer use ships with the binary. The `computer-use` plugin — 38 tools
  across macOS, Windows, Linux and HarmonyOS, accessibility-first observation
  with pixel fallback, screenshots, zoom, screen recording, and registered
  remote computers over ssh and hdc — is embedded in Codewhale and written to
  `$CODEWHALE_HOME/builtin-plugins` on first run, so every install channel
  carries it. It lists as `builtin · not-reviewed` and stays disabled until
  you review and enable it: shipping it is not consenting to it. The
  stdlib-Python computer-use server it replaces is gone.
- Alibaba Model Studio joins the data-driven provider table as an
  `openai-compatible` descriptor: international compatible-mode endpoint,
  `DASHSCOPE_API_KEY` credential, live `/v1/models` discovery. Qwen 3.8
  Flash and Qwen 3.8 Max arrive through the catalog authority — never a
  hard-coded id.
- Concentrate: first-class opt-in BYOK Responses gateway with live models
  discovery and typed SSE streaming (#5725).
- Cloud dispatch: remote runner offloads coding agent tasks to isolated
  cloud sandboxes with machine token auth and structured job tracking
  (#5701, #5712).
- Per-session control socket: config-gated `[control_socket]` table binds
  `<sessions-dir>/<session-id>/control.sock` per running session, exposing
  message, interrupt, relaunch, and status JSON-RPC verbs (#5533, #5831).

### Changed

- **Anonymous usage counting is on by default.** The 0.9.11 release asked
  first; 0.9.12 counts the same aggregate version/platform, session, feature
  and error totals unless you turn it off, and says so once at first launch
  (policy notice version 5, schema 3, `notice_version` replacing
  `consent_version`). Every recorded opt-out stays off: a durable
  `telemetry = false`, a decline recorded under the old opt-in notice,
  unreadable privacy state, and the `CODEWHALE_TELEMETRY=0` / `--telemetry
  false` kill switches. Showing the disclosure records only that it was
  shown, never an acceptance. `codewhale config set telemetry false` turns
  it off and wipes queued counts; `codewhale config set telemetry true`
  deliberately re-enables it. Nothing new is collected: no conversations,
  code, prompts, files, names, model content, credentials, or IP.

- The launch screen is our own card take: a thin top line
  `⑂ branch  path`; a centred bordered card with the whale mark,
  `Codewhale` + version, one announcement line only when it is true (the
  no-model warning, or MCP news), and the menu New worktree / Resume
  session / Changelog / Quit with their real chords right-aligned. Enter
  runs the highlighted entry, Up/Down move it, and typing goes straight to
  the composer. The card dissolves on the first keystroke or command
  (≤240 ms, instant under reduced motion) (#5826, #5801, #5815, #5286).
- The work surface sits under the composer by default, keeping history
  readable and leaving the stage unencumbered (#5809).
- Skills command shapes: FEAT-022 command shapes and retained-host
  validation (#5825, #5829).
- After the card dissolves, the working screen shows `⑂ branch  path` with
  `⋮ MCP n/m` on the right, the transcript starts with the
  `◆ session_start` receipt (naming the configured session-start hooks),
  and the composer's bottom rule carries `model (effort) · permission` —
  the route's one launch reading. The posture bar and metrics line appear
  only once a session exists.
- Vocabulary: `fleet` is the public term and `Pod` is retired from copy —
  roster, setup, detail, worker-runtime and managed-API messages now say
  Fleet (`/fleet` canonical, `/pod` alias). The workflow wire accepts the
  canonical role spellings (general/explore/planner/reviewer/implement/
  test/advisor) with the pre-rename ones kept as load-time aliases, and
  serializes canonical names.
- The Operate mode-picker hint is shortened to fit 80 columns.

- The footer always shows the permission posture; when only one chip
  fits, the permission chip outranks the mode word (#5796).
- Local Ollama: the header names a model only when the local catalog can
  serve it, and says `unknown` until it knows. The startup mark, web and
  app icon carry the new side-view prompt-eye whale (#5795).
- One focus owner: Tab and Shift+Tab work regardless of what is in the
  composer; Alt shortcuts survive mid-draft; Ctrl+Tab no longer cycles the
  mode by accident (#5798).
- Tool cells carry their own state: a running, failed or warned tool
  reads as such in the transcript itself, with per-entry rail dots and
  family-coloured glyphs (#5799).
- Web: docs hub with task search, shared empty/loading/error states, an
  offline-to-back-online banner, `/changelog` in every locale, and real
  404s with correct metadata (#5743).
- Web: the app's colours come from one file generated from the TUI whale
  palette; re-typing a colour by hand fails web CI (#5797).
- Web: a one-way ceiling on `isZh` branching outside the i18n spine —
  the count may only go down (#5805).
- An internal agent handoff doc was removed from the public tree and
  `.playwright-mcp/` is now ignored (#5800).
- First run paints the composer immediately: the Welcome/language/provider/
  trust gates no longer precede the first keystroke. Missing-key and
  workspace-trust recovery stay for returning users; language and provider
  remain in `/setup`.
- The canonical whale-tile mark propagates beyond web to the exact-raster
  surfaces that can carry it (#5738).
- Dead-code sweep: delete proven-unreferenced helpers (unused builders,
  wrappers, and leftover identifiers) and drop stale `#[allow(dead_code)]`
  where the item is production-called or test-exercised. No runtime behavior
  change (#5791, #5587).
- Remote-control recovery gives every fresh pre-dispatch attempt a new lease
  generation while preserving that generation across its typed start (#5605).

- Public roster language is Pod. `/pod` is the customer surface; fleet remains
  the internal wire, storage, and migration name (#5776).

- Compaction replacement history keeps a bounded last user round (assistant +
  tool results) instead of dropping them behind a summary. `/context` names
  the compaction path and `/anchor` survival. Failed compact still does not
  replace live history (#4394).
- Provider catalogs: compatible hosts (Baseten, Groq, Cerebras, SenseNova,
  Command Code) no longer compile a frozen model roster. Descriptors name the
  wire, URL, and env; live `GET /v1/models` and a Codewhale-owned catalog
  layer are the offering list. Command Code is a catalog/descriptor row, not
  a `ProviderKind`. Catalog presence is not an availability, entitlement, or
  provider-acceptance claim (#5783).

- Provider selection no longer probes or adopts an external CLI credential on
  ordinary picker use. Reuse requires an explicit "Use external CLI credentials"
  choice, exact-path confirmation, and Codewhale-owned revoke (#5772).

- TUI: startup no longer presents an approximate ASCII or block-glyph whale as
  the product mark. It keeps the direct Tideline prompt while exact-raster
  surfaces remain responsible for the canonical asset.

- TUI: the active-session composer paints the same three-cell `[↑]` send
  target as Startup and clicks it through the existing Enter submit
  dispatcher (#5771). Compact/quiet composers still omit the control.

- TUI/CLI: Pod is the public roster surface. User-facing Fleet wording
  moves to Pod; durable receipt keys stay compatible (#5776).

### Contributors

- **hexin ([@h3c-hexin](https://github.com/h3c-hexin))** — provider-native web
  search across four routes (#5682, #5683, #5685, #5687), authoritative
  edit-last-turn boundaries (#5621), Kimi Code k3-256k (#5622),
  post-compaction input-token reporting (#5623), and preserving the scheduled
  model selection in automations (#5650).
- **秋月凉梦 ([@qiuYliangM](https://github.com/qiuYliangM))** — co-authored the
  edit-last-turn boundary fix (#5621), Kimi Code k3-256k support (#5622), and
  post-compaction input-token reporting (#5623).
- **Isabel Wu ([@wuisabel-gif](https://github.com/wuisabel-gif))** — live
  session token totals (#5624), persisted context-pressure warnings (#5629),
  discoverable Fleet roster editing (#5604), the capability-gated cursor
  accent (#5599), and `/copy` for the latest completed response (#5692).
- **Paulo Aboim Pinto ([@aboimpinto](https://github.com/aboimpinto))** —
  Windows verbatim-path operands preserved through POSIX word splitting
  (#5610), the plugins group moved onto the command shapes (#5657), FEAT-022
  skills command shapes with retained-host validation (#5825), and FEAT-020
  plugin command shapes re-landed on main (#5865).
- **Alex Musichen ([@musichen](https://github.com/musichen))** — a stable
  DeepSeek heading in the configured-view model picker, keeping every official
  catalog model for the active provider visible (#5689).
- **[@gaord](https://github.com/gaord)** — the `GET /v1/fleet/profiles`
  runtime API endpoint, reusing the FleetManager validation path (#5688).
- **Sh1Zuku ([@SparkofSpike](https://github.com/SparkofSpike))** — corrected
  English documentation inaccuracies and the first zh_hans translations for
  the Tier-2 docs (#5613).
- **[@M-Maciej](https://github.com/M-Maciej)** — goal continuation cadence
  (#5591) and the per-session control socket (#5533, #5831).
- **Serephus ([@serephus](https://github.com/serephus))** — nixpkgs update
  (#5669).
- **[@whp233](https://github.com/whp233)** — `wire = responses|anthropic` for
  openai-compatible custom routes and opencode-zen muse-spark (#5716, landed
  as #5719).
- **Gabriel Degret ([@Gabriel-Degret](https://github.com/Gabriel-Degret))** —
  found the reasoning-only retry gap and built the first fix; landed as the
  `[reasoning_only]` retry ceiling with a request-scoped nudge (#5867).
- **[@huangxianzhan](https://github.com/huangxianzhan)** — the
  `x-opencode-session` header for OpenCode Go and Zen gateways (#5868).
- **[@zhuowp](https://github.com/zhuowp)** — task origin preserved in job
  snapshots (#5869).
- **AdityaG ([@AdityaVG13](https://github.com/AdityaVG13))** — a ten-commit
  performance pass: a zero-copy LaTeX fast path for streaming render,
  single-pass token accounting on the per-turn pressure paths, memoized
  provider resolution in the catalog cutline, parsing the bundled and
  on-disk models.dev catalogs once per process (interactive boot -70%),
  adaptive poll cadence for foreground shell completion, and worker caps
  across the read-only diagnostic family.
- **Nightt ([@nightt5879](https://github.com/nightt5879))** — isolated remote
  recovery lease generations (#5790).
- **[@yiheng-kkk](https://github.com/yiheng-kkk)** — replaced stale todo
  transcript snapshots so a rewritten todo list renders its current tasks
  (#5871, #5873).
- **[@Lfanxing](https://github.com/Lfanxing)** — Moonshot routes now degrade
  incompatible tool definitions per request instead of failing the turn.
- **WissssleyL ([@Lstarsky0](https://github.com/Lstarsky0))** — moved
  `docs/subagents` and `docs/mcp` onto the dictionary spine (#5337), with the
  metaTitle probe that keeps them there.

Reports and reproductions that shaped this release:

- **[@slowly247](https://github.com/slowly247)** — reported the Ollama input
  budget collapsing to 1,024 tokens on 32K local models (#5820).
- **[@ronohara](https://github.com/ronohara)** — reported the engine stopping
  after recoverable network errors, with the reproduction that pinned the
  discarded approval (#5769), and surfaced DeepSeek's model-service notices and the subsequent reversal
  retaining V4 Pro (#6025).
- **[@Lujc0523](https://github.com/Lujc0523)** — asked for ACP session
  configuration of mode and model (#5863).
- **[@senka9h](https://github.com/senka9h)** — reported that `serve --acp`
  lacked `session/list` and `session/load` (#5864).

### Added

- Native ChatGPT sign-in for the `openai-codex` route: `codewhale auth
  chatgpt` opens a browser PKCE flow and stores refreshable tokens in
  Codewhale-owned credentials — no Codex CLI install required.
  `/auth chatgpt-revoke` clears them off the event loop (#5784, #5778).
- MCP servers and plugins can be connected self-serve from the session: a
  unified auth flow with rotation-safe token handling, a spoken authorization
  URL, and catalog refresh when stored credentials stop working (#5747).
- `/operate` reads match the landed CWC `OperateRecord` contract: fetching an
  absent record returns a truthful not-found view instead of a fabricated
  operation, and an empty evidence path is rejected rather than resolving to
  the workspace directory (#5703).
- TUI: scheduled automations project into the top strip
  (`⏱ N scheduled · M running`, compact `⏱ N·M`) with typed
  `HistoryCell::Automation` receipts when a run this session watched settle.
  `/automation` acknowledges failures. The merged footer does not carry the
  work fact (#5748).
- The app-server can listen on a unix domain socket and advertise a
  `daemon/attach` handshake, so a local client can attach to an already-running
  engine instead of spawning its own. The socket is created with
  owner-only permissions and stale sockets are reclaimed on start. Non-unix
  hosts return a typed unsupported-platform refusal; the Windows named-pipe
  endpoint is named but not yet implemented (#5749).
- The engine's internal `Op`/`Event` types and the wire protocol's `Op`/
  `EventMsg` now carry a compile-enforced twin for every variant: adding an
  engine variant without a protocol counterpart fails the build instead of
  drifting silently. Internal durability work — no user-visible surface
  change yet (#5751).
- Machine tokens: with `CODEWHALE_API_KEY` set, the CLI authenticates as the
  Codewhale account with no local session file and no browser — the CI
  authentication path, with a typed token shape and redaction (#5721).
- Compaction publishes a structured survival contract for session-tree
  journal entry types (`crates/tui/src/compaction/SURVIVAL_CONTRACT.md`) and
  fails closed when the last user round, tool results, `/anchor` text, or
  checkpoint receipt would vanish (#4394, #5782).
- Internal: `codewhale-config` gains `RouteAuthoritySnapshot`, one immutable
  authority that owns a compiled provider catalog together with the route
  resolver projected from it, so a picker, a readiness view, and an execution
  path can no longer resolve against different catalog snapshots without a
  type-level signal. Resolution still goes through the sole resolver; the
  returned receipt distinguishes an exact catalog row, a custom-endpoint route
  whose provider facts are deliberately not reused, and an allowed
  pass-through route with no catalog row. All state is secret-free. No call
  site changed and no user-visible behaviour changed yet (#5766).

- Computer session records now count only time a provider actually accepted the
  session as active, at per-second granularity. Idle, queued, stopped, and
  teardown time are excluded, and a session whose allocation does not match a
  standard profile is refused rather than recorded approximately. Covered by
  hermetic fixtures; no live provider call and no deploy (#5781).

- Website: the public site moves to the Tideline deep-ocean design language
  (dark by default with an opt-in light documentation sheet, palette grounded
  in the TUI's WHALE_* tokens) and the new whale brand mark across the favicon,
  app icons, web manifest, nav wordmark, and social card (#5573).

- Add `codewhale dispatch` / `/dispatch` so a local session can propose a
  Codewhale cloud agent against an explicit `github`, `cnb`, or `gitee` remote.
  Confirmation is required; missing credentials fail closed; cloud jobs share
  the existing `/jobs` surface as `kind=cloud`. See
  [DAYTONA_CLOUD_DISPATCH.md](docs/DAYTONA_CLOUD_DISPATCH.md).
- `/login` reports the Codewhale account session and provider-key next
  steps. The internal cloud-agent credential is not user surface: there is
  no `auth set-slot`/`auth clear-slot` command, no hint, and no completion
  entry for it — signing in with `codewhale login` is the only door.
- Add the Tideline component family from the ratatui translation spec
  (#5698's screens, riding the #5699 work-strip layout): hero startup
  surface with quick actions and option strip, notifications inbox, merged
  footer band, pod ledger, receipt
  stream, theme list with motion toggles, live preview, settings rail,
  and the left rail — each a standalone render module pinned by 28 new
  byte-exact golden buffers. Frame wiring follows the Tideline acceptance
  gate; `NO_COLOR` is now honored by palette depth detection.
- Route Contract Phase 1: `RouteResolver` is the runtime path for
  `resolve_runtime_options`; `codewhale providers export --json` ships the
  owned descriptor catalog; CLI `--provider` accepts any catalog route id
  (the closed `ProviderArg` enum is deleted). Catalog layers are
  bundled → models.dev → provider `/v1/models` → config.toml → user, with
  policy DENY last and never overridden.
- Add provider-native web search for documented Xiaomi MiMo 2.5 Pro and 2.5
  chat routes while keeping neighboring models and custom gateways fail-closed.
- Add structured provider-native web search for exact Z.AI global and Zhipu
  China general API routes, using each site's documented search engine value.
  Existing `open.bigmodel.cn` configurations now share Z.AI's official model
  namespace and credential scope; unknown model IDs still pass through.
- Add provider-native web search for documented Qwen models on ModelStudio
  Token Plan's Responses Harness, without enabling Coding Plan or Anthropic
  routes.
- Added `/copy` to place the latest completed assistant response on the
  clipboard without copying tools, system messages, hidden reasoning, or
  active partial output (#5668).
- Add provider-native web search for documented DeepSeek V4 routes through the
  Responses API, with fail-closed capability gating for compatible custom
  endpoints.
- Add provider-native search for exact Moonshot K3 Formula, legacy K2.6
  built-in search, and Kimi Code membership `/search` routes. Treat the exact
  Moonshot China endpoint as a first-party direct route.
- Z.ai `GLM-5.3-Flash` and OpenRouter `z-ai/glm-5.3-flash` are first-class
  picker rows (`/model GLM-5.3-Flash`). Flash is the faster/explore sibling
  of `GLM-5.3`; the Z.ai default stays `GLM-5.3`. List price is $0.15/$0.50
  per 1M (durable; the 50% promo through 2026-09-09 is not the catalog row).
- Baseten, Groq, and Cerebras are bundled OpenAI-compatible setup templates
  (`[providers.<id>] kind = "openai-compatible"`), not new `ProviderKind`
  variants. `/provider` fills URL, model, and env from one catalog row.
- MCP manager copy now names the server, the failure, and one recovery
  command (`The X MCP server requires OAuth reauthentication. Run /mcp login X`).
- Settings Advanced exposes clickable MCP Connect, Reconnect, and Diagnose
  actions, while Extensions and Problems route recovery through the existing
  `/mcp login`, `/mcp reload`, `/mcp validate`, and `/plugin validate` commands
  (#5643, #5655).
- Plugin prompt matching (#5579): sending a task can toast the next review
  step when the prompt strongly matches an installed-but-idle plugin or a
  marketplace catalog you added (for example a Supabase prompt suggesting
  `/plugin trust supabase`). A live composer CTA offers the same review
  command while you type, matching turns append a bounded
  `<recommended_plugins>` user block, and `request_plugin_install` surfaces
  review without installing. `/plugin suggest` now ranks manifest keywords and
  catalog candidates, never auto-installs, and on-disk plugin changes also
  nudge `/plugin reload` between turns.


- Added `/import-claude` (#5557): reads `~/.claude.json` and
  `~/.claude/settings.json` read-only and renders an explicit, reviewable
  migration plan plus a written report. MCP servers route through the
  existing `/mcp import <name> --approve` consent flow, allowlisted env keys
  become an unapplied portable bundle for `codewhale config import`, and
  permissions/hooks map to manual follow-ups; secret-shaped values are named
  but never echoed or imported.
- Added the managed Chat relay: account-owned Chat commands now execute on the
  native runtime thread engine through a new `runtime_chat_relay` module
  instead of a second execution path. Each Chat thread is a dedicated,
  isolated runtime thread with an empty model-visible tool allowlist, a
  chat-only system prompt, and no workspace, memory, skill, credential, or
  local-path context; the active interactive TUI thread is never reused. The
  relay keeps one durable state file per scope behind a session-wide owner
  lock, binds a saved session permanently to its first remote target, replays
  exact duplicate commands from retained results instead of starting a second
  inference turn, terminalizes orphaned reservations on restart, and rejects
  (never queues into) a busy local Work turn with an immediate retryable
  result. Stop commands require the exact run and turn identity, and a worker
  aborts on any account or target mismatch during token refresh.

- Added a verified Omarchy/AUR packaging path: `packaging/aur` now carries a
  `PKGBUILD` template, `.SRCINFO` renderer and tests, release-candidate
  render step, and docs; the live AUR compatibility alias `codewhale-tui ->
  codewhale` is preserved, AUR dependencies match the live package, and the
  self-updater refuses to fight an Omarchy/package-manager installation.
- Added a Fleet run-wide cost/token usage ceiling (R6, #5567): an accumulator
  plus admission gate and alert bound a whole run's spend across workers.
- Added the real provider cache hit rate to `/context` (C3, DSH #3): the
  token-weighted provider-reported rate from the same telemetry `/cache`
  aggregates, plus an honest "no cache telemetry yet" state when nothing is
  recorded.
- Added per-step cost movement: `TurnUsage` receipts are priced as they land
  so the live cost surface moves during long agentic turns instead of only at
  `TurnComplete` (#5578), and the footer now honestly shows `cost: unknown`
  when nothing can be priced instead of hiding the line.
- Added the underwater session surface: the ambient water reads session state
  from across the room, its animation shape follows live agent activity, and
  attention tints are steady (no breathing) with a distinct reading treatment
  and no mid-water seam on tall windows.
- Added `@path:START-END` ranged line mentions (#5550, picker half to follow),
  a predictable last-copy backup file for clipboard exports with the path
  named when the clipboard fails (#5555), `wait` on multiple background shell
  tasks with `until=any|all` (#5549, named-kill half to follow), and composer
  double-click word / triple-click line selection.
- Added workflow parallel-`schema` slot partial success (#5583): a slot that
  produces a schema-valid partial result no longer fails the whole parallel
  branch.
- Added plugin load-failure startup hints (#5579) and OpenRouter app
  attribution headers on outbound requests.
- Added `codewhale doctor --fix` (with `--yes` for non-interactive consent):
  the doctor now computes a concrete repair plan — delete stale `.tmp*`
  leftovers from interrupted atomic writes, tighten secret-store file
  permissions to `0600`, disable structurally broken (Error-status) MCP
  entries through the atomic MCP save path, and scaffold missing user-global
  `skills`/`tools`/`plugins` directories — shows it, and applies it only after
  explicit consent. Every action is narrowly scoped and idempotent; JSON and
  context-JSON modes stay read-only and conflict with `--fix` (#5552, v1).
- Added `/context` reporting of the real provider prompt-cache hit rate (C3)
  alongside token pressure.

### Changed

- Provider-native web search now applies domain constraints before accepting an
  attempt, discards generated answers when returned citations violate those
  constraints, and preserves the caller's configured/local timeout as an
  independent fallback budget (#5681).
- Idle session metrics omit zero facts (`0 turns`, `LLM 0s`) until the
  runtime has evidence. Working chrome says `in the current` instead of a
  generic `working`.
- Deleted nine uncompiled `runtime_contract/` staging files. Live contracts
  remain `model.rs` and `termination.rs`.

- The first #5587 dead-code sweep converts audited test-only helpers to
  `#[cfg(test)]`, keeping production builds free of test-only APIs without
  changing runtime behavior.
- `/plugin reload` is now discoverable when on-disk plugin bundles change: the
  next send and `/plugin list` nudge once with `Run /plugin reload to apply`
  instead of silently keeping the stale catalog (#5579). Trust is unchanged;
  this does not auto-reload.
- Context-pressure warnings and critical alerts now remain visible in sticky UI
  status until compaction or explicit dismissal, instead of disappearing into
  scrolling turn metadata (#5620).
- The Runtime thread store defaults to a per-session root
  (`$CODEWHALE_HOME/sessions/<id>/runtime`) so multiple Codewhale processes on
  one machine no longer share one owner lock (#5630). The exclusive lock is
  unchanged; `CODEWHALE_RUNTIME_DIR` still selects a shared root when that is
  intended.
- Session token totals now include display-only per-model-call deltas while a
  turn is running, including input/output and cache-class counters; the
  authoritative `TurnComplete` totals still reconcile exactly once (#5581).
- Transcript focus now exposes per-block actions: `y` copies content, `Y`
  copies the rendered metadata view, Enter opens a fullscreen block pager, and
  `r` opens raw detail; the existing Tasks rail shortcuts remain unchanged
  (#5551).
- Provider neutrality (#5588): model resolution of omitted/aliased models is
  now provider-relative, OpenAI-native defaults no longer route through
  another provider's table, CLI credentials stay provider-scoped, and NVIDIA
  credentials no longer leak into the DeepSeek keychain. Neutrality test
  matrices exercise several providers instead of standing in with one.
- The workflow engine module was decomposed out of its 3k-line mega-file into
  `journal`, `usage`, and `report` modules plus a module directory (#5586
  slices 1a/B/C/D), a semantic-free move verified by normalized-content hash.
- Compaction refusals are now always named (#5577): silent holds under context
  pressure are gone, the context meter honors the same provider-billed prompt
  the trigger uses (T1), and prune outcomes are projected without cloning the
  transcript.
- Step budgets now end honestly: an ~80% soft landing nudges the model to
  write its final report, and exhaustion grants exactly one bounded
  report-on-exhaustion turn instead of dying silently (A1/A2).
- Contributor credit: recognized agent contributors (e.g. `Codewhale Agent`)
  may now carry `Co-authored-by` trailers; unknown bot/tool trailers are
  still rejected by the credit gate.

### Fixed

- Read-only Fleet workers no longer send `"action": {"enum": null}` in their
  projected `bash` schema. The read-only projection probed the action enum
  with a mutating index, which auto-vivified the key on schemas that have no
  action property, and strict OpenAI-compatible validators then rejected the
  whole request (`null is not of type "array"`). The probe is non-mutating
  now, in both the read-only projection and the `Run` arm next to it, and a
  regression test walks the whole projected catalog for nulls
  (#5944, thanks @gaord).
- Fast typing no longer corrupts the composer. The paste-burst heuristic ran
  on every session until a real bracketed paste arrived, holding, buffering,
  retro-grabbing, and absorbing Enter on timing guesses; it is now
  fallback-only (gated off when the terminal provides bracketed paste), the
  retro-grab is deleted, and Enter on held command text flushes and submits.
- Ctrl+C works on the pre-session launch menu and speaks everywhere: the
  first press arms the two-second exit window with a visible localized
  "Press Ctrl+C again to quit" hint (previously silent), the second exits.
  The worktree name input keeps Ctrl+C as cancel-input.
- Fresh interactive sessions no longer leave a phantom one-message duplicate
  behind. The TUI claimed one session id (Runtime store lock, turn-start crash
  checkpoint) while the engine minted a second one; the first `SessionUpdated`
  re-keyed the App, the completion commit cleared only the engine id's
  checkpoint, and `codewhale --continue` later "recovered" the orphaned
  checkpoint as a duplicate session instead of the real one. The engine now
  adopts the host-owned id at spawn (`EngineConfig::session_id`) and `/clear`
  mints the next id in the App like `/new`. A non-TTY `--continue` no longer
  promotes and consumes the crash checkpoint before failing the terminal
  check, and the root `codewhale --resume <id>` / `--session-id <id>` flags
  documented in the operations runbook now parse instead of being swallowed
  as a prompt.
- Website: `/signin`, `/signup`, and `/auth/callback` are locale-aware public
  routes instead of localized 404s. Sign-in and create-account send the person
  to the CWC app; OAuth callbacks hop to `app.codewhale.net` with the query
  intact; `/login` and `/register` are aliases. Local CLI use is not presented
  as requiring an account (#5767).
- The sandbox read deny-list matches a rule's resolved path as well as its
  literal spelling. On macOS `/etc` and `/var` are symlinks into `/private`,
  so a read of `/private/etc/sudoers` walked around the `/etc/sudoers` rule,
  and a rule written against a symlinked directory never fired for the real
  path that `canonicalize` and the process cwd hand back.
- Background shells are first-class work-strip rows (`▾ Shells N`) you can
  open, watch, and cancel by the `shell_*` id on the row. `/jobs cancel all`
  cancels running shells; it no longer looks up a task named `all`. The
  composer hourglass crumb no longer stands in for a shell surface.
- `codewhale logout` and `/logout` now clear the Codewhale account session
  and the Daytona secret slot, not only provider API keys. The TUI crate's
  leftover `login --api-key` path no longer claims to save a key.
- Account sessions no longer read the macOS Keychain. Unsigned or rebuilt
  `codewhale` binaries were a new Keychain ACL principal every time, so
  `codewhale web` and the TUI popped a password dialog on start. Sessions
  now use `~/.codewhale/secrets/secrets.json` (mode 0600), the same store
  as provider keys. Extracted from the Keychain-retirement half of #5632.
- Hardened the dispatcher-side config parse the same way: `ConfigStore`
  loads and project-config parsing now deserialize `ConfigToml` on a
  dedicated 16 MiB-stack thread (the guided-setup save path could overflow
  a 2 MiB worker stack the same way the TUI's `ConfigFile` parse did), and
  the #5585 setup-confirm toast test runs its runtime on an equally sized
  thread instead of overflowing the default libtest stack.
- Fixed detached interactive agents reporting worker usage after the parent
  turn ends with the usage missing from the session/live `/cost` total
  (#5597): interactive turns acquire an owner-scoped runtime usage lease,
  late usage enters the session cost pool without reopening the sealed
  mailbox, and worker/session/reload accounting share one hashed response
  identity so retried deliveries stay exactly-once.
- Fixed the sub-agent fiasco class: in-workspace absolute `git -C` no longer
  trips the read-only child shell gate with a coherent bounded gate (#5595),
  turn end parks turn-owned children resumably instead of silently cancelling
  them (#5596), stale write-claims are released by liveness with coordinate
  release (#5562), and the verifier role description matches its real
  surface (#5562).
- Fixed workflow responseSchema failure handling (#5583): bounded repair with
  typed receipts (kind + attempt), raw-output receipts persisted as artifacts
  that survive reload, and failures surfaced instead of null success (#5528).
  Degraded owner snapshots no longer project as ordinary Completed runs
  (#5582), typed task error kinds enable fail-fast parallel/pipeline (R9), and
  `/workflow confirm` finds the draft despite interleaved messages.
- Fixed the DeepSeek session that never auto-compacted at 842k/1M (#5577): the
  exact `billed_842k_on_a_1m_window_compacts_despite_a_small_estimate`
  regression pins the trigger.
- Fixed sandbox escapes and authority gaps: workspace-write tools resolve
  hard-linked files before writing (S2, #5569), an opt-in read deny-list
  bounds full-disk reads in any posture (S1, #5568), and session grants match
  the command family instead of widening the whole tool (R2).
- Fixed provider-transport robustness: non-streaming HTTP requests are bounded
  by a read timeout (R4), and Chat-Completions mid-stream error frames surface
  instead of hanging (R3). MCP OAuth expiry now reacts to 401/403 with a named
  recovery path and login hint instead of looking like a broken server (T4,
  #5572).
- Fixed Fleet lifecycle gaps: detached workers are reaped when their manager
  dies (R7) and the per-task wall-clock timeout is enforced (R5); the local
  Fleet host compiles on non-Unix targets; detached schema repair stays within
  the runtime budget.
- Fixed prompt-cache correctness: the tool catalog is fingerprinted in
  provider wire order (C1), prefix changes between requests are always
  declared (C5) — including the newly named mid-turn `change:tool_surface`
  reasons for deferred-tool admission, tool-search activation, and runtime MCP
  tool arrival — and a reasoning-only response stopped at the output limit now
  fails the turn honestly instead of re-issuing a request that can only
  reproduce the stop.
- Fixed docs/public-surface drift: REBRAND.md no longer presents
  `api.deepseeki.com` as a China fallback (#5564), and the web facts/tool
  counts match the repository.

- Heavy pull requests now run the real Linux workspace nextest, doctest, and
  lockfile lanes directly on GitHub Actions instead of reporting a green
  placeholder while waiting for a branch-specific CNB mirror (#5547).
- Fleet roster members in a selected Fleet now expose a visible edit affordance
  and a direct `m` model-picker shortcut, while the coordinator row remains
  read-only (#5604, covers #5589).
- The context inspector now attributes bounded tool-schema cost to the built-in
  catalog and each discovered MCP server without changing prompt assembly or
  cache behavior (#5553).
- The goal-continuation quiet period (`[goal] continuation_delay_seconds`,
  added in #5508) now applies on every dispatch path. Previously the
  within-turn dispatch hook fired the next continuation prompt immediately
  whenever a model step ended with the goal still active, so CLI-resumed and
  host-managed sessions never observed the configured delay (measured
  end-to-start gaps of ~9 s with a 300 s delay configured). The wait now
  runs unconditionally inside `goal_continuation_message_if_needed`,
  remains cancellable, and pause/clear/terminal `update_goal` calls still
  cancel a pending pass (#5534).
- Two unit tests no longer depend on process-global environment state that
  sibling tests mutate concurrently.
  `route_budget::tests::v4_trigger_uses_window_percent_when_it_fits_spendable_input`
  asserted no-override output-budget values while reading
  `CODEWHALE_MAX_OUTPUT_TOKENS` / `DEEPSEEK_MAX_OUTPUT_TOKENS` without
  holding `lock_test_env()`, so a concurrent writer could flip the value
  mid-assertion (the order-dependent full-suite flake).
  `prompts::tests::system_prompt_prefix_never_leaks_private_content` read the
  real home via `HOME`/`USERPROFILE`, so a machine with
  `~/.codewhale/instructions.md` leaked its absolute path into the prompt and
  failed the no-private-paths assertion unless a sibling's temporary `HOME`
  guard happened to be live. Both tests now hold the env barrier and pin the
  variables (the route-budget test removes the overrides; the prompts test
  points `HOME`/`USERPROFILE` at a scratch dir). Assertions unchanged.

- TUI sessions now apply a subtle OSC 12 cursor accent only on explicitly
  supported terminals and restore the terminal default through normal, panic,
  and signal cleanup paths (#5554).

## [0.9.11] - 2026-08-22

Codewhale v0.9.11 tightens the long-running agent loop, makes workflow
failures visible instead of successful-looking, adds an experimental
vision-capable DeepSeek route, and prepares reproducible Codewhale-versus-Pi
evaluation without publishing a result before a real run. The complete
item-level change record is retained below the categorized release highlights.

### Added

- Added first-party `deepseek-v4-flash-vision-exp` discovery and selection for
  DeepSeek, including the `flash-vision` alias, bundled offline metadata,
  registry and picker entries, and image-input capability on the chat route.
  Context and output limits inherit from V4 Flash until DeepSeek publishes
  distinct values; pricing remains unknown rather than guessed.
- Added a provider-controlled Codewhale-versus-Pi parity harness with three
  hermetic coding tasks, route and reasoning-effort receipts, doctor/dry-run
  modes, and bounded result artifacts. The repository ships the harness, not a
  benchmark verdict; comparable real runs remain an acceptance gate.
- Added portable, secret-free config export/import with a reviewable plan,
  explicit headless consent, backup and rollback, and idempotent re-import.
- Added bounded multi-file diagnostics through the existing model-facing `lsp`
  tool without increasing the tool-catalog count. Thanks to **Isabel Wu
  ([@wuisabel-gif](https://github.com/wuisabel-gif))** for PR #5524.
- Added portable presentation, media-attachment, and operation-digest facets to
  the command contract, then moved all seven utility handlers onto the
  contract-backed dispatch path. Thanks to **Paulo Aboim Pinto
  ([@aboimpinto](https://github.com/aboimpinto))** for PR #5525.

### Changed

- Sub-agent, Fleet-worker, workflow-task, and thread-runtime model turns no
  longer inherit a hidden role-based step ceiling. An omitted or zero
  `max_steps` is unbounded; a positive user/config value remains an explicit
  cap and is still clamped to the runtime safety ceiling. Wall-clock, provider,
  heartbeat, cancellation, and admission safeguards are unchanged.
- `/rc` now mirrors one shared session rather than transferring terminal
  ownership: local and web prompts remain available while idle, approvals use
  first-decision-wins semantics, and transport/integrity failures remain
  fail-closed.
- The terminal status rows around the composer are now two stable bands:
  `provider · model · thinking level` is the persistent identity row below
  the composer in every phase, and a separate activity row above the
  composer carries the live phase, notices, and cost/metrics. Sending a
  prompt no longer relocates the route identity above the composer, and
  neither row ever duplicates it.
- The embedded local Web client now uses the current CWC Ocean hierarchy and
  readable control sizing, follows the shared Enter/Shift+Enter composer
  grammar, and chooses a provider plus model per new thread without mutating
  Runtime defaults. Exact image-input capability is labelled honestly; a
  vision-capable route does not imply that browser attachments exist.
- The runtime now has one authoritative model-turn loop. The placeholder
  `crates/core` engine tree is gone, while the active TUI loop and its extracted
  tool-call stages retain existing policy, hook, cancellation, and budget
  behavior. Thanks to **Sun Zhenyuan
  ([@bistack](https://github.com/bistack))** for PR #5523.

### Fixed

- Chat Completions streams now require terminal proof from `[DONE]` or a
  non-empty `finish_reason`. Protocol-only frames no longer count as answer
  content or time-to-first-token, and a provider continuation that ends after
  tool results with no answer or tool call fails durably instead of producing
  a false `Completed` receipt.
- A selected v2 Fleet now drives one bounded, deterministic Agent roster across
  terminal and runtime surfaces. Fleet operator/member/explicit-route
  precedence, resolved member identity, and exact `vision` requirement
  admission now fail visibly instead of silently falling back, first-matching,
  or rerouting.
- A workflow whose `task()` dispatch was rejected no longer loses that failure
  inside a `parallel()` null slot or presents a successful-looking run. Rejected
  dispatches now fail the run, persist as typed bounded receipts with an exact
  count, and appear in transcript, activity detail, and workflow-panel views.
- Provider readiness, credential-source explanations, focused-agent scrolling,
  compact `/status` and `/help` rendering, shell/web output bounds, MCP
  lifecycle reporting, and narrow-terminal onboarding received the detailed
  fixes recorded below.
- Portable config import/export now preserves typed tables, arrays, numbers,
  booleans, and datetimes without stringifying them, while refusing
  machine-bound trust overlays, credential readers, automatically executable
  hooks/LSP definitions, local-path authority, machine-local network proxy
  routes, cookies, redaction placeholders, and nested or camel/dotted
  credential keys. Project and global bundle operations now load and validate
  the document for their actual scope in both directions, including a
  workspace whose document still lives under the legacy app directory.
- `codewhale login` now means Codewhale account sign-in (the same browser
  device flow as `codewhale account login`, with `--no-open` and
  `--timeout-seconds`); provider API keys are configured exclusively through
  `codewhale auth set --provider <provider>`, and the hidden legacy
  `--api-key`/`--provider` flags redirect loudly instead of silently writing
  a key.
- Account sessions prefer the OS credential manager and now fall back
  automatically to the private `0600` Codewhale secrets file on headless
  hosts, SSH boxes, and containers; the `CODEWHALE_CLOUD_ALLOW_FILE_SESSION_STORE`
  opt-in is deprecated and ignored.
- `/update` gained a `Ctrl+Shift+U` install chord (catalogued in
  `docs/KEYBINDINGS.md`, localized in all 15 packs) and a startup hint that
  names the previous and current version on the first launch of a newer
  build, pointing at `/change`.
- Fleet product-model copy pass: the TUI, docs, and locale packs now use
  Fleet / Member / Role / Model / Access / Saved consistently so a user can
  say "scout", "DeepSeek V4 Flash", or the member name and mean the same
  thing.
- A reasoning model that returns only hidden reasoning and a clean stop (no
  answer, no tool call) is now re-requested automatically up to twice before
  the turn fails, instead of dead-ending with "the provider response was
  incomplete." The retry reuses the cached prefix so it is cheap; an
  output-length stop (`length`/`max_tokens`) is never retried, and a
  persistently answerless model still fails honestly after the bound.
- Model-bound tool results now use a credential-shaped redaction policy:
  only values that look like secrets (known prefixes, JWTs, bearer tokens,
  PEM private-key blocks, long opaque strings) are masked before a `read` or
  shell result reaches the model, so code such as `password:
  credentials?.password` or `"password-validator": "^5.3.0"` stays byte-exact
  for edits and read-back. Exact configured credential values are still always
  replaced, and logs/previews/exports keep the broad key-based scrubber. (#5546,
  reported by @ronohara)
- Terminal input shutdown no longer waits forever on a wedged TTY read,
  Windows launch receipts can atomically replace an existing record, and the
  complete `/status` report now follows the active locale without rewriting
  exact custom-provider identities that contain brace-like text.
- Localized READMEs again match the English install and third-party-notice
  surface, including shell-completion guidance in all 18 translations.

### Security

- Unified OAuth device-code polling now validates verification URLs before
  opening them, redacts token-bearing types, honors server slowdown intervals,
  and keeps credential save/logout mutations serialized.
- Project instructions, rules-directory traversal, secret-shaped config data,
  URL fingerprints, and shell network authority now retain the explicit bounds
  and fail-closed behavior described in the detailed record.

### Contributors

- **xyzs996 ([@xyzs996](https://github.com/xyzs996))** — DeepSeek V4 whole
  Beijing weekends are billed as off-peak, and the scorecard window comment now
  matches (#5545).
- **Sun Zhenyuan ([@bistack](https://github.com/bistack))** — tool-call stage
  extraction with the existing execution and policy contracts preserved
  (#5523).
- **Isabel Wu ([@wuisabel-gif](https://github.com/wuisabel-gif))** — bounded
  multi-file `read_lints` support (#5524), plus independently reviewed
  completion-routing overlap in #5530.
- **Lstarsky0 ([@Lstarsky0](https://github.com/Lstarsky0))** — maintainer review
  hardening for truthful per-file states and truncation metadata in #5524.
- **Paulo Aboim Pinto ([@aboimpinto](https://github.com/aboimpinto))** — portable
  presentation/media/digest facets and the seven utility-handler migrations
  (#5525).
- **RepentStar ([@RepentStar](https://github.com/RepentStar))** — reported and
  reproduced the stale completion-generator path and missing `codew`
  registration fixed for #5526.

### Detailed change record

The notes below are preserved in full so the categorized highlights do not
erase behavior, migration, security, compatibility, or verification details.

- Provider completion is now evidence-based. A Chat Completions stream reaches
  `MessageStop` only after `[DONE]` or a non-empty `finish_reason`; raw EOF
  without either is a typed failure. Message-start, ping, usage/terminal
  deltas, block-stop, and message-stop frames do not count as productive
  content or mint time-to-first-token. After tool results, a terminal provider
  step with no answer or tool call now emits a durable failed turn and never
  fabricates an empty assistant message.

- A selected v2 Fleet is the single effective Agent roster across terminal,
  Runtime threads, direct Workflow, Fleet execution, doctor, and
  setup/readiness; legacy profile layers are consulted only when no Fleet is
  selected, and invalid selections fail visibly with bounded, redacted errors.
  Member references resolve exact id first and otherwise require a unique
  display name, role, pinned model, offline model name, or provider/model route;
  `agent action=roster` exposes that same bounded roster. The Fleet operator
  supplies fresh-root and inherited-member routing unless an explicit launch
  route or member pin wins, the resolved member is shown separately from the
  requested alias, and `requires = ["vision"]` is admitted only on an exact
  route with verified offline `image_input` support—never by silent rerouting
  or custom-proxy inference. Fleet selection remains an explicit user/folder
  contract independent of legacy project-profile loading.

- **Breaking (app-server):** `/prompt`, `prompt/request` and `prompt/run` now
  execute a real model turn instead of reporting success for work they never
  did. `Runtime::handle_prompt` called no model: it resolved config, ran a
  local `ModelRegistry` lookup, emitted three canned hook events
  (`ResponseDelta` was literally the string `model-selected`), and returned
  HTTP 200 with `output` set to a stringified JSON echo of the caller's own
  routing metadata — the prompt included. Worse, when a `thread_id` was
  supplied it appended a real user row, flipped the thread to `Running`, and
  then wrote that echo into durable history as an **assistant message** plus a
  `prompt_response` checkpoint. Nothing marked the row synthetic and nothing
  ever moved the thread out of `Running`. All three endpoints now route
  through the same `RuntimeBridge` that stdio `thread/message` has always
  used, so `output` is the model's streamed text, `model` is what the runtime
  reports for the thread that ran the turn, and `events` are the real
  streaming frames. `Runtime::handle_prompt` and its synthetic history write
  are gone.

- **Breaking (app-server):** a failed prompt is now a typed failure rather
  than a success-shaped body. `POST /prompt` returns
  `{"error":{"code":...,"message":...}}` with `400` (invalid request), `404`
  (thread not found), `503` (`runtime_unavailable`) or `500`, instead of HTTP
  500 carrying a `PromptResponse` with the error text stuffed into `output`
  where model text belongs. The stdio surface gained JSON-RPC `-32005`
  `runtime_unavailable` for "the turn engine could not be reached, so nothing
  ran" — distinct from `-32603`, and retryable. There is no configuration in
  which a prompt silently echoes instead of running.

- **Breaking (app-server):** `POST /thread` with a `Message` body runs the
  turn. It previously replied `status: "accepted"` with a
  `ResponseDelta("queued")` frame while starting no worker and calling no
  bridge — the stdio path for the same request has always done real work, so
  the two transports disagreed about what `accepted` meant. HTTP now replies
  `status: "completed"` once the turn reaches a terminal state, with the
  streamed frames in `events` and the turn id in `data`. `Runtime::handle_thread`
  no longer accepts `ThreadRequest::Message` at all: it owns thread
  bookkeeping, not the turn engine, and returns an error naming
  `POST /v1/threads/{id}/turns` rather than a canned acceptance.

- **Breaking (app-server):** `AppRequest::SubmitUserInput` now refuses
  explicitly (`ok: false`, `error: "user_input_reply_unsupported"`) instead of
  returning `resolved: true` and filing the answers in a map that had no
  reader anywhere in the crate — every answer submitted was silently
  discarded. It cannot be made to work on this transport: while a turn
  streams, the stdio loop executes only `thread/interrupt` and queues
  everything else, so an answer sent there would wait on the very turn
  waiting for it. The refusal names the surface that does accept it,
  `POST /v1/user-input/{thread_id}/{request_id}` on the runtime API. The
  client-visible refusal is whitespace-clean, and the `/tool` path that mints
  the `UserInputRequest` is unchanged and still genuine.
- Split the coordination ledger out of `tools/subagent/coord.rs` into
  `tools/subagent/coord/ledger.rs`. The file held two unrelated things: the
  model-facing `agents/*` tool wrappers, and the durable decision/claim/
  contention records those wrappers happen to write — records whose consumers
  are mostly *not* in the tool layer (`tui::coordination_detail`,
  `tui::work_surface`, `tui::ui::tests`, `core::engine::tests` all name these
  types). At 3.8k lines, reading either one started by scrolling past the
  other. A pure move with a glob re-export from `coord`, so every
  `crate::tools::subagent::coord::{…}` path still resolves and no consumer file
  was edited; the only content change the move required is one constant going
  from private to `pub(super)` because its caller stayed behind. `coord.rs` is
  now 2.3k lines and `ledger.rs` 1.6k.

- `agent` is now the only sub-agent tool the model can see. `AGENTS.md` has
  said "the model-facing sub-agent surface is `agent` only" since the lifecycle
  tools were removed, but six more were reachable: `agents/list`,
  `agents/message`, `agents/followup`, `agents/interrupt`, `agents/coordinate`,
  and `agents/wait` all defaulted to model-visible, so they shipped in the
  catalog and `tool_search` could load any of them — and the `agent`
  description told the model they existed. They now declare
  `model_visible() -> false`, the same shape `rlm` and `exec_shell` use: still
  registered, still executable by name so a persisted transcript replays
  against the same implementation, never advertised and never returned by
  either `tool_search` matcher.

  Five of the six were already duplicates of an `agent` action. The sixth was
  not: `agents/coordinate action=claim` was the *only* way to widen a write
  claim, and write enforcement fails closed, so hiding it would have left a
  refusal ("expand it first with…") pointing at a tool the model could no
  longer call. `agent` gains one action, `claim`, taking the write scope
  vocabulary `action=start` already uses (`write_roots`, plus parse-accepted
  `exact_files` and `coordination_contracts`). It keeps `agents/coordinate`'s
  `Auto` approval — gating it deadlocks autonomous fan-in — and it can only
  widen the caller's own scope; peer contention still fails. A scopeless claim
  is refused rather than reported as granted, because `expand_write_claim`
  returns the unchanged claim with `Ok` when every list is empty.

  Collapsing six tools into one action set also collapses the gating: `agent`
  is deliberately exempt from both name-keyed gates (`posture_permits_tool`
  short-circuits it so delegation depth governs spawning, and
  `execution_envelope` classifies it `Bounded` so a read-only member can fan
  out read-only work), so a capability folded into it inherits no gate. `claim`
  is therefore gated per action, reproducing the envelope check that kept
  `agents/coordinate` off a read-only role's catalog — in the catalog and again
  at dispatch, since catalog shaping is not an authority boundary. The other
  actions keep exactly the visibility they had.
- One placement table now decides which wire channel a message role belongs
  in, and unrepresentable role/dialect pairs are refused at the outbound seam
  (`DeepSeekClient::prepare_outbound_request`) instead of at the provider.
  Chat Completions and OpenAI Responses used to drop an unfamiliar role
  silently, Anthropic Messages forwarded `message.role` verbatim and took an
  opaque provider 400 for it, and Google cloud-code was alone in failing
  closed. Positioned `system` and `developer` history — including compaction
  and branch summaries — is carried natively by Chat Completions and Responses
  and projected, in place, onto Anthropic's user channel. It is neither
  hoisted nor dropped. Genuinely unknown roles keep the previous
  dialect-specific fail-closed/omit behavior, now decided in one table. The
  dead `"tool"` arm in the Responses adapter is gone — nothing constructs that
  role.

- Message roles are a closed `Role` enum (`crates/core/src/role.rs`) instead of
  a free-form `String` on `Message`. Four wire adapters each decided
  independently what an unfamiliar role meant, and a typo in a role string was
  a silent transcript edit rather than a compile error. `Role` keeps an
  `Unrecognized(String)` variant and serializes via `as_str()`, so a saved
  session's bytes are unchanged, a transcript written by a newer build still
  loads here, and `assistant_interrupted` stays a distinct session item — no
  session schema bump and no migration ladder.

- Portable config bundles: `codewhale config export --portable` writes a
  deterministic, secret-free bundle (credential and machine-specific keys
  dropped), and `codewhale config import <FILE|URL|->` applies one with a
  strict versioned envelope, a printed added/changed/skipped/conflicting/
  rejected plan, consent gating (`--yes` required headless), a timestamped
  backup with rollback, and idempotent re-import. Credential-shaped entries
  are rejected by key name and value shape — rejections name the field,
  never the value. Remote imports revalidate the HTTPS-or-loopback-HTTP policy
  on every same-scheme redirect hop, and duplicate keys across applicable
  section labels fail before any backup or write instead of silently resolving
  by section order. Structured TOML values round-trip with their original
  types and exact named-provider identity; recursive sanitization covers
  arrays/tables and camel-case, dotted, cookie, and access-key spellings while
  retaining ordinary token-count metrics. Machine-bound project trust,
  credential-source consent, automatic hook/LSP execution, and local-path
  authority are non-portable and fail before mutation. A missing target is
  created transactionally and removed again on rollback, and project/global
  scope validation rejects the wrong document before import or export.
  Imported tables deep-merge portable fields into the target, so omitted
  machine-local provider credentials, endpoints, and executable definitions
  remain intact instead of being erased by a sanitized bundle.

- `/rc` is now a shared-session mirror instead of a terminal takeover.
  Attaching the web app no longer locks the local composer or hides
  approvals: both surfaces can prompt while idle (one turn runs at a
  time), approval cards stay visible in the terminal and are shared with
  the web with first-decision-wins semantics (the losing side is told, a
  web decision dismisses the local card), and structured questions are
  answered locally instead of cancelled. Fail-closed behavior survives —
  the post-failure reconnect lockout, integrity-gated `/rc stop`, and the
  fail-closed shared-approval channel on transport loss are unchanged.
  The takeover vocabulary ("web owns prompts and approvals") is gone from
  every surface.

- Auto-mode provider readiness no longer reports "key saved · not checked"
  forever. Readiness checks are recorded against the concrete model the
  router ran, but auto-mode reads resolved against the literal `auto`
  identity, which never matched any recorded check — so the setup receipt,
  model picker, and fleet setup view showed an eternal unchecked badge
  even after hundreds of successful turns. The read now falls back to the
  most recent check on the same route (provider + endpoint + auth class);
  concrete-model reads keep exact per-model scoping.

- The focused sub-agent transcript now scrolls like the main transcript.
  The frame renderer sampled the ocean column through a `ChatWidget` whose
  constructor consumed `pending_scroll_delta` — every PageUp/PageDown and
  wheel event was swallowed by an invisible widget before the focused pane
  could read it. The delta is now parked across the sample; the pane pins
  on user scroll-up, follows new child activity at tail, and
  jump-to-bottom releases the pin.

- Every Codex OAuth Responses request carried `max_output_tokens`, a parameter
  that endpoint rejects outright ("Unsupported parameter: max_output_tokens"),
  so every gpt-5.6-sol turn — including every sub-agent on that route — failed
  at the first request. Codex Responses bodies now ship without a client-side
  output cap; the backend applies its own. Every other Responses route keeps
  the central cap on the wire, exactly as before.

- The model-facing `lsp` tool now supports a bounded `read_lints` operation
  for multi-file, workspace-relative LSP diagnostics without adding another
  tool catalog entry (#4070).

- HTTP 400 classification no longer calls an unsupported-parameter error a
  context-window overflow. Responses shape errors such as "Unsupported
  parameter: max_output_tokens" name a token-shaped field, which the generic
  keyword rules read as prompt-size exhaustion and pointed users at compaction
  that could never help. Such responses now classify as invalid requests.

- xAI device login validated nothing about the URL it opened. The
  `verification_uri` from the device-code response went straight to
  `webbrowser::open` with no parse, no scheme check and no credential check, so a
  spoofed or compromised issuer could hand the platform's "open this" call a
  `file:` path, a custom application scheme (`vscode://`, `slack://`), or a
  credential-bearing URL. The shared primitive now refuses anything that is not a
  web page before the URI is printed or opened. **Behaviour change:** a
  non-loopback plain-`http:` verification URI now aborts login where it
  previously opened; `http:` on a loopback host is still allowed, because local
  runtimes legitimately use it.
- The xAI OAuth types no longer print bearer material through `Debug`. Five types
  holding tokens (`GrokAuthEntry`, `TokenResponse`, `DeviceCodeResponse`,
  `DeviceCodeGrant` and the poll outcome) either redact or no longer derive
  `Debug` at all, so a token has no printable path through a `{:?}` on any
  surrounding struct. The shared `DevicePollOutcome` derives nothing, which the
  compiler enforces.
- **Behaviour change:** an `interval` of `0` from the authorization server now
  falls back to RFC 8628's five-second default rather than a one-second floor,
  in both the xAI and account device flows.

- OAuth device-code login is now one implementation. xAI/Grok device login and
  Codewhale account login each carried their own hand-rolled RFC 8628 polling
  loop with nothing shared between them; both now call a single primitive
  (`codewhale-config`'s `device_code`), ported from pi. Three fixes come with
  it. `slow_down` now honours a server-supplied `interval` instead of always
  adding five seconds, which is what stops polling from running early forever
  under WSL and VM clock drift. Timing out after a `slow_down` now says so and
  names clock drift, rather than reading as a plain timeout. And the xAI
  verification URI is validated before it is handed to the browser opener —
  Codewhale previously opened whatever the device-code response said, so a
  spoofed or compromised issuer could point the platform "open this" call at a
  `file:` path or a custom application scheme. It must now be `https:`, or
  `http:` on a loopback host for self-hosted issuers. Stored credential files
  are unchanged and existing logins keep working. MCP OAuth is untouched: it
  delegates to `rmcp`/`oauth2` and was never hand-rolled.
- Shell output truncation now stays inside its own budget. A truncated shell
  result keeps a 6 KB head, a 24 KB tail, and any high-signal lines rescued
  from the omitted middle — but that rescued block was bounded only by a line
  count. One rustc `error:` line carrying a long inferred type or a minified
  bundler frame is routinely hundreds of kilobytes, so a "30 KB" result could
  arrive at 430 KB with the omitted line pasted back in whole. Each rescued
  line is now clipped and the block has a 4 KiB ceiling; the signal survives,
  the payload does not.

- Fetched web pages in non-Latin scripts no longer arrive half-read. Page text
  was reflowed against a column budget measured in bytes, so Cyrillic and Greek
  wrapped at roughly half the intended width and CJK at two thirds — and since
  the page view is delivered by line count, the surplus lines pushed real
  content off the end of the window. A Russian or Japanese URL returned a
  fraction of the text an English one did, for the same call. Wrapping now
  measures display width.

- The `bash` tool no longer tells the model it has no default timeout when it
  does. An omitted timeout has always been bounded at 120 seconds and the
  command killed there, but the tool description and its `timeout` field both
  claimed otherwise — steering the model away from the one parameter that
  would have saved a longer build. Both now name the real bound.
- MCP servers no longer restart because an unrelated setting was saved. The
  lazy config reload re-reads every watched source whenever one of their
  mtimes moves and keeps the live connections only when the content hash
  matches — but the hash was taken over `serde_json` bytes produced straight
  from the config's `HashMap`s, and two `HashMap`s with identical contents do
  not iterate in the same order. Any touch of any watched file therefore hashed
  differently, tore down every connection, and SIGTERMed and respawned every
  stdio child. Keys are now sorted before hashing.

- An MCP server marked `required` now still tells you *why* it failed to start.
  `connect_all` appended a generic "required MCP server failed to initialize"
  entry after the real per-server error, and the snapshot folds those pairs into
  a map keyed by server name — so the contentless entry replaced the diagnosis
  and /mcp showed the marker instead of "No such file or directory". The marker
  is now only synthesized when nothing else reported a cause.

- A crashed stdio MCP server is now rebuilt instead of being handed back dead.
  A failed transport *read* disconnected the connection; a failed *write* did
  not, so after the child exited the connection stayed `Ready`, the pool reused
  it on every later tool call, and /mcp kept listing the server as connected.

- An MCP response carrying neither `result` nor `error` is now an error rather
  than an empty success. It previously reached the model as a successful tool
  call with a `null` payload, indistinguishable from a tool that did nothing.
  An explicit `"result": null` is still a valid empty success.
- Stdio MCP server requests are answered while the client is idle instead of
  blocking behind the zero-capacity response rendezvous until an unrelated
  client call. `ping` receives its prompt empty result, unsupported methods
  receive JSON-RPC `-32601`, and the reader keeps only a weak stdin handle so
  dropping the client still delivers graceful EOF.
- `base_url_fingerprint` is a persisted-key change for two input shapes.
  The digest is serde-serialized into `ProviderCatalogCache` and
  `LiveOffering`, pricing defect receipts, and
  `TurnRecord.routed_usage_source_ids` — it is not an in-memory-only cache
  label. Empty or whitespace-only values (and scheme-less query-only strings
  that strip to an empty authority) now hash the invalid-or-secret-bearing
  sentinel instead of SHA-256 of the empty string. Scheme-less URLs that
  contain `@` now strip `userinfo` before hashing, matching the
  scheme-bearing branch, so a typed `user:pass@host/v1` no longer embeds the
  password in a stored digest. `routed_usage_source_fingerprint` feeds
  arbitrary scheme-less source ids into the same function, so a turn
  rehydrated from an older build can fail to dedupe one routed-usage row.
  Recovery is a cache miss and a re-fetch, not corruption. Empty input was
  not restored to the old digest: an empty authority is not a usable
  endpoint, and mapping it to the same sentinel the scheme branch already
  uses for an empty host keeps invalid inputs from minting a unique cache
  scope.

- Diagnostic lines that mention token *counts* are no longer swallowed by
  secret redaction. A stream error such as `max tokens = 8192 but budget =
  4096` was matching the `token` hint as a substring of the English word
  `tokens`, and the spaced-assignment pass then dropped the rest of the
  line, leaving `max tokens = [redacted]`. Token counts are not credentials;
  the hint now matches a credential identifier (`token`, `api_token`) rather
  than an English word, so the numbers survive while `token = Bearer …` is
  still redacted.
- Dashboard thread search no longer loads every thread's transcript to decide
  whether the row matches. `GET /v1/threads/summary?search=` walked the full
  thread list and called `get_thread_detail` on each row before matching, and
  that detail read is itself a whole-store walk of every turn JSON and every
  item JSON. A non-matching keystroke was therefore
  O(threads × (all_turns + all_items)) file reads — on the order of 10^8 JSON
  parses at a few thousand threads. Search now matches `id`, title, and model
  from the thread record (and, when the title is unset, the single latest-turn
  file that supplies the displayed title) and loads detail only for matches, so
  preview stays a display field rather than a search key. Session summary
  already refused to search last-message text for the same reason.

- Silent `#[allow(dead_code)]` suppressions on the modules AGENTS.md warns
  auditors not to delete — prompt zones, context budget, the route seam —
  and on the next-largest holders (palette tokens, hotbar actions, core
  events) are now `#[expect(dead_code)]`, or gone where the lint was already
  stale. A suppression that stops matching the lint fails the `-Dwarnings`
  gate instead of sitting quiet. The same gate is recorded in
  `[workspace.lints]` so member crates inherit it from the manifest rather
  than only from CI `RUSTFLAGS`.
- "missing key" now says where it looked. The provider picker reported
  credential readiness as the bare strings `missing key` / `key:not-set`,
  which named no source at all — so a home whose secret store held a working
  DeepSeek key could show `DeepSeek  missing key` in the picker while a real
  turn from that same home completed, and nothing on screen said which layer
  disagreed. Every row now resolves through one sourced resolver and states
  the place its credential came from ("OPENROUTER_API_KEY", `secret store
  "deepseek"`, `[providers.x] api_key`, "xAI OAuth", a consented external CLI
  file); a row without a credential lists the places that were probed, in
  precedence order, and the command that fixes the first of them. Where a
  durable slot is deliberately *not* read — an inactive provider whose config
  table carries no api-key marker — the row says so rather than implying an
  empty slot.

- Provider credential precedence is now stated once, in a doc comment beside
  the single resolver that enforces it, instead of being implied by a
  150-line cascade of provider special cases. No precedence decision changed:
  `has_api_key_for` is now a wrapper over that resolver, and a test asserts
  the two agree for every provider.

- Credential saves and logouts no longer interleave. Both took a snapshot of
  the durable slot, wrote it, mutated the config document, and rolled back on
  failure, with no lock held across the sequence — so a save racing a logout
  on the same slot could leave the secret store and the config file
  disagreeing. Both now hold that provider's credential write lock for the
  whole read-modify-write.

  Design ported from pi-mono (MIT, Copyright (c) 2025 Mario Zechner); see
  `docs/THIRD_PARTY_NOTICES.md`.

- Enumerating stored credentials no longer fails closed on one bad slot.
  Listing used to propagate a backend read error, so a single unreadable
  secret-store entry made `/provider` and logout treat every other stored
  credential as missing. Enumeration now skips the unreadable slot and
  continues, matching the probe loop it replaced.

- The first screen of first run no longer cuts its own headline. The welcome
  and ready titles, and the provider-step heading, were emitted as single
  unwrapped lines while the sentence beneath them wrapped, so at 40 columns
  German read "Codewhale arbeitet mit dir in diesem O", Russian lost its final
  stop, and Japanese lost "します。". Headings are prose and now wrap like it,
  in every shipped locale.

- The workspace-trust screen no longer cuts its own question in half on a small
  terminal. The question, the prompt-injection risk hint, and the trust-effect
  hint were each pushed as one unwrapped line, so at 40 columns the screen read
  "Should Codewhale work with the instruc" — severed mid-word with nothing
  marking the cut, while the workspace path directly beneath it wrapped
  correctly. Asking someone to grant filesystem trust while the question itself
  is truncated is the worst place in the product for that to happen. All three
  now wrap through the same helper the rest of onboarding uses, which also
  means they wrap correctly in Japanese and Chinese. Verified across all
  fifteen shipped locales at 40, 60, 80 and 120 columns.
- `codewhale completions <shell>` generated a script for the wrong program.
  The subcommand forwarded to the in-tree `codewhale-tui` binary, which
  rendered completions from *its own* clap tree under *its own* name, so the
  output ended in `complete -F _codewhale__tui ... codewhale-tui` (bash),
  `#compdef codewhale-tui` (zsh), and
  `Register-ArgumentCompleter -Native -CommandName 'codewhale-tui'`
  (PowerShell). Sourcing it registered nothing for `codewhale` or `codew` —
  the two commands current installers expose — so tab completion appeared to
  do nothing. The forwarded tree was also stale against the real CLI: it offered
  `pr`, `scorecard`, and `session-diagnostics`, which `codewhale` does not
  have, and omitted `run`, `rc`, `config`, `model`, `thread`, `lane`,
  `workflow`, `web`, `account`, `app-server`, `mcp-server`, `metrics`,
  `update`, `cloud`, `completion`, and `lane-log-proxy`, which it does.
  Completions are now rendered in-process from the CLI's own command tree,
  and `completions` is an alias of the existing
  `completion` subcommand rather than a second, divergent path. Regenerate any
  script you installed from an earlier release. Reported by **RepentStar**
  (#5526); part of the `deepseek-tui`-era identifier retirement in #5443.

- Completion scripts now fire for the `codew` shorthand as well as
  `codewhale`. Releases publish `codew` as a byte-identical copy of the
  `codewhale` binary, so a script bound to only one of the two names was half
  installed for anyone who types the short one. Each shell gets its own
  idiomatic hook rather than a second copy of the script: bash re-binds the
  generated function, zsh widens the `#compdef` tag line to
  `#compdef codewhale codew`, fish adds `complete -c codew -w codewhale`,
  PowerShell registers `-CommandName 'codewhale','codew'`, and Elvish aliases
  the completer with
  `set edit:completion:arg-completer[codew] = $edit:completion:arg-completer[codewhale]`.

- Documented shell completions. `docs/INSTALL.md` § 8 now gives the generate
  and install commands for bash, zsh, fish, PowerShell, and Elvish, with a
  note to regenerate after upgrading and to delete scripts produced by
  v0.9.10 or earlier. There was previously no completion documentation
  anywhere in the repository, which is how #5526 was reported as three
  problems instead of one.
- `/status` was 31 rows. On an 80x24 terminal the transcript viewport is 18, so
  typing `/status` landed you on the *tail* of the report: the version, route,
  directory, mode and sandbox rows had already scrolled past, and what stayed on
  screen was five `not reported` rows and a `$0.0000`. The report is 18 rows on a
  fresh session — `Window override:` is present unless the value is already
  configured. That is the viewport's height, so once `/status` itself occupies a
  history cell the title row still scrolls off; it does not fit that terminal
  whole. Provider, model and reasoning effort are one `Route:` lockup, the way
  the header rail already writes them. Mode and its permissions are one statement
  of posture. `Rate limits:` is gone — it was a `push_row` of a string literal
  and could never say anything but "not available from provider telemetry". The
  per-turn token ledger is gone too, because `/tokens` is that ledger's whole
  subject and `/status` was printing six rows of it at the same weight as the
  sandbox policy; the two facts that lived nowhere else, the cumulative in/out
  split and the cumulative cache totals, survive on one `Session tokens:` row.
  `Footer items:` no longer prints ten internal config keys across the full
  width — `/statusline` owns them, and the report now points there in the same
  row that points at `/tokens`. Two blank gutters do the grouping; the
  `===================` rule under the title is gone.

- The `/status` window-override key has its own labelled row. It used to be
  parenthesised onto the end of the provenance row, which pushed
  `context_window in config.toml` past the right edge at 80 columns and wrapped
  the sentence. `Window source:` states the provenance and `Window override:`
  names the exact key — and the override row is omitted entirely when the value
  is already configured, rather than advising you to set what you have set.

- `/help` no longer truncates anything. Every label and description used to run
  through a `truncate_to_width` that appended `…`, which in a two-hundred-row
  list promises text no keystroke can reveal and lands mid-token:
  `(aliases: /qin…` left the parenthesis hanging open. Descriptions now shed
  whole fields — the alias parenthetical first, then trailing clauses at their
  own joints, and only where there is no joint at all, the sentence's short form
  on a whole word with no mark, keeping the head noun of a simple verb +
  modifier + noun phrase rather than the adjectives that qualified it. The
  focused row's description is restated under the filter at the panel's full
  width, *only when the row itself could not hold it*, so a wide terminal does
  not say the same sentence twice. At 60 columns that restatement is itself
  shed — the `/advisor` detail stops before `session` — so the detail is longer
  than the row, not a copy of the original sentence.

- The `/help` label column is measured instead of assumed. It was a flat 28
  columns at every terminal size, so at 60 columns twenty blank cells sat
  between `/advisor` and a description cut down to 21. Each group now sizes its
  column to the labels it actually holds, which nearly doubles the description
  column on a narrow terminal, and the label — the string you have to type —
  reads one step brighter than the description that qualifies it.

- `/help` stopped spending rows on itself. The match count moved onto the filter
  row it describes, the blank spacer under it is gone, and the footer no longer
  repeats `type to filter` while the filter box says `Type to filter` two lines
  above — at 60 columns that duplicate was what pushed the footer onto a second
  row. A group header also stopped printing `▸ ▾`: the selection cursor and the
  collapsed chevron are the same glyph, and a focused collapsed group was
  showing it twice for two different facts. Help now opens focused on the first
  entry rather than the header above it.

- The bottom status rail is no longer one run-on sentence. At 120 columns it
  read `▌· idle · Ollama · deepseek-v4-flash · max · Anonymous usage counts are
  on. … ⌥V:output · /context:context · fn+F1:keys` — live state, route
  identity, a telemetry consent notice, and keyboard hints all strung together
  by the same middle dot in the same ink, so nothing was grouped and the eye
  had nothing to skim by. At 80 columns it simply stopped mid-notice, and at 60
  the row overflowed and was clipped by the terminal mid-word. The rail now
  divides its groups with a blank gutter instead of another dot (the dot is
  kept for peers *inside* a group), the model name reads one step brighter than
  the qualifiers that narrow it, and `Esc to interrupt` reads in the same hint
  weight as the right-hand chords rather than in the separator weight.

- Nothing on the status rail is ever truncated now. A notice sheds whole
  sentences to fit, and if one sentence is still too long it sheds at the inner
  joints — a colon, a semicolon — with the trailing mark cut so the phrase that
  survives does not itself advertise that more was coming. Route identity sheds
  the provider, then the reasoning effort, rather than rendering
  `deepseek-v4-flash-prev…`; a clipped model name is worse than no model name
  because routes share prefixes. Clauses rejoin without a Latin space after a
  full-width stop, so the Japanese receipt reads as Japanese.

- A notice now stands the standing facts down instead of queueing behind them.
  Route identity and the ledger chips are still there in ten seconds; the
  notice is not, so it takes the row and the key hints yield last. This is what
  makes the telemetry receipt readable at 80 columns, where it used to be
  simultaneously always present and never legible.

- The status rail no longer advertises `/context:context`. It was spending
  eighteen columns of a 24-row screen to name a slash command that announces
  itself the moment you type `/`; the rail advertises chords you cannot
  discover any other way. The rail now reads the same at 80 columns as at 200.

- The idle screen no longer has an absolute path stretched across it. The
  workspace caption between the wordmark and "What do you want to accomplish?"
  was composed at full length and then truncated to the lane width, which made
  the centering inset `(width - caption.width()) / 2` evaluate to zero — so a
  line that was written to be centered rendered flush-left and full-bleed,
  cutting the centered whale/wordmark/prompt composition in half. The clipping
  also destroyed the information it was supposed to carry: at 80 columns the
  line read `/private/tmp/claude-501/-Volumes-.../34267917-11f4-4d15-911a-…`,
  which tells the reader nothing about where they are. The caption now sheds
  detail instead of being cut — MCP count first, then branch, then leading path
  components — so it always fits with room to center, and the folder you are
  standing in is the last thing to go. Elisions land on a path separator rather
  than mid-directory.

- Removed the placeholder engine tree in `crates/core/src/engine/`. Its
  `Engine::run` accepted `Op::SendMessage`, appended to a journal, and emitted
  `TurnComplete { status: "completed" }` without ever contacting a model, and
  `TurnExecutor` was a struct with a field-copy constructor and a
  `step < max_steps` comparison. Nothing in the workspace referenced any of it —
  the only mention of `codewhale_core::engine` anywhere was a doc comment inside
  the tree itself — but its comments ("the real turn loop is wired here in the
  next slice") were what `docs/ARCHITECTURE.md` leaned on to claim that
  `crates/core` owns the agent loop. There is now exactly one turn loop in the
  workspace, `Engine::run_turn`, and a guard test fails if a second one appears.
  `docs/ARCHITECTURE.md` and `AGENTS.md` now say where it actually lives.

- First-run onboarding no longer silently truncates its explanation in
  languages that do not put spaces between words. `wrap_words` split on
  whitespace, so a Japanese sentence arrived as a single token, the
  line-break check (which only fires once a line is non-empty) never
  triggered, and the over-wide line was clipped by the terminal. At 80
  columns the provider screen read
  "Hosted providers need a key, but loca" and stopped — losing exactly the
  half that tells the reader local runtimes need no key, on the screen where
  they choose a provider. Space-less scripts now break by display width on
  grapheme clusters, and a line may not begin with closing punctuation
  (`。`, `、`, `」`, `）` and friends). Wrapping for languages that do use
  spaces is unchanged.

- Project instructions are bounded by one budget and no longer treat other
  agents' files as law by default. Previously `.claude/instructions.md` and
  `CLAUDE.md` sat at ranks 2 and 3 of the canonical instruction list — *above*
  Codewhale's own `.codewhale/instructions.md` — `.claude/rules/` was an
  auto-discovered rules directory, and `.cursorrules`, `.cursor/rules`,
  `.clinerules`, `.windsurf/rules`, `.gemini`, `.github/copilot-instructions.md`
  and `.github/muse-instructions.md` were all imported into the system prompt
  with no opt-in. Dropping a `CLAUDE.md` written for a different tool into a
  repository silently made it standing authority here, which is an injection
  surface rather than a convenience. Codewhale now reads `AGENTS.md`, the
  cross-agent `.agents/AGENTS.md`, and its own instruction files by default;
  every other agent's format is opt-in by name through
  `project_instruction_imports` (env `CODEWHALE_PROJECT_INSTRUCTION_IMPORTS`),
  imported files rank *below* Codewhale's own, and a workspace that contains an
  un-imported format says so in a warning naming the exact setting.
- Separately, a symlinked candidate rules directory — `.cursor/rules`,
  `.windsurf/rules`, or `.gemini` pointing outside the workspace — was
  traversed and its contents imported as instruction authority, because the
  directory check followed the link while only the files inside it were
  checked. The two instruction loaders now apply the same no-follow rule that
  `.codewhale/rules/` already had.
- The three separate ceilings on standing instructions (200 KiB for the
  root->workspace chain, 500 KiB for the rules block, 40 KiB for imported
  fragments, and a global layer that was merged in after the chain budget had
  already closed and so counted against nothing) are replaced by a single
  48 KiB aggregate budget covering all of them together. Instructions claim it
  before rules, and are trimmed from the broadest scope inward so the
  nearest-scope file is the last thing dropped rather than the first thing
  stranded. Truncation still leaves an explicit marker.

- Editing the workspace no longer grants the shell outbound network access.
  `workspace-write` sandboxes are created network-restricted; `curl`, package
  installs, and `git fetch` inside a sandboxed shell are denied by the OS
  sandbox unless network is granted explicitly. This closes a real gap rather
  than tightening a working boundary: the elevation added in #273 was justified
  by the application-level `NetworkPolicy` remaining "the only outbound
  boundary", but that policy governs `fetch_url`, `web_search`, and MCP HTTP
  and never constrained shell subprocesses, so workspace-write turns had
  unrestricted egress with nothing enforcing anything. Network now comes from
  one of three explicit places: the new `sandbox_network_access` config key
  (also `CODEWHALE_SANDBOX_NETWORK_ACCESS`), a `danger-full-access` posture, or
  the existing post-denial elevation prompt that grants network for a single
  call. Yolo and `--yolo`/Bypass are unchanged — they resolve to
  `danger-full-access`, which applies no sandbox at all. `external-sandbox`
  reports the network it was actually granted instead of hardcoding `true`, and
  `/status` reads the flag instead of printing "network on" for every
  workspace-write policy. Platforms with no sandbox backend (default Linux
  without bubblewrap, and Windows) still enforce nothing, and both `/status`
  and `doctor` continue to say so.

- The nightly Windows ARM64 artifact build works again. Every nightly from
  2026-08-16 failed while compiling `codewhale-tui`, deterministically on the
  same codegen unit across all three build attempts, with
  `thread 'optimize module codewhale_tui...-cgu.13' has overflowed its stack`.
  The trigger is stack depth in the LLVM worker threads that run per-codegen-unit
  optimization, not the workflow's `lto=off` override: holding the crate and
  every flag fixed and varying only `RUST_MIN_STACK` on aarch64 shows 1 MiB
  crashes rustc while 2 MiB and 4 MiB succeed. Unix std defaults to 2 MiB and
  passed; the Windows ARM64 runner sat under the requirement. Nightly now sets
  `RUST_MIN_STACK` explicitly for every target, because the requirement follows
  from the size of `crates/tui` rather than from the platform. The redundant
  `codegen-units` override is gone -- `[profile.release]` already sets 16, so
  restating it never changed anything. Shipped binaries were never affected;
  `release-artifacts.yml` builds `--profile dist` with fat LTO and
  `codegen-units = 1`.

- Test debt: the transcript history-cell suite has been rebuilt. It was 123
  tests across 3,964 lines, and about a third of it pinned the current skin
  rather than any behavior -- `assert_eq!(spans[1], "⣤")` for the
  reduced-motion marker, `title_span.style.fg == theme.tool_title_color`,
  `visible[1] == "▏ done: scan repo"`, four separate tests each asserting one
  shape of fenced code never takes the transcript rail, and one test whose
  only assertion was `!text.is_empty()` under a name promising it checked the
  rendered tool id. Assertions like those break on every legitimate visual
  change and catch nothing a reader of the transcript would notice, which is
  the liability `d64b9429b` named. The replacement is 40 tests, each named
  for the property it protects and asserting the property instead of the
  token: reduced motion is checked by rendering the same running card at two
  different elapsed times and requiring the frames to match -- which also
  catches an animation leak the glyph constant missed -- and a frozen marker
  must stay visible rather than landing on the spinner's invisible blank
  (U+2800). Severity colors are checked by requiring warning not to read as
  error rather than by naming a palette entry. A streaming assistant glyph
  must actually pulse when motion is allowed, checked against
  `pulse_brightness` rather than by sleeping on the 2s sine. Each of the
  invariants claimed was verified to fail the new suite when deliberately
  broken in the renderer.
## [0.9.10] - 2026-08-19

- Show the full slash-command or `/model` completion row in a bounded, wrapping hover popover whenever narrow terminals truncate it, closing the remaining scoped gap from [#998](https://github.com/codewhale-hq/CodeWhale/issues/998). Thanks [@AiurArtanis](https://github.com/AiurArtanis) and [@formp3](https://github.com/formp3) for identifying the affected surfaces.
- `registry_sync` no longer ships the full MCP Registry catalog into the
  conversation. It takes a required query, scores the local snapshot
  host-side, and returns at most eight matches; the complete catalog stays on
  disk, and the compaction and spillover exemptions that let a multi-hundred-
  kilobyte dump reach the model unchanged are gone.
- Providers that mirror the outgoing `(reasoning omitted)` replay placeholder
  back as a reasoning delta no longer have that echo ingested as real
  thinking: the exact transport placeholder is dropped on arrival, so live
  sessions stop showing a stream of placeholder reasoning blocks and saved
  transcripts stay free of them.
- Mid-stream connection drops during an interactive turn no longer persist a
  synthetic `[runtime]` user message. Retry state is a typed engine-internal
  descriptor; a thinking-only drop re-issues the request without claiming a
  partial reply was preserved, the retry budget is enforced in mechanism, and
  recovery produces exactly one authoritative final answer.

Codewhale v0.9.10 is a retention, identity, and product-clarity release: the shell and
transcript can no longer retain unbounded tool output in memory or on disk,
mid-turn history inserts no longer strand in-flight tool rows, every agent
that ran this session is visible from `/agents list`, the PTY acceptance
lane has a stall watchdog and bounded CI steps, approval outcomes are
durable and fail closed (cyq1017, #5360), and three $HOME disk leaks are
reclaimed. Extension surfaces now name their real state and act only
through the reviewed install and trust flows, and sub-agent, shell, task,
and workflow state is owned by the session that created it (#5518). Test
threads get an 8 MiB stack so the lib suite can no longer
abort under load.

### Fixed

- First run starts on the welcome screen again. A missing key no longer
  skips Welcome and auto-opens the local-provider list: Enter walks to the
  calm provider explanation, then Enter opens the picker so a first API key
  can be set. Returning missing-key recovery still opens the picker on
  launch.
- A foreground `bash` command that named no timeout is bounded again. The
  model-facing `bash` tool left an omitted `timeout_ms` at the internal
  ceiling (~24.8 days) instead of the 120 s default its own schema
  advertises, so a CLI that blocked on an interactive prompt or a hung
  network call held the turn open indefinitely — one report sat on a single
  unauthenticated CLI call for over two hours with the tool row simply
  counting seconds. The advertised default now applies, which arms the
  existing recovery: the process is killed and the model is told to rerun
  with `background=true` and poll with `action="wait"`. An explicit
  `timeout_ms` is still honored for genuinely long foreground work, and
  background and interactive runs keep their own lifetimes.
- The Extensions (`/plugin`) Marketplace is no longer a read-only list.
  Every recommendation and stored candidate names its truthful state and
  primary action — Add, Enable, Configured, or Unavailable — and Enter or a
  mouse click runs that action through the existing reviewed `/mcp add
  recommended`, `/mcp enable`, and `/plugin` install/trust controllers, so
  no second trust path exists. Browser Use and Sandbox Runtime stay
  honestly Unavailable with their real setup routing instead of implying an
  install Codewhale cannot perform.
- The Extensions MCP tab now renders one honest inventory: the header count
  and the visible rows derive from the same configured-server set, so
  `MCP (6)` can no longer sit above two rendered rows. Disabled servers
  stay visible and labeled disabled instead of silently disappearing, and
  configured servers absent from the live snapshot list as not-yet-inspected
  with their own explicit reload affordance through the MCP command
  controller.
- Installed plugin rows now act on their real state: Enter opens an active
  bundle (`/plugin show`), offers Enable for a trusted-but-disabled bundle,
  or routes an untrusted bundle to the existing trust review — through the
  same confirmation and persistence controllers as the slash commands.
- Sub-agent handoffs and rosters, background shell jobs, durable tasks,
  delayed continuations, and workflow controls are now scoped to the
  session that owns them. Records carry immutable root-session ownership,
  stale completion-channel payloads are rejected before deduplication,
  background work drains and reports only to its owning session, and
  legacy ownerless jobs fail closed (#5518 failure class reported by
  @hxfhd; the report's exact JavaScript provenance was not claimed as
  reproduced).
- The resolved route envelope now reaches every outbound model call: all
  wire dialects and auxiliary calls clamp at the shared transport seam
  under one wire/reservation budget, provider input limits are honored, and
  switching models on the same protocol no longer inherits the previous
  model's limits (#5516, #5518).
- First-run continuity: the chosen onboarding provider persists across
  restarts, a missing first-run config no longer interrupts the flow, and
  the automatic working-agreement checkpoint renders as a standalone setup
  handoff instead of regressing the onboarding rail to the full wizard's
  4/10 progress.
- Explicitly worded natural-language `/goal` declarations now create a
  durable goal in the provider-neutral engine before model dispatch, while
  ordinary tasks and quoted transcripts stay out of goal mode and prose
  acknowledgement alone can no longer stand in for goal creation.
- `/model` now keeps the current Z.ai default (`GLM-5.3`) visible when an
  older installation has an explicit `GLM-5.2` route saved. The saved 5.2
  route remains exact; choosing 5.3 sends and remembers the distinct 5.3 ID.
- The constitution checkpoint now leads with the bundled balanced agreement;
  the default path writes no custom constitution. The startup launch surface
  distinguishes read-only Chat from folder-bound, approval-gated Work.
- Tabby and other IME bridges no longer observe a stale visible caret while a
  frame diff is being painted; Codewhale hides the cursor during the diff,
  restores the canonical composer cell, and only then reveals it again
  (BrathonBai, #5023).
- Pre-header HTTP/2/SSE transport failures get one bounded HTTP/1.1 retry;
  authentication, provider-semantic, response-body, and already-pinned HTTP/1
  failures remain fail-closed (demian-welt, #4683).
- MCP `tools/call` images now travel as bounded typed content instead of
  leaking base64 through model-visible JSON. Direct and parallel calls share
  the same MIME, size, validation, and one-image boundary (PR #5515 by
  @cacdcaecawae).
- Linux npm installs and updates race GitHub Releases against the CNB mirror
  at the checksum-manifest layer, then download from the first verified source
  without making users wait through a doomed slow-source timeout.
- `CODEWHALE_PREFER_BWRAP` now applies the documented Linux sandbox override,
  and Codewhale-era names own build metadata, hook session/tool-call IDs, and
  sandbox child markers. The corresponding `DEEPSEEK_*` names remain as 0.9.x
  compatibility aliases (#5443).
- Windows default launch prefers Windows Terminal: zip archives ship
  `codewhale.bat` (CRLF, `wt.exe` then the exe), `install.bat` copies that
  launcher, and the NSIS Start Menu shortcut opens it instead of the raw
  binary (#1854).
- `fix(tui): make the header status mark honour its setting` — `status_indicator`
  did nothing for three of its four documented values. The header hardcoded a
  leading `cw` span *and* asked for a second mark beside the effort chip, then
  filtered the second one against the literal `"cw"`; because `cw`, the legacy
  `whale` opt-in, and every unknown value all normalize onto that same mark,
  the filter discarded them and left `off` with nothing to turn off. `cw`,
  `whale`, `off`, and a typo all rendered byte-identical headers. There is one
  mark now and the setting owns it: `cw`/`whale` draw the typographic mark,
  `dots` draws the activity frames, `off` removes it (thejayjetson, #5512).
- `fix(tui): rebase active-cell tool bindings on every mid-turn history
  insert` — `/rename` mid-turn left the running tool row spinning forever
  (#5478).
- `fix(tui): bound what the shell and transcript retain from tool output` —
  a 1.1 MB Bash call kept over a megabyte resident for up to an hour; raw
  streams now cap at 16 MiB in flight and release delivered output, and
  retained tool outputs cap at 64 KiB per record / 8 MiB per transcript
  (#5472).
- `fix(tui): reclaim the three $HOME disk leaks` — orphaned session dirs,
  the unbounded audit.log, and stranded writer temp files.
- `fix(tui): persist approval outcomes before execution` (cyq1017) —
  approval receipts are committed to a session-owned log before execution
  proceeds; unpersistable evidence blocks the tool; resume reconstructs
  closed and interrupted approvals (#5360).
- `test(tui): break the LazyLock/env-barrier deadlock in the test harness`.
- `ci: give test threads the 8 MiB stack they need` — the lib suite aborted
  with SIGABRT under load on the default 2 MiB stack.
- YOLO entry points honor a locked approval policy: `--yolo`, `/mode yolo`,
  `/zidong`, and Alt+Y can no longer set Full Access + trust + shell when
  config or managed requirements own the posture.
- Terminal PTY tools fail closed without a sandbox backend under a narrowed
  filesystem posture, and otherwise start `$SHELL -i` through
  `SandboxManager::prepare` like `bash`.
- Skill update refuses to replace a directory that has no `.installed-from`
  marker — same ownership gate plugins already used.
- `cp`/`mv` are workspace-safe only when every path operand stays inside
  the workspace — Auto-Review no longer auto-allows `cp /etc/passwd .`.
- Main CI no longer shares one concurrency group per branch: each SHA
  gets a verdict instead of a cancelled pending run. A hermetic Safety
  gate job runs authorization tests in under 15 minutes (test bankruptcy
  restructuring — no tests deleted).
- Config-fixture tests no longer honor `lock_test_env` as a license to
  read a populated `~/.codewhale/config.toml`; they need an `EnvVarGuard`
  like settings already did. Safety-gate and CNB workspace tests pin a
  hermetic `CODEWHALE_HOME`. `exec_persistent_service` is serialized in
  nextest and inside the cargo-test binary instead of dropped (#5355).
- Short CLI no longer waits up to three seconds for a telemetry POST on
  exit; `session_end` is recorded and the buffer ships on the next
  interactive session.
- Bare `/` now opens a deliberately small starter set: `/help`, `/setup`,
  `/model`, `/settings`, `/resume`, and `/rc`. The full command inventory
  remains searchable through `/help`, the command palette, and direct prefix
  typing, without front-loading the entire control surface (#5442, #5439).
- First run now asks only for decisions needed to become usable, keeps the
  offline route explicit, and leaves optional provider, tools, policy, and
  appearance work in the progressive `/setup` repair guide. The idle aquarium
  asks one task-oriented question instead of advertising a tutorial or command
  billboard, and the localized telemetry choice appears after the workspace is
  ready without blocking the composer.
- Provider, active model, and reasoning effort moved out of the crowded header
  into a quiet, width-aware footer identity. Compact layouts keep model and
  effort before provider detail and shed whole low-priority groups instead of
  clipping the composer or control hints.
- The model picker no longer re-parses `~/.codewhale/config.toml` once per
  provider when deciding who has a saved key.

### Added

- `/workflows` opens a live run dashboard over this workspace's durable
  workflow journal: every retained run with status, phases, child roster,
  progress, and host-side cancel — observation only, it never launches a run.
- Repository instructions now assemble from the actual containing checkout:
  applicable `AGENTS.md` files resolve repository-root to current-directory in
  order under one aggregate budget, a linked worktree is its own root, and
  scope is never inferred from path mentions or whichever branch is named
  `main`.
- `/goal` is a codex-style control plane: setting an objective dispatches it
  to the engine, which owns the goal and starts the first goal turn itself —
  the objective is never echoed back as the user's own message, pause/resume
  are real control ops, and the hunt-era vocabulary and trophy cards are
  gone.
- `/extensions` and `/plugins` open one localized inventory for Hooks,
  Plugins, local Marketplace catalogs, Skills, and MCP. Reviewed suggestions
  include Playwright, Chrome DevTools, Cua Computer Use, Browser Use, and the
  sandbox runtime without granting trust or installing anything on open.
- Turn Inspector now opens the newest turn and pages across complete recorded
  user, reasoning, tool/subagent, and assistant output with page-scoped search,
  copy, and export (sky-sun-moon, #1682).
- Background tasks have bounded incremental persistence, durable terminal
  reasons, truthful timeout/cancellation receipts, restart recovery, and
  interruptible continuous-goal delays (#5497, #5508).
- `/title` once again controls the terminal window title independently from
  `/rename`, survives session save/load, and sanitizes control, bidi, and
  zero-width characters (PR #5509 by @SparkofSpike).
- MCP snapshots preserve whether capabilities were advertised by the server,
  discovered through the bounded legacy fallback, or not observed (#4170).
- `codewhale auth status --diagnostic` reports canonical paths, isolation
  source, backend class, and value-free provider-source presence without
  opening credential stores or creating/migrating state (#2369).
- `codewhale doctor --probe-search` performs an explicit credential-free,
  policy-checked transport probe for the selected search provider; ordinary
  doctor and JSON output remain offline (#5442).
- The safe deferred `read_media` tool is available to supported read-only
  roles, and history receipts distinguish localized tool execution outcomes
  without exposing raw payloads (#5102).
- **npm Linux x64 first-party source selection.** The wrapper concurrently
  fetches the GitHub Releases and CNB checksum manifests for the exact
  package version, locks the first source whose HTTP response and manifest
  validate, and downloads binaries only from that source. Explicit
  `CODEWHALE_RELEASE_BASE_URL` / `CODEWHALE_USE_CNB_MIRROR=1` still skip the
  race; other targets stay on GitHub.
- `/workflow <objective>` and `/workflow run <path>` now produce a bounded,
  tool-less proposal for review. Only `/workflow confirm` can launch that
  reviewed draft; status, cancel, settings, and the `/workflows` dashboard stay
  host-owned and do not spend a model turn (#5439).
- `feat(tui): add cancellable cadence to continuous goals` (M-Maciej) —
  `[goal] continuation_delay_seconds` gives coordinator goals a visible quiet
  period between successful turns while reusing the existing coalesced goal
  continuation token; Esc, Ctrl+C, pause/done/blocked/clear cancel before the
  next provider request, and failures never continue (#5508).
- `feat(tui): add command context adapters and migration gate (FEAT-015)`
  (aboimpinto) — TUI-owned capability facets, a dual-path dispatch seam, and
  source-aware CI enforcement so a command slice cannot claim to be migrated
  while it still accepts concrete `App`. Zero production commands migrate in
  this slice (#5316).
- `feat(web): move docs/hooks and docs/troubleshooting onto the dictionary
  spine` (Lstarsky0) — both pages now read copy from the locale dictionaries
  instead of inline bilingual literals (#5337).
- `feat(web): move docs/constitution and docs/runtime-api onto the dictionary
  spine` (Lstarsky0) — both pages now read copy from the locale dictionaries
  instead of inline bilingual literals; another incremental phase of #5337,
  not completion of the full epic (#5517).
- `docs(i18n): complete Tier 1 of Chinese docs localization` (SparkofSpike) —
  Chinese and Indonesian docs move to `docs/zh_hans/` and `docs/id/`, with
  redirect stubs at the old paths for one release cycle (#5482).
- `feat(tui): show repository context in git chrome` (wuisabel-gif) — the TUI
  header now identifies the active repository or linked worktree before the
  branch and dirty marker, so operators can see where the agent is working
  without opening the worktree manager (#5437).
- `feat(tui): formalize the status-bar color grammar` — seven semantic
  families live in `docs/design/STATUS_BAR_COLOR_GRAMMAR.md` and
  `palette::grammar`; header and phase-strip ink resolve through named
  `ChromeInk` slots so chrome cannot invent an eighth meaning or spend
  Failure red on a dirty worktree or selected mode. The footer's session
  metrics strip resolves through the same inks, and the red reservation is
  checked against every selectable theme, not just the whale default;
  typed footer toasts resolve through the grammar too.
  Repo/worktree chrome stays metadata and still renders when Git names a
  location but not a ref (#5437).
- `feat(tui): first slice of the agents roster` — every agent that ran this
  session, receipts-only, via `/agents list` and the sidebar fan-out rows
  (#5479 spec items 1 and 5).
- `ci: bound PTY acceptance and add a stall watchdog to the harness` —
  QA_PTY_STALL_TIMEOUT_SECS aborts a wedged PTY run with a diagnostic;
  the isolated PTY step is capped at 15 minutes; Windows NSIS provisioning
  gets a bounded retry (#5496).
- `chore(scripts): dev-cache warns before it fills a disk` (#5465 class).

### Contributors

- [Sh1Zuku](https://github.com/SparkofSpike) (`@SparkofSpike`) — restored
  `/title` as an independent, persistent terminal-window title in PR #5509,
  in addition to the Tier 1 Chinese and Indonesian documentation work below.
- [Sun Zhenyuan](https://github.com/bistack) (`@bistack`) — extracted the
  turn-loop stream processor in PR #5514 while preserving retry, cancellation,
  usage, TTFT, steering, and partial-response behavior.
- [OctoBored](https://github.com/OctoBored) (`@OctoBored`) — supplied the
  working no-token Star History mirror used across the localized README set
  after the canonical chart endpoint began returning a restricted placeholder
  (#5510).
- [cacdcaecawae](https://github.com/cacdcaecawae) (`@cacdcaecawae`) — added
  provider-neutral typed MCP image forwarding in PR #5515; the harvested
  version also makes malformed image fields produce a visible omission receipt.
- [DingYong4223](https://github.com/DingYong4223) (`@DingYong4223`) — reported
  the narrow-terminal completion truncation closed by the bounded hover reveal
  (#998). Thanks also to @AiurArtanis and @formp3 for identifying the affected
  completion surfaces.
- [sky-sun-moon](https://github.com/sky-sun-moon) (`@sky-sun-moon`) — reported
  the missing full per-turn input, reasoning, tool, and assistant pages that
  shaped Turn Inspector navigation (#1682).
- [cy2311](https://github.com/cy2311) (`@cy2311`) — reported the Windows launch
  path that now ships and installs a Windows Terminal-aware batch launcher
  (#1854).
- [demian-welt](https://github.com/demian-welt) (`@demian-welt`) — provided the
  reproducible pre-header SSE transport failure behind the bounded HTTP/1.1
  retry (#4683).
- [BrathonBai](https://github.com/BrathonBai) (`@BrathonBai`) — reported the
  Tabby/CJK IME candidate-window jump that led to the hide-diff-position-show
  cursor transaction (#5023).
- M-Maciej (@M-Maciej) — the real-world organization-coordinator use case and
  5–30 minute cadence requirement behind cancellable cross-turn goal delays
  (#5508).
- cyq1017 (@cyq1017) — approval outcomes are persisted before execution can
  proceed: receipts commit to a session-owned log first, unpersistable
  evidence blocks the tool, stale decisions are rejected, and resume
  reconstructs closed and interrupted approvals (#5491, closes #5360).
- aboimpinto (@aboimpinto) — the TUI-owned dependency-injection and migration
  infrastructure that makes slash-command extraction safe: seven capability
  facets, a dual-path dispatch seam, and source-aware CI enforcement so a
  command slice cannot claim migration while it still accepts concrete `App`
  (#5506, EPIC-005/FEAT-015 under #5316, which they also filed).
- wuisabel-gif (@wuisabel-gif) — the TUI header now names the active
  repository or linked worktree before the branch and dirty marker, derived
  from Git's common directory and capped by shell density tier (#5511, the
  repo/worktree slice of #5437).
- SparkofSpike (@SparkofSpike) — Tier 1 of the Chinese docs localization:
  Chinese and Indonesian documentation moves to `docs/zh_hans/` and
  `docs/id/` with redirect stubs held at the old paths for one release cycle
  (#5507, epic #5482, which they also filed).
- Lstarsky0 (@Lstarsky0) — `docs/hooks` and `docs/troubleshooting` move onto
  the dictionary spine, retiring their inline bilingual literals in favor of
  locale dictionaries with token-aware code spans (#5504, closes #5337, which
  they also filed).
- Lstarsky0 (@Lstarsky0) — `docs/constitution` and `docs/runtime-api` follow
  the same dictionary spine: 28 inline `isZh` branches become typed English
  and Chinese dictionaries held to key and token parity, while the other
  sixteen locales keep the English fallback (#5517, a further phase of #5337).
- @thejayjetson — the header status-indicator report that pinned the
  regression to a specific setting, with every value, theme, and
  `fancy_animations` combination already ruled out (#5512).
- hxfhd (@hxfhd) — reported the deterministic cross-session contamination
  class behind this release's session-ownership boundary, plus route
  budgeting evidence (#5518).
- sfdzhmr (@sfdzhmr) — reported the route budgeting root causes that exact
  route-limit propagation now closes (#5516).

## [0.9.9] - 2026-08-18

Codewhale v0.9.9 is a truth-and-resilience release: the shell tool can no
longer wedge a session when the host runs out of disk or descriptors,
unverified context windows and output ceilings are labeled honestly at every
surface, DeepSeek V4 is priced on the published peak/off-peak tiers, SSE
UTF-8 fails closed in every dialect, Fleet shadowing is visible, bwrap gets
container essentials and extra roots, the `dsh` skin rides the bundle
profile, the `agent` tool schema is down to 12 fields, and README/website
locales grow to 18 and 8.

### Fixed

- The lowercase `bash` tool no longer wedges when its complete-output spill
  file cannot be created: a full temp volume or exhausted descriptor table
  used to fail *every* call — `echo ok` included — with the harness-internal
  "Failed to create streaming shell output" and never recover until the
  host was cleaned up. The spill is now best-effort (the bounded tail is
  still returned and the truncation notice says why the full-output path is
  missing), and any remaining spawn/stream failure names the exhausted
  resource — disk, file descriptors, memory — and says the next call is safe
  to retry (#5465; the wedge that took out the owner's own 0.9.9 session).
- A concrete route/offering output limit now outranks the conservative
  8,192-token compatibility guess for an uncatalogued model. Routes that
  publish no output limit remain fail-closed, documented model ceilings stay
  authoritative, and a route limit can never raise the requested cap (#5460).
- Context-window honesty at every surface (#5239, #5441): the
  `model-name hint` and `fallback` rungs of the context-window ladder are
  guesses, and every surface that renders one now says so — the status line,
  `/status`, `/config`, the context-pressure message, the model picker chips,
  and the auto-router inventory. Unverified windows still drive real budgets
  (compaction trigger, context meter, output reservation); they just stop
  reading as capabilities anyone checked. A window parsed from an `_Nk`
  model-name suffix (`qwen3-32b-256k` → 256K) is now its own
  `model-name hint` rung below `catalog`, because it is optimistic rather
  than conservative — a catalog or provider-reported value beats it. The
  `[providers.<name>] context_window` override remains the hard fix and
  renders as `configured` with no marker.
- Output-ceiling honesty (#5440): an Anthropic-family model the catalog does
  not describe keeps the 64K Messages floor as its clamp and the ChatGPT/
  Codex OAuth route keeps its 4K policy, but `OutputCeilingSource` gained an
  `unverified` rung for both, so exec-stream receipts and the model picker
  label them `unverified`/"assumed floor" instead of `documented`. Clamp
  values are unchanged.
- Telemetry default-on is visible (#5441): `codewhale doctor`'s
  runtime-posture section gained a `telemetry=on (default)`-style row with
  the source that decided it (cli | env | config | default), and
  `codewhale config get telemetry` reports the resolved consent with its
  source instead of `key not found` on a machine whose batches ship. Truth
  change only; resolution and behavior are untouched.
- Fleet: a scout's read-only shell carve-out (#5428) is now honored by both
  the posture gate and the execution envelope, so `git log`, `find | head`,
  `npm view` and the other bounded read-only commands run in-place instead
  of being refused as "Executes" (#5426). Delegation still never widens
  authority: the role-isolation test and docs/SUBAGENTS.md pin that a child
  cannot exceed its parent's posture (#5426, #5435).
- `/rename` and `/title` now apply mid-first-turn: the session file does
  not exist until the first autosave, so the rename fell through with
  NotFound; the shared path now prefers the per-session checkpoint and
  rebuilds from App state, with a PTY regression test through the live
  event loop (#5430).
- `integrations dsh plan` no longer refuses DeepSeek's default
  Responses-dialect route (`deepseek-v4-flash`); Responses and
  Anthropic-Messages routes are carried through pi-ai
  `openai-responses` / `anthropic-messages` instead of being approximated
  or refused; only credentialed base URLs are still refused, with an error
  that names provider and model (#5434).
- Session cost no longer sits at `unverified_live_pricing` when live pricing
  cannot be verified (control-plane 503, Models.dev capabilities-only
  overlays): provider-docs bundled fallback rates for the DeepSeek V4
  family on Fireworks / OpenCode Zen restore a usable figure, live
  per-provider rows still win, and `kimi-k3` stays unpriced until a
  published rate exists (#5241; harvested from #5402).
- Release assets: `release.yml` asset-freshness checks compare against the
  release job's own `started_at`, so job-level reruns of the npm step are no
  longer poisoned by earlier uploads (#5429).
- macOS CI: the `agent_focus_pty` auto-review receipt test waited on a
  worker that had already completed and raced the rail's focus; it now holds
  the child's wrap-up and waits for a settled live row (refs #5056, #5403).
- DeepSeek V4 pricing follows the published peak/off-peak tiers (peak
  01:00–04:00 and 06:00–10:00 UTC; off-peak is half of peak) for
  `deepseek-v4-flash` and `deepseek-v4-pro` in USD and CNY, resolved from
  each turn's recorded time; the stale single-tier rows understated cost up
  to ~4×. Because every direct DeepSeek first-party rate is now
  time-windowed, the scorecard fails closed (`missing_recorded_time`) on an
  undated DeepSeek turn instead of guessing a tier (#5470; #5241 follow-up,
  verified against api-docs.deepseek.com on 2026-08-17).
- SSE UTF-8 split across HTTP/2 DATA frames now fails closed in every
  streaming dialect: a shared strict decoder, tail flush, and
  `decode_failed` propagation (`InvalidSseUtf8`) replace the per-dialect
  approximations, with byte-chunk decoder tests (#5374; supersedes draft
  #5404).
- CI: `release_four_read_only_fleet_roles_launch_with_canonical_prompts`
  answered Fleet children with SSE while they call the blocking JSON path;
  the parse failure was retried and double-counted the worker on slow macOS
  runners (#5471; refs #5056).
- Context: every web tool surface (`Web`, `web_search`, `web.run`,
  `fetch_url`) now uses the noisy-result soft limit, so large fetches are
  compacted like shell output instead of consuming the ordinary hard limit
  (#5474, thanks @h3c-hexin).
- Routing: a lowercase saved selector such as `glm-5.2` resolves against the
  owning Z.ai / DeepSeek catalog row (case-fold fallback, only when exactly
  one provider-owned wire id matches) instead of being classified as another
  provider's bare model (#5475, thanks @h3c-hexin; diagnosis by @asto18089
  in Pinvou/CodeWhale#14).
- Model catalog brought current as of 2026-08-17 against the official
  pricing pages: gpt-5.6-terra / gpt-5.6-luna rates, `claude-sonnet-5` keeps
  $2/$10 (the announced September increase was withdrawn), `claude-opus-5`
  added, `kimi-k3` and `kimi-k2.7-code-highspeed`, `MiniMax-M2.7-highspeed`,
  Mistral first-party rows, xAI `grok-4.5` / `grok-4.3` with long-context
  tiers, Gemini and Qwen limits, and RedNote's `dots3-note` preview as an
  OpenRouter row (no first-party API exists yet) — every number carries its
  source and a pinned test (#5485).
- Website: copy on codewhale.net rewritten in plain declarative sentences —
  one idea per sentence, numbers from the generated facts, no self-narration
  — with a voice sheet at docs/design/WEB_VOICE.md (#5483).
- CI: the release workflows no longer restore npm/cargo caches after
  checking out a caller-supplied SHA — the CodeQL cache-poisoning Highs
  #88–#107 are closed with a contract test over the workflow files (#5463).
- Compact TUI rows below 60 columns no longer reserve a hidden session-metrics
  strip, so narrow terminals reclaim the row instead of clipping the
  transcript (#5486).
- Ghostty's truecolor underwater field now uses a dedicated synchronized
  60 FPS lane instead of the legacy 30 FPS compatibility cap, with continuous
  caustic fades replacing visibly stepped color changes.
- Live reasoning's advertised `Space:expand` action now runs before the
  composer's first-character paste-burst hold, while spaces in an active paste
  remain payload. The newest reasoning preview also spends only genuinely free
  viewport rows before truncating instead of stopping at the fixed 10/12-row
  fallback on roomy terminals.
- Strict `cargo doc` builds no longer fail on bare URLs in rustdoc comments;
  the remaining links are explicit Markdown targets (#5489).

### Changed


- The model-facing `agent` tool advertises exactly 12 fields — `action`,
  `prompt`, `type`, `profile`, `name`, `agent_id`, `message`, `until`,
  `detached`, `worktree`, `write_roots`, `resume_from` — down from 33
  (#5324, refs #5123). Budgets (`max_steps`, `wall_time_secs`, `max_depth`),
  routing overrides (`model`, `model_strength`, `thinking`), worktree-path
  knobs, the deliberate/spawn-contract fields and the wait/status/interrupt
  extras moved off the advertised schema. Every removed field stays
  parse-accepted and honored unchanged (same contract as `token_budget`), so
  saved transcripts, ACP/MCP clients and Fleet configs replay as-is; the
  #5426/#5435 containment clamps are untouched. Child budgets now resolve
  from role defaults (60/120 turns, 1800 s wall time, unchanged clamps) and
  new `[subagents]` keys `default_max_steps` / `default_wall_time_secs`.
  Because the tool catalog is part of the session-pinned prompt prefix
  (docs/CACHE.md), upgrading re-fills the KV prefix once per session.
- TUI prose — user messages, assistant answers, and reasoning/thinking —
  now wraps at the full content width on wide terminals, matching
  tool/status cells, instead of stopping at a 105-column rail that left a
  dead right margin on ultrawide displays (#5436).
- Configured skill prompts are stable across session roots and operating
  systems: only custom configured roots hide their physical path, ordinary
  workspace/global skills keep a discoverable privacy-safe path, warning
  replacements are boundary-aware (including non-UTF-8 Unix paths), and
  Windows separators render as `/`. The skills prompt is also 50 bytes
  leaner without raising a runtime-contract ceiling (#5492, #5473).
- Auto-router classifier requests accept `[auto.router] timeout_secs`, while
  preserving the existing default when the key is absent (#5494).
- Every `ci.yml` job now has an explicit 10–90 minute timeout appropriate to
  its workload, bounding stale assigned runners instead of inheriting
  GitHub's six-hour default (#5495).
- The docs shell and shared web components now route localized copy through
  the typed dictionary spine; these are two incremental phases of #5337,
  not completion of the full epic (#5488, #5490).
- Dependency: rusqlite 0.40.2 (#5391).
- Documentation: stale A/B/C-tier references, provider defaults, module
  descriptions, and line anchors now match the current code (#5481).

### Added

- `[transcript] prose_measure` (positive integer, optional): caps prose
  wrap at N columns for owners who want a bounded reading measure on
  ultrawide terminals. `0` or absent keeps the full width; negative or
  non-integer values are rejected with a clear config error. Tool, diff,
  and status cells never inherit the cap (#5436).
- Localization: README translations for Français, Deutsch, 繁體中文, हिन्दी,
  Türkçe, Italiano, Polski, العربية and Català join the existing nine
  (#5451); codewhale.net routes fr, de, ca, hi, tr, it, pl and ar (with
  `dir="rtl"` plumbing) as partial locales (#5453).
- Docs: README Integrations section (incl. the DeepSeek Harness `dsh` plugin
  path, docs/INTEGRATIONS_DSH.md) localized across all READMEs; RFC keeping
  the deterministic-first auto-review hybrid (#5427); Claude Code parity
  reference for agents/workflows/plugins/skills
  (docs/design/CLAUDE_CODE_PARITY.md); config.example.toml / SUBAGENTS.md /
  TOOL_LIFECYCLE.md brought back in line with the code (#5447).
- `dsh` integration: the Codewhale palette is applied through the bundle
  profile via dsh's documented `overrideTokens` (on by default;
  `codewhale integrations dsh update --skin false` turns it off), replacing
  the 0.9.8 exported-CSS skin that dsh's inline body variables overrode
  (docs/design/DSH_BUNDLE_SKIN.md, docs/INTEGRATIONS_DSH.md) (#5469).
- `dsh` integration: an ambient ocean scene behind the DSH web UI — slow
  whale silhouettes, a school of `><>` glyph fish, bubbles — drawn on a
  canvas under a translucent veil of the Codewhale palette, plus an explicit
  responsive `WHALE BROTHERS / CODEWHALE × DEEPSEEK HARNESS` lockup; light
  and dark, ~30 fps capped, paused when hidden, a static frame under
  `prefers-reduced-motion`; on by default with the skin,
  `codewhale integrations dsh update --ocean false` turns it off (#5484).
- Fleet: agent shadowing is visible — a roster-row badge, a Layers block in
  agent detail, and a `doctor` "Fleet roster layers" section (JSON
  `operate_fleet.roster.multi_layer`), in all 15 TUI locales. Layer collapse
  and `[fleet.profiles]` migration stay for 0.9.10 (#5098).
- Sandbox: bwrap containers get the `--dev/--proc/--tmpfs` essentials plus
  configurable extra roots (`bwrap_ro_roots` / `bwrap_dev_roots`) so
  toolchains that live outside the workspace stay reachable read-only
  (#5410).
- Tests: `crates/tui/tests/README.md` states the keyless assembled-journey
  rule and maps the Auto-Review guardian acceptance items to the engine
  journeys that exercise them (#5361).
- OrcaRouter's default endpoint is classified as an aggregator billing
  surface, so pricing and session-cost reporting use the correct billing
  posture instead of treating it as a first-party provider (#5493).
- Dependencies: ratatui 0.30.2, thiserror 2.0.20.

### Removed

- `dsh` integration: the exported-CSS skin file and its "skin export" status
  line (superseded by the bundle-applied `overrideTokens` skin, #5469).

### Contributors

- Lstarsky0 (@Lstarsky0) — compact rows no longer reserve a hidden
  session-metrics strip (#5486); docs shell and shared component pick-text
  moved onto the typed dictionary spine (#5488, #5490).
- Sh1Zuku (@SparkofSpike) — topbar session title (#5481).
- hexin (@h3c-hexin) — a concrete route/offering output limit outranks the
  8,192-token compatibility guess for an uncatalogued model (#5461, closes
  #5460); web tool results use the noisy soft limit (#5474); owned direct
  model casing resolves safely (#5475); and configured-skill prompts stay
  stable across ephemeral roots and operating systems (#5492, #5473).
- Gabriel-Degret (@Gabriel-Degret) — configurable auto-router classifier
  timeout (#5494; first contribution).
- @asto18089 — diagnosed the Z.ai `glm-5.2` casing collision and wrote the
  first provider-scoped fix in Pinvou/CodeWhale#14 (carried upstream in
  #5475).
- Reports and reproductions that shaped this release: @hardy922 (context-
  window honesty, #5239), @redstar (bwrap extra roots, #5410), @all-lopezg
  (SSE UTF-8 garbling on DeepSeek Flash, #5374), @alitvak69 (unverified live
  pricing, #5241), and @wuisabel-gif (the macOS filtered-suite hang
  investigation on #5056).

## [0.9.8] - 2026-08-16

Codewhale v0.9.8 ships the remaining assigned finish. Remaining web
settings polish moves to v0.9.9. Prefab third-party templates that have
a published OpenAI-compatible host ship here (#5350).

### Fixed

- `sudo` (and `su`/setuid helpers) work again for wheel-group administrators
  who want Codewhale to be able to escalate: the Linux startup hardening's
  irreversible `PR_SET_NO_NEW_PRIVS` flag — inherited by every child process —
  is now skippable with `CODEWHALE_NO_NEW_PRIVS=0` (#5413). The flag stays on
  by default; the no-ptrace and no-core-dump measures are never skipped.

- Abort-class process deaths no longer poison the terminal (#5424). A
  stack overflow, allocation failure, or double panic skips the panic hook
  and every cleanup guard, which is how a v0.9.7 user's mid-turn exit left
  mouse capture leaking SGR sequences into their shell. An
  async-signal-safe handler now restores the terminal modes and appends a
  one-line cause marker to `~/.codewhale/crashes/last-fatal-signal.log`
  before re-raising, keeping the honest 128+signal wait status. A SIGKILL
  (OOM killer) remains uninterceptable by design.

### Changed

- Prompt-cache prefix is pinned for the session. The tool loop no longer
  recomposes the system prompt from disk on every model step, so an agent
  writing a file no longer busts the provider KV prefix cache mid-turn. The
  system prompt and tool catalog are re-composed only on a declared header
  change (`/model`, mode, goal, session resume), which re-pins under a logged
  reason; an undeclared change is reported as drift and the original pin is
  kept instead of silently becoming the new baseline. Workspace, AGENTS.md,
  skills, memory, and goal drift now reaches the model as one bounded
  `<context_update>` user message at the next user turn — a history append,
  not a header rewrite. `/cache stats` shows the pin reason, the last-miss
  reason, the undeclared-drift count, and the context-update count. See
  [docs/CACHE.md](docs/CACHE.md).

- Plugin compatibility is now per-component. A reviewed, trusted, enabled
  bundle that mixes Skills or MCP with unsupported commands, agents, hooks,
  LSP, native, filesystem-roots, or lifecycle-mutation declarations keeps the
  supported adapters active and reports the rest as inactive (`full` /
  `partial` / `unsupported`). All-unsupported bundles still cannot be enabled.
  The capability hash is now v2 and binds this build's activation policy, so
  older v1 receipts and any later adapter-enablement change fail closed as
  needs-review. Skills and each MCP transport re-request their own capability
  at the consumption boundary.

### Added

- Opt-in multiline composer mode (`composer_multiline_mode = true`) makes
  Enter insert a newline and Shift+Enter send. Alt+Enter, Ctrl+J, and supported
  Ctrl+Enter/Cmd+Enter behavior stays unchanged (#5345, @AiurArtanis).

- `/plugin marketplace add|list|show|remove|install` completes the
  federated marketplace journey (#5311). `add` reads one LOCAL catalog
  document in the real published schemas (Kimi, Claude, Codex, or
  Codewhale native) — no network, regular files only — and persists it
  beside the plugin state with the same hardened, fail-closed store.
  `list`/`show` render every candidate with per-entry diagnostics,
  display-only tiers, and honest install plans that say when Codewhale
  cannot fetch a source; `install` routes through the existing reviewed
  installer, so installed bundles still enter disabled and untrusted.
  Foreign auto-install policy (Codex `INSTALLED_BY_DEFAULT`) is visibly
  ignored; nothing is auto-installed, auto-trusted, or granted vendor
  trust.

- `/rc` attach now includes an observed `owner/name` git remote when the
  folder has a GitHub, CNB, or Gitee origin, so CWC can label the paired
  session. Paths stay off the wire. Reconnect after both this client and
  CWC #202 land to backfill existing empty rows.

- The local Runtime web client keeps the thread rail clipped so **New
  thread** cannot paint over the session fact chips. Chips wrap instead
  of sliding under the rail.

- Z.ai `GLM-5.3` is live on the Coding Plan and is now the default direct
  Z.ai model: `DEFAULT_ZAI_MODEL` resolves to `GLM-5.3` in both
  `codewhale-tui` and `codewhale-config`, and it is the first `/model` row
  after `/provider zai`. Explicit `GLM-5.2` selections (`model = "GLM-5.2"`
  and its `glm-5.2` aliases) keep their own id — only the default moved.
  Limits and reasoning options still inherit from `GLM-5.2` until Z.ai
  publishes distinct 5.3 numbers. No USD price is claimed. A live call
  can still 429 with entitlement code 1311 on accounts that are not
  provisioned for 5.3.

- The TUI transcript renders Markdown blockquotes (`>` lines) with a quote
  rail — nested quotes, inline bold/code/links, wrapped continuation rows, and
  selection copy that keeps the quote text and skips the rail chrome.

- Sub-agent details show the resolved model, fleet role, and type. Labels
  use the session/role name instead of a generic Agent N (#5371, #5287).

- Documented catalogue output ceilings (including DeepSeek V4's 384K maximum)
  remain authoritative bounds, while ordinary requests start at a safe 64K
  cap and explicit overrides can raise it within the resolved route window. A
  clean output-limit stop continues the turn instead of killing it (#5373,
  #5516, #5518). Thanks @sfdzhmr and @hxfhd for the route evidence.

- Ollama Cloud is a first-class hosted provider (`/provider ollama-cloud`)
  on the official OpenAI-compatible `https://ollama.com/v1` route. Local
  Ollama stays keyless. The exact released `ollama` + Cloud URL tuple keeps
  a bounded compatibility path across saved sessions, Fleet, and nested
  subagents; neighboring remotes stay custom and fail closed against
  inherited official credentials.

- Homebrew ships a `codewhale` formula. `brew tap Hmbown/deepseek-tui &&
  brew install codewhale` is the install path; `brew upgrade codewhale`
  updates it. The legacy `deepseek-tui` formula remains a deprecated alias
  for one overlap release.

- `/title [name|off]` sets a per-session tab/window title, shown as
  `[title] …` in front of the terminal window title (`Codewhale` /
  `reasoning…` / `using tool…` / `done`). The `title` config key supplies
  the default (`/config title … --save` persists it); multi-window
  workflows can tell parallel sessions apart at a glance. `/title` is
  independent of `/rename`, which keeps naming the session in the picker
  and composer. Control, bidi, and zero-width format characters are
  stripped from both the saved session name and the window title, so the
  picker, the Runtime API, `codewhale sessions`, and the OSC 0 tab title
  all carry the same escape-free text (#5419, #5430).
- Eden AI is a named OpenAI-compatible Chat Completions provider (`edenai`,
  aliases `eden-ai` / `eden_ai`) with `EDENAI_API_KEY`, global and EU base-URL
  overrides, a live provider-scoped model catalog, and
  `deepseek/deepseek-v4-pro` as the verified default. Generic reasoning fields
  stay omitted because Eden AI routes multiple upstream model families
  (#5422, Kai Nacke).
- Children (sub-agents and Fleet workers) inherit the session's permission
  posture faithfully: Auto-Review's deterministic floor and model guardian
  decide a worker's held calls (fail closed when unavailable, never a
  prompt); under Ask a held call is raised in the parent's approval UI and
  the worker waits visibly; Full Access still fails closed on the safety
  floor. Each prompt-less decision is a one-line note in that worker's
  transcript (focus mode) and an audit-log record.
- Worker role defaults keep what the role does not intend to withhold:
  every built-in role keeps network reads; `planner` may run read-only
  shell probes; `custom` inherits the parent's write/network/shell posture
  and is narrowed only by its explicit tool list or the spawning call.
  Read-only roles (`scout`, `reviewer`, `planner`, `verifier`,
  `consultant`) still never write the workspace. The focused worker's
  header states its effective posture from the runtime snapshot.
- `/workflow status`, `/workflow cancel [run_id]`, `/workflow settings`, and
  `/workflow help` are answered by Codewhale itself from the run journal and
  live run state — no model turn — and `/workflow run <path>` launches a
  checked-in workflow as-is. `/config workflow` and `/config goal` explain
  the effective tables. The workflow tool now honors the session `[workflow]`
  table (`automatic`, `auto_start_read_only`, `require_approval_for_writes`,
  limits) instead of product defaults.
- Goal mode enters as readily as DeepSeek Harness: the agent may create the
  session goal when a direct request describes a verifiable multi-turn end
  state, and Codewhale shows a one-line `Goal set` receipt with how to pause
  or clear it. Bare `/goal` shows plain progress (and how to continue when no
  turn is running), prints usage on an empty session instead of asking the
  model, and `/goal help|status` are reserved words.

- Whale Teams in the terminal: the six Signal Cut whale identities (Scout,
  Patch, Harbor, Echo, Keel, Lantern) appear as species badges on `/fleet`
  roster rows and worker rows, with an identity portrait in the roster detail
  pane and a six-state word (Resting, Thinking, Working, Waiting for you,
  Blocked, Offline) derived only from the child's real runtime status. Colors
  come from the theme tokens, every glyph has an ASCII fallback, and the
  working wake animates only under full motion. See
  `docs/design/WHALE_TEAMS_TUI.md`.
- A session metrics strip on the phase row (`4 turns · 108 steps │ LLM
  11m46s · Tool call 1m52s │ TTFT avg 1.5s · 120 tok/s │ Cache hit 99% │
  Input 9.3M`), on by default as the `session_metrics` footer item
  (`/statusline`, `[tui].status_items`). Every value comes from engine
  receipts — turn starts, per-model-call usage with stream time,
  time-to-first-token and whole-call time, tool start/complete edges, and
  provider-reported cache and input tokens. Cells without evidence are
  omitted, never estimated. `/status` prints the untrimmed line; the phase
  row sheds its lowest-value groups to fit the columns it actually has.
- Auto-Review decisions nobody was prompted for are now visible in the
  transcript as one-line notes: model-guardian allow/deny verdicts with
  their risk tier and stated reason, guardian failures (denied, fail
  closed), deterministic policy blocks, and holds Auto-Review denied
  without pausing. The audit log keeps the full record. `/permissions`
  ends with the active posture, what it decides on its own versus never,
  and the audit-log path. The footer's `Esc to interrupt` hint is
  localized. See `docs/design/AUTO_MODE_PARITY.md` for the Claude Code /
  Kimi Code parity ledger and follow-ups.
- `codewhale integrations dsh status|plan|connect|update|launch|disable|enable|remove`
  connects an existing official DeepSeek Harness (`dsh` 0.1.0-rc.6, verified)
  through Codewhale using only its documented seams: a `--patch` overlay that
  pins the exact Codewhale provider/model/endpoint identity (native
  `deepseek-official` route, or a hand-declared `openai-completions` route
  named `codewhale-<provider>` for OpenAI-compatible providers), the
  Codewhale permission posture exported as `DSH_PERMISSION_MODE`, and an
  append-only receipt. Codewhale writes only under
  `$CODEWHALE_HOME/integrations/dsh/`, never copies API keys or edits DSH
  files, never broadens permissions (`--allow-full-access` only mirrors an
  existing Codewhale full-access posture), and reports not-installed /
  offline / incompatible / detected / connected / stale-config /
  stale-version / disabled honestly. Anthropic Messages and OpenAI Responses
  routes are refused as not carriable. The documented DSH plugin path is an
  explicit opt-in: `install-bundle` materializes a Codewhale bundle package
  (`codewhale-dsh-bundle`, MIT notice retained) and installs it with
  `dsh plugin --profile codewhale add <path>` into a dedicated `codewhale`
  profile (pnpm required, reported truthfully when missing; `web`/`headless`
  untouched), so `dsh --profile codewhale` alone carries the identity;
  `update` regenerates the bundle patch and `remove-bundle` reverses it,
  leaving the DSH-owned profile directory in place. `/setup tools` and `codewhale doctor`
  show the read-only detection state; `doctor` also lists the DSH read-only
  credential consent alongside Codex and Grok. The optional `--skin` export
  writes a Codewhale token stylesheet generated from the TUI palette
  (Blue Stage dark/light, ombre water column, mode/permission/state colors,
  reduced-motion fallbacks); DSH exposes no custom-theme API, so the sheet is
  labeled an unsupported overlay and is never injected. See
  `docs/INTEGRATIONS_DSH.md`.

### Fixed

- Selecting the `google` provider kind resolved to the `antigravity`
  TUI identity (and vice versa): the agy provider entry was inserted at
  different positions in the config-level enum and the TUI's
  discriminant-indexed lookup table. The table now matches the enum, so
  provider pickers, sorted display, and kind round-trips are correct.

- The provider picker's key-entry stage accepted typed input and pastes
  for OAuth-only providers after `antigravity` declared OAuth
  acquisition; those gates now key off the OAuth acquisition class
  instead of a hard-coded provider identity.

- The webhook hook sink no longer panics when its HTTP client fails to
  build; it falls back to a default client (#5381, EvanProgramming).

- Session-index JSONL writes are serialized behind a process-wide mutex
  so concurrent state stores cannot drop an append during compaction
  (#5382, EvanProgramming; complements the cross-process file lock).

- A billed `max_tokens` stop followed by a transport error fails the turn
  instead of continuing into a second request. A clean output-limit stop
  still continues. Mid-size context windows keep the ordinary 65K internal
  reservation so compaction does not collapse to the 1K headroom floor
  when the catalogue documents a matching output ceiling.

- Thinking cycle, `/effort`, and Settings now walk each model's real ladder
  instead of the DeepSeek off/high/max shortcut. Grok 4.6 is
  auto/low/medium/high/xhigh (cannot disable); Grok 4.5 is
  auto/low/medium/high; first-party DeepSeek keeps a documented `low` tier.
  `/effort` persists and receipts through the same path as Ctrl+T.

- Google Gemini is its own backend (`/provider google`) on the official
  OpenAI-compatible route with thought-signature capture/replay and
  fail-closed replay for thinking models. Antigravity (`agy` 1.1.13) is
  a separate provider: consent-gated read-only import of the official
  CLI's login, then a text-only cloud-code stream
  (`/v1internal:streamGenerateContent`). Tools, images, and unknown SSE
  shapes fail closed. Gemini 3.7 Flash is not advertised until a live
  turn succeeds on this wire. The website 44-count still excludes
  Antigravity.

- DeepSeek Flash SSE on macOS no longer turns mid-character HTTP/2
  flushes into U+FFFD replacement characters (#5374). Invalid UTF-8
  fails the line instead of using lossy decode.

- `[workshop] read_result_max_bytes` and `tool_result_max_bytes` raise
  the model-visible read/tool-result floor; they never lower the
  compile-time defaults and cap at 2MiB (#5367).

- Fireworks and OpenCode Zen DeepSeek V4 Flash/Pro keep a bundled
  family rate when the live control plane is down, so session cost is
  not stuck on `unverified_live_pricing` (#5241). `kimi-k3` stays
  unpriced until a published rate exists.

- Provider setup ships a typed beginner template catalog (#5350). OpenCode
  Zen/Go stay first-class key-only rows with their documented hosts and
  curated models. SenseNova fills a named OpenAI-compatible table on the
  published `https://token.sensenova.cn/v1` host (`S` or `/provider setup
  sensenova`). Agnes is listed as unpublished because this repository has
  no published URL. `/provider` `P` and Settings → beginner templates open
  the list; `T` tests `/models` and refreshes status without treating 2xx
  as model-ready. `/model` names a failed Models.dev refresh as
  `refresh failed; catalog available` instead of `cache failed`.

- Privileged release workflows no longer restore rust-cache, sccache,
  or npm caches after checking out a caller-supplied SHA (CodeQL
  cache-poisoning #88–#106). Catalog drift no longer prints raw
  bundled/upstream blobs (#107).

- Cancelling a turn now cancels its foreground child agents with it.

- Empty compaction no longer wipes conversation history.

- Wide terminals and tmux panes fill the full available width again for the
  transcript and composer (#5322). The brief v0.9 session-shell side gutter
  is gone so expanding a pane rematerializes layout the same way shrinking
  does.

- The agent tool schema rejects empty calls.

- The local web client keeps recovered stream gaps closed, user questions
  answerable, manual bootstrap access intact, and streamed prose quiet for
  assistive tech.

- Website zh-Hans copy now says 宪章, matching the TUI pack (#5397,
  Lstarsky0).

- Public website provider facts include Google Gemini and Ollama Cloud
  (44 runnable routes). Antigravity stays credential-plane-only.
  Harvested from #5398 (Lstarsky0) with that correction.

- The website models page carries a truthful read-only settings preview
  built from repository facts; it never implies the site can change local
  configuration (#5370, #5411, mvanhorn).

- The canonical `ultra` reasoning effort now maps to each provider's
  maximum tier alongside the legacy `ultracode` alias, instead of being
  silently dropped (#5303, #5409, buiducnhat).

- Session titles truncate by character count, not byte offset, so
  multi-byte titles (CJK, emoji) cut at the intended width and word
  boundary instead of past the limit (#5415).
- Wide terminals and tmux panes fill the full available width again for the
  transcript and composer (#5322). The brief v0.9 session-shell side gutter is
  gone so expanding a pane rematerializes layout the same way shrinking does.
- The background verifier test drives the current libtest executable
  instead of the rustup `rustc` shim, so the TUI suite no longer depends
  on `$HOME` or holds the process-wide test environment lock across an
  async wait (#5056, #5423, Isabel Wu).

### Removed

- The source-structure budget ratchet (CI step, checker, baseline JSON).
  It measured line counts, not quality: every legitimate feature required
  a hand-edited ceiling and the accompanying "review" was self-review, so
  it bought ceremony, not protection. Behavior-measuring gates (dead-code,
  runtime-contract, persistence-backlog) stay enforced.
- DeepSeek can reuse a key already stored by official DeepSeek Harness
  (`dsh`) after
  `codewhale auth external-consent --provider deepseek --mode read-only`.
  Codewhale reads only `DEEPSEEK_API_KEY` from the exact granted
  `$DSH_HOME/.credentials.yaml` and never writes or refreshes that file.
- The TUI markdown parser now honors CommonMark fence-length rules: a ````
  opener is not closed by a shorter ``` line, so `>` content inside a longer
  fence stays literal code instead of escaping into a quote.
- Sub-agents finalize when the parent session id changes, so a closed
  session cannot block new children as a live owner (#5372).
- Child spawn-route receipts stay live and usage is deduped by response
  (#5366).
- Doctor keeps persisted setup readiness across first-run / update
  checkpoints (#5340).
- Approval default selection is applied and explained; agents are told
  when approvals are disabled (#5293).
- A `/models` 2xx probe is a connection check, not model readiness.
- Site layout uses one container, the ticker no longer implies false
  provider readiness, and install links stay in the active locale.

### Contributors

- Arlo (@xiaoray-blip) — MCP list responses omit `nextCursor` when there
  are no further pages (#5336, reported in #5335).
- EvanProgramming (@EvanProgramming) — webhook client panic fallback
  (#5381); session-index JSONL mutex (#5382).
- Lstarsky0 (@Lstarsky0) — session peek hides internal runtime events
  (#5376); thinking-ladder test re-pin (#5378); provider-count follow-ups
  (#5383/#5384); macOS agy fixture canonicalization (#5392); zh-Hans 宪章
  terminology (#5397); regenerated website facts harvested and corrected
  from #5398.
- Matt Van Horn (@mvanhorn) — read-only models settings preview on the
  website (#5411, fixes #5370).
- Nhat Bui (@buiducnhat) — canonical `ultra` reasoning effort mapped across
  provider effort tables (#5409); session titles truncated by character
  count, not byte offset (#5415).
- Sh1Zuku (@SparkofSpike) — `/title` and the session name in the terminal
  tab/window title, plus the mid-turn title deadlock fix (#5419).
- Kai Nacke (@redstar) — Eden AI provider registration, aliases,
  `EDENAI_API_KEY`, and the global/EU endpoints (#5422).
- Isabel Wu (@wuisabel-gif) — background verifier test isolated from
  rustup and `$HOME` (#5423, slice of #5056).

## [0.9.7] - 2026-08-12

Codewhale v0.9.7 keeps the catalog ordinary. Grok 4.6 lands as a normal catalog
row instead of a provider-shaped pile of special cases, OrcaRouter joins as a
named provider, and a panic-safety advisory in `lru` is cleared by lifting the
pin that caused it rather than living around it.

### Added

- Grok 4.6 is the direct xAI default, with the `grok` alias moving onto it and
  `grok-4.5` still explicitly selectable. Its 500K context, text/image input,
  tool and structured-output support, `low`/`medium`/`high`/`xhigh` reasoning
  efforts (default `high`), and server-side web search all come from the
  Models.dev-shaped catalog rather than model-specific code. `reasoning_effort`
  reaches the wire only on the exact first-party `https://api.x.ai/v1` route,
  and the usage-aware 200K-token pricing boundary is scoped to direct xAI so
  aggregator routes reusing the model slug cannot inherit xAI billing.
- OrcaRouter is a first-class named provider: `ORCAROUTER_API_KEY`, default base
  URL `https://api.orcarouter.ai/v1`, `deepseek/deepseek-v4-pro` default,
  `orcarouter/auto` routing, CLI `--provider` selector, and TUI picker entries
  (#5321).

### Changed

- Reasoning-effort normalization and the model picker read a model's published
  `reasoning_options` list from the catalog instead of collapsing every route to
  the historic Low/Medium ladder. Any catalog row that publishes an effort list
  keeps its own vocabulary.
- Docs record DeepSeek's live `DeepSeek-V4-Pro-0813` backend label while the
  callable API ID stays `deepseek-v4-pro`. No aliases are remapped and no
  `deepseek-v4-pro[1m]` selector is sent.

### Fixed

- Auto-Review once again executes proven read/build/test shell commands and
  bounded workspace writes without opening an approval modal. Explicit policy
  blocks, unknown tools, publish operations, secret actions, MCP mutations,
  and shell commands requiring approval still fail closed (#5323; reported by
  USTHzhanglu and root-caused by Lstarsky0).
- Copying a user or assistant message takes its canonical content instead of
  reserialized transcript lines, keeping role glyphs, continuation rails, and
  visual wrapping out of the clipboard while preserving authored Unicode,
  Markdown, and hard line breaks. Tool and Thinking cells stay on the existing
  full-transcript path (#5319).
- `load_session` no longer runs crash recovery on every read. Snapshot reads go
  through a side-effect-free `load_session_snapshot` and recovery is explicit
  via `recover_session_for_resume`, so an embedding host inspecting a durable
  session while a tool is still running no longer gets a spurious crash repair
  (#5320).

### Security

- `lru` moves to 0.18 to clear RUSTSEC-2026-0253, where `LruCache::pop()` was
  not panic-safe and could leave dangling list pointers. The `ratatui-core`
  `=0.1.0` pin that transitively forced `lru` ^0.16 is lifted, so
  `ColorCompatBackend` now answers `get_cursor_position()` from tracked cursor
  state — the upstream-recommended workaround for the startup CPR race
  (ratatui/ratatui#2483, ratatui/ratatui#2640) that the pin originally worked
  around. `ratatui` itself stays pinned at `=0.30.0`, so the API surface is
  unchanged.

### Known issues

- The integration test
  `exec_persistent_service::failed_exec_kills_pending_service_and_exits_nonzero`
  is a confirmed flake under parallel load ("service pid file never appeared").
  It passes in isolation and is unrelated to any v0.9.7 change.

### Contributors

- XhesicaFrost (@XhesicaFrost) — canonical message copy (#5319).
- h3c-hexin (@h3c-hexin) — session snapshot and crash-recovery split (#5320).
- XiaoHuo888-hue (@XiaoHuo888-hue) — OrcaRouter provider registration (#5321).
- USTHzhanglu (@USTHzhanglu) — Auto-Review regression report and Windows
  evidence (#5323).
- Lstarsky0 (@Lstarsky0) — Auto-Review regression root-cause analysis (#5323).

## [0.9.6] - 2026-08-11

Codewhale v0.9.6 is a subtractive release: fewer runtime guards, one stable
prompt, truthful provider endings, and a smaller compaction path that preserves
the provider cache. The changes were grounded by matched Terminal-Bench 2.1
runs against Pi 0.8.41 and by dogfooding repeated manual compaction.

### Added

- `web_search` defaults to Firecrawl Cloud without an API key; keyless requests
  are headerless and quota-bounded, while an optional user key raises limits.
- Green web builds on `main` now emit an actionable manual-deploy reminder, so
  site changes cannot quietly appear shipped while Cloudflare still serves an
  older revision.
- Mistral AI is a first-class provider route, including Codestral models,
  first-party reasoning support, authentication, picker entries, and aliases.
- Headless `Bash` can transfer explicitly requested persistent Unix services
  out of an exec run, with ownership and cleanup receipts.
- `/remote-env` opens hosted Work from the current GitHub or CNB branch tip and
  states exactly which unpushed, dirty, ignored, secret, and session state stays
  local.
- Linux ARM64 release and nightly assets are static musl builds with native
  launch checks.
- Maintainers can report observed daily active installs from the same anonymous,
  aggregate telemetry dataset; no additional client data is collected.
- Fleet-dispatched members under a read-only evidence (no-network) ceiling now
  keep the `Web` tool's read-only `search` and `fetch` actions — parity with an
  ordinary scout — while every reaching surface (`web.run`, `fetch_url`,
  `github`, MCP) stays denied and the sentinel-backed capability envelope
  remains the fail-closed backstop.
- `/fleet setup` can show an optional, deterministic, unratified role-to-model
  advisory built only from configured ready routes. Accept, edit, and reject
  all remain inside the existing human-reviewed profile save boundary; the
  advisory never launches a Fleet or writes a second configuration.
- `/update` checks for a newer Codewhale release and installs it from inside
  the TUI, while `tui_help` gives agents the same command and key map users see.
- Markdown file paths render as OSC 8 links where the terminal supports them,
  and every agent row can open that agent's transcript directly.
- ACP editor sessions can execute multi-round file, search, Git, patch, and
  explicitly enabled shell tool calls through the shared Runtime registry.
  Shell access requires both the client's terminal capability and Codewhale's
  headless shell opt-in, and cancellation stops an in-flight tool before the
  turn returns (#5225 by @rafaelcavalheri).
- Lowercase `read` returns bounded typed PNG, JPEG, GIF, and WebP results to
  image-capable Chat, Responses, Anthropic, and ACP routes. Text-only routes
  receive an explicit omission receipt; image bytes never spill into ordinary
  transcript, export, compaction, or relay text.

### Changed

- Anonymous usage counting is on by default for fresh installs and disclosed in
  a native first-run Codewhale modal with an immediate opt-out. Prior declines
  remain off. Codewhale does not collect conversations, code, prompts, files,
  repo or branch names, credentials, model content, or per-turn activity
  timelines.
- Wide terminals use a responsive, full-screen ocean canvas with modest
  gutters: prose keeps a readable measure while tools, diffs, work surfaces,
  the composer, and status chrome can use the available width. Turn and major
  activity seams breathe without padding every call inside a tool group.
- Root CLI help describes product actions directly instead of exposing internal
  TUI/runtime layers.
- `Bash action="wait"` now blocks by default when a wait is requested; callers
  can still ask for a nonblocking snapshot, and persistent service ownership
  remains explicit.
- Compaction is one cache-stable summary request followed by one committed
  replacement summary and a bounded recent-message tail. Older saved sessions
  still restore.
- Ask, Work, Auto-Review, and Full Access share one stable base prompt. Modes
  continue to differ through permissions and the live tool catalog; the former
  Act label is now Work throughout the product and shipped locales.
- Full Access now auto-approves non-bypassable tools consistently, and the
  default choice shown on ordinary approval cards is configurable.
- Model, context-window, dispatch-name, and nested-agent spawn receipts report
  the route and limits actually used rather than silently substituting a
  guessed identity.
- Child-agent launches mint one immutable route receipt before admission and
  preserve it through status, interruption, completion, resume, Work Graph,
  and ledger projections, so provider/model attribution cannot drift (#5305).
- Goal runs no longer stop because of internal continuation, repeated-gap, or
  unanswered-question guards. Explicit user limits and terminal goal states
  remain authoritative.
- Account-owned `/rc` remote control now keeps exclusive ownership and a
  crash-recoverable delivery journal until the server acknowledges terminal,
  approval, failure, and snapshot state.
- `todo_write` is an optional progress surface rather than required model
  ceremony.
- New turns use one small, stable toolbox: `read`, `write`, `edit`, `bash`,
  `agent`, `todo_write`, and `tool_search`. The optional progress tool stays
  visible as familiar working memory; specialized native, Web, MCP, plugin,
  memory, task, and verification tools are policy-filtered and searchable;
  activated schemas stay in a bounded per-conversation cache. Every sub-agent
  keeps its own search and cache, including policy-allowed Web research, while
  forked context and parent activations remain warm starts rather than allowlists.
- The direct file and shell schemas follow Pi's deliberately small contract:
  bounded complete-line reads, hash-free writes, unambiguous multi-edit with
  BOM/CRLF preservation and conservative fuzzy matching, and one foreground
  `bash` command with a bounded chronological output tail. Modes change
  execution authority, not those primitive names.
- Codewhale no longer re-states the To-do list to the model. The model learns
  what is on the list from the tool result its own `todo_write` call returned,
  which is ordinary conversation history — the same way Pi's To-do works. The
  transient `<codewhale:work_state>` block that used to ride the tail of every
  parent turn-loop and sub-agent step request is gone, along with the stable
  system prefix being disturbed by list changes. A snapshot is still shown once,
  where a person asked for it: the `<codewhale:fork_state>` block a newly forked
  sub-agent is handed, `/relay` handoff instructions, and the agent card. The
  complete To-do stays visible in the UI. A structural test asserts real
  outbound provider request bodies do not carry the list.
- Scout and Reviewer name the read-only investigator roles. Both expose exactly
  one shell entry point — canonical lowercase `bash`, bounded by the strict
  read-only classifier — and the legacy `Bash` alias stays denied in the catalog
  and at dispatch. Previously a case-insensitive name match let a call spelled
  `Bash` execute through that carve-out, returning raw shell to a read-only role.

### Fixed

- Sending more context while a lowercase `bash` command is running now moves
  the command to `/jobs` and returns a successful running receipt instead of
  falsely reporting `Command exited with code -1`; the process keeps running
  and its completion still arrives through the normal runtime event.

- First-run usage disclosure now opens as a native Codewhale modal instead of a
  shell questionnaire before application startup. Telemetry remains unarmed
  until the native choice is made, and an in-memory Disable choice governs the
  current session even when its preference cannot be saved.
- `/compact` completion, failure, queued, duplicate, and mailbox outcomes are
  durable transcript receipts instead of short-lived toasts. A stray terminal
  event can no longer leave every later compaction stuck as already running.
- Compaction now follows Codex's simple transcript shape: recent user context
  followed by one ordinary history checkpoint. It never appends the summary,
  the To-do list, or volatile shell/worker state to the standing system prompt;
  reloads migrate the persisted carrier back into exactly one history item.
- Automatic compaction uses a percentage of the real context window, clamped to
  the route's spendable ceiling. Pressure comes from the current parent-route
  prompt, not cumulative billing or child-model usage.
- Compaction, review, verify, routing, setup, Fleet, MCP, RLM, vision,
  translation, and sub-agent calls inherit the resolved route's normal output,
  sampling, and reasoning policy. Small internal-task token caps no longer
  truncate thinking routes or special-case individual providers.
- Incomplete provider responses fail truthfully across ordinary turns and every
  internal model consumer. Partial text stays interrupted, pending tool calls do
  not execute, and billed usage is retained.
- Transport-only `(reasoning omitted)` placeholders no longer enter new
  transcripts and are filtered from restored sessions. Reasoning expand/collapse
  actions stay attached to the exact rendered cell, including after replacement,
  restore, filtering, and resize (#5291).
- Step-budget exhaustion is a typed failure and cannot release a pending
  persistent service. Cancellation after terminal usage still charges the turn.
- Deferred tools now preserve a completed result when a provider reuses its
  tool-call ID on the retry turn, preventing successful plugin calls from
  entering a repeated execution loop.
- Website setup, provider, diagnostics, Fleet, and single-runtime claims now
  match the source candidate.
- Opening the sub-agent register no longer hides the to-do list: the Agents
  panel shows the full register and the durable checklist together, and the
  register header is a two-way door that returns to Tasks on a second click.
- The ⌥V / Alt+V details chord opens the selected work-surface row's own
  inspector instead of the transcript's nearest tool cell, so a selected
  to-do row shows its own content rather than the latest reasoning.
- The first-run usage disclosure now asks a clear question — "Help improve
  Codewhale?" — with unambiguous "Yes, keep anonymous counts" / "No, turn off
  tracking" choices in every shipped locale, and states the persistent opt-out
  command. Consent semantics are unchanged: telemetry stays unarmed until a
  choice is made.
- macOS screencapture screenshots referenced in a message are copied to a
  stable attachments directory the moment the message is received, and the
  reference is rewritten to the stable path, so the image still exists when
  the agent reads it. Only files under a screencapture "Temporary Items"
  directory are touched; copies are idempotent and a failed copy keeps the
  original reference.
- Manual `/compact` during an active turn now queues even when the engine's
  bounded op mailbox is saturated. The request defers client-side, retries as
  mailbox slots free, and cannot latch as already running after it settles.
- Interactive `/load`, startup `--resume`, and `/resume` picker paths preserve
  the persisted provider, endpoint, and model identity; picker resume also
  leaves a durable transcript receipt.
- Relative `mcp_config_path` values no longer depend on the launch directory or
  silently load an empty server pool: Codewhale warns and falls back to the
  user-global MCP configuration. Explicit absolute paths remain authoritative.
- Alibaba Model Studio `qwen3.8-max` and `qwen3.8-max-preview` still stream
  their current reasoning, but no longer replay historical `reasoning_content`
  that those routes do not accept. Historical reasoning replay is now gated by
  the exact provider/API/model contract, so unknown `*-thinking` lookalikes
  fail closed while documented Qwen, Kimi, DeepSeek, Mistral, Anthropic, and
  Responses continuity rules remain intact.
- Compatibility File/patch calls retain optional content-hash guards when a
  caller supplies them. The new direct `write` and `edit` schemas do not expose
  hash or prior-read ceremony.
- Shell previews hold back incomplete UTF-8 sequences instead of emitting
  replacement characters, and compaction receipts report token deltas.
- Nested agents may narrow but can never widen their inherited depth budget
  (#5317 by @ousamabenyounes).
- Container publication now assembles AMD64 and ARM64 images in parallel on
  native runners from the already-verified static release binaries, then
  publishes and checks one multi-architecture manifest. It no longer rebuilds
  both targets through the single long-running QEMU job that lost its runner.

- Google Gemini is its own backend (`/provider google`) on the official
  OpenAI-compatible route with thought-signature capture/replay and
  fail-closed replay for thinking models. Antigravity (`agy` 1.1.13) joins
  as a separate credential-plane provider: consent-gated read-only import
  of the official CLI's login with `ANTIGRAVITY_API_KEY`/`AGY_ADC_AUTH`
  precedence; requests fail closed until the cloud-code wire protocol is
  implemented.

### Removed

- The no-progress guard, repeated-read guard, and injected tool-error strategy
  coaching. Productive polling, repeated inspection, and model-owned recovery
  are no longer interrupted by runtime heuristics.
- Never-wired decision-card, keybinding, hover, shell-execution, engine-op, and
  release-script paths were deleted so the supported runtime has one route for
  each behavior.

### Contributors

- Xavier Pestel (@xavierpestel-ai) — Mistral AI provider route (#5295).
- Ben Younes (@ousamabenyounes) — inherited nested-agent depth cap (#5317).
- Rafael Cavalheri (@rafaelcavalheri) — ACP agentic tool turns (#5225).

## [0.9.5] - 2026-08-08

Codewhale v0.9.5 consolidates the terminal application into one compiled
runtime while preserving the familiar `codewhale` and `codew` commands. It
also expands the managed Runtime API, makes session and Fleet work easier to
inspect and resume, and removes the hidden local continuation backstop that
could end productive work without a final assistant response.

### Added

- **`model = "auto"` for prompt-based tier selection**: When set, the
  dispatcher analyses the user's prompt before delegating to the TUI and
  selects `deepseek-v4-pro` for complex tasks or `deepseek-v4-flash` for simple
  tasks (PR #5257).
- Runtime API controls for persistent goals, bounded memory inspection, MCP
  server and skill lifecycle management, and durable Fleet receipt evidence.
- Append-only session-tree history with `/tree`, `/branch`, `/fork`, and
  `/resume`, plus `/rc` remote control and managed login.
- A unified Fleet roster for built-in dispatch postures and a pinned indicator
  that keeps active background work visible above the composer.
- Incremental MCP registry refreshes that return the local snapshot immediately
  and update it in the background.
- Scout and Reviewer agents can use a bounded direct-command evidence shell for
  read-only workspace, Git, and GitHub inspection, and can keep private working
  notes in their own To-do while the durable transcript retains their evidence.

### Changed

- `codewhale-cli` now contains the terminal runtime directly. Release installers
  expose byte-identical `codewhale` and `codew` commands without a separate TUI
  executable. v0.9.5 introduced deprecated `codewhale-tui-*` release filenames
  as byte-identical compatibility copies; later releases retain those filenames
  while installed v0.9.4 clients remain supported upgrade sources.
- Startup release checks cache successful lookups for one hour. The updater
  downloads and verifies the primary runtime once, then refreshes any existing
  `codew` or legacy `codewhale-tui` command paths from the same bytes.
- Headless `codewhale exec` runs and verifier benchmark rollouts no longer
  impose a 100-step default. `--max-turns` remains available as an explicit
  opt-in ceiling; Fleet workers retain their separately configured budget.
- Goal token and time budgets are telemetry rather than default stop
  conditions, and automatic goal continuation is unlimited unless the user
  explicitly configures a continuation ceiling.
- Command-palette and slash-completion shadowing now share one alias-aware
  discovery contract.
- The website install guidance, localized product copy, navigation controls,
  social metadata, and Cloudflare build pipeline now describe and deploy the
  same one-runtime release contract.

### Fixed

- The hidden 20-step no-user-input backstop no longer ends productive turns.
  Tool results, queued steering, child completions, REPL feedback, and goal
  continuations can all reach the next provider step and a final assistant
  response; explicit user-configured limits and genuine stuck-loop guards remain.
- Complete error details are directly inspectable after a failure instead of
  leaving the terminal with a clipped, unrecoverable error fragment.
- A newly minted OAuth credential is adopted in the same provider-selection
  flow instead of requiring a second picker trip.
- Fresh session titles can replace a stale cached `New Session` placeholder,
  unknown model context limits fail loudly, and release/source-install fallbacks
  no longer request binaries removed by the single-runtime conversion.

### Contributors

- [Sh1Zuku](https://github.com/SparkofSpike) (`@SparkofSpike`) fixed stale
  cached session titles that could pin the `New Session` placeholder.
- [Paulo Aboim Pinto](https://github.com/aboimpinto) (`@aboimpinto`) built the
  shared alias-aware command discovery contract and acceptance coverage.
- [Sun Zhenyuan](https://github.com/bistack) (`@bistack`) contributed the
  background incremental MCP Registry refresh.
- [SKY ZHAO](https://github.com/skyzhao1223) (`@skyzhao1223`) contributed
  prompt-based `model = "auto"` routing in PR #5257.

---

Older releases: [CHANGELOG.md](https://github.com/codewhale-hq/CodeWhale/blob/main/CHANGELOG.md) and [docs/CHANGELOG_ARCHIVE.md](https://github.com/codewhale-hq/CodeWhale/blob/main/docs/CHANGELOG_ARCHIVE.md).
