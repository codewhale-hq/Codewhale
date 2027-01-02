# Modes and Permission Postures

> 阅读简体中文版：[zh_hans/MODES.md](zh_hans/MODES.md)

Codewhale has three related concepts:

- **TUI mode**: what kind of visible interaction you're in (Plan/Work).
- **Permission posture**: how aggressively the UI asks before executing tools.
- **Workflow**: named steps that coordinate sub-agents, with dependencies and
  results, available in any TUI mode.

Model selection is separate. `--model auto` and `/model auto` route each turn to
a concrete model and thinking level; they are not TUI modes and are not on the
permission dial.

Workflow runs named steps through the same sub-agent runtime; Fleet manages
their saved roles and model assignments. A workflow adds ordering, result
handoffs, gates and a progress view. The active mode and permission posture
still control what each step may execute.

Before assigning steps, query `agent(action="roster")` for the saved Fleet
models and roles. A plan child can select a listed model with `model`, or use
the saved `role`/`profile` assignment. An Exact Fleet fixes each member's route.

Plan omits command execution tools from interactive request definitions, available tool-search results and `execute_tools` discovery. Calls carried in history remain subject to the execution permission check.

## TUI Modes

One dial says how much Codewhale may do without asking. Press `Shift+Tab` to
step it: **Ask → Accept Edits → Plan → Auto-Review → Full Access → Ask**. Plan
is the Plan mode; every other stop is Work with that permission posture. The
footer shows the current stop and `Shift+Tab to change`; after you have pressed
it twice the hint shortens to `Shift+Tab`, except on Auto-Review and Full
Access, which keep the full hint. Either form shows while the footer has room. New installs start on
Accept Edits when no permission posture is saved. An explicit saved choice,
including Ask from an earlier version, stays in control.
`Tab` only completes composer menus, commands, file mentions and suggestions;
it never changes the mode, and never sends or queues composer text (use
`Enter`).
Every change of effective permission writes a `Permissions changed to …` line
in the transcript.
Press `Ctrl+T` to cycle reasoning effort.
Run `/mode` to open the mode picker, or switch directly with `/mode work` or
`/mode plan`. `operate` and its spellings still parse, as Work, and say that
Operate was retired, so an older setting or script never errors.

### Conversation modes

The `/mode` picker has two groups. **Permissions** holds Work and Plan, on `1`
and `2`. **Conversation mode** lists the modes the Engine offers, Standard and
Creator mode, each with a one-line description; a mode that cannot be used yet
is listed, disabled, with its reason. Conversation modes have no number keys.

A conversation's mode is chosen before its first message and is fixed after
it. A mode never changes a permission: Creator mode in Plan is still Plan.
How to start a Creator mode conversation, what it loads and how its plugin
changes are approved are in [Creator mode](CREATOR_MODE.md).

### Plan and Work

- **Plan**: design-first prompting. The stable primitive names remain familiar, but the runtime centrally refuses file mutation and shell execution. Read-only inspection and policy-allowed research, including deferred Web search/fetch, remain available. When a Plan turn successfully finishes a nonempty response, including a prose-only plan, the TUI asks how to continue: Work (Ask), Work (Accept Edits), Work (Auto-Review), or keep planning. Work sends the exact approved response as a normal follow-up and preserves that turn's existing To-dos, or adds one pending plan item without replacing unrelated work.
- **Work** (internally `agent`): ordinary multi-step execution. The first-turn toolbox includes `read`, `write`, `edit`, `list_dir`, `file_search`, `grep_files`, `bash`, `agent`, `todo_write`, `present`, and `load_skill`, plus `create_goal`. Follow-up goal and background-shell controls activate on demand. Permission rules in `permissions.toml` must use the canonical tool names `read_file`, `write_file`, and `edit_file`; a rule written with `write` or `edit` matches nothing today. The agent can propose a persistent objective with `create_goal`. The user confirms it before activation. Approval, sandbox, repository law, and managed policy decide what may execute.
- **Operate is retired.** It was Work with an orchestration contract, and that contract now lives in every session's constitution: make a goal of a durable request, keep the plan visible, fan independent work out to parallel sub-agents, and have an independent reviewer try to refute a non-trivial change. A saved `default_mode = "operate"` loads as Work and says so once; a Runtime API request with `mode: "operate"` runs as `agent` with the default posture (Accept Edits) and logs one notice per process, never an error. Agents forked from an older Operate conversation do not inherit its contract. Multi-agent work stays on `agent`, `workflow` and `/fleet` in every mode.

