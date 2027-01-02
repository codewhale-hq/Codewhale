# Agent fleet

> Baca terjemahan bahasa Indonesia: [id/FLEET.md](id/FLEET.md)

Agent fleet is the local-first roster and member-selection layer for durable
multi-worker runs. It does not execute or authorize work. After fleet resolves
who should participate, local native (`this_computer`) workers run in-process on
their own Runtime thread (`NativeFleetExecutor`), while SSH, Tailscale, and
external ACP/CLI workers launch a headless `codewhale exec` run and the Runtime
tracks them durably. See
[AGENT_RUNTIME.md](AGENT_RUNTIME.md) for how sub-agents, `exec`, and
fleet-backed workers converge on one runtime. In product language, a user may
still "open a sub-agent"; in architecture language, durable nested work uses a
fleet member identity with delegated runtime execution.

## Ask several agents

To compare responses to the same question, open a trusted Git project at
its root and type a plain text draft in the composer. Click the current model
to open the model picker. Choose **Ask several agents** or press Ctrl+G.

1. Select at least two available models or installed command-line agents.
   Type to filter and press Space to toggle a choice.
2. Press Enter to review the recipients, draft and base commit. Each agent
   gets a separate Git worktree at the same committed HEAD. Uncommitted edits
   and attachments stay out of the request.
3. Read through the preview and press Ctrl+Y or click **Send** to confirm.
   Each agent may incur charges on its own account. Escape returns to the
   selection or cancels it before sending.

Fleet tracks each result. Press Enter on the comparison to see the recorded
answer excerpts together. Select a task with **t** and open its saved session
with **s** when available. Each task gets one attempt. A partial failure keeps
your draft available. Check which agents completed before sending again.

This one-off choice leaves your saved team and current model unchanged.
Workspace-selected teams and existing permission restrictions still apply.
The initial comparison uses read-only workers. Review the individual checkouts
in `/worktree` when you finish. If setup fails before launch, Codewhale
removes the unchanged detached checkouts created for this attempt. It
reports any retained paths so you can review local changes.

## Coordinate the current conversation

Type `/fleet` and continue talking to the agent you already selected. You can also start with a task, for example `/fleet Investigate the failing import, fix it, and have a second worker verify the result.` Your current agent receives the prompt with the conversation history. It decides who should investigate, implement, and verify the work, then brings the results back to you. Send corrections and follow-up questions in the same chat.

Use `/fleet board` to inspect missions and `/subagents` to inspect live children. Use `/agents` to manage individual agent profiles and `/fleet members` for the team roster. `/fleet off` returns this chat to ordinary turns. Workers already running keep their own lifecycle and approvals.

Each mission has its own live board. `/fleet` with a task starts a new mission, and so does turning Fleet on after it was off. Follow-up messages and resumed workers continue the current one. Agents start with an empty live board after you restart Codewhale or change conversation, folder or profile. You can still read earlier posts in the saved conversation’s Board tab. Saved decisions and pinned findings belong to the project folder and profile, so they are still there after a restart or in a new conversation. A worker still running from an earlier mission keeps posting to that mission’s board, and its result still returns to the chat.

## Naming and compatibility boundary

**Fleet** is the public product noun. The durable ledger, saved rosters, config
tables, and `--fleet` flag share that name:

| Surface | Canonical |
| --- | --- |
| CLI | `codewhale fleet …` |
| Slash command | `/fleet …` |

These shared names are load-bearing wherever changing them would break
existing workspaces, receipts, or scripts:

- the durable ledger `.codewhale/fleet.jsonl` and the log directories
  `.codewhale/fleet/` and `.codewhale/fleet-host/`;
- saved rosters `fleets/<name>.toml` and their `schema = "fleet"` header, under
  `$CODEWHALE_HOME/` or the workspace's `.codewhale/` (checked-in rosters at the
  workspace root's `fleets/` are still read);
- the `[fleet]` config table (named fleets live in `fleets/<name>.toml` files);
- the `codewhale workflow run --fleet <name>` flag;
- wire, receipt, and control-plane operation ids such as `fleet.status`.

The rest of this document uses fleet as the public product noun and retains
these literal paths, keys, flags, and ids.

Use a fleet roster rather than anonymous short-lived `agent` fanout whenever a
delegated run needs stable member identities across retries, sleep/restart,
remote execution, receipts, or a ledgered audit trail. The initial CLI surface
is:

For a guided start-to-monitor walkthrough that combines fleet task specs with
Workflow authoring, see [fleet + Workflow Tutorial](FLEET_WORKFLOW_TUTORIAL.md).

```sh
codewhale fleet init
codewhale fleet run tasks.json --check   # validate only; nothing is created or launched
codewhale fleet run tasks.json --max-workers 4
codewhale fleet status
codewhale fleet inspect <worker-id>
codewhale fleet logs <worker-id>
codewhale fleet artifacts <worker-id>
codewhale fleet interrupt <worker-id>
codewhale fleet restart <worker-id>
codewhale fleet resume <run-id>
codewhale fleet build <run-id> --check
codewhale fleet build <run-id> --expect <full-build-id>
codewhale fleet stop --all
```

`codewhale fleet resume <run-id>` is the restart-recovery verb: it replays the
ledger, reconciles any in-flight lease whose worker stopped heartbeating
(retrying within the task's budget, else failing and escalating per the alert
policy), and prints the post-resume status. It launches no new work and is
idempotent, so it is safe to run after a manager exit, laptop sleep, or runtime
restart.

Coordinator state for fleet-backed runs is stored under the workspace in
`.codewhale/fleet.jsonl`. Worker logs and adapter logs are stored under
`.codewhale/fleet/` and `.codewhale/fleet-host/`.

## Try the combined build

After a local mission finishes, choose **Build together** in Fleet Overview,
then **Try build**. In the terminal, use `/fleet build fleet-01234567` with
your mission ID, or `/fleet build --run my-demo` for a custom ID. Ordinary
requests like `/fleet build a game` still go to your coordinator.

In a shell, `codewhale fleet build <run-id> --check` prints the full build ID
and task list without opening a listener. Use `--expect <full-build-id>` when
you want to open exactly that version. Omit both flags to preview the latest
eligible files. Follow the local link while Codewhale is running. Choose
**Stop preview** to close it for all tabs, or press Ctrl+C in the CLI.
Previews expire after 30 minutes.

### Reopen a saved version

Use `codewhale fleet builds` or `/fleet builds` to see the saved builds for
this project and local profile. Add a full mission ID to limit the list
to that mission. Fleet retains up to 12 builds. Copy the full 64-character
build IDs for the following commands.

| Shell command | What opens |
| --- | --- |
| `codewhale fleet compare <before-id> <after-id>` | Both build summaries, changed files and a bounded diff of text files. |
| `codewhale fleet restore <build-id>` | A local preview of the saved files, even if you have edited the workspace since then. |
| `codewhale fleet reopen` | The selected mission's previous terminal preview, after checking the current files against the saved ID. |

Use `/fleet compare`, `/fleet restore` and `/fleet reopen` with the same
arguments inside the TUI. Both `builds` and `compare` accept a trailing
`--json` to read the complete records. Opening a saved version leaves
project files and the current build selection alone.

Fleet can serve a static site from the shared project root. For separate
outputs, add `fleet.build.json` to your workspace and map every **task ID**
to its own folder. An optional base folder supplies common assets.

