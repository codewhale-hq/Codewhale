# Codewhale User Guide

This guide is for your first hour with Codewhale. It explains the main
workflow, the important safety controls, and where to go next when you need a
complete reference.

Codewhale has deeper reference documents for installation, configuration,
providers, modes, keybindings, tools, and operations. Use this page as a guided
walkthrough, then follow the "Next" links when you need every option.

## 1. Welcome to Codewhale

Codewhale is a coding agent you use from the desktop app or the terminal. You
run it in a workspace, give it a task, and it can use structured tools to
inspect files, run commands, edit code, and report back with evidence.

The important difference from a normal chat model is that Codewhale is built
around a harness:

- It keeps the active workspace and session visible.
- It routes each turn through explicit modes and approval rules.
- It shows tool calls in the transcript instead of hiding the work.
- It can preserve sessions, fork conversations, and continue later.
- It can run sub-agents for focused background work.

You can use Codewhale for small questions:

```text
Explain the authentication flow in this repository.
```

You can also use it for multi-step work:

```text
Find the failing validation path, propose a fix, and wait for my approval
before editing files.
```

For a new repository, start conservatively. Ask Codewhale to explore and plan
before asking it to change files. That gives you a reviewable path and makes it
easier to catch wrong assumptions early.

Next: [ARCHITECTURE.md](ARCHITECTURE.md) explains the internal harness and
runtime model.

## 2. First Launch