`Act` and `/mode act` remain compatibility aliases for Work. Saved settings
still normalize to the internal value `agent`.

### Tool availability by mode

| Tool family | Plan | Work |
|:---|:---:|:---:|
| `read` and policy-allowed deferred research tools | yes | yes |
| `write` and `edit` | visible names; execution denied | approval- and policy-gated |
| `bash` | hidden from the tool definitions. Execution denied. | approval- and policy-gated; delegation is preferred when parallelism or isolation helps |
| `agent` | yes, subject to child-depth authority | yes, subject to child-depth authority |
| Deferred native, MCP, and plugin tools | loaded through `tool_search` and called directly when policy permits (or discoverable inside `execute_tools` when `code_mode = true`) | same |
| Paid or external-service tools | follows permission posture | follows permission posture |
| Access outside the workspace root | file tools: explicit trusted paths only (shell is denied in Plan) | file tools: only through trusted paths or trust mode (fleet profiles never widen it); an allowed shell command can read outside the workspace because the shell sandbox mounts the filesystem read-only |

Mode changes scheduling emphasis, not authority. No mode adds a specific tool
denial or bypasses the active approval, sandbox, shell, ask-rule,
repository-law, or managed-policy boundary. Plan remains the mode-specific
execution boundary for shell and write-capable tools; that authority difference
does not require a different primitive vocabulary.

### Orchestration loop (one screen)

```text
User message
  → small / chat / one-file?  → parent does it (Work-equivalent tools)
  → multi-step work? → goal → named steps + dependencies + completion checks
       → Workflow phases → independent sub-agents in parallel
       → collect results → check evidence → hand off to the next phase
       → missing required result? → stop dependent work and repair the step
       → one independent task? → one direct sub-agent
  → parent integrates results and reports completed, blocked and next steps
```

Lifecycle claims stay exact: dispatched ≠ settled ≠ verified.

`allow_shell` controls whether `bash` can execute; it does not rename the tool
or make mode the approval authority. Durable tasks and automation keep
conservative omitted-field defaults and receive shell authority only when their
settings explicitly grant it. Stateful terminal/background controls are
specialized deferred tools rather than fields on the small foreground `bash`
schema. Full Access changes the permission posture: the deterministic
Auto-Review floor applies in the reviewing postures and is skipped under Full
Access, while repository-law holds remain authoritative for the covered file
write tools (`write_file`, `edit_file`, `apply_patch`, and `fim_edit`). Repo
law does not apply to shell commands or MCP tools.

Action-capable modes reach the deferred `rlm` family by calling it, through
`tools.load`, or through `tool_search` where it is offered; its `open`, `eval`,
`configure`, and `close` actions own persistent
RLM sessions. The legacy split `rlm_*` spellings remain replay-only aliases.
Inside an RLM Python REPL, `sub_query_batch` fans out 1-16 cheap parallel child
calls pinned to `deepseek-v4-flash`.

The fast `deepseek-v4-flash` / thinking-off path is called Fin in the product
language. Fin is a seam for routing, summaries, cheap child calls, and
coordination work; it does not change approval behavior.

