# Published DeepSeek Harness packages in Codewhale

## Survey at DSH 0.4.0-rc.1 (2026-12-27)

`scripts/dsh-plugin-acceptance/dsh_survey.py` installs, reviews, enables and
starts each package in a real Engine with its own throwaway home. On macOS
arm64, with a source build and no network access after the inputs were fetched:

| Packages | Installed | Fully running | Running in part |
| --- | --- | --- | --- |
| 27 bundles DSH offers its users, at 0.4.0-rc.1 | 26 | 0 | 5 |
| 17 marketplace packages, at their pinned versions | 17 | 6 | 0 |
| The newest version of those 17 | 16 | 2 | 3 |

None of the five official bundles that run in part adds a working tool,
command, hook or view yet. Most official bundles stop on a service Codewhale
does not provide: `workingDirectory`, `fs`, `subprocess`, `sandboxPolicy`,
`typert`, `mcpManager`, `cliAccounts` or `deepseekAuth`. The marketplace
packages that run fully are `@michengai/dsh-btw`, `@michengai/dsh-code-review`,
`dsh-image-gen`, `@liustack/modlens`, `@linxin666/dsh-client-ui-skill-explorer`
and `@linxin666/dsh-client-ui-task-board`. Linux and Windows were not measured.

## Earlier measurements at DSH 0.2.x

On the `0.10.5` source build (`6f093967ae3`, macOS arm64, default network
policy, no model provider calls). Except for the first bullet, these figures
were measured at that commit, not at current `main`; the pinned lifecycle table
is still due for requalification before 0.10.5:

- **Requalification on the DSH `0.2.2-rc.5` build (`aace1d6c470`, 2026-11-30):**
  despite the `0.2.2-rc.2..rc.5` host and importer changes since the figures
  below (`@deepseek-ai/dsh-error`, the guard and attachment shims, the
  importer's version range), the direct cold-activate survey over the same 36
  tarballs reproduces them exactly: **15 of 36** activate, 1 has no server entry, 20
  fail on the same causes (missing third-party npm packages, policy
  boundaries). `@deepseek-harness-tui/dsh-tui` `0.20.2` (peer ranges list
  `0.2.2-rc.2..rc.5`) passes peer resolution and stops, like `0.19.0`, only on
  the third-party `emoji-regex` package. Extension-host suites: Node 534
  passed, 0 failed; Bun 535 passed, 0 failed. The pinned lifecycle table was
  not rerun on this build.
- **Pinned 33-row Engine lifecycle (`dsh_acceptance.py run`):** **13 of 33**
  packages pass every local Engine lifecycle step (`admission.preview`,
  `install`, `trust`, `enable`, `restart_retained`, `revoke`, `uninstall`, and
  `security.no_key_leak`; provider and desktop slot steps remain `UNAVAILABLE`),
  **3 of 33** match their pinned `BLOCKED` admission refusals
  (`dsh-agent-squad`, `dsh-im`, `dsh-archive-manager`), and **17 of 33** stop
  cleanly at `registry.npmjs.org` network approval (**0** stop at the 2 MiB
  scan limit).
- **Direct plugin-host cold-activate (all 36 surveyed tarballs, without
  `npm install`):** **15 of 36** activate cleanly in the plugin host,
  registering **18 tools**, **9 commands**, and **2 hooks** (`dsh-image-gen` 6
  tools, `dsh-client-ui-task-board` 8 tools + 1 hook, `modsearch` 2 tools,
  `modlens` 1 tool, `dsh-code-review` 1 tool + 3 commands, `dsh-btw` 3 commands
  + 1 hook, `dsh-pet` 3 commands, plus 8 zero-registration plugins). Of the
  remaining 21: **14** fail only on missing third-party npm packages in the raw
  tarball (zero missing `@deepseek-ai/*` peers prior to npm staging), **6** hit
  explicit policy or runtime boundaries, and **1** (`dsh-web-ui`) has no server
  entry.
- **Prior `0.10.3` scripted-turn check:** `@michengai/dsh-code-review` 1.0.9
  ran its `dsh_code_review` tool end to end in one terminal turn against a
  scripted local model (starting its reviewer sub-agent and returning its
  report). Review quality with a real model was not tested.

This page lists the published DeepSeek Harness (DSH) packages we qualified,
unmodified, in Codewhale. The services and limits behind each row are in
[DSH plugin compatibility](DSH_PLUGIN_COMPAT.md).

## How this was tested

Built from source on 2026-11-24 (`0.10.5` wave-3 build `6f093967ae3`, macOS
arm64, Node runtime). Two checks ran with zero model-provider calls:

1. **Pinned 33-row Engine lifecycle:** `scripts/dsh-plugin-acceptance/dsh_acceptance.py`
   (`selftest` 15/15 passed; `pins` 33/33 SHA-256 verified) drove every pinned
   row through `/v1/apps/plugins` on a throwaway `CODEWHALE_HOME` with
   `--enable extension_host` and default network policy (no `--allow-provider`).
2. **Direct plugin-host cold-activate:** each of the 36 SHA-256-pinned
   survey tarballs was extracted without `npm install` and activated directly
   against `crates/engine/extension-host/dist/codewhale-extension-host.mjs`
   with an isolated `data_dir`.

Earlier `0.10.3` npm-approved terminal checks and the scripted local-model turn
for `dsh-code-review` are marked where carried forward. Nothing here was run on
Windows, Linux, Bun, or live Desktop slot mounts.

## What the columns mean

**Status in the terminal** is what happens on this build with the default
network policy:

- **activates**: the plugin host logs the plugin as active.
- **fails: …**: import, review, trust and enable succeed, but the plugin does
  not activate, and the host log names what it is missing.
- **stops at import review: …**: `codewhale plugins import dsh` refuses
  before anything is installed.

**Where it belongs** is our reading of the package and its failure:

- **terminal**: it has a headless part a terminal can host.
- **desktop or web only**: its main purpose is a web panel or client UI that
  a terminal cannot show. This means the package was designed for a desktop or
  web host. It does not mean it works in the Codewhale desktop app: none of
  these packages was verified there, and the Engine's plugin web server route
  exists but no package's panel has been verified through it in those clients.
- **refused by policy**: it needs an authority Codewhale keeps in its core,
  and the policy is named.
- **needs a host service not built yet**: it needs a service or module the
  plugin host does not provide, named in the row.

**Checked** says where the status comes from: **this build** means the
package was run again on the build described above; **0.10.3 survey** means
the status is from the 0.10.3 run, carried forward because the cause is in
code this change did not touch, with the changed wording of its message
predicted from the code.

## Packages

Counts on `0.10.5` (`6f093967ae3`, default network policy, no provider calls),
measured at that commit. `main` has moved on since, and the counts are due for
requalification before 0.10.5 ships:
in the pinned 33-row Engine lifecycle, **13** pass full local lifecycle, **3**
match pinned `BLOCKED` admission refusals (`dsh-agent-squad`, `dsh-im`,
`dsh-archive-manager`), and **17** stop cleanly at `registry.npmjs.org` network
approval (**0** at the 2 MiB scan limit). In direct plugin-host
cold-activate across all 36 tarballs (no `npm install`), **15** activate,
**14** fail only on missing third-party npm packages, **6** hit explicit
policy/runtime boundaries, and **1** (`dsh-web-ui`) has no server entry.

The Runtime plugin list and detail include `native_service_state` for plugins with native entries. Desktop can read the exact UI revision with `GET /v1/apps/plugins/{selector}/service` and the quoted `If-Match` grant. This loopback read returns `revision` and `state` without starting code. A stale grant returns HTTP 412. An enabled plugin can serve reviewed UI assets before its backend starts. The first route request using that UI revision starts the matching reviewed service. A failed backend reports `failed`. A user plugin with an active service in another workspace reports `workspace_conflict` until that attachment retires. A fresh revision requires a new grant. `@nanmicoder/dsh-agent-teams` 0.1.29 ships bundled as a first-party default plugin (enabled by default with an off switch) and activates cleanly with owner-scoped subagent delivery, continuable setup, `agent/pre-step`, and root prompt sections; third-party plugins keep the shared `subagents` refusal.

### Bundled Agent Teams in development builds

Turn on the experimental extension host and restart the Engine. In Desktop,
open **Customize → Plugins → Installed** and review the bundled Agent Teams
package. An installed panel can display static assets before the user grants
the native service permission to run. The service reports `needs_review`
until a review is recorded. The host stores team plans and mail in its private
plugin data directory, grouped by workspace. The plugin does not need write
access to project folders. Use team tools to read task status. Project file
checks are outside this private storage view.

Choose `/agent-teams` in a local conversation and give the captain a goal.
The bundled tool stages the roster and tasks. **Approve & Run** asks Desktop
to show the approval message. Sending it creates a separate user turn. The
web panel has no tool invocation ticket and cannot grant itself approval.
Review any subsequent tool requests in the conversation.

Members use the captain's session model route. The captain can use
`agent_teams_status` to collect unread reports, check failed attempts and
schedule tasks whose dependencies are complete. **Stop** cancels unfinished
work for that conversation. After a stop, the Engine refuses
`agent_teams_resume` and `create_task` with `resume` unless the user sends
exactly `I approve resuming the stopped Agent Teams work.` in that turn. After
launch, adding or removing a member needs a turn where the user sends exactly
`I approve the changed Agent Teams roster.` Each approval covers one call.

When only the extension host restarts, the next assignment starts the member
again under its saved identity, persona and tool policy, without its earlier
conversation. Staged rosters remain editable after a restart. The plugin
checks the saved plan phase while holding the team lock on each change.
Separately installed copies retain ordinary third-party restrictions.

### Previously checked packages

| Package | Version | Status in `0.10.5` (default network policy) | Where it belongs | Checked |
| --- | --- | --- | --- | --- |
| `@michengai/dsh-code-review` | 1.0.9 | passes local Engine lifecycle; cold-activates (1 tool `dsh_code_review`, 3 commands; `/review` renamed to avoid built-in collision; Chinese UI because no host language setting is exposed) | terminal | 0.10.5 build (+ 0.10.3 scripted tool turn) |
| `dsh-anchored-standard` | 1.2.1 | passes local Engine lifecycle; cold-activates and registers nothing (preset installer) | terminal | 0.10.5 build |
| `dsh-plugin-model-proxy` | 0.1.6 | stops at import review: npm network approval (`undici` missing offline). With npm approved (0.10.3): activates and registers nothing | terminal | 0.10.5 build + 0.10.3 npm approved |
| `@michengai/dsh-btw` | 1.3.7 | passes local Engine lifecycle; cold-activates registering 3 commands and 1 hook (`ctx.tools.guard` blocker cleared; `fork` sub-agent provider still not implemented) | terminal | 0.10.5 build |
| `@linxin666/dsh-liangshen` | 0.4.16 | passes local Engine lifecycle; cold-activates (`agentPresets` service now provided; registers no tools/commands) | terminal | 0.10.5 build |
| `@michengai/dsh-automation` | 1.0.22 | passes local Engine lifecycle; direct cold-activate fails on `@deepseek-ai/dsh-user-approval` (`@deepseek-ai/dsh-workspace` blocker cleared) | refused by policy: scheduled runs set approval policy to `never`, and approval authority stays with Codewhale core | 0.10.5 build |
| `@nanmicoder/dsh-agent-teams` | 0.1.29 | bundled first-party default plugin (enabled by default with off switch; third-party installs keep the `subagents` refusal) | terminal + desktop/web panel | 0.10.5 build |
| `dsh-context` | 0.83.0 | stops at import review: npm network approval (`zod` missing offline). Pure `deriveEventMessage` export is now provided in `0.10.5` | needs npm approval (`zod`) | 0.10.5 build |
| `dsh-whale-widget` | 0.4.2 | passes local Engine lifecycle; cold-activates (0 tools/commands; balance widget UI still requires desktop/web client slot) | desktop or web only | 0.10.5 build |
| `@michengai/dsh-codex-ui` | 2.0.21 | passes local Engine lifecycle; cold-activates (0 tools/commands; UI skin requires desktop/web client slot) | desktop or web only | 0.10.5 build |
| `@linxin666/dsh-client-ui-skill-explorer` | 0.4.16 | passes local Engine lifecycle; cold-activates (0 tools/commands; web panel requires desktop/web client slot) | desktop or web only | 0.10.5 build |
| `@linxin666/dsh-client-ui-git-graph` | 0.4.14 | passes local Engine lifecycle; direct cold-activate fails: requires `subprocess` (core-owned) | refused by policy: `subprocess` belongs to Codewhale core | 0.10.5 build |
| `@linxin666/dsh-client-ui-task-board` | 0.4.16 | passes local Engine lifecycle; cold-activates registering **8 tools** and **1 hook** (`ReasoningEffortId` and `typertGateway`/`workspaceRegistry` blockers cleared) | terminal + desktop/web panel | 0.10.5 build |
| `dsh-image-gen` | 0.11.1 | passes local Engine lifecycle; cold-activates registering **6 tools** (`attachments` blocker cleared) | terminal | 0.10.5 build |
| `dsh-cost-meter` | 1.9.62 | stops at import review: npm network approval (`acorn` missing offline) | needs npm approval | 0.10.5 build |
| `@anionex/dsh-vision-toolkit` | 0.1.49 | stops at import review: npm network approval (`tar` missing offline) | needs npm approval | 0.10.5 build |
| `@dfy-plugins/dsh-image-generation` | 0.1.4 | stops at import review: npm network approval (`@dfy-plugins/resource-core` missing offline) | needs npm approval | 0.10.5 build |
| `@goodandready/dsh-image-gen` | 0.12.27 | stops at import review: npm network approval (`sharp` missing offline) | needs npm approval | 0.10.5 build |
| `@michengai/dsh-agency-agents` | 1.2.27 | stops at import review: npm network approval (`zod` missing offline) | needs npm approval | 0.10.5 build |
| `@liustack/modsearch` | 5.10.12 | stops at import review: npm network approval; direct cold-activate passes registering **2 tools** | terminal (needs npm approval on import) | 0.10.5 build |
| `@liustack/modlens` | 3.27.3 | stops at import review: npm network approval; direct cold-activate passes registering **1 tool** | terminal (needs npm approval on import) | 0.10.5 build |
| `@michengai/dsh-im-connect` | 1.0.34 | stops at import review: npm network approval (`undici` missing offline) | needs npm approval | 0.10.5 build |
| `dsh-mnemon` | 0.5.43 | stops at import review: npm network approval (`dsh-mnemon-source-memory-spaces` missing offline) | needs npm approval | 0.10.5 build |
| `@deepseek-harness-tui/dsh-tui` | 0.19.0 | stops at import review: npm network approval (`emoji-regex` missing offline) | needs npm approval | 0.10.5 build |
| `@michengai/dsh-skills-manager` | 1.4.0 | stops at import review: npm network approval (`fflate` missing offline) | desktop or web only | 0.10.5 build |
| `dsh-pocket` | 2.12.0 | stops at import review: npm network approval; direct cold-activate passes (0 tools/commands) | desktop or web only | 0.10.5 build |
| `dshmarket` | 1.73.17 | stops at import review: npm network approval (`js-yaml` missing offline) | desktop or web only | 0.10.5 build |
| `dsh-better-sidebar` | 0.30.1 | stops at import review: npm network approval (`ws` missing offline) | desktop or web only | 0.10.5 build |
| `@linxin666/dsh-web-all` | 0.4.16 | direct cold-activate passes (0 tools/commands; not in 33-row `pins.json`) | desktop or web only | 0.10.5 build |
| `dsh-pet` | 0.4.7 | stops at import review: npm network approval (2 MiB scan-limit refusal cleared); direct cold-activate passes registering **3 commands** | desktop or web only | 0.10.5 build |
| `dsh-univer-office` | 0.4.0 | stops at import review: npm network approval (2 MiB scan-limit refusal cleared; `@puppeteer/browsers` missing offline) | desktop or web only | 0.10.5 build |
| `@changfenhuang/dsh-genui` | 0.16.0 | passes local Engine lifecycle (2 MiB scan-limit refusal cleared); direct cold-activate fails: system prompt sections are only available on a child agent's `agent/created` context | refused by policy: root-agent system prompt sections | 0.10.5 build |

Pinned `BLOCKED` admission refusals (all 3 verified matching exact pinned basis
in `0.10.5`): `dsh-agent-squad` (direct cold-activate also refused on root
`systemPrompt.section`), `dsh-im` (direct cold-activate passes with 0
registrations), and `dsh-archive-manager` (direct cold-activate throws
`TypeError`). Client-only without server entry: `DamonKoy-dsh-web-ui`
(`dsh-web-ui` 0.1.1).