```json
{
  "base": "site",
  "workers": {
    "whale-1": "out/layout",
    "whale-2": "out/behavior"
  }
}
```

For example, place `index.html` in `out/layout` and `game.js` in
`out/behavior`. Reference `game.js` from the page using its relative path.
A task can replace a base file in the preview. If two tasks supply the same
path, Fleet stops and names both owners. No project files are overwritten.

- Finish active work in this workspace first. Failed tasks, stale attempts
  and incomplete checks block the build. Tasks without a configured check
  are labeled for manual testing.
- The build ID covers the workspace, mission, attempts, folder map and
  included file bytes. Fleet saves a fingerprint at mission completion
  when possible. Older missions without that record show **Current workspace**.
  An edited workspace needs a fresh build. An open preview keeps its
  original files and reports changes or a failed check.
- Use a local static site with `index.html`, relative assets and at most
  16 MiB of web files within 4,096 entries. Keep source folders separate.
  Hidden and generated directories such as `node_modules`, `dist`, `build`
  and `target` are skipped. The preview runs in a sandboxed frame on
  loopback. It does not run build scripts, merge branches or start a backend.

## Project Coordinator and Shared Context

Open `/fleet board` and press **2** to follow the live discussion. The
feed keeps the latest 500 posts in memory. Scroll up to pause following
and press End to see the latest replies. Click a post to read all of it.

Posts are also saved with the session, in `fleet-board.jsonl` in its folder,
so they are still there after a restart. Scroll up at the top of the feed,
press Home or click `↑ Show earlier messages` to load 50 older posts. The
file holds up to 8 MiB. When it is full, the oldest half is let go. Deleting
the session deletes its posts. Earlier missions of the same session appear
above the current one. Agents still read only their own mission.

The tab shows `@` and a count while posts that mention `@coordinator` or
`@all` are unread, and reading to the end of the feed clears it. When a worker mentions
`@coordinator` or `@all` on the current board, a brief notice shows the post
number and mention. The author and message stay on the board. Reopening
the board does not repeat notices. Coordinator and system posts do not
trigger them.

Press **4** to see saved project notes and the current mission’s posts,
newest first in each group. Arrows move the selection. Enter reads the whole post.
On a live post, press **p** to pin a finding or **d** to save a decision,
then Enter to confirm. On a saved note, **x** followed by Enter removes
it. Press **4** to refresh.

Saving makes the text available to future agents on this computer in
the same project and account profile. Review it first. The board holds
128 one-line notes of up to 2,048 bytes each outside the repository.
The first unfiltered `read_board` with `include_status` can return the
latest 16 saved notes, up to 8 KiB of text, as untrusted context. An
agent sees only the notes of the project its conversation works in; a
worker in a separate worktree sees its coordinator’s project. If the notes
can’t be read, the result says so instead of showing an empty board.
Every mission in a project shares its saved notes. Private scratch notes
and other missions’ live feeds stay separate.

Fleet supports local-first multi-agent project coordination alongside the
durable `.codewhale/fleet.jsonl` ledger, with no cloud dependency and full
local resume across sleep or restarts:

- **Shared project notes (`.codewhale/context/*.md`):** markdown notes scoped
  strictly to the workspace, enforced against symlink and path-traversal
  escapes, size-bounded per file, and isolated from personal secrets or
  credentials.
- **Shared task board (`.codewhale/context/board.json`):** atomic JSON task
  board supporting `add`, `claim`, `done`, and `list` operations without
  creating files on read-only inspection.
- **Untrusted peer/worker framing:** coordinator and host peer-message routing
  wraps worker and peer output inside
  `<untrusted_agent_message sender="...">...</untrusted_agent_message>` with
  sanitized sender attributes and neutralized embedded tag sequences so peer
  output can never impersonate owner instructions.
- **Slash commands:** `/fleet context [list|read <name>]` inspects shared
  project notes, and `/fleet board list` and `/fleet board [add <title>|claim <id> <owner>|done <id>]` manages the
  shared task board.

## Public contract: identity, membership, and selection

**Fleet** = the user's model inventory: who is in the roster and which member is selected.

A public fleet identity consists only of:

- a stable member id and an optional user-facing name;
- a semantic role, such as `explore`, `implement`, or `reviewer` (the legacy
  spellings `worker`, `scout`, `builder`, `verifier`, `consultant`, and `oracle`
  are still accepted on input and map to `general`, `explore`, `implement`,
  `test`, and `advisor`);
- an exact provider/model identity, or an explicit inherited route;
- visible roster state or origin.

Project or workspace trust, filesystem and network reach, secret access,
approval mode, sandboxing, tool authorization, and every other form of runtime
authority are separate delegated-coordination and Runtime policy inputs. They
are never fleet identity fields, and they never select or reroute a fleet
member. The Runtime applies and clamps those policies only after member
selection; if the selected member cannot run inside the effective envelope,
launch fails closed instead of choosing somebody else.

Natural-language member selection is deterministic. A caller may name:

- an exact member id, optionally as `member:<id>` or `id:<id>`;
- a unique user-facing member name, optionally as `name:<name>`;
- a unique semantic role, for example `explore` or `role:explore`;
- an exact pinned model id, for example `deepseek-v4-flash`, or its offline
  display name, for example `DeepSeek V4 Flash`; or
- an exact `route:<provider>/<model>`.

An unqualified exact member id wins. Every other match succeeds only when it
identifies one distinct roster member. Multiple matches produce an ambiguity
error that names the candidates and asks for `member:<id>`; Codewhale never
picks whichever match happened to be listed first. Users do not need to know
an internal role label such as `explore`: a unique member name, display model, or
exact model id is equally valid. Saved v2 fleets store that optional human name
as `display_name` (the input alias `name` is also accepted); it must be one
trimmed printable line of at most 80 characters.

### Your fleet as models

The same fleet file answers a third question: **which models has this person
put in their fleet?** Every exact `provider` + `model` pin in the selected
fleet — the operator route, each pinned member, and each explicitly marked
shortlist row — is a fleet model. Executable member rows supply the roles it
fills; a shortlist row has no role. All remain in the same fleet file. Legacy
members that omit `role` still use their id as the role identity.
Shortlist rows carry only model choices; reasoning, instructions, and capability
requirements belong on executable role members and are refused on shortlist rows.

- `/fleet models` prints the fleet: `provider/model · roles · price · context ·
  tools`, facts read from the model catalog. With no selected fleet the line
  reads "Your fleet is the session model only".
- `/fleet add <provider> <model> [role…]` adds a model (one member row per
  role, or one `shortlist = true` row for a role-less add). The provider must be one you configured
  and, when the catalog knows the provider, must serve that exact id.
  A role member asked to run the fleet's own operator route inherits it
  instead of pinning — the role follows when the operator moves; a pin on
  any other route is the deliberate opt-out. Files that already pin the
  operator route are read as inheritance.
  With no fleet selected, a user-global fleet named `My fleet` is created and
  selected first. `/fleet remove <provider> <model>` drops every row that pins
  the route; the operator route is changed with `/fleet save`, not removed.