The orchestration controls remain available without taking over the starting
screen: `/auto` turns on Auto-Review so the agent just works, `/goal` keeps one
objective across turns, and `/workflow` prepares a repeatable ordered or
fan-out workflow. They are directly callable and searchable through the full
command palette, but are not pinned to the starter slash menu, idle welcome,
footer, or default Hotbar. A bare `/` starts with `/fleet`, `/mode`, `/undo`,
`/model` and `/help`, and everyday words such as `team` or `parallel` find the
matching command. `/help` opens with what Codewhale can do, then examples, keys
and every command. Choose `/provider`, `/view`, `/role` or `/rc` there to put
the command in the prompt. You can edit it before pressing Enter. Selecting
`/rc` in Help alone does not start sharing.

Until you start typing, a new session shows one line under the prompt that says
what the current permission setting does. It changes when you press `Shift+Tab`.
If you have never saved a permission setting and no session has been saved yet,
your first request also says once what Codewhale may do without asking. The line
appears under your message as the request starts and stays in the conversation.
It appears even when hints are off. If that first request runs in Plan, under a
permission chosen for one session only, or under a configured approval policy,
the line waits for a later request that can use the default.

`/goal <objective>` sets a session objective with an optional token budget and
keeps active objectives visible as Work context. The agent can propose a goal for
multi-turn work. You must confirm the objective and budget first, even in
Full Access. Without someone to answer, the proposal cannot start a goal.
Questions and one-shot edits need no goal. Bare
`/goal` shows progress (state, elapsed, continuations, and how to continue when
no turn is running); with no goal and no conversation yet it prints usage.
`/goal pause` stops goal continuation without changing the objective, `/goal
resume` resumes and sends the objective back into the turn, `/goal complete`
marks it done, `/goal blocked` marks it blocked, and `/goal clear` removes it. Goal state does not change the active TUI mode,
permission posture, or model route. This remains distinct from `--model auto`, which
only controls model and thinking selection.

Workflow builds on the same separation: a goal can ask the agent to keep
working, while Workflow supplies the repeatable workflow/progress surface for
large fanout. In the UI, a Workflow run should be shown as an overlay on the
main screen, not as another mode beside Plan and Work.

App-server clients can read an existing thread-scoped goal with `thread/goal/get`
and clear it with `thread/goal/clear`. Clients should not call `thread/goal/set`:
it is omitted from capability discovery while `goal_execution` is `false` and is
refused with a typed `interactive_execution_unsupported` error before changing
the goal; starting goals uses the full Runtime HTTP API (`docs/RUNTIME_API.md`).
That persisted record carries `active`, `paused`, `blocked`, `usage_limited`,
`budget_limited`, or `complete` status plus token/time accounting fields for
clients that need thread resume semantics.

## Mode Persistence

Choosing a mode interactively also sets the mode a fresh session starts in.
The `Shift+Tab` dial, the `Alt+A` / `Alt+P` shortcuts, the hotbar's
Plan/Work actions, and `/mode` all write `default_mode` to
`~/.codewhale/settings.toml`, so switching to Plan survives a restart. The
write happens off the event loop; if it fails, the TUI says so in a warning
toast rather than reverting silently on the next launch.

Mode, thinking level, and the model picker share one serialized writer, so the
selection you made last is the one on disk — a burst of Shift+Tab presses cannot end
up persisting whichever write happened to finish last — and a mode write never
rolls back an unrelated key such as `default_model`.

Restoring a saved session deliberately does **not** rewrite the startup
default: it re-installs the mode that session was in. The legacy `yolo` entry point installs Work
plus Full Access, and `agent` is what it persists — `yolo` is a permission
alias, never a startup mode.

Re-selecting the mode you are already in is not a no-op. After a restored
session the live mode and `default_mode` routinely disagree, so choosing the
live mode again is how you make it durable; Codewhale confirms with a
"saved as startup default" receipt rather than reporting "already in that mode".