To use the desktop app, follow the [desktop app section](INSTALL.md#desktop-app)
of the installation guide; the rest of this guide covers the terminal app.

For a new macOS or Linux installation, use the official GitHub release.
The installer verifies the release checksums and provides the same runtime
under the `codewhale` and `codew` command names:

```bash
curl -fsSL https://codewhale.net/install.sh | sh
```

Windows users should choose the matching installer or archive from
[GitHub Releases](https://github.com/codewhale-hq/Codewhale/releases/latest).
For an existing direct install, use `codewhale update --check`, then
`codewhale update`. npm and Cargo remain secondary packaging routes; Cargo
also supports source builds where a compatible prebuilt is unavailable.
For occupied directories, package-managed installs, and PATH setup, follow
[the installation and migration guide](INSTALL.md#recommended-official-github-releases).
Android/Termux uses its own [preview archive or source-build path](INSTALL.md#android--termux-arm64).

Docker is also available when you want an isolated runtime. Pull
`ghcr.io/codewhale-hq/codewhale:latest` or [build it from source](DOCKER.md#building-locally).

```bash
docker volume create codewhale-home
docker run --rm -it \
  -e DEEPSEEK_API_KEY="$DEEPSEEK_API_KEY" \
  -v codewhale-home:/home/codewhale/.codewhale \
  -v "$PWD:/workspace" \
  -w /workspace \
  ghcr.io/codewhale-hq/codewhale:latest
```

Once the install directory is on PATH, launch Codewhale from the repository or
directory you want it to work in:

```bash
codewhale
```

For the default GitHub installer destination, you can use
`"$HOME/.local/bin/codewhale"` until that directory is on PATH.

On first launch, Codewhale opens the composer, even with no key or route.
With no key or route, workspace trust is asked once a provider is connected;
otherwise only when the folder requires a decision. A provider is asked for
when you send your first message: the message stays in the box while you sign
in, use your own key, or choose a model on this computer. The provider step also
has an explicit offline route.

Everything optional stays available after that. Use `/setup` for the
progressive setup and repair guide, `/settings` for the full typed editor, and
`/constitution` when you want your own constitution on top of the bundled one.
The localized telemetry choice appears only after the workspace is ready and
does not block the composer.

No provider is chosen for you. You can also save a key before or after the
first launch. For example, for DeepSeek:

```bash
codewhale auth set --provider deepseek
```

You can also provide a key through the environment:

```bash
export DEEPSEEK_API_KEY="your-key"
codewhale
```

New Codewhale config is stored under `~/.codewhale/config.toml`. The first
startup migrates a legacy `~/.deepseek/` tree into `~/.codewhale/` once and
tells you what moved; reads use `~/.codewhale/` afterwards.

Use `/constitution` to review or change standing guidance. After setup, run a
doctor check:

```bash
codewhale doctor
```

It prints a short verdict: whether Codewhale is ready, what works, what needs
attention and the next step. `codewhale doctor --full` prints every check.

Use the JSON form when you need a machine-readable report for an issue:

```bash
codewhale doctor --json
```

Both forms are offline by default. They report structural configuration and
literal unknown/not-probed credential states without loading workspace `.env`
credentials, opening secret/OAuth files, probing a keyring, contacting a
provider, or starting MCP servers. Use `--check-updates`, `--probe-api`,
`--probe-local`, or `--probe-mcp` only when you intentionally want that live
boundary. JSON remains offline and does not accept live flags.

JSON reports credential `source` separately from literal `availability`.
Configured environment, external-auth, OAuth, consent, and secret-store sources
remain `not_probed`; their declaration alone does not make Setup or fleet ready.
Only a structurally present literal config value, or a route where credentials
are not required, certifies offline readiness. A legacy secret-store sentinel on
a route that cannot use the shared store is reported separately as
`secret_store_unavailable`/`unavailable`, not as eligible or merely unknown.

Both `doctor` and `doctor --json` also include a session-recovery diagnostic
that compares legacy session filenames against the current store and reports
one of `isolated`, `no_legacy_sessions`, `migration_pending`,
`migration_incomplete`, `migration_complete`, or `scan_failed`; it never reads
session contents. Use `migration_pending` or `migration_incomplete` as your
cue to finish the legacy `~/.deepseek` → `~/.codewhale` migration described
above. Setting an explicit `CODEWHALE_HOME` suppresses this ambient inspection
and the startup migration.

Next: [INSTALL.md](INSTALL.md) covers platform-specific install paths,
[CONFIGURATION.md](CONFIGURATION.md) covers config resolution, and
[PROVIDERS.md](PROVIDERS.md) covers provider IDs and credentials.

## 3. Your First Task

For a bounded first task, open an existing project folder and launch Codewhale:

```bash
cd /path/to/your/project
codewhale
```

Replace `/path/to/your/project` with your folder. Choose Plan, then paste this
into the message box:

```text
Read one source file in this project and explain what it does. Cite its file
path and the lines that support your explanation. Do not edit files or run
commands.
```

The model receives the file content it needs to answer. Open the cited file
yourself and compare the cited lines with the explanation. This task is
complete when you can confirm what the file does and the cited evidence
supports the answer. Ask about any mismatch. If setup fails or no reply
arrives, follow [the troubleshooting steps](INSTALL.md#13-troubleshooting).
You can configure a Fleet after this; it is not required for your first task.


Start with a read-only task in a real workspace:

```text
Map the repository structure and tell me where the CLI entrypoint lives.
```

Then ask for a focused plan:

```text
I want to add a small validation for empty config values. Inspect the relevant
code and propose the smallest safe change before editing anything.
```

When you are ready for edits, be specific about the acceptance criteria:

```text
Implement the validation you proposed. Keep the change scoped to config
parsing, add or update the narrowest test, and run the relevant check.
```

Good first prompts include four details:

- The outcome you want.
- The files, feature, or behavior you care about.
- What is out of scope.
- What verification should count as done.

For example:

```text
Fix the broken provider error message in the config loader. Do not change the
provider registry. Add a regression test and run only the config crate tests.
```

If you are not sure where the bug is, say that:

```text
Investigate why `codewhale doctor` reports the wrong provider. Do not edit
files yet. Return the likely cause, evidence, and a proposed patch plan.
```

Codewhale works best when you let investigation and implementation happen in
separate steps for unfamiliar code. For small, well-understood changes, a
single implementation request is fine.

Next: [MODES.md](MODES.md) explains when to use Plan and Work.

## 4. Understanding the Interface

The interactive TUI has a few stable regions:

- Header: current session, active model, mode, and high-level status.
- Transcript: the conversation, tool calls, command output summaries, and
  model responses.
- Composer: where you type prompts, slash commands, and file mentions.
- Workbar: the strip under the composer (or an optional side workbar) that
  holds the active goal, the to-do list, and sub-agents. Rows stay for the
  whole session — finished work reads as done rather than disappearing — and
  clicking a row (or pressing `Enter` on it) opens its detail.
- Status and footer areas: live activity, queued follow-ups, and short command
  hints.

When the model asks a question (`request_user_input`), a bottom sheet opens
over the transcript rather than a centered overlay. The conversation stays
visible above it. Use `PageUp`/`PageDown`, `Home`/`End`, or modified `↑`/`↓`
(`Ctrl`, `Alt`, or `Shift`) to review the transcript while the sheet stays open.
The mouse wheel scrolls the transcript above the sheet and the question content
over the sheet itself. Moving the highlight or typing brings that content back
into view after wheel browsing. Use `↑`/`↓` to move, `Enter` to confirm, `←`/`h`
to go back to a previous question, and `Esc` to cancel the whole request.
Every question offers an "Other" row for a custom response; that text stays on
screen while you type. Keys for the sheet are in [KEYBINDINGS.md](KEYBINDINGS.md).

If the question sheet is gone from the screen while the request is still
unanswered (a surface opened over it, or a failed submit), Home is the way
back. While the request is pending, the card shows an **Action required** row
above every other row; clicking it, or arrowing onto it and pressing `Enter`,
brings the sheet back to the front. When the sheet was only buried under
another surface it returns with the questions you already answered intact;
when it had been dropped entirely, it is rebuilt from the request and starts
at the first question again.

Your answer is recorded in the transcript as your own message, directly under
the call that asked, so a choice stays readable after the sheet closes. It
behaves like any prompt: the pinned header carries it once it scrolls above the
viewport, and clicking that header returns to it. When the request asked more
than one question, each answer is prefixed with the header that asked it;
skipped questions are left out.

The message is rebuilt when a session is resumed, from the request and the
answer saved with the call, so the choice and its jump target survive `/resume`
and a branch switch. It is wording rather than a replayed recording: a saved
answer that can no longer be read leaves the call and its result on screen
without that message.

Run `/statusline` to choose the status readings, or set `[tui].status_items`
in `config.toml`. Each reading appears once. Moving or hiding the workbar
can change where you see it.

The available keys are `mode`, `model`, `context_percent`, `cost`, `balance`,
`cache`, `tokens`, `ttft`, `output_rate`, `workspace` and `git_branch`.
`balance` works with prepaid providers including DeepSeek, DeepSeekCN,
OpenRouter and SiliconFlow. Omit `status_items` to keep the built-in
selection or set it to `[]` to clear that selection.

`workspace` is on by default and `git_branch` is opt-in. The workspace chip shows
the folder name, and clicking it opens the folder picker; linked worktrees include its parent to distinguish repeated names. The
branch chip shows the current branch or a short detached HEAD SHA, with `(wt)`
for linked worktrees. Both keep the last 24 display columns when long. Git
metadata refreshes in the background on the existing 15-second cadence and
when a refresh is requested; unavailable Git data removes the branch chip.
These identify the active session workspace. The full path remains in `/status`.

The default selection includes `context_percent`. As the context fills,
the water gets darker. At 80% a warning suggests making room.

The keys `status`, `agents`, `reasoning_replay`, `prefix_stability`,
`last_tool_elapsed` and `rate_limit` were retired in 0.9.13:
they drove nothing. Old configuration files still load — the retired keys are
ignored with a warning in the log.

Use `[tui].posture_bar` and `[tui].metrics_line` to choose how much space
the controls take. Both accept `full`, `compact` and `hidden`. The defaults
are `full` for the posture bar and `compact` for metrics. Use lowercase in
TOML. The `/config` command accepts either case.

Try `/config posture_bar compact` to reduce hints. Use
`/config metrics_line hidden` to give that row back to the conversation.
These presets preserve your `/statusline` selection.

The default selection includes mode, model, context, cost and the folder. Open `/status` for
session diagnostics. Use `/statusline` to add `ttft`, `output_rate`, `cache`
or `tokens`. Both timing readings work in full and compact rows. For cache
and token counts, choose `/config metrics_line full`. Space previews changes
in the picker, Enter saves them, and Esc restores your previous settings. Legacy `session_metrics` still enables
both readings. The pair shows: `ttft 1.5s` — the mean time to first streamed token — and `120 avg tok/s`,
the session's provider-reported output tokens divided by the measured request
seconds for those same calls. The rate includes connection setup, time to first
token and pauses within a response, and excludes tools and idle time between
calls. It measures effective request throughput, not decoder speed. Streaming
and non-streaming calls follow the same rule; receipts without individual
request timing are excluded from both tokens and time. While a request runs,
the last measured average stays visible. Both readings use the same
accumulators `/status` prints in full. Missing evidence is omitted rather than
estimated. On narrow rows the pair sheds before cost and context.

Click the work line for a turn to see its file reads, commands and edits.
`/receipts` lists what the session did, one line per action; see
[What Codewhale records](#what-codewhale-records). If a command fails, use the
visible failure output as part of your next instruction instead of starting
over.

The composer accepts normal prompts and slash commands. Type `/` to discover
available commands. Use file mentions when you want the model to focus on a
specific file or directory instead of searching broadly.

The workbar is useful when a turn spans multiple steps. It keeps the goal,
the to-do list, and agent state visible while the transcript continues to
grow — including after the work settles, so you can still open what happened.

Keyboard shortcuts vary by context, terminal, and platform. This guide avoids
duplicating the full shortcut catalog so it does not drift from the TUI.

Next: [KEYBINDINGS.md](KEYBINDINGS.md) is the complete shortcut reference.

## 5. Modes

Codewhale has two visible TUI modes:

| Mode | Use it for | Default posture |
| --- | --- | --- |
| Plan | Exploration, design, and review before changes | Read-only investigation |
| Work | Normal multi-step coding work | Tool use with approval gates |

Switch modes from the TUI with the mode picker:

```text
/mode
```

Or switch directly:

```text
/mode plan
/mode work
```

`operate` still parses, as Work, so an older setting or script keeps working.

Plan mode is the safest place to start in an unfamiliar repository. It is for
inspection and decision-making, not file edits.
When a Plan turn successfully finishes a nonempty response, Codewhale asks
how to continue, including when the plan is plain text. **Work (Ask)**,
**Work (Accept Edits)** and **Work (Auto-Review)** switch to Work with that
permission and send the exact approved response as the next message. Existing To-dos from that turn are
preserved; a prose-only plan adds one pending item without replacing unrelated
work. If Codewhale cannot prepare the work state, it stays in Plan without
starting the task. **Keep planning**, or `Esc`, stays in Plan. You can also
type feedback there to have the plan revised. The question appears only when
the composer is empty and no other view is open; `/mode work` always works.

Work mode is the default for most contribution work. It lets Codewhale read,
run checks, and edit files while keeping risky actions behind approval gates.

Work keeps that direct tool surface and its approval, sandbox, shell,
ask-rule, and repository protections. Small or tightly coupled work stays
direct. Multi-step delegation uses a compact Workflow plan with dependencies,
bounded scopes, and completion evidence passed between steps. Fleet configures
and manages those same sub-agents and their roles. One bounded, independent
task can use a direct agent; continued work reuses it through `followup`.
`codewhale dispatch "<task>"` runs work on a Codewhale cloud computer when
your account has access. Cloud availability and admission come from the account
service.

Local work needs no Codewhale account. In 0.10.6,
`codewhale account status` shows the [account](ACCOUNT.md) for this profile.
`/login` opens account sign-in inside the
TUI, with a browser link and code, Copy, and Cancel. `/connect` connects a model provider or local model. Signing in
preserves your selected model and unsent message. An account connection is
separate from usable model access.

`/logout`, `codewhale logout` and `codewhale account logout` sign out of
Codewhale while keeping local model connections and conversations. To remove
all saved provider credentials as well, use `codewhale logout --all`; that
operation asks for confirmation (`--all --yes` confirms non-interactively).

For trusted workspaces where you intentionally want actions to proceed without
approval prompts, select the Full Access permission posture with `Shift+Tab`.
Do not use Full Access in a repository you do not trust.

Modes are separate from model routing. The `Shift+Tab` permission dial steps
Ask → Accept Edits → Plan → Auto-Review → Full Access, while `/model auto`
controls model and thinking selection for turns.

You can also change approval behavior from `/config` by editing the approval
mode. Use this only when you understand how it changes tool execution.

Next: [MODES.md](MODES.md) has the full mode, approval, and trust-mode
reference.

## 6. Slash Commands

Slash commands are typed into the composer. They are useful when you want to
change Codewhale state directly instead of asking the model in natural
language.

Common commands for first-time users:

| Command | Use |
| --- | --- |
| `/mode` | Open the mode picker or switch with `/mode agent` |
| `/model` | Select a model or use `/model auto` |
| `/provider` | Pick the active API provider |
| `/fleet [task]` | Have the current agent coordinate work in this conversation. Use `/fleet off` to leave Fleet mode |
| `/agents` | Manage individual saved agents |
| `/fleet members` | Inspect the Fleet roster |
| `/fleet saved` | Pick or switch among named saved fleets |
| `/fleet context` | List shared project notes or read one with `/fleet context read <name>` |
| `/fleet board` | Inspect missions. Use `/fleet board list` for the shared task list and `add`, `claim`, or `done` to update it |
| `/view-plan` | Open the session plan. Use `save`, `edit`, or `build` for that plan |
| `/cd [path]` | Change folder. Bare `/cd` opens the folder picker; `/workspace` is the same command |
| `/worktree` | Open the Git worktree manager. `/workspace worktrees` opens the same view |
| `/context limit <tokens>` | Set the model’s context window. `/context limit reset` restores automatic sizing |
| `/goal` | Set a persistent objective the agent works toward across turns; bare `/goal` shows progress |
| `/workflow` | Orchestrate the current work as a Workflow; `status`, `cancel`, `settings` answer without a model turn |
| `/workflows` | Open the live Workflow run dashboard: every run this workspace's journal keeps, with phases, children, progress, and host-side cancel |
| `/config` | Edit runtime and provider settings |
| `/settings` | Open the typed settings editor; `/settings text` prints the resolved values |
| `/statusline` | Choose which footer status chips are visible |
| `/anchor` | Pin a fact that stays when Codewhale makes room; `/anchor list` and `/anchor remove <n>` manage pins |
| `/structcopy` | Copy one session object (`turn <n>`, `tool <call-id>`, `plan`, `workflow <run-id>`) as redacted JSON |
| `/remote-env` | Show hosted Work options; `/remote-env open` opens new hosted Work from a GitHub or CNB branch tip |
| `/color` | Give this chat's composer box its own color: bare `/color` cycles red, orange, amber, green, cyan, blue, purple and pink, `/color blue` picks one, `/color off` returns to the theme |
| `/receipts` | List what this session did: files changed, commands run, web and MCP calls, agents, approvals and who gave them, failures |
| `/compact` | Summarize long context to recover token budget |
| `/purge` | Let the agent propose messages to remove, shorten or archive; nothing changes until you confirm the preview |
| `/copy` | Copy the last completed assistant response to the clipboard |
| `/export` | Copy the conversation, or save it as Markdown, HTML or JSON; see [Exporting a conversation](#exporting-a-conversation) |
| `/review` | Ask for a structured review workflow |
| `/memory` | Inspect or manage memory when enabled |
| `/mcp` | Configure or inspect MCP server integration |
| `/plugin` | Review and manage disabled-by-default local plugin bundles |
| `/rc` | Hand this exact session to the signed-in Codewhale web app |

Toolbox commands stay searchable when you type them directly: `/models`
fetches live endpoint IDs, `/modeldb` opens the bundled model reference, and
`/rlm` loads a file or block of text into a working context that stays
available for the rest of the session.

Use `/provider` when you want to switch away from the default DeepSeek route.
Provider IDs, environment variables, model defaults, and capability notes are
kept in the provider registry document.

Soft-auto multi-agent work: [AUTOMATIC_WORKFLOWS.md](AUTOMATIC_WORKFLOWS.md).

Posting Codewhale PR reviews as a bot identity:
[GITHUB_APP.md](GITHUB_APP.md).

Next for durable multi-worker work: [FLEET_WORKFLOW_TUTORIAL.md](FLEET_WORKFLOW_TUTORIAL.md)
walks through fleet task specs, monitoring, and Workflow authoring.

Fleet is the public noun for the durable roster. `codewhale fleet …` is
the command and `/fleet` the slash command. The Fleet name is
shared by what has to stay stable across versions: the durable ledger
`.codewhale/fleet.jsonl`, saved rosters `fleets/<name>.toml`, the `[fleet]`
config table, and the `codewhale workflow run --fleet` flag.

Use `/model auto` when you want Codewhale to choose the model and thinking
level per turn. When the DeepSeek routing model is available, Auto may select
any runnable provider/model pair in the redacted inventory. That classification
sends the latest request (capped at 4,000 characters) plus a bounded summary of
up to six recent context rows (900 characters each) to
`DeepSeek / deepseek-flash`. Credentials, endpoints, and provider error text
are not included in the inventory. Without that router, Auto uses a local,
provider-aware heuristic and sends no routing request. If a classifier attempt
fails validation or errors, Auto falls back to that heuristic while retaining
the attempted classifier data path in the turn receipt.

The `/model` picker states which data path is available and shows the last
resolved route. `Ctrl+O` opens the reasoning detail for the selected or current
turn; `Ctrl+Alt+O` (or `/turn inspect`) opens the whole-turn Turn Inspector,
whose model-route section records the concrete provider/model, strong/fast pair,
selected tier, selection scope, route reason, and whether the classifier received
routing context. Use a
fixed model when you need repeatable comparisons, a strict provider boundary,
or no classification request.

Use `/compact` when a session gets long and the model starts carrying too much
history. Compaction trades raw transcript detail for a concise working summary.
If the summary would take as much space as the original conversation or more,
Codewhale keeps the original. The summary request still counts toward usage.
Use `/compact <focus>` to request a specific handoff even when it takes more space.

Use `/purge` to drop specific messages instead. The model proposes the changes,
and a preview lists every message that would be removed, shortened or archived,
with a short excerpt. Choose **Apply purge** to make exactly those changes, or
**Cancel** to keep the conversation as it is. `Esc` or `Ctrl+C` also stops a purge while
the model is still working out what to propose. A session that cannot show the
preview refuses to purge unless it runs with Full Access.

### Viewing the live transcript

Run `/transcript` to open a view of the current conversation that follows new
output. Use `PageUp` and `PageDown` to scroll. Scrolling up pauses automatic
following. Press `End` to return to the latest output and resume following, or
`Esc` to return to the composer.

### Exporting a conversation

`/export` copies a redacted transcript to the clipboard. `/export file` saves
it instead, and the file format follows the extension:

```text
/export file                     auto-named Markdown under the Codewhale exports folder
/export file notes.html          a self-contained HTML page (light and dark, no scripts)
/export file notes.json          structured JSON with typed message blocks
/export file notes.md --no-tools Markdown without tool calls and results
/export file notes.md --force    replace an existing file
/export turn                     the latest turn as a handoff note
```

`--format md|html|json` overrides the extension, and `--format html` or
`--format json` on its own writes an auto-named file. HTML and JSON are
file-only because a clipboard paste would lose their structure. Auto-named
files are `codewhale-<title>-<timestamp>.<ext>` in `<codewhale home>/exports`.
`~` is expanded, quotes keep a path with spaces together, and an existing file
is never replaced without `--force`.

Every format omits the system prompt and internal reasoning, redacts
secret-like values and credential-bearing URLs, and fences tool output so it
cannot forge a heading or a message. `/share` publishes the same HTML page as a
secret gist after a confirmation.

This guide intentionally does not list every command. The command surface
changes more often than the onboarding flow, and the TUI command palette is the
source of truth while you are inside a session.

Next: [CONFIGURATION.md](CONFIGURATION.md) covers runtime settings and
[MCP.md](MCP.md) covers Model Context Protocol integration.
[PLUGIN_BUNDLES.md](PLUGIN_BUNDLES.md) covers the disabled-by-default bundle
inventory, capability review, and namespaced Skill/MCP activation boundary.

## 7. Working with Tools

Codewhale tools are structured actions. Instead of only producing prose, the
model can call tools to inspect and change the workspace.

Examples of tool-backed work include:

- Reading a file before explaining it.
- Searching for call sites before proposing a refactor.
- Running a focused test command.
- Applying a small patch.
- Opening a sub-agent for parallel investigation.

Tool use is governed by mode, approvals, and sandbox policy. The exact behavior
depends on the current mode and config, but the basic rule is simple: start in
Plan for read-only exploration, use Work for normal changes, and reserve Full
Access for trusted automation.

The workspace boundary matters. Codewhale is expected to work in the directory
you launched it from or the workspace you configured. Be explicit when a task
should stay inside a repo:

```text
Only inspect and edit files under this repository. Do not touch parent
directories or global config.
```

When a command needs network, writes outside the workspace, or a risky shell
operation, expect an approval prompt unless you have configured more permissive
behavior.

Good tool instructions are concrete:

```text
Run the narrowest test that covers this parser change. If it fails, report the
failure and stop before broadening the test scope.
```

Avoid asking for broad cleanup during a focused fix. Smaller tool scopes make
the transcript easier to review and the final diff easier to merge.

Next: [TOOL_SURFACE.md](TOOL_SURFACE.md) lists the tool surface and
[SANDBOX.md](SANDBOX.md) explains sandbox behavior.

### What Codewhale records

Codewhale keeps these records on your machine, under `~/.codewhale/`:

- **The session.** `sessions/<id>.json` holds the full conversation,
  including every tool call and its result text. App and `codewhale serve`
  threads keep each call as a turn item under `tasks/runtime/`, with its
  input, status, start and end time, and structured result.
- **Approvals.** `sessions/<id>/approval_receipts.jsonl` records every
  approval Codewhale asked for, the decision, and who made it: you, a
  session rule, or the active posture. App threads also record each decision
  in their event log. A call that ran without asking (Full Access, an allow
  rule, a remembered grant) has no approval record; the posture each turn
  ran under is saved with the turn.
- **Undo points.** `/undo` takes back your last request and its proven file
  changes. `/undo select` lets you choose the first request to undo along with
  all later requests, with visible checking, restoring and saving progress.
  Neither command changes your access mode. File reversal requires the
  request's own recorded tool executions, complete restore points and files
  that still match what those executions left. Missing or incomplete records,
  including older sessions or turns run with snapshots disabled, cause a
  refusal that preserves the files and conversation. `/undo force` cannot
  bypass these checks. A request with no file-writing work can rewind only its
  conversation. Esc Esc also rewinds the conversation only.
- **Agent restores.** If you ask the agent to use `revert_turn`, the default
  target is the start of the previous turn in this session. Restoring that
  snapshot also removes edits made during the current turn. Read the warning
  before approving. A turn with no file changes still counts. Repeating the
  request can undo an earlier restore and bring those edits back. If a
  starting snapshot is missing or inconsistent, the agent refuses the
  restore. Use `/restore` to review the available snapshots yourself.
- **Workspace restores.** `/restore` selects
  an explicit workspace snapshot and can overwrite later edits; it requires
  `/trust on` or Full Access.
- **Security events.** `audit.log` records credential changes, hook
  environment key names, compaction passes, the terminal's approval
  routing, and Auto-Review verdicts. It is not a list of what a session did.

To see what a session did, run `/receipts`, or from a shell:

```bash
codewhale receipts --last
codewhale receipts <session-id> --format json
```

A receipt says what it cannot show. A terminal session's receipt lists the
files a command changed from each turn's workspace snapshots; a Runtime
thread's lists only file tools. Terminal sessions do not save a passing
command's exit code or how long each call took. A call Codewhale blocked
before it started (Auto-Review, a policy, invalid input) is listed as
blocked, with the reason, and is not counted as run. [RECEIPTS.md](RECEIPTS.md) has the full contract.

## 8. Sub-agents and Parallel Work

Sub-agents are background child agents. The parent session gives a child a
focused task, receives an agent id, and can continue working while the child
runs.

The main orchestration tool is:

- `agent`: start a focused child with a task and role. The child runs in the
  background and returns a compact receipt plus transcript handle.

You normally do not need to call these tools directly. Ask for parallel work in
plain language:

```text
Open one read-only explorer for the config crate and another for the TUI
provider picker. Have both return file references and risks before we plan the
fix.
```

Useful roles include:

| Role | Good for |
| --- | --- |
| `general` | Multi-step tasks; the default when no role is specified |
| `explore` | Read-only code mapping |
| `plan` | Design and migration planning |
| `review` | Bug-focused review of an existing change |
| `implementer` | A tightly specified edit |
| `verifier` | Running checks and reporting pass/fail evidence |

Sub-agents are most useful when work can be separated cleanly. Do not use them
for tiny edits, and do not ask multiple agents to write the same files at the
same time.

### How long work stays coherent

Work that spans many turns does not rely on an ever-growing chat transcript.
This is ordinary Agent behavior — there is nothing to turn on and no separate
workflow to learn:

- A working context stays loaded for the session. Large source material and the
  durable transcript are held as data the agent can search and slice, and useful
  variables and imports survive across turns.
- Workflow composes independent `task(...)` calls and parallel fan-out.
- `agent` messages and follow-ups coordinate active children directly.
- Goals retain the durable objective across the work.

`/rlm <file-or-text>` points that working context at a specific file or block
of text. The historic action-shaped `rlm` tool remains registered only so older
sessions replay, and is deliberately not taught to new model turns.

Next: [SUBAGENTS.md](SUBAGENTS.md) covers roles, lifecycle, concurrency, and
output contracts.

## 9. Skills

Skills are reusable instruction packs. A skill is usually a `SKILL.md` file
that teaches Codewhale how to perform a recurring workflow, use a tool family,
or follow a project convention.

Use skills when a task has a repeatable process:

- Reviewing a specific kind of PR.
- Working with a document or spreadsheet format.
- Following a team release checklist.
- Using a project-specific memory or wiki workflow.

Inside the TUI, `/skill <name>` activates a skill when one is available, and
bare `/skills` opens Plugins → Skills (owned-only inventory, no network).
Use `/skills manage` for the manager and
`/skills <prefix>`, `/skills inspect`, `/skills --remote`, `/skills suggest <task>`,
or `/skills sync` for the text/registry paths. Suggestions rank the remote
catalog but never install or activate anything. The command palette can also
surface skill entries alongside normal slash commands.

Good skills are narrow. They should tell the model what workflow to follow,
what evidence to collect, and what to avoid. They should not hide credentials
or replace normal repository documentation.

If a repository has its own instructions, treat them as part of the active
work. Read the local guidance before editing, and keep any contribution within
the repository's conventions.

Next: see [SKILLS.md](SKILLS.md) for the manager, ownership, and provenance
rules; [CLAUDE_PLUGIN_COMPAT.md](CLAUDE_PLUGIN_COMPAT.md) for Claude Code
skill/plugin compatibility; and [CONFIGURATION.md](CONFIGURATION.md) for config
paths and project authority.

## 10. Getting Help

Start with doctor output:

```bash
codewhale doctor
```

Add `--full` for every check. Use JSON when filing a detailed issue:

```bash
codewhale doctor --json
```

For authentication problems, use the structural source state in
`codewhale doctor --full` to identify what is declared. Doctor deliberately does not inspect environment, secret-store,
keyring, or OAuth token values. When a live check is appropriate, opt in with
`codewhale doctor --probe-api` (or `--probe-local` for a local endpoint).

For provider problems, confirm the active provider and model:

```text
/provider
/model
```

For long or confusing sessions, use `/compact` to reduce context pressure, or
start a fresh session in the same workspace and summarize what you need.

When reporting an issue, include:

- Codewhale version.
- Install method.
- Operating system and terminal.
- Provider and model.
- The exact command or prompt.
- Relevant doctor output.
- Whether the problem happens in a fresh workspace.

Do not paste API keys, private source code, or secrets into a public issue.

Next: [OPERATIONS_RUNBOOK.md](OPERATIONS_RUNBOOK.md) has operational triage and
recovery steps.

## FAQ

### Is Codewhale only for DeepSeek?

No. Codewhale supports DeepSeek and other hosted and local OpenAI-compatible
providers. Use `/connect` or
`codewhale --provider <id>` to choose a provider. Keep the provider registry
open when configuring one.

### Which mode should I use first?

Use Plan for unfamiliar code, Work for normal implementation, and Full Access
only for trusted repositories where automatic execution is acceptable.

### Why does Codewhale ask before running commands?

Approvals are part of the safety model. Shell commands, paid tools, writes, and
actions outside the expected workspace can have side effects. Approval prompts
let you keep control while still letting the model do useful work.

### How do I run a Python file on macOS?

Open Terminal in the folder that contains the file and run:

```bash
python3 your_file.py
```

If macOS says `python3` is missing, install Python from
[python.org](https://www.python.org/downloads/macos/) or with Homebrew:

```bash
brew install python
```

Inside Codewhale, ask the agent to inspect the file and run it with
`python3 your_file.py`. If the script needs packages, install them in a virtual
environment first:

```bash
python3 -m venv .venv
source .venv/bin/activate
python3 -m pip install -r requirements.txt
python3 your_file.py
```

### Where is my config stored?

New Codewhale config uses `~/.codewhale/config.toml`. The startup migration
moves a legacy `~/.deepseek/` tree there once; reads use only the canonical
path afterwards. Project overlays can also affect behavior when a workspace
config exists.

### How do I keep costs predictable?

Use `/model auto` for routing, choose a fixed model when you need a strict
profile, and compact long sessions. For larger tasks, ask Codewhale to plan
before implementing so you do not spend tokens on the wrong path.

### How do I work in another folder?

Type `/cd`, click the folder name in the footer, or choose Change folder on the
launch screen. The picker lists recent folders and the folders inside the
current one. Enter switches, Tab looks inside or completes a typed path, and
Shift+Tab goes up. `/cd ~/code/app` switches directly.

On Home, **Continue** asks you to confirm the latest saved Codewhale
conversation in this folder. Choose **Recent** to see titles or pick an
earlier one. If a conversation is already open, Home offers a way back to it
instead. Answer a pending question before switching conversations.

Choose Find projects to list folders you have used with Codex or Claude Code.
Codewhale reads their history on this computer only when you choose it, looks
at up to 10,000 recent session files, and shows folder paths that still exist.
Set `CODEX_HOME` or `CLAUDE_CONFIG_DIR` if that history is not in your home
folder. Select a folder, then press Enter or click it again to switch. Esc stops
the search and goes back. Finding projects does not trust a folder or import
conversations; `/import-claude` remains the way to bring over settings.

Choose Preview conversations to look at the Codex and Claude Code conversations
recorded for the folder you are browsing. To preview a project from Find
projects, press Tab on it first. Enter opens a conversation, the arrow, Page and
Home/End keys scroll, and Esc goes back. Codewhale reads the history only when
you choose this row. It lists up to 200 conversations and shows at most the last
4 MB and 200 messages of one. Recognized secrets are masked, terminal controls
are removed, and tool calls, thinking and attachments are left out. The preview
is read-only: nothing is saved, sent to a model, trusted or imported, and
symbolic links inside the history folders, or in place of them, are not followed.

The conversation and your draft come with you, and the session is then saved
under the new folder. A switch is refused while a turn, task or agent is
running. A folder you have not trusted keeps its own settings, skills and hooks
off until you run `/trust on --save`. Its approval, sandbox and shell limits
apply at once; its other settings apply the next time you start Codewhale there.

### How do I continue previous work?

Codewhale saves sessions. Use the session picker or resume/continue CLI paths
documented in the README and modes guide. For a risky experiment, fork the
session before changing direction.

The `/sessions` picker starts scoped to the current workspace so resumes stay
attached to the project you opened. Press `a` in the picker to show sessions
from every workspace, or run `codewhale sessions` to list all saved sessions
with last-updated timestamps before resuming a specific id.

Sessions saved by `codewhale exec` and `--output-format stream-json` are
hidden from `codewhale sessions`, the session picker, and the default
`/v1/sessions` list until you resume one interactively; `--resume <id>` still
opens it by id and makes it visible. Pass `include_non_interactive=true` to
list the hidden sessions through the Runtime API.

Codewhale names a session with a short phrase from your first real request. It
does this locally, without a model call, and keeps the name afterwards.
Use `/rename <name>` to choose your own name; it is never replaced. A session
with no messages, name or draft is not saved.
Use `/title <name>` to set the terminal tab title for the current session.
Run `/title` to see the effective title or `/title off` to clear the session
setting. The configured default applies again if one exists.

If you move or rename a project folder, update saved sessions, recovery
checkpoints, and Runtime thread bindings together before resuming:

```sh
codewhale sessions migrate --old-path /path/to/old-project --new-path /path/to/new-project
```

Pass `--dry-run` to preview affected records, or `--session <id>` to migrate
one session.

#### Back up, move and restore a session

To archive the durable record and its artifacts, run:

```sh
codewhale sessions export <id-or-unique-prefix> --output session.tar.xz
```

To restore it here or on another computer, run:

```sh
codewhale sessions import session.tar.xz
```

Import checks the whole archive before it writes anything: the manifest, the
format version, and the size and SHA-256 checksum of every file. It then adds
the session in one step, so a failed import leaves no partial session. It never
overwrites a saved session:

| Result | What it means |
| --- | --- |
| `restored` | The session was added with its original ID. |
| `already_exists` | The same session is already saved. Nothing changed. |
| `copied` | You passed `--copy`, so it was added as a new session with a new ID. |
| `failed` | Nothing changed. For example, the archive is damaged, or a session with this ID has different content. Pass `--copy` to keep both. |

A restored session keeps its messages, thinking, tool calls and results, inline
images, saved artifacts, MCP media, history branches, approval receipts, goal,
title, cost record and the ID of its parent session. Export and import a parent
and its forks separately; the links work again once both are present. You can
also import a session that you deleted.

These stay on the original computer:

- Workspace files and undo snapshots. If the session's folder is not on this
  computer, the import prints the `codewhale sessions migrate` command that
  points the session at another folder.
- Queued messages, unsaved recovery checkpoints, the file tools' scratch notes
  and the fleet board.
- App and `codewhale serve` thread records, and the check that ties a saved
  `exec` session to its provider endpoint.
- Original image files. The images the model saw are inside the messages.

With `--copy`, tool results that mention a saved file by its full path still
name the original session.

Checksums show that an archive is intact, not who made it. Import only archives
that you trust. Archives written by 0.10.6 or earlier have no checksums, so import
checks their sizes and the xz integrity check instead. Import refuses links,
unsafe paths, repeated files and archives that expand to far more data than a
session holds.

For scripts, `codewhale sessions import <archive> --json` prints one object with
`status`, `session_id`, `source_session_id`, `messages`, `files`,
`checksums_verified`, `workspace_exists` and `parent_exists`. A failure exits
`1` and prints `status: "failed"`, `error`, `error_category` and `error_code`:
`invalid_archive`, `session_exists`, `session_busy` or `io_error`.

The archive contains `session.json`, a portable `container.json`, a manifest,
`goal.json` when the session has a goal, and regular files under `artifacts/`
and `mcp-media/`. The export summary counts the data files; the manifest is one
more file. Use `--skip-artifacts` for the record
only, `--compression 0` through `9` to choose the xz preset (default `6`),
and `--force` to replace an existing output. Store the archive outside the
session store. Symlinks are skipped; linked artifact roots, hard links,
nonportable filenames, and trees exceeding 64 directory levels or 100,000
entries fail the export without replacing the destination.

Unlike the sanitized `/export`, these archives retain unredacted
session content, including system prompts, thinking, tool calls and results,
journal branches, and approval receipts. You can still open the extracted
record by hand: if `session.json` is at most 256 MiB,
close any other window using that session and run `/load <path-to-session.json>`
in the TUI. The size limit applies to the extracted file. `/resume` imports
the conversation only. Extracted
artifacts remain separate files and are not installed into the artifact store
by `/load`. Pause writes before archiving if every artifact must reflect the
same instant; growing files are bounded to their recorded size and shrinking
files abort the export.

If a long linear session exceeds the 8 MiB full-history transport limit and
cannot be resumed directly, preview or apply an archive-backed trim that moves
the oldest journal entries into `.journal-archive/<id>.jsonl` while keeping the
recent working tail:

```sh
codewhale sessions trim <id-or-unique-prefix>                  # dry run
codewhale sessions trim <id-or-unique-prefix> --apply          # trim to 7.0 MiB
codewhale sessions trim <id-or-unique-prefix> --keep-mib 6 --apply
```

Close any open session before running `--apply`. Export first with
`codewhale sessions export <id>` if you also want a standalone `.tar.xz`
backup.

### How do I use Remote Control from another device?

Use a published build that the Codewhale service accepts. Sign in to the same
account on both devices.

To continue the exact running session from the web app, type `/rc` or launch
with `codewhale rc`. Approve the one-time code in the system browser. While
connected, the terminal and the browser can both send prompts and answer
approvals. One turn runs at a time, and the first answer to an approval counts.
A prompt from the browser has the same access as one typed in the terminal,
including Full Access.

Before it connects, the terminal says what will be stored with your Codewhale
account: recent messages, new replies, tool names and approval requests in this
conversation, plus the folder and repository names. Turning Remote Control off
does not delete them. It asks once for each conversation. In a small terminal,
scroll to the end of the notice before you turn it on. Press Esc to cancel.
If you start, clear or resume another conversation, Remote Control turns off and
nothing from that conversation is sent. Use `/rc` there to turn it on.

Codewhale relays messages and approval requests between your computer and
devices signed in to your account. A request can include a description of the
task. The other device shows the tool category. Check the details on your
computer before approving.

The same permissions apply when you share a conversation from a linked computer.
Messages use the conversation’s current permissions. If a tool asks for approval,
you can allow it once or deny it from the linked device, including requests that
only the owner may answer. Remote approvals start on for each shared
conversation. In Desktop, turn off **Allow remote approvals** under
**Remote Control** to approve only on the host. A client on the host can set
[`remoteApprovals` to `false`](RUNTIME_API.md#remote-control-for-one-conversation).
The linked device can still send messages and deny requests. Changing this
setting does not make Full Access ask before running tools. Sharing respects
organization policy.

Once connected, the banner and a transcript note
show the live session link; `/rc open` opens it in your browser and `/rc link`
prints it. Open the link on the other device at `app.codewhale.net`. `/rc status`
shows the connection, `/rc stop` ends it, and interrupt remains available. After
a dropped connection the terminal still works, but `/rc` may have to wait for the
previous lease to end before it can connect again. Every folder you enroll from one
terminal shares a single stable device id, so the web app lists one computer
per machine rather than one per session.

If remote control fails, the reason remains in the current terminal transcript
and TUI log after the error toast expires. The footer then shows `/rc status`;
run it to inspect the failure and whether retrying must wait for a prior lease.

For a local browser session on this computer, run `codewhale web`. It needs
no account.

### What should I do when the model gets confused?

Stop and restate the goal, constraints, and current evidence. If the transcript
is long, use `/compact` or start a fresh session with a short handoff. If the
problem is operational, run `codewhale doctor` and inspect the reported config
and provider state.

### Should I put project rules in prompts or files?

Use repository files for durable project rules and prompts for turn-specific
intent. If a workflow repeats across projects, consider turning it into a
skill.

### Can Codewhale edit files outside the current repository?

That depends on workspace boundaries, sandbox settings, trust mode, and
approval policy. For contribution work, keep instructions scoped to the current
repository unless you intentionally need something else.

### Where should I go after this guide?

Read the focused reference for the thing you are changing. For most users, the
next pages are install, configuration, providers, modes, keybindings, tools,
and sub-agents.

Next: [INSTALL.md](INSTALL.md), [CONFIGURATION.md](CONFIGURATION.md),
[PROVIDERS.md](PROVIDERS.md), [MODES.md](MODES.md), and
[TOOL_SURFACE.md](TOOL_SURFACE.md).

## Live Terminal dock

Open `/workbar terminal` to watch the same workspace PTY sessions the model
uses. Click the dock or press `Alt+W` to give it input focus. While focused,
typing, Enter, Tab and Ctrl+C reach the selected shell. Esc returns focus to
the composer; the output remains visible. Click a session or use `Alt+Down` /
`Alt+Up` to switch. `Ctrl+N` starts your own fresh shell without replacing the
model’s session. Mouse-wheel and PageUp/PageDown review the retained output.
The active permission posture and filesystem scope govern fresh shells and
refuse reuse of an unsandboxed shell after the scope narrows.

On macOS and Linux, interactive tabs render terminal cells. Progress updates
overwrite their line, and alternate-screen programs restore the shell when they
exit. The dock fits the PTY to its pane up to 512 columns by 256 rows,
keeps 256 rows of scrollback and caches the four most recently viewed screens. It reads the Engine’s
retained output in 64 KiB chunks with its own cursor. A gap starts a fresh
screen and shows how many bytes were missed. Background command tabs show
their stdout and stderr logs. A reset or lost session requires explicit
selection before input reaches its replacement. Process restart ends the PTY.

Paste
is direct terminal input and may execute commands containing newlines; control
characters and pastes over 64 KiB are refused. While a process uses canonical
line input, batches of 1 KiB or more are refused before any bytes are sent:
the terminal can discard oversized input. Transfer long content through a file.