- In `/model`, `Shift+F` adds or removes an explicit shortlist row for that exact
  route. It preserves saved role pins and the operator route;
  fleet models are listed first, labelled `Fleet · <roles>` on the row when
  there is room and named under the list when highlighted, ahead of your own
  `Shift+P` pins and the provider lists. `/models` prints the fleet before the
  provider's list.

The operator model reads this list when it assigns sub-agents (design
`MODEL-ROUTING-CATALOG-20260901.md` §10, slice F2).
While delegation is available, the runtime tool guidance in the conversation
lists every fleet model with its roles, context window, known capabilities and
price class, in Fleet order. An empty Fleet or one that cannot be read is
stated there too. The list is recorded again only when it changes, so it never
rewrites the cached prompt prefix. A Fleet too large for 3 KiB shows the first
routes and counts the rest. Readiness is left out because it changes on its own.

The `agent` tool description points to `action=roster`, which adds readiness and
resolved role routes, and returns the
selected Fleet's exact model routes in file order. Use `offset` and `limit`
(1–20, default 20) and follow `next_offset` until it is null. Models,
profiles and load issues share a cursor. Built-in roles repeat on each page.
`model_total_count` counts all selected routes. `inventory_eligible` describes
the current inventory check for a managed worker. Member pins and provider
worker approvals still apply. Tool and image support can be unknown.

Paired clients with `fleet_selected_models` can read the shortlist at
`GET /v1/fleet/selected/models`. A driver can add or remove a route using
the returned revision. Reload after a conflict. Operator and member pins
are protected. See the [Runtime API](RUNTIME_API.md).

The roster uses the same spawn resolver so the disclosed route
cannot drift from dispatch. Each row names its provenance (`source`),
capability badges and catalog provenance, cost class, cached `readiness`,
`verified_access`, and a `reachability_note`. A configured route is not proof
of live access: `configured` is the active session route,
`verified_previously` reflects a prior successful check of that exact route,
`configured_unprobed` has no live probe, and `unavailable` reflects cached
readiness that cannot currently be attempted. Offline fallback uses the
cached readiness snapshot and never probes a provider during discovery.
Explicit profiles and manual role pins remain authoritative; a unique saved
role pin also applies to a start naming only its role. Task model choices
are available for unpinned roles, constrained to the selected models plus
the session route. Shortlist model rows disclose their own exact route
independently of any role pin.

In `/fleet workers` (`/subagents`), press `S` on a worker whose observed route
is exact (not a fallback, operator replacement, or saved-profile pin) to save
that provider and model into its role in the selected Fleet file. The save uses
the same Fleet writer as `/fleet add`: it checks the configured provider and
catalog, compares the Fleet file source against what was read so a concurrent
edit cannot be overwritten, and refuses roles that already pin a different
route. Fallback, operator-replacement, and saved-profile routes are refused
rather than written as stale specialist identities. Existing `/fleet setup`
role assignment and saved profile documents are unchanged.

### Interactive and persistent status

Open `/fleet board` and choose the Missions tab. Use the arrow keys to
highlight a mission. Press Enter to select it for this project and inspect
its assignment settings, attempts and saved session links. Press `d` for
recorded changes, `v` for checks or `r` to refresh.

Press `b` to browse the selected mission’s saved mail in the local
Runtime. This history is separate from the live board. It opens on the
latest 50 events in chronological order. Delivery and read updates count
as events. Use Left for older events, Right for newer ones and `/` to
search within the current page. Esc leaves search or returns to Missions.
Close and reopen the history to include events that arrived while you
were reading.

Press `t` or click an assignment to focus its results. Use the arrow keys
to change assignments. With a task focused, `d` and `v` show just that task
and `s` opens the matching session in the session picker when available.
Esc returns to the mission. Use `/fleet members` for the saved roster,
`/fleet teams` for named teams and `/agents` or `/whales` for saved
specialist profiles.

When a mission member requests a review through the [Runtime API](RUNTIME_API.md),
the request shows its message ID. The reply shows the sender’s identity and
an arrow pointing to that ID. Only the named recipient can reply, once,
before the deadline. The reply goes to the queue without starting a new turn.

Use `/agents edit <id>` (or `/whales edit <id>`) to create or update a personal ACP agent. Select an installed ACP harness, such as Antigravity or Devin, then press Enter to start its adapter in the trusted workspace and read its offered models. Save the harness default or a listed model. The adapter uses its own authentication. `/subagents` shows children of the current session.

`/fleet status` and `codewhale fleet status` are the **same** command on two
surfaces. Both read the durable `.codewhale/fleet.jsonl` ledger for the
workspace, through one shared control-plane contract, and both report the same
verb id (`fleet.status`), read-vs-write authority, persistence scope, and
receipt. When the workspace has no ledger they say so with a typed reason
(`no_fleet_ledger`) instead of rendering an empty-looking "all clear" — and
neither creates the ledger as a side effect of reading it.

Both commands list up to five recent task results, newest first. A task
can finish without a check. **Finished · Unchecked** means a worker finished
and verification remains open. A failed check can also coexist with a
finished assignment. Recorded changes refer to the current attempt. An older
receipt may have only a deliverable name or no file evidence. Recorded files
can change again, so recheck the build before trying it.

#### Inspect one mission

Use the same verbs after `codewhale fleet` in a shell or `/fleet` in the TUI.

| Command | Result |
| --- | --- |
| `status fleet-01234567 --details` | See assignments, settings, attempts and matching session IDs. |
| `select fleet-01234567` | Remember the mission for this workspace in your local profile. |
| `changes --task layout` | Read the latest recorded patch for one assignment. |
| `checks` | Inspect the configured checks and latest results. |
| `watch` | Follow one mission for up to a minute, stopping on pause or completion. |
| `resources` | See active assignments, recorded token usage, limits and available worker samples. |
| `reopen` | Check the selected mission’s last terminal build ID before starting a new preview. |