Mode and permissions can change while a turn is running, from any surface
(Shift+Tab, `/mode`, the hotbar, `/config mode …`), including stepping the dial
into or out of Plan. The change does not
restart a response that is already streaming. The engine applies it at its next
step in the same turn: before the next tool batch, at every approval gate, and
before the next model request, which carries a new mode notice. A call that was
still waiting for approval, or that no approval covers, goes back to the model
to retry under the new posture; a call you already approved runs only if the
new posture is equal or broader. The status line says the change is pending
until that step, and the engine reports `Permissions: … · <mode>` once it
applies.

Model, thinking level, and provider are still refused while a turn runs, on
every surface (`/model`, `/provider`, `/config <key> <value>`,
`/config preset`): they change the route the running request is on. Press Esc
to interrupt first.

Codewhale writes `settings.toml` under a lock that spans processes, and replaces
the file atomically, so a second Codewhale instance on the same home directory
cannot lose your selection or read a half-written file. At exit, queued writes
are flushed before the terminal is restored; anything that failed is printed on
the way out instead of disappearing with the alternate screen.

## Compatibility Notes

- Older settings files with `default_mode = "normal"` still load as `agent`; saving rewrites the normalized value.

## Escape Key Behavior

`Esc` is a cancel stack, not a mode switch.

- Close slash menus or transient UI first.
- Cancel the active request if a turn is running.
- Discard a queued draft if the composer is empty.
- Clear the current input if text is present.
- Otherwise it is a no-op.

## Permission Posture

Permission posture controls tool approval and whether a turn may pause for a
missing user decision. It is one layer of the full
[authorization order](AUTHORIZATION_ORDER.md), not a bypass for tool admission,
repository law, or [sandbox](SANDBOX.md) enforcement. Step it with the
`Shift+Tab` dial, or edit it at runtime:

```text
/config
# edit the permission_posture row to: ask | accept-edits | auto-review | full-access
```

Legacy note: `/set approval_mode ...` was retired in favor of `/config`.

- `ask` (**Ask**; internally `suggest`): tool approvals may interrupt,
  and Codewhale asks when an unresolved user choice materially changes
  authority, cost, scope, or outcome. Every file edit and every command asks,
  including edits inside the workspace.
- `accept-edits` (**Accept Edits**, default; wire `accept_edits`): Ask, except that a
  file edit whose every target stays inside the workspace's git work tree runs
  without a card. Edits to `.git` internals, `.codewhale`, `.env*`, credential
  and key files always ask, and so does every edit in a folder without git
  (the card says the folder has no repository). Commands, network, MCP actions
  and anything outside the folder ask exactly as in Ask; ask rules, hooks
  (which gate the root agent's calls only), repository law (only for
  `write_file`, `edit_file`, `apply_patch` and `fim_edit`) and the safety floor
  still force a card. This is Claude
  Code's `acceptEdits`. ACP sessions run it as Ask, because ACP turns never
  apply the in-folder edit rule.
- `auto` (**Auto-Review**): Codewhale reviews each tool call instead of
  asking. A deterministic floor allows proven-safe calls and blocks publishing
  and destructive unattended work; anything it cannot prove safe goes to a
  one-shot model reviewer that fails closed. Every block names its rule and
  reason, and repeated blocks switch an attended session to Ask. The rules,
  what the reviewer sees, retries, unattended runs and the design references
  are in [Auto-Review](AUTO_REVIEW.md).
- `bypass` (**Full Access**): ordinary tool calls do not show approval prompts,
  while deliberate user questions remain available. Sharing a page address with
  DeepSeek for Markdown extraction still asks. The deterministic
  Auto-Review floor is skipped — publish-like commands, destructive
  background/headless work, and the Windows npm-launcher platform hold do not
  strand a call the person already granted. Non-bypassable registered holds
  auto-approve instead of opening a contradictory modal. Repository-law holds
  (which cover `write_file`, `edit_file`, `apply_patch`, and `fim_edit`, not
  shell commands or MCP tools) and managed-policy holds fail closed as hard
  blocks instead of contradicting Full Access with an approval modal.