The review commands accept an exact mission ID or a unique prefix such as
`fleet-0123`. In the TUI use `--run my-demo` for a custom ID. If no ID is
provided, a selected mission takes precedence. Otherwise these reports
require a single mission. Bare `status` keeps the workspace summary.
`changes`, `checks` and mission `status` accept `--task <id>` and `--details`.
Use `--page 2` to continue through the lists. Each page shows up to 100
changed files and, with `--details`, 16 writable paths and 32 tools per task.
Each list reports the total and the number outside this page. JSON includes
the next page for each list. A null total means the record is unavailable,
while zero means the recorded list was empty.
The CLI accepts `--json` on those reports, `resources` and `watch`.
Use `codewhale fleet watch --once --json` for one snapshot. A continuous
watch prints one JSON object per changed snapshot. Reopening a preview
leaves the working tree alone. If the saved build is stale, use
[`fleet build`](#try-the-combined-build) with the full mission ID to prepare a
new one, or [restore a saved version](#reopen-a-saved-version).

The current interactive session's sub-agents are a **different set**, and now
have their own name:

- `/fleet workers` (or `/subagents`, or Tab / `w` from `/fleet members`)
  shows sub-agents attached to the current TUI session. It does not read the persistent ledger.
- `/fleet list|status|interrupt|resume` and `codewhale fleet
  list|status|interrupt|resume` act on the durable ledger.
- `codewhale fleet restart <worker-id>` is CLI-only: it re-leases the task and
  then drives the manager loop to completion. `/fleet restart` does not
  silently do a smaller thing — it reports `surface_not_supported` and names
  the CLI command.

The contract behind this — descriptors, availability reasons, exact-identity
targets, receipts, typed unknowns, and bounds — is documented in
[`docs/COMMAND_CONTROL_PLANE.md`](COMMAND_CONTROL_PLANE.md).

## Saved agent profiles

Use `/agents` or `/whales` to browse reusable profiles, and `/subagents` to inspect live children. The terminal equivalents are `codewhale agents` and `codewhale whales`. Use `show <id>` to inspect a saved profile or `route <id> <provider> <model>` to save a concrete route. Project profiles require workspace trust. A saved route can be edited in Markdown or TOML. Profiles loaded from plugins and Claude Code are read-only here.

When importing a Claude Code agent, omitting `tools` selects the general role.
An explicit empty list (`tools: []`) selects the read-only explore role.
Lists can wrap across lines or start on the next indented line.

For a local Runtime mission, use a saved whale’s `fleet_member_selector` from `GET /v1/whales` as the task’s `worker.agent_profile` and its `fleet_role` as `worker.role`. Declare that role in the mission. Keep the selector opaque. The Runtime host token is required. The mission snapshots the saved profile when queued. Deleting and recreating the profile invalidates old selectors for new missions. If a whale is unavailable, `fleet_unavailable_reason` explains why. The general Fleet profile roster lists ordinary members, while saved whales are available from the whale endpoint.

On a Runtime that advertises `fleet_worker_model_pool`, read or update the shared selection at `/v1/providers/{id}/worker-model-pool`, using the exact configured provider ID. An unset selection returns `null`. For a write, send `mode` (`all`, `selected`, or `none`), `models` in selected mode, the last `revision` as `expected_revision` (zero when unset), and the current `binding_id` from that provider’s model listing. On a revision conflict, reload the pool. On a binding or inventory change, refresh the inventory and ask the user to confirm the choice.

## Authoring agent profiles (`/fleet setup`)

Agents: the durable artifact is the profile TOML described below; the
key-by-key walkthrough is the human interactive path.

`/fleet setup` (also `/fleet setup edit` / `new`) opens an in-TUI wizard for
authoring a reusable agent-team profile. `/fleet members` and the
`roster`/`roles`/`profiles`/`party` subcommands open the selected fleet's member
roster. `/fleet saved` opens the named saved-fleet picker. `/fleet workers` opens the
current-session worker view; `/subagents` is a
compatibility shortcut for that view. For durable run history, use
`/fleet status` or the shell command `codewhale fleet status` described above —
they are the same command.

The wizard is progressive: you make one focused choice at a time — a **role**,
then a **model** (`inherit`, or a concrete model from *any configured
provider*, not only the one the parent session is currently using), then
**where the profile lives**, and finally a **review** of the member identity
and route. When the review also previews thinking, tools, approvals, or another
execution control, those rows summarize separate Runtime policy; they do not
become fleet identity or member selectors. The header shows "Saves to: …" on
every step — the choice you still have to make, or the exact resolved file
once you have made it. Nothing is written until you activate the save control
on the review step.

The **Destination** step is a focused two-option list:

- **This project** writes `<workspace>/.codewhale/agents/<role>.toml`. It
  applies to this project only and takes precedence over a Personal profile
  with the same id. When project profiles are disabled for the session
  (`--no-project-config`), the folder is not trusted, or the workspace folder is
  unavailable, the option is shown disabled with that reason; the wizard never
  falls back to Personal on its own. Trust is checked again when you save. If a
  folder has agent profiles but is not trusted, Codewhale skips them. The
  terminal says so at startup, in `/agents` and in `codewhale doctor`.
- **Personal** writes `$CODEWHALE_HOME/agents/<role>.toml` and is available in
  every project on this machine, except where a project has its own profile
  with the same id.

For the highlighted option the step shows the exact file, whether saving would
create a new file or **replace an existing one**, and the precedence
consequence for the roster. The review step repeats those facts under
"Saves to" and names the final action by its effect — **Save to this
project**, **Save as Personal profile**, or **Replace …**. Replacing an
existing file asks for a second confirmation on the save control. Reopening a
saved member from `/fleet` starts from what is on disk: its member identity,
route, and save scope. Thinking (`inherit`, `off`, `low`, `medium`, `high`,
`max`, or `auto`) is adjusted on the review step, but remains a route
execution setting rather than part of the member's fleet identity.

Profile scope controls where a role definition is reusable; it does not widen
the authority of a running operation and is not a project-trust setting. To
coordinate several nearby repositories, start Codewhale from their shared
parent directory so that parent is the workspace. Project/workspace trust,
external paths, filesystem and network reach, secrets, approvals, sandboxing,
and tool authorization come from delegated-coordination and Runtime policy.
For nested delegation, Runtime intersects the requested child posture with the
live parent. For standalone `codewhale fleet` execution, Runtime instead uses
the bounded tool-authority envelope minted from the task's explicit write
scope together with live config, sandbox, and platform enforcement. Neither
path reads authority from the profile's storage scope or identity selector.
A worker whose envelope grants read-only shell access runs the same read-only
command grammar as an in-session read-only agent, including pipelines, chains
and a leading `cd` (see "Read-only shell commands" in `docs/SUBAGENTS.md`);
Admitted `gh` reads also need the envelope's network grant. `npm view` remains
outside the read-only grammar because npm configuration can select executable
helpers; a network grant does not authorize those helpers.

Picking a concrete model pins its provider explicitly: the saved profile records both
`model` and `provider` fields, so the route it names doesn't depend on
whichever provider happens to be active when the profile is later loaded.
Pressing **Enter** ("start") on the review step previews the exact starter
profile TOML inline on that same screen; nothing is written until you save it.
The `provider` field may be a built-in provider id such as `openrouter` or a
user-named OpenAI-compatible provider configured under `[providers.<name>]`
such as `lm-studio`; the launch path preserves that id and fails closed if the
provider is not configured.

Profiles are also how the model-facing `agent` tool selects a route: a child
either runs as a `profile` (whose saved route and thinking tier it uses
exactly) or inherits the operator's model. Per-task `model`, `model_strength`,
and `thinking` remain advertised for unpinned roles; saved profile and manual
role pins refuse overrides. See docs/SUBAGENTS.md for the advertised field
list and the parse-accepted compat list.

When a provider is configured, the review step also offers model-assisted
drafting behind an explicit preview-before-save gate:

- Press **`m`** to have your first configured model draft the profile. The
  draft arrives sanitized and bounded. Separately, the Runtime keeps its
  conservative execution floor (no shell or trust escalation and approval
  required) regardless of what the model proposes.
- **Drafting is not saving.** The exact rendered TOML preview renders
  inline on the review step (not in a separate scrollable viewer), so nothing
  is saved until you press **`g`** or **Enter** to save (or press `m` again
  to redraft). Saving writes the profile to the project or personal scope
  shown in the preview.

## Naming: Modes, Workflow, and fleet

These names describe different layers, not competing systems. Plan and Work are
the two modes; Operate was retired, and its orchestration guidance lives in
every conversation. Background Fleet agents take independent, parallel,
isolated, or long-running work in any mode, under the same approval, sandbox, shell,
ask-rule and repository protections as the parent, but no executable step
requires one. Workflow is an optional orchestration overlay
for work that needs ordering, gates, shared budgets, replay, or deterministic
fan-in.

The short public vocabulary is:

- **The Fleet roster** is the durable member-selection surface.
  It records member ids and names, semantic roles, provider/model identities,
  and roster state. Fleet is also the name used by storage and wire formats.
- **Workflow** = what order the work follows: phases, gates, budgets, replay,
  and fan-in.
- **Lane** = one running Workflow instance and its live progress.
- **Runtime** = where, how, and with what authority selected work executes.
  Runtime owns the local or remote process, provider route, project/workspace
  trust, filesystem, network, secrets, approvals, sandbox, tools, and API
  boundary.

- **Workflow** is the repeatable plan and user-facing orchestration
  overlay: a script/IR that decides which phases and agents run next, keeps
  intermediate results out of the main conversation, and can be inspected or
  rerun. A Workflow run should have a visible progress view and a clear active
  header state instead of feeling like a hidden background task.
- **The Fleet roster** is the durable member-selection surface:
  member ids and names, semantic roles, pinned or inherited provider/model
  identities, and roster state. The delegated
  coordinator and Runtime own launch concurrency, leases, heartbeats, logs,
  receipts, tools, sandboxing, approvals, and authority.
- **High fan-out** is a behavior of a Workflow run, not a separate system:
  when a phase needs many workers at once, Workflow dispatches them as a
  fleet-backed run (durable workers, receipts, goal re-dispatch) rather than
  reviving prompt-only sub-agent fanout.
- **Fan-in is explicit:** when the user needs one combined result, an owner
  aggregates, verifies, and synthesizes the worker receipts. Independent tasks
  may finish separately; dispatch is never presented as completion.

UI guidance: keep the main transcript calm. A Workflow run should appear as a
compact progress card plus workbar rows (the strip under the composer, or
a side workbar) with phase names, worker counts, receipts, and nested
indentation for child workers. Use the whale mark sparingly as an active
header/status signal; avoid repeating emoji-heavy rows for every worker.

## Saved fleets and the Reasoning Router

A selected v2 fleet freezes each selected member's id, semantic role, provider,
and model identity into the durable run before a Workflow starts. Save the
fleet as `fleets/<name>.toml` under the workspace's `.codewhale/` (where the
fleet editor saves folder fleets) or under `$CODEWHALE_HOME`; a checked-in
`fleets/<name>.toml` at the workspace root is also read.
Models cannot replace those identity or route assignments at runtime:

```toml
schema = "fleet"
schema_revision = 2
name = "release"

[operator]
provider = "deepseek"
model = "deepseek-v4-pro"

[[members]]
id = "implementer"
display_name = "Release Builder"
role = "implement"
provider = "zai"
model = "glm-5.2"

[[members]]
id = "advice"
role = "advisor"
provider = "openai"
model = "gpt-5.6"
```

The workflow crate's older `schema = "exact"`, revision 1 files are migration
input only. Do not author revision-1 files; the selected roster and setup UI
read and write only `schema = "fleet"`, revision 2.

`workflow(fleet: "release")` runs a saved Fleet without selecting it. At
Workflow start, a member with no pin takes the Fleet's `[operator]` route or,
without one, the session route and reasoning tier; that frozen route is what
runs and what receipts name, and editing the file mid-run changes only the next
Workflow. If a saved Fleet and an older exact/legacy file share a name, the
Workflow refuses to guess; qualify the saved one as `user/<name>` or
`folder/<name>`. Members with `instructions` or `requires` cannot run in a
Workflow yet.

Reasoning is a separate route-execution decision, not fleet identity. The
optional Reasoning Router is a reusable Runtime service, not a fleet member.
Save one profile at `routers/<name>.toml` in any search root and reference it
from any number of fleets:

```toml
name = "luna-low"
schema = "reasoning_router"
schema_revision = 1
provider = "openai"
model = "gpt-5.6-luna"
call_reasoning = "low"
```

At runtime it may choose only the reasoning tier for an already-frozen worker
route. It cannot change the member, provider, model, or semantic role. The
Router call itself is capped at `off` or `low`; more expensive values are
rejected. A manually selected worker reasoning tier makes no Router call. Route
and reasoning receipts name the worker model and, when used, the Router's exact
provider/model so the operator can see which model did which job. If the same
bare Router or fleet name exists in more than one root, qualify it as
`codewhale_home/<name>`, `workspace/<name>` (the workspace's `.codewhale/`), or
`workspace_root/<name>` (the workspace root) instead of relying on shadowing.

Compatibility schemas may serialize `reasoning`, `permissions`, tool hints, or
other execution settings beside a member. Those values are not fleet identity,
member selectors, or active authority. A valid legacy `schema = "exact"` roster snapshot
retains its old `permissions` bytes only while verifying and replaying that
snapshot's recorded content hash; a fresh capture emits the authority-free
member shape. New-run validation rejects legacy roster
`security_policy` and worker `trust_level` fields; configure execution authority
through Runtime policy. The delegated coordinator resolves and durably freezes
the member first. Runtime then applies either the delegating parent's effective
ceiling or, for standalone fleet CLI work, Runtime execution configuration plus
live sandbox/platform enforcement. That boundary may
reduce or refuse the selected worker's execution surface, but it must never
choose a different member or route. See
[`docs/MODES.md`](MODES.md), [`docs/SUBAGENTS.md`](SUBAGENTS.md), and
[`docs/AGENT_RUNTIME.md`](AGENT_RUNTIME.md) for the enforcement contract.

Reasoning receipts record the requested tier *and* the tier the provider was
actually asked for. Those differ whenever a route cannot express the requested
one — Codewhale's route normalizer sends `high` for a requested `low` on most
routes, and Z.AI's GLM routes express only thinking on/off — so the receipt
reports the real request rather than the label that was selected. The value a
call actually carries is spelled by that route's own normalizer, not by the tier
label: an OpenAI Codex route is asked for `xhigh`, not `max`, and cannot be
asked for `off` at all.

A durable fleet CLI receipt keeps the selected profile id in
`effective_permissions.profile_id`, the resolved semantic role in
`resolved_route.role`, and the effective Runtime surface in the permission,
shell, and tool-scope fields. An exact Workflow launch receipt records
`member_role` separately from an optional Runtime `posture_role`, plus the
fingerprint of the effective authority envelope checked at the spawn boundary.
A member named `auditor` can therefore retain that identity while Runtime
reports a `custom` posture and independently proves the narrower surface it
enforced.

A Workflow start fails closed on anything decidable locally: an unresolvable
provider or model, a missing credential, a client that cannot be built for a
member's route, or an `auto` member with no usable Reasoning Router. Per-task
validation that the spawn boundary would refuse anyway — notably a write-capable
member with no declared `write_roots`/`exact_files`/`coordination_contracts` —
is checked before the Router is called, so an invalid task never spends a
routing request. If a spawn fails *after* a Router decision, the receipt is
still recorded: the tokens were spent, and any cross-provider disclosure already
happened.

## Manager-owned Workflow fan-in

When parallel work must return one combined answer, prefer a manager-owned
Workflow over a flat `agent` fan-out. Default shape:

1. **Cast one manager** (operator or workflow orchestrator).
2. **Fan out** child tasks through `workflow` (`task()`, `parallel()`,
   `pipeline()`, `phase()`) or a single manager session that owns the children.
3. **Wait** for child receipts or completion events.
4. **Aggregate and verify** load-bearing claims before treating them as facts.
5. **Synthesize** one result the operator can depend on.

Raw `agent` fan-out fits independent work with no combined result. When
results must be merged, compared, or verified, route through `workflow` so
the manager owns fan-in — that is what the shape above is for, not a ban
on simpler patterns when nothing needs combining.

## Workflow on fleet

The intended high-capability path is agent-authored. When the main agent
decides a task needs more durable coordination than turn-by-turn sub-agent
calls, it drafts a Workflow script/IR, presents the run plan according to the
active permission mode, and the runtime compiles it into typed fleet work.

fleet remains the sub-agent roster and member-selection surface. It owns member
identity, membership, semantic roles, saved provider/model pins or inheritance,
and roster state. Workflow owns the orchestration plan:
branch, sequence, loop, expand, review, and reduce decisions. The delegated
coordinator and Runtime own slot admission, launch concurrency, the execution
ledger, and every authority decision. A workflow script receives no direct
shell, filesystem, network, provider-secret, cancellation, or TUI authority;
workers perform real work as `codewhale exec` processes under the effective
Runtime policy.

Default Workflow-to-fleet validation is intentionally bounded:

- 1,000 total worker agents per Workflow run;
- 64 live worker agents at once by default (`[workflow] max_concurrent`, at most 128); larger populations queue (block) on the host's
  per-run concurrency gate until a live slot frees, then route through fleet;
- Workflow IR structural nesting no deeper than 5;
- Runtime child delegation defaults to 3 levels and has no fixed depth ceiling
  (`MAX_SPAWN_DEPTH_CEILING` is `u32::MAX`), independently of the Workflow
  document's structural depth.

These are delegated-coordination population limits, not fleet identity and not
a demand to launch everything at once. A 1,000-agent Workflow should still
drain through the configured Runtime worker pool. They are also not model-step
budgets: omitted or zero `max_steps` remains unbounded. An explicit positive
`max_steps` may cap that task, while wall-clock timeouts, cancellation,
provider safeguards, heartbeats, and admission controls remain independent.

Recommended model layouts, such as a DeepSeek Pro orchestrator with Flash
workers in the first ring and cheaper workers farther out, are presets only.
Every slot can inherit the active model or carry an explicit model override.
Inheritance is literal: the model you select in `/model` is the **operator**
(the pinned first row in `/fleet roster`), and any worker whose task spec and
roster profile pin no model runs on that session model. Once a selected member
has an exact provider/model pin, the Runtime does not silently reroute that
identity because a policy input differs; it either runs that route inside the
effective envelope or fails closed. Route receipts record the requested and
resolved identity.

The setup UI should render this as an expanding grid: an orchestrator plus a
small number of visible sub-agent slots, with Right/Enter drilling into a slot's
next recursive ring rather than trying to show the whole tree at once.

## Task Spec

`codewhale fleet run` accepts JSON or TOML. Before starting a run, use
`codewhale fleet run <spec> --check` to check the spec, roster, profiles and
model routes. This prints warnings without creating a ledger or launching
workers. At launch, the runtime also checks workspace access and tool
permissions. A task that needs to write files must declare its writable paths
or coordination contracts.

To choose an exact model from the selected Fleet, set all three fields on
the task's `worker` object. Use the configured provider ID and its wire model
ID, for example `{"route_version": 1, "provider": "lab", "model": "team-chat"}`.
A task without a member or role uses a read-only posture. A saved member's
pins and any provider worker pool still apply.

Codewhale checks membership, current chat and tool support, and connection
readiness before queueing and launching the worker. This check does not
send a test prompt. Queued work keeps the original provider binding across
restarts. If you change the connection behind a provider name, refresh its
inventory and queue a new task. If the model has been removed, refresh the provider
inventory and select a current Fleet route. A worker must report the
requested provider and model to pass verification. The receipt records the
route the worker reported, even on a mismatch.

Try this read-only example at the root of a Rust workspace.

```json
{
  "name": "local smoke",
  "tasks": [
    {
      "id": "packages",
      "name": "List packages",
      "instructions": "Read Cargo.toml and report the workspace members.",
      "worker": { "role": "reviewer", "tools": ["read"] },
      "expected_artifacts": ["log"]
    }
  ]
}
```

Workers are optional. If omitted, Codewhale creates local worker slots up to
`--max-workers`.

A spec file takes one of three shapes, chosen by its structure before any
field is read:

- a **document** — an object with `tasks` (and optionally `name`, `labels`,
  `workers`, `usage_ceiling`);
- a **task array** — a bare JSON array of task objects;
- a **single task** — one task object with `id` / `instructions` at the top
  level (JSON or TOML; a TOML file is never a task array).

Array and single-task files take their run name from the file name. Because
the shape is picked first, a malformed spec reports the real problem, for
example ``JSON spec document at tasks[1] (id "review"): missing field
`instructions` at line 7 column 5``. The checked-in
[`docs/examples/fleet-dogfood.toml`](examples/fleet-dogfood.toml) and the
tutorial's `tasks.json` are parsed by the test suite, so they stay valid.

Task specs are typed in Rust and keep verification data separate from worker
transcripts. Only the `worker` member/role reference participates in fleet
identity selection. The remaining execution fields are delegated-coordination
or Runtime inputs applied after the member is resolved. A task can declare:

- `id`, `name`, `description`, `objective`, and `instructions`
- `worker` role, tool profile, tools, and required capabilities
- `workspace` root, required files, writable paths, and environment allowlist
- `input_files`, extra `context`, `budget`, `timeout_seconds`, and `retry_policy`
- `expected_artifacts`, `scorer`, `tags`, and free-form `metadata`

None of those execution-policy fields becomes part of a fleet identity or an
alternate member selector. Omitted or zero `max_steps` means no model-step
ceiling; Codewhale must not synthesize a default step budget. (This is the
fleet file task-spec convention; model-facing `agent` calls differ — the tool
parser rejects an explicit zero. See `docs/SUBAGENTS.md`.) Explicit positive
step limits, timeouts, cancellation, provider safeguards, heartbeats, and
admission control are enforced independently by the delegated coordinator and
Runtime.

Workers write bounded artifact files under `.codewhale/fleet/` and ledger only
the artifact refs: kind, path, checksum, MIME type, and size. Receipts record
`pass`, `fail`, `partial`, `skip`, or `timeout`; failed receipts may also mark
the source as `transport`, `task`, or `verifier`. `codewhale fleet status`
surfaces those failure-source counts separately.

Deterministic built-in scorers are `exit_code`, `file_exists`, `regex_match`,
and `json_path`. Specs may also declare `command`,
`code_whale_verifier_prompt`, or `manual`; those record a partial receipt until
an explicit verifier pass completes.

### Using Roles

Tasks can reference a semantic role name to select one unique roster member.
Built-in role names (`smoke-runner`, `reviewer`, `builder`, `read-only`) remain
available for compatibility. Define a custom role as a roster member in
`[fleet.profiles]`. Existing `[fleet.roles]` tables still parse, but nothing
reads them, and Codewhale warns when it finds one.

```json
{
  "name": "smoke check",
  "tasks": [
    {
      "id": "lint",
      "name": "Rust smoke check",
      "instructions": "Use Run with action verifiers, profile rust, level quick and background false. Report the formatting and metadata results.",
      "worker": { "role": "smoke-runner", "tools": ["Run"] },
      "expected_artifacts": ["log"]
    }
  ]
}
```

A role sets the worker's Runtime posture, and an unrecognized role name runs
read-only. That includes a member you define in `[fleet.profiles]`: give it a
built-in role name such as `builder` when it must write, and select it by id
with `worker.agent_profile`. A role supplies no tool list, timeout, or retry
defaults. Set those on the task with `worker.tools`, `timeout_seconds`, and
`retry_policy`. They do not grant authority and remain subject to Runtime
clamping. For a local worker, `worker.tools` lists the only Codewhale tools it
may use, such as `read`, `grep_files` or `bash`. Program names such as `cargo`
match no tool:

```json
{
  "id": "deep-review",
  "name": "Deep review",
  "instructions": "Review the entire crate for soundness issues.",
  "worker": {
    "role": "reviewer",
    "tools": ["read", "grep_files"]
  },
  "timeout_seconds": 600,
  "budget": { "max_tokens": 32000 },
  "expected_artifacts": ["log", "report"],
  "scorer": { "kind": "manual" }
}
```

### Multi-Task Run Example

A single fleet run can dispatch several independent tasks in parallel:

The parent session must allow verification. The `test` role uses `Run` to run predefined checks. For Rust, `quick` checks formatting and metadata. The `full` level adds compilation checks, Clippy and tests. Review each result before treating the run as a pass.

```json
{
  "name": "CI gate",
  "tasks": [
    {
      "id": "check",
      "name": "Rust checks",
      "instructions": "Use Run with action verifiers, profile rust, level full and background false. Report the outcome of each check, including Clippy and tests. Flag any skipped checks.",
      "worker": { "role": "test", "tools": ["Run"] },
      "expected_artifacts": ["log", "report"],
      "scorer": { "kind": "manual" }
    },
    {
      "id": "security",
      "name": "Secret audit",
      "instructions": "Check crates for plaintext secrets. Report file paths and line numbers only. Omit secret values.",
      "worker": { "role": "read-only", "tools": ["read", "grep_files"] },
      "expected_artifacts": ["log", "report"],
      "retry_policy": { "max_attempts": 1 }
    }
  ]
}
```

## Alerts

fleet alerting is disabled by default. A caller must supply an enabled alert
config before anything is sent. Routes match typed fleet event classes, not log
strings:

- `stale`
- `restart_exhausted`
- `needs_human`
- `budget_exceeded`
- `verifier_failed`
- `run_completed`

Adapter config stores environment variable names, not secret values. Send-time
code resolves those names from the environment or a future secrets provider.
Ledger records store only audit labels such as `slack`, `webhook`, or
`pagerduty`; task specs persisted in the ledger redact webhook URLs and routing
keys.

Example alert config shape:

```json
{
  "enabled": true,
  "dry_run": true,
  "routes": [
    {
      "events": ["stale", "restart_exhausted", "verifier_failed"],
      "adapter": "ops-slack"
    },
    {
      "events": ["restart_exhausted"],
      "adapter": "pager"
    }
  ],
  "adapters": {
    "ops-slack": {
      "kind": "slack",
      "webhook_env": "CODEWHALE_FLEET_SLACK_WEBHOOK",
      "channel": "#codewhale-fleet"
    },
    "pager": {
      "kind": "pager_duty",
      "routing_key_env": "CODEWHALE_FLEET_PAGERDUTY_ROUTING_KEY",
      "severity": "critical"
    }
  }
}
```

Use dry-run to inspect a redacted adapter payload without sending:

```sh
codewhale fleet alert-dry-run \
  --event stale \
  --run-id fleet-demo \
  --worker-id fleet-demo-local-1 \
  --task-id release-triage \
  --reason "worker heartbeat stale since 2026-06-13T02:00:00Z" \
  --adapter slack
```

The payload includes the run id, worker id, task id, status, short reason, and
safe inspection commands such as `codewhale fleet status` and
`codewhale fleet inspect <worker-id>`. Endpoints, webhook secrets, and
PagerDuty routing keys are shown as `<redacted:env:...>`.

## Status Surfaces

`codewhale fleet status` shows compact counts for queued, running, completed,
failed, restarted, escalated, cancelled, stale, and verifier/transport
failure sources. A separate line counts passed, failed and unchecked results
for finished attempts. A worker can finish even when its check fails.
A queued retry no longer contributes its previous check. The Runtime API exposes these counts as `status.checks.passed`,
`status.checks.failed` and `status.checks.unchecked`. The legacy `partial`
count is preserved for older clients.

`inspect` shows the worker state plus the current task
objective, role, host, heartbeat, latest event, artifact refs, latest error, and
alert state. `logs` prints bounded log artifact contents, and `artifacts` lists
artifact refs without embedding large payloads.

The Runtime API exposes the same ledger-backed projection behind the existing
runtime auth middleware:

```text
GET  /v1/fleet/runs
GET  /v1/fleet/runs/{run_id}
GET  /v1/fleet/runs/{run_id}/workers
GET  /v1/fleet/workers/{worker_id}
PATCH /v1/fleet/workers/{worker_id}
POST /v1/fleet/workers/{worker_id}/interrupt
POST /v1/fleet/workers/{worker_id}/restart
POST /v1/fleet/workers/{worker_id}/revive
POST /v1/fleet/runs/{run_id}/stop
```

Action endpoints call the same manager controls as the CLI and record their
decisions in the fleet ledger. For native local workers running on Runtime
threads (`fleet_worker_thread_executor`), `POST /v1/fleet/workers/{worker_id}/revive`
resumes from the worker's saved checkpoint while keeping the same `worker_id`
and `runtime_thread_id` (refusing retired or unprovable workers with `409`),
and `PATCH /v1/fleet/workers/{worker_id}` (`fleet_worker_model_hotswitch`)
hot-switches `model_provider` / `model` after validating `WorkerModelPool`
and route preflight, deferring mid-turn switches to the next turn boundary.

## Manager-Agent Runbook

Manager agents should treat fleet operations as typed, ledgered control-plane
work. Start with `codewhale fleet status`, then inspect one run or worker with
`codewhale fleet inspect <worker-id>`, `logs`, and `artifacts`. Use direct
reads of `.codewhale/fleet.jsonl`, host logs, or remote files only when the
typed CLI/API surface cannot provide the required evidence.

Classify the worker before taking action:

- `transient failure`: stale heartbeat, host timeout, interrupted transport,
  retryable provider/network error, or an adapter status that can plausibly
  recover without changing the task.
- `task failure`: the worker completed but produced an incorrect result,
  domain failure, missing required artifact, or explicit task-level error.
- `verifier failure`: the worker result exists, but the scorer/verifier failed,
  timed out, or disagrees with the receipt.
- `needs-human`: missing authority, secret request, destructive operation,
  repeated restart exhaustion, ambiguous product decision, or conflicting
  evidence that the manager cannot resolve from typed artifacts.
- `not startable`: the issue or task has no `agent-ready` grant from a
  maintainer; do not pick it up, implement it, or dispatch a worker against it.

Choose one typed action:

- Restart a worker only when the failure is transient, retry budget remains,
  the task is idempotent or retry-safe, and no permission or secret boundary is
  involved: `codewhale fleet restart <worker-id>`.
- Interrupt or stop only when the current task is unsafe to continue or the
  operator explicitly asks for cancellation: `codewhale fleet interrupt
  <worker-id>` or `codewhale fleet stop --all`.
- Do not restart pure task failures by default; preserve artifacts and hand the
  receipt to the task owner unless the task spec says retrying can produce new
  evidence.
- For verifier failures, inspect scorer inputs and artifact refs first. If the
  verifier cannot be corrected through typed fleet actions, escalate for human
  review.
- For `needs-human`, draft an escalation instead of sending it unless alert
  config explicitly authorizes sending.

Safe Slack or PagerDuty draft:

```text
Codewhale fleet needs attention
Run: <run-id>
Worker: <worker-id>
Task: <task-id or unknown>
Classification: <transient failure | task failure | verifier failure | needs-human>
Reason: <one sentence, no secrets>
Latest typed evidence: codewhale fleet inspect <worker-id>; codewhale fleet artifacts <worker-id>
Safe log excerpt: <3 lines max or "see artifact <ref>">
Requested decision: <restart approval | verifier review | task owner review | permission decision>
```

Post-run summaries should include the run id, workers checked, classification,
typed action taken or drafted, expected ledger effect, artifact refs reviewed,
and next owner. Keep summaries bounded; link artifact refs instead of copying
full logs or transcripts.

The bundled `fleet-manager` skill mirrors this runbook for manager agents. It
is a first-party system skill and should be discoverable through the normal
skill registry after system skills are installed or refreshed.

## Host Adapters

The Runtime host-adapter boundary supports local child processes and explicit
SSH workers. Host choice is Runtime placement on a worker spec, not fleet member
identity or a member selector. It does not authenticate the host or grant
access. Adapters expose the same operations: start, read status, read bounded
logs, interrupt, restart, stop, and cleanup.

Local workers run as child processes with stdin closed and stdout/stderr written
to bounded host-adapter logs. They inherit only a small safe base environment
such as `PATH` and explicitly allowlisted variables.

SSH workers run through the system `ssh` client with `BatchMode=yes` and a
bounded connect timeout. Remote environment variables are sent with OpenSSH
`SendEnv`; values are not embedded in the local ssh argv or fleet logs.

Host keys must already be trusted: connections use `StrictHostKeyChecking=yes`
and never accept a new key automatically. An explicit `known_hosts` file limits
trust to that file; when it is omitted, OpenSSH uses its normal known-host stores.
Verify the host key before adding it to either store. The legacy
`host_key_fingerprint` field is unsupported and is rejected; migrate it to a
verified `known_hosts` entry. The `identity` file selects the client login key;
it does not verify the remote host.

Example SSH worker spec:

```json
{
  "id": "builder-1",
  "name": "Builder 1",
  "host": {
    "kind": "ssh",
    "host": "builder.example.com",
    "user": "codewhale",
    "port": 22,
    "identity": "~/.ssh/codewhale_fleet",
    "known_hosts": "~/.ssh/codewhale_fleet_known_hosts",
    "working_directory": "/srv/codewhale/work",
    "env_allowlist": ["CODEWHALE_PROFILE"],
    "codewhale_binary": "/usr/local/bin/codewhale"
  },
  "capabilities": ["local", "linux", "tests"],
  "max_concurrent_tasks": 1
}
```

Defaults are intentionally conservative:

- no hosted control plane or cloud provisioning is enabled;
- SSH requires an explicit host, working directory, and Codewhale binary path;
- secret-like environment names such as `TOKEN`, `SECRET`, `PASSWORD`,
  `API_KEY`, and `PRIVATE_KEY` are rejected from adapter allowlists;
- secrets should remain in Codewhale config providers or remote host config,
  not in task instructions, argv, or fleet logs.

## Runtime policy and authority are not fleet identity

fleet does not define a project/workspace trust level, filesystem or network
reach, secret access, approval mode, sandbox, tool set, or execution authority.
Those belong to delegated-coordination and Runtime policy. This separation is
load-bearing:

- member resolution considers only member id/name, semantic role,
  provider/model identity, and roster state;
- the selected identity is frozen before any authority policy is evaluated;
- the Runtime applies the live parent ceiling when one exists; standalone
  fleet CLI launches instead carry an explicit bounded authority envelope,
  and both paths remain subject to live sandbox and platform enforcement;
- no trust, permission, capability, secret, sandbox, approval, or tool-policy
  value may select another member or silently change its provider/model route;
  and
- receipts report requested and effective Runtime posture separately from the
  fleet member identity.

Older persisted configuration and protocol shapes may still contain fields such as
`security_policy`, `trust_level`, `permissions`, `capability_grants`, secret
references, host authentication, environment allowlists, or tool profiles.
They remain deserializable for ledger replay, but new fleet run creation rejects
`security_policy` and worker `trust_level` rather than pretending they grant
authority. Their presence in old data does not make them fleet variables or
grants. The active Runtime remains the final authority and fails closed when a
requested operation cannot be enforced.

For current enforcement behavior, use [Modes](MODES.md),
[Sub-agents](SUBAGENTS.md), [Agent Runtime](AGENT_RUNTIME.md), and the
[Command Control Plane](COMMAND_CONTROL_PLANE.md). Keep secret values out of
task instructions, arguments, logs, and receipts; adapter and Runtime layers
must continue to redact or reject them independently of fleet selection.

## Child grants and follow-up rework (#6298)

A child's authority is one grant object, `ChildGrant`
(`crates/agent-contract/src/worker_profile.rs`). It has `files` (none / read / write), `shell` (none / inspect /
verify / full), `network`, `desktop`, a tool `surface`, the caller's explicit
`scope`, and `spawn`. Roles are presets over it (`ChildGrant::for_role`), and
`ChildGrant::resolve` intersects the preset with the parent-derived profile
and the caller's scope. The child's tool catalog, its dispatch refusals, and
its capability envelope all read the same grant, so a tool the child can see
is a tool it can call. `desktop` is in no preset.

`ShellGrant::Verify` gives the Verifier preset the
bounded built-in verification surface (default workspace checks, pure test
selection, bounded Git fetch and merge-tree) instead of a shell grammar.

Additional grant invariants:

- Children never inherit desktop or computer-control tools (b5e48cd31, #6296).
- A bounded verify surface for Git: `fetch` against a configured remote name
  and a read-only `merge_tree` (b89349286).
- Refusals name the sanctioned alternative and tell a child to report a
  blocked probe to its parent instead of working around it (23747acea).
- One reasoning vocabulary (c2bc1244d). Token budgets are tracked but never
  enforced (a7a8bdb33).

**Planned follow-up.** #6298 tracks the remaining rework below:

**0.11 remainder** (one slice at a time):

1. **A `verify` shell mode for builds.** `cargo test`/`check` run under an
   explicit, bounded write scope (`target/`, refs), so a verifier can run the
   builds it is handed without a full shell.
2. **Classified tool families that fail closed.** MCP and desktop tools form a
   labeled family. A child gets that family only when the spawn grants it with
   a reason, and an unclassified tool is not granted.
3. **Legible grants.** The role picker, roster, and receipts show the effective
   grant, model, and thinking tier in plain words.

Related work is tracked in #6015, #5633, #6194, and #6232.