- `never`: blocks any tool that is not considered safe/read-only unless a
  matching typed `allow` rule in `permissions.toml` clears ordinary approval
  (including allow rules saved from the approval card's "Always allow this exact
  rule"). A matching `deny` rule and a `tool_call_before` hook `ask` still
  block; deliberate user questions remain available.

The effective posture and its question discipline are projected into every
turn from the same runtime authority that gates tools. A mode/posture change is
therefore visible to the next turn. Untrusted runtime-generated input is
narrowed before metadata is built and cannot invent approval authority. An
explicit Full Access sub-agent handoff preserves the parent's standing posture
so ordinary child work does not begin prompting again.

### Answering an approval

When a call needs your say, the terminal shows a one-line approval bar: what
will run, then `Details [d]`, `Allow [Enter]`, `[▾ m]` and `Deny [n]`.

- `Enter` commits the highlighted control, which is the one tagged `[Enter]`.
  A new bar highlights **Allow**, so `Enter` allows the one action shown,
  once. `y` allows once wherever the highlight is.
- `n` denies the action and the turn carries on. `Esc` refuses it too and
  stops the turn; on a sub-agent's card `Esc` only hides the card and the
  request stays pending.
- The arrow keys move the highlight between Allow and Deny.
- `d` or `Tab` opens the details. `m` opens the scope menu, whose rows keep
  their numbers: `[1] Allow once`, `[2] Allow in this conversation` and, where
  it is offered, `[3] Always allow in this repo`.
- An `Enter` that would allow is ignored for the first three quarters of a
  second the bar is the prompt in front of you (again each time it comes back
  to the front after another prompt covered it), and straight after another
  `Enter` or typed characters. An `Enter` already in flight, held or pasted
  therefore does not approve, and a notice says the key was ignored and why;
  press `Enter` again to allow. Denying is never delayed, and the letter keys
  (`y`, `a`, `1`) answer at once.
- To make `Enter` deny instead, set `[approval] default_selection = "deny"`
  (see [Configuration](CONFIGURATION.md)).

The sandbox elevation prompt is a separate card. It still starts on the
option that skips the call, and takes no letter shortcuts.

### Children (sub-agents and fleet workers)

Children inherit the session posture faithfully rather than a bare
auto-approve bit:

- **Auto-Review**: a worker's held call goes through the same deterministic
  floor and one-shot reviewer as the parent's. No prompt is ever opened for a
  child, and its blocks are recorded in the parent's blocked-actions list. See
  [Auto-Review](AUTO_REVIEW.md#sub-agents-and-fleet-workers).
- **Ask** and **Accept Edits**: a call the role may delegate runs. A held call is raised as an
  approval prompt in the parent's UI (`agent:<id>:approval:<n>`) when the
  host is an interactive TUI; the worker waits visibly (`waiting for user`)
  and the person's answer is routed back to it, whether the parent turn is
  idle or itself awaiting an approval. Hosts that cannot prompt deny with the
  reason.
- **Full Access**: calls run, including destructive detached work — the
  Auto-Review floor is skipped exactly as it is for the parent turn. The
  execution envelope still applies and never widens.

Role posture and the execution envelope are checked before and after this
gate and never widen. Every decision a person did not make at a prompt is
written to the audit log and to the child's transcript as a one-line note
(`Auto-Review allowed 'bash' (low risk, model guardian) [reviewer: <model>]: …`), visible when
the worker is focused.

## Small-Screen Status Behavior

When terminal height is constrained, the status area compacts first so header/chat/composer/footer remain visible:

- Loading and queued status rows are budgeted by available height.
- Queued previews collapse to compact summaries when full previews do not fit.
- `/queue` workflows remain available; compact status only affects rendering density.

## Workspace Boundary and Trust Mode

By default, Codewhale's file tools (`read_file`, `write_file`, `edit_file`, `apply_patch`, and
file-search tools) are restricted to the `--workspace` directory. This boundary
does not confine shell reads or MCP servers: the OS shell sandbox mounts the
filesystem read-only (minus the read deny-list), so a shell command that is
allowed to run can read outside the workspace. In Auto-Review, the first shell
read whose path is named in the command and resolves outside the workspace asks
once per session (see `docs/AUTO_REVIEW.md`); a read that a script opens itself
is not detected. Shell writes follow the sandbox policy instead:
`read-only` blocks them, `workspace-write` allows the workspace, extra roots and
`/tmp`, and Full Access with no narrower `sandbox_mode`, `external-sandbox` or
a missing wrapper impose no limit. Enable trust mode to allow file
tools to access paths outside the workspace:

```text
/trust on
```

Codewhale asks you to confirm before it opens the whole computer to file tools.
"Keep to this folder" is selected first. `Esc`, or a click outside the question,
changes nothing. The choice lasts for this session and is never saved.

Bare `/trust` (like `/trust status`) only *reports* — it does not enable
anything. It shows the saved trust for this folder and this session's file
access on separate lines. Use `/trust off` to restrict access again.

`/trust on --save` does both: it opens outside files for this session, and it
saves trust for the folder's `.env` keys, Fleet, project skills, commands and
context. Project hooks and MCP servers still need `/hooks approve` and
`/mcp approve`.

Choosing Ask returns file tools to the project. Switching back to Full Access
does not restore machine access. Full Access does not change which files
the file tools can reach, and starting Codewhale with a saved Full Access
permission keeps them in the project until you run `/trust on`.
(`codewhale exec --auto` is the exception described in
[Installation](INSTALL.md).) Plan, an organization policy that lowers the
permission, and remote or delegated sessions still limit file tools after you
allow the whole computer. `/trust` shows the access that applies now and names
Plan or the policy when one of them limits it.

## MCP Behavior

MCP tools are exposed as `mcp_<server>_<tool>` and go through approval (skipped
in Full Access, except Computer Use consent, registration and script cards), exact-name rules in `permissions.toml` (with no `path`), and
`enabled_tools` / `disabled_tools` on the server. Read-only MCP helpers may
auto-run in Ask and Auto-Review when policy permits; MCP tools with possible
side effects require approval. Local stdio MCP servers run as ordinary child
processes with a scrubbed environment and no OS sandbox wrapper, and Codewhale
does not check MCP tool arguments against the workspace boundary, the read
deny-list, or repository law. In Full Access, explicit `deny` rules and
`disabled_tools` still block an MCP tool, while repository law does not apply
to MCP tools.

Auto-Review consults the reviewer for tools from unverified MCP servers,
including tools the server marks as read-only. Ask and Accept Edits keep
prompting for those tools. When policy permits, a tool with `readOnlyHint: true`
can run without a prompt in Ask if it comes from a reviewed, enabled plugin or
the desktop side browser. In Auto-Review, a plugin's read-only tools still go to
the reviewer, and the desktop browser's do not. ACP turns have no reviewer, so
they refuse calls that need one. The Engine checks the browser's signed registration.
The name `codewhale-browser` alone grants no trust. Explicit `deny` and `ask`
rules still take priority.
A tool that declares `destructiveHint: true` never gets
that relaxation, even from a reviewed plugin, and its approval card says the
server marked it destructive. Full Access still runs it without a prompt, like
any other tool that would ask.

See `MCP.md`.

## Related CLI Flags

Run `codewhale --help` for the canonical list. Common flags:

- `-p, --prompt <TEXT>`: open the interactive session and submit this prompt as its first message; use `codewhale exec` for a non-interactive run
- `codewhale exec --auto --output-format stream-json <PROMPT>`: run the tool-backed non-interactive agent and emit one JSON object per line for harnesses and backend wrappers. Pass `--json-schema <JSON|@file>` (not with `--agent`) to validate the final reply fail-closed: text mode prints the validated JSON only, `--json` and `stream-json` `metadata` carry `structured_output`, and invalid JSON or schema violations exit `1` with `termination_reason: "unresolved"`. `--auto` enables Full Access by default (no Codewhale shell sandbox, trust mode on); add `--sandbox workspace-write` to keep the shell sandbox and file-tool workspace restrictions, with trust mode off. Any `--sandbox` other than `danger-full-access` (or the equivalent `sandbox_mode` in config) keeps trust mode off; `external-sandbox` relies on your own isolation. `codewhale exec` follows a [managed approval policy](CONFIGURATION.md#managed-configuration-and-requirements) the same way the terminal does. Exec runs that offer tools are saved in every output format. Exit codes: `0` on success and `1` on failure. With `--json`, every run prints one summary object, including a run that fails before the model is called: `success`, `status`, `termination_reason`, `stop_reason` (the engine's stop, `null` when none was observed), `usage` (`null` when the provider reported none), `usage_status` (`complete`, `partial` or `unreported`; `partial` when a request, a dropped settlement or a sub-agent has no usage receipt) and `agents` (each sub-agent's `id`, `model` and `usage`). The terminal stream `metadata` event carries `usage_status`, carries `stop_reason` when one was observed, and omits token counts the provider did not report; a run that fails before its turn starts emits an `error` event with `error_category` and `termination_reason` instead. `termination_reason: "input_error"` with `error_category: "invalid_input"` means the command itself needs correction: a missing, unreadable, empty or non-UTF-8 prompt file, an empty prompt, an invalid option or an unknown session ID. No model was called, and the same command fails again, so do not retry it unchanged. `infrastructure_error` is reserved for failures on the computer itself, such as a disk error or a session that is open in another window. Invalid options exit `2`; other input errors exit `1`. Network and timeout errors do not authorize a supervisor to repeat the command: its request may already have run or its user message may already be saved. The terminal stream `metadata` event retains `error_category` for diagnosis; it is not an idempotency receipt.
- Put exec flags before the prompt. A prompt starting with `-` needs `--` first, for example `codewhale exec -- "- explain this option"`. A lone `-` is literal text. Known exec long flags (including `--flag=value`) after the prompt are rejected unless they follow an explicit `--`, which marks them as literal prompt text.
- `codewhale exec --prompt-file <PATH>` / `cat prompt.txt | codewhale exec --prompt-file -`: read the prompt from a file or stdin instead of argv, for prompts past the OS per-argument limit (~128 KiB on Linux). Conflicts with a positional prompt, and a positional `-` is literal prompt text; `--prompt-file -` is refused with `--parent-death-watch`, which owns stdin
- `codewhale exec --atif-trajectory <PATH>`: write an atomic ATIF-v1.7 JSON trajectory (including full untruncated reasoning, tool outputs recovered from spillover artifacts, per-step token metrics, compaction markers, and linked sub-agent trajectories) as steps complete and on run exit, error, cancel, or EOF. Cannot be combined with `--agent`.
- `codewhale exec --atif-trajectory <PATH> --atif-version 2`: write an atomic ATIF-v2.0 NDJSON document (`trajectories`) on exit. The root and recorded subagents share a session ID and have separate trajectory IDs and step records.
- `codewhale exec --atif-trajectory <PATH> --atif-version 2-events`: stream ATIF-v2.0 NDJSON (`events`) to a **new** file while the run is active. Tool results and compaction outcomes are synced as they settle; subagent transcripts are exported from their recorded artifacts. After a crash, the final line may be incomplete and the run may lack a terminal record. Both v2 modes require an output path without symlinked parent directories. Omit `--atif-version` (or set it to `1`) for the existing v1.7 export.

An explicit v2 export failure makes `exec` fail without replacing an earlier
turn error. Batch v2 exports include inherited subagent history when it is
available. Live v2 exports link to the source trajectory and fork event when
the inherited prefix can be matched, and mark the export partial when it
cannot be reconstructed. Child transcripts include request nudges but do not
persist per-checkpoint LLM usage. The export marks those compaction steps as
unmeasured and reports measured child-run usage separately from step totals.
- `codewhale exec --ephemeral <PROMPT>`: keep no session, checkpoint or transcript. Tool output, image copies, sub-agent state and workflow journals go to a private temporary folder that is removed at the end; a folder left by a killed run is removed by the next `--ephemeral` run. Workflow report files are not written. Nothing is listed, and there is no session id to resume. Workspace snapshots and automations are off. Still kept: files the run creates or you ask for, such as `--atif-trajectory`; what your own hooks, plugins, MCP servers, memory setting or other agent programs store; and local activity records (`audit.log` and crash reports), which hold ids, model and agent names and token counts but no conversation text. Cannot be combined with `--resume`, `--session-id`, `--continue` or `--agent`.
- `codewhale exec --resume <ID|PREFIX> <PROMPT>` / `--session-id <ID|PREFIX>`: continue a saved session non-interactively
- `codewhale exec --continue <PROMPT>`: continue the most recent saved session for this workspace non-interactively
- `codewhale fork <ID|PREFIX>` / `codewhale fork --last`: copy a saved session into a new sibling session; forked sessions retain additive parent-session metadata and show that lineage in session listings
- `--model <MODEL>`: when using the `codewhale` facade, forward a DeepSeek model override to the TUI
- `--workspace <DIR>`: workspace root for file tools
- `-r, --resume <ID|PREFIX|latest>`: resume a saved session
- `-c, --continue`: resume the most recent session in this workspace
- `--max-subagents <N>`: concurrent sub-agent limit, `1..=128`; other values are refused
- `--permission-mode <ask|accept-edits|plan|auto-review|full-access>`: start in the named permission mode (works on `codewhale` and `codewhale exec`). `codewhale exec --auto` keeps meaning Full Access. When managed config sets `auto_review.disabled = true`, `Shift+Tab` skips Auto-Review, and `--permission-mode auto-review`, `/auto`, and `approval_policy = "auto"` are refused.
- `--full-access`: start with Full Access, no approval prompts and no Codewhale sandbox; the same as `yolo = true`. `serve --acp --full-access` and `--full-access serve --acp` are equivalent.
- `--mouse-capture` / `--no-mouse-capture`: opt in or out of internal mouse scrolling, transcript selection, right-click context actions, and transcript scrollbar dragging. Mouse capture is enabled by default on non-Windows terminals and on Windows Terminal/ConEmu/Cmder so drag selection copies only transcript text, removes visual wrap-column line breaks from paragraphs, and stays scoped to the transcript pane; hold Shift while dragging or use `--no-mouse-capture` for raw terminal selection. It defaults off on legacy Windows console (CMD without `WT_SESSION` / `ConEmuPID`) and inside JetBrains JediTerm — PyCharm/IDEA/CLion/etc. — where the terminal advertises mouse support but forwards SGR mouse events as raw text (#878, #898). Use `--mouse-capture` to opt in anywhere it's defaulted off. Raw terminal selection may cross the right workbar and include visual wraps because the terminal, not the TUI, owns the selection.
- `--profile <NAME>`: select config profile
- `--config <PATH>`: config file path
- `-v, --verbose`: verbose logging

## Branching and Rollback

Codewhale has three related but intentionally separate recovery paths:

- `codewhale fork <ID>` creates a new saved session from an existing saved
  conversation and records the source session id. This is the safe way to
  explore a different answer path without overwriting the original session.
- Esc-Esc backtrack rewinds the live transcript to a previous user prompt and
  restores that prompt into the composer for editing. It does not change
  files; `/restore` rolls the folder back to a chosen restore point and needs
  `/trust on` or Full Access.
- `/restore` and the `revert_turn` tool restore workspace files from side-git
  snapshots. `/restore list [N]` lists more snapshot options before choosing a
  rollback point. They do not rewrite conversation history.

A Pi-style in-file tree browser is a larger UI/data-model project. Codewhale
ships the bounded fork/backtrack primitives and explicit lineage metadata.
