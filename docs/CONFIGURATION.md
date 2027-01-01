# Configuration

codewhale reads configuration from a TOML file plus environment variables.
At process startup it may also load literal built-in-provider credentials from
a workspace-local `.env` file. Use the tracked `.env.example` as the template;
copy it to `.env`, then add only credential values.

Codewhale reads a folder's `.env`, and uses the Fleet that folder selects, only
when you trust the folder. In a folder you have not trusted, it names what it
ignored at startup. To trust the folder, open Codewhale there, run
`/trust on --save`, then start Codewhale again. Trusting the folder that holds
the `.env` also covers work started in its subfolders. `/trust on --save` also
lets file tools reach files outside the folder for that session. Your own Fleet selection, saved
keys, and exported variables work in every folder. `--no-project-config` ignores
the folder's `.env` and Fleet selection, including for sub-agents.

A workspace is not configuration authority. Codewhale therefore ignores
config/profile/home paths, provider/model/base-URL routing, MCP/plugin state,
approval/sandbox/shell posture, executable paths, runtime settings, and every
other non-credential `.env` entry. Variable expansion is rejected so a
repository cannot substitute an ambient secret into a credential value. Use
`config.toml`, CLI flags, or values exported by the launching shell for those
explicit control-plane settings. `.env` is read from a stable regular-file
handle, is capped at 1 MiB, and symbolic links, reparse points, and multiply
linked files are rejected.

### Worktree setup commands

`.codewhale/worktrees.toml` can list commands that prepare each new Git
worktree. They run only when the repository is trusted and you have approved the
exact file. Open `/worktree`, select the checkout, press **s**, read the file,
then press **a** to approve or **r** to revoke. Any change to the file needs a
new approval. Until then Codewhale creates the worktree, skips the commands and
says so, including for sub-agents and `codewhale exec`.

The commands run with `sh -c`, or `cmd /C` on Windows, in the OS sandbox. They
can write to the new worktree, its Git metadata, and temporary folders. The
sandbox can block creating `.env` files and, on Linux, writing to package caches
in your home folder. The commands get network access only when the session's own
commands have it (`sandbox_network_access = true`), and they do not receive your
provider keys. On macOS they can also write to package caches. A Full Access
session runs approved commands without the sandbox, except on hosts that run all
tools through a tool launcher. An `external-sandbox` session relies on that
outer sandbox.
On a computer without an OS sandbox they run only in a Full Access session.

In the sandbox, setup commands also keep the limits of the session's workspace,
normally your main repository. They cannot read its `.env` and `.env.*` files
(templates such as `.env.example` stay readable) or the files that `deny` in its
`.codewhale/sandbox.toml` names. A command such as
`cp "$CODEWHALE_REPO_ROOT/.env" .env` therefore does not copy your values. macOS
refuses it. On Linux an empty stand-in covers the file, so depending on the
command the setup stops with an error, or it reports success and leaves an empty
`.env`. If a new worktree needs that file, create the worktree in a Full Access
session, or take the copy out of the setup commands and copy the file yourself
afterwards.

In terminal `/settings`, select a row and press **F2** to read its effective and saved values, source, and storage path. For removable preferences, **Ctrl+R** clears the winning session override first. A second reset can remove the saved field from the active settings file. An explicitly saved default is removable. Settings controlled by policy, the environment, or the terminal identify their owner. Security changes use the dedicated permission and sandbox controls. Resetting a thinking preference restores the active configuration or route default. Fleet operator thinking identifies the selected Fleet as its owner.

## Reading and checking configuration from the CLI

`codewhale config get <key>` reads scalar keys, whole tables such as `tools`,
and nested paths such as `tools.user_input_timeout_seconds`. Displayed tables
and nested values apply the same recursive credential redaction as `config dump`.

`config set` supports its named scalar keys and the provider, route, and
notification commands. It refuses a key that nothing reads and suggests the
nearest real key (`config set calm_mod on` names `calm_mode`). A settings.toml
key such as `calm_mode` or `tool_collapse` is validated and written to the
selected profile's settings file. `config get` reads it back from that file
and `config unset` removes the preference there. Use `config edit` to remove
an obsolete copy from config.toml. Settings keys have no project
scope, so `--project` refuses them. A config.toml key is checked against the
type its reader expects and stored as a TOML boolean or number where the
reader needs one (`yolo = true`, `max_subagents = 4`); `reasoning_effort`
accepts the same aliases as `/effort` (#6563). Other dotted writes fail before
modifying the file and name the TOML table to edit. For example, set a tools
timeout in the file as:

```toml
[tools]
user_input_timeout_seconds = 0
```

The doctor also checks the settings file selected for this config scope. Invalid TOML and typed settings show the selected file, line, column and a caret in a masked excerpt. Each asterisk represents one source character. Diagnostics omit file values and invalid endpoint URLs.

`codewhale config doctor` checks credential presence and endpoint shape, and
warns about each config.toml root key that nothing reads: a settings.toml key
left in config.toml is named as misplaced, and any other unread key gets a
did-you-mean. Keys read by any runtime reader are not reported. The warnings do
not fail the check, and a clean result does not validate every runtime setting's
value (#6083, #6563).

### Terminal footer density

In Settings → Work, choose **Footer density**. The default, Comfortable, uses your selected status items. Quiet keeps the model and context controls available, hides idle workspace and performance readings, and shows selected cost and live timing readings when space permits. The activity row, composer spacing and transcript spacing keep their own controls. To save this preference from the command line, use `codewhale config set chrome_density quiet`.

### Editor completion for settings.toml

Generate an editor schema with `codewhale config schema > settings.schema.json`. In a Taplo-enabled editor, put `#:schema ./settings.schema.json` at the top of the adjacent `settings.toml`. The schema describes editable preferences using their on-disk spellings, types, defaults and declared choices. Regenerate it after upgrading Codewhale. Generating the schema works even when a configuration file contains a syntax error.

## Usage and execution statistics

`codewhale stats` is an alias of `codewhale metrics`; both use the same local,
read-only backend. Use `--json` for the structured `stats` report. For example:

```sh
codewhale stats --days 7 --models 10 --tools 20 --roles 10
codewhale metrics --project /path/to/workspace --json
```

`--days N` accepts a positive number of days and conflicts with `--since`.
`--since 24h` and the existing duration syntax remain available. `--models N`,
`--tools N` and `--roles N` select the top positive N rows by known tokens,
identified tool executions and recorded Fleet tasks respectively. These limits
only shorten the display; they do not remove stored receipts.

The report separates saved-document and Runtime views, frozen native-source
money and token subtotals by actual model, retained tool-result history
estimates and outcomes, completed compaction observations, and recorded Fleet
roles. USD and CNY stay separate. A cumulative correction replaces its proven
predecessor; copied Session/Runtime receipts and inherited Runtime fork rows
are not added as new provider work. Conflicting source versions are shown
separately and excluded from the subtotal. Saved legacy display totals remain
visible as document projections without being charged again globally.
Each model line in the text report also shows cache read, cache write and
reasoning tokens, and the cache hit rate over the sources that report cache
usage; a figure no source reports reads `unknown`.

Each tool line in the text report also shows the truncated and spooled shares
over executions whose output shape is known, the failure rate over executions
with a known outcome, and the most frequent failure category. A tool with no
recorded output shape, judged outcome or failure category prints `unknown` for
that figure.

Completed compaction lines report observed triggers, message counts, summarizer
input and output tokens, attributable summarizer cost, and estimated history
tokens dropped (the reduction between the audit's estimated input before and
after). The cost comes from the frozen route pricing of the summary call and
stays `unknown` for a currency whenever a completed summary is unpriced or its
price is missing. Older audit records and records without before/after
estimates keep those fields `unknown`.

Coverage is explicit. A missing quote, usage receipt, tool outcome, output
shape or recovery link is unknown, not zero. New terminal sessions save an
explicit success or failure flag on tool results. A missing or invalid flag
leaves the outcome unknown unless a Runtime receipt identifies the same
execution and records its outcome. A failed result is assigned a best-effort
failure category anchored to its failure line, or `unknown` when no known
pattern matches. The per-tool failure rate is computed over calls with a
known outcome only. Empty scalar usage from older transport records cannot prove
a reported zero. Token counts describe known reported data; tool history tokens
are estimates of retained text, not bytes proven to have been replayed on a
provider request. A Fleet role's usage and cost come from the saved session
its worker's receipt links and are shown as `usage from N of M tasks`. Each
source counts once, as the revision the per-model rows select; a session named
by two tasks stays with the first task visited. Tasks without a linked session,
or whose session adds no countable usage, stay out of the sums and surface as
inspection gaps. A currency without an authoritative price for every source
prints `unknown`. The report does not infer provider invoices or prove complete
historical coverage.

The latest captured request shows estimated input tokens for the system prompt,
tool schemas, message history, tool results, readable reasoning and framing.
The terminal saves only the latest numeric breakdown. Runtime records estimates
with the prepared tool snapshot. Older snapshots may have only the tool JSON
byte count. These estimates describe the prepared request before the provider
transforms it. They do not establish delivery or billed usage.

For saved transcripts, an exact retry starts after a recorded failure in the
same user turn and repeats the tool name and serialized arguments. The next
such attempt counts as a recovery on explicit success or a repeat on identical
retained error text. Changed errors, missing results and conflicting outcomes
stay out of the rate. JSON reports recoveries divided by judged retries as a
fraction, or `null` without evidence. The most frequent exact failure count
groups identical tool names, arguments and error text across the selected
sessions. Neither the arguments nor the errors appear in these statistics.

`--project WORKSPACE` filters current saved/thread/Fleet views. Original source
workspace is not yet captured, so native money, model subtotals and compaction
attributable cost are unavailable for that filter, and Fleet role usage and
cost stay unset; mutable current metadata is not used to assign a charge. Older receipt projections without reliable workspace scope are also
unavailable under this filter. Without it, those legacy receipt views remain
separate from native subtotals and may overlap one another.

Inspection uses the existing session-size bound (16 MiB per record/frame and
for each retained query index). Date and workspace filters are applied before
parsing session bodies where possible. Unreadable, linked, oversized or
incomplete records create visible gaps; hitting the 16 MiB retained index cap
stops admitting further records without evicting collected evidence and returns
a labelled partial report (`inspection_cap_reached: true`). Use a narrower time
window or `--project` filter where possible. Reading statistics does not create
a store, repair history, refresh pricing, start a model call or retire
accounting receipts. Existing state-root overrides remain the read boundary.

`/cache calls [count]` shows recent retained native source receipts in the TUI;
it defaults to 10 and displays at most 50. A source correction updates its row.
The view keeps frozen USD/CNY estimates and known subtotals separate from missing
usage or prices; absent or contradictory cache classes show unknown. The header
counts retained sources, not physical requests or complete historical calls.
The command does not issue a model request or remove accounting receipts.

Published prices are frozen for DeepSeek's root, `/v1`, `/beta` and Anthropic
endpoint variants, and for other providers' default endpoints. Each quote stays
bound to the exact endpoint, identity, model and dispatch time when saved or replayed.
Operator endpoint overrides do not become published pricing authorities, and
subscription or token-plan routes remain outside money coverage. Signed cloud
facts keep their separate route-scoping rules. Recognition as an official
credential endpoint alone does not authorize sharing prices across regions or plans.

Missing request outcomes, omitted provider usage, unverified legacy usage and
usage corrections have distinct cost reasons. Known limitation: saved receipts
without a frozen price are not repriced from today's catalog; their complete
cost remains unknown even after updating the binary.

## Constitution, project instructions, and repo authority

Codewhale has several instruction surfaces. They are deliberately separate so a
personal constitution, repo policy, project instructions, and runtime security
controls do not blur together.

- **Bundled global Constitution** — the compiled base law in the binary. It is
  the default floor for every session.
- **User-global constitution** — the normal guided setup output. Manage it with
  `/constitution` or `/setup`; Codewhale stores structured data at
  `$CODEWHALE_HOME/constitution.json` (default `~/.codewhale/constitution.json`)
  and renders it into a separate `<codewhale_user_constitution>` prose block.
  This can express preferences and stop conditions, but it does not change
  runtime approval policy, sandbox, shell, network, trust, or MCP permissions.
- **Repo-local constitution** — optional project policy in
  `.codewhale/constitution.json`, described below.
- **`AGENTS.md`** — cross-agent **project instructions** (prose). This is the
  canonical file for "how should an agent work in this repo." Run `/init` to
  scaffold one. Instruction files written for other tools (`CLAUDE.md`,
  `.claude/instructions.md`, `.cursorrules`, `.github/copilot-instructions.md`
  and similar) are read only when you opt in with the top-level
  `project_instruction_imports` key, for example `["claude"]`, `["cursor"]` or
  `["all"]` (see `config.example.toml`); Codewhale warns when it finds one it
  did not load.

  Codewhale reads one instruction file per directory, from the repository
  root down to the workspace, and puts your global instruction file (such as
  `~/.codewhale/AGENTS.md`) in front of them. The nearest scope reads last
  and wins: the workspace file overrides its parents, and project files
  override the global file. Global and project instructions are budgeted
  separately in estimated tokens (see [Instruction budget](#instruction-budget-instruction_budget-6526)
  below): a scope over its budget drops whole files from the broadest end
  first, and a single file larger than the remaining budget keeps its head
  with a marker that names the bytes and tokens dropped. A file keeps at most
  its first 100 KiB, and a file larger than `file_max_bytes` (8 MiB, lowerable
  only) is skipped with a notice. Every loss — trimmed, skipped, or refused —
  reaches the model and `/context report`.
- **Memory and handoffs** — recalled state. Useful, but lower authority than
  constitutions and project instructions.

### Managing the user-global constitution (`/setup` and `/constitution`)

The bundled **working agreement** is the safe default and no longer adds a
required first-run screen. Customize it later through `/constitution` or the
progressive `/setup` guide. Provider/model readiness, workspace trust, and
runtime posture stay separate from this guidance.

On the **Working agreement** (constitution) step:

- **`1`–`6`** tune the guided draft. **`G`** previews it, and **`G`** again
  ratifies and saves a fresh structured `constitution.json`.
- **`A`** (shown only when a provider is configured) asks your first configured
  model to draft the constitution. Drafting is **not** saving: the draft is
  rendered through the same preview and you still press **`G`** to ratify
  before anything persists.
- **`K`** keeps your existing loaded constitution unchanged (shown only when a
  valid file is already present).
- **`U`** (or `/constitution bundled`) records the bundled/default law.

`/constitution` (alias `/law`) is the primary management surface once you are
set up. Subcommands: `status` (the default), `preview`, `review`, `repo` (the
repo-local law block), `explain`, `base`, `suggestions`, `ratify <id>`,
`migrate`, `rollback`, `edit`/`guided`, `repair`, `posture`, and `bundled`.
Managing the constitution never changes runtime approval, sandbox,
shell, network, trust, default mode, or MCP authority — those stay in runtime
posture/config.

Each repo can carry two distinct, complementary files:

- **`AGENTS.md`** — ordinary project working instructions.
- **`.codewhale/constitution.json`** — Codewhale-specific **repo authority /
  prioritization policy**: when local sources conflict, which should Codewhale
  trust first, and what to verify before claiming a task is done. `.codewhale/`
  lives inside the repo (like `.github/`). Example:

  ```json
  {
    "schema_version": 1,
    "authority": [
      "current user request",
      "live code and tests",
      "GitHub issue/PR details",
      "AGENTS.md",
      "memory",
      "old handoffs"
    ],
    "protected_invariants": [
      "do not break old-session transcript replay"
    ],
    "branch_policy": "PRs target the integration branch, not main",
    "verification_policy": {
      "before_claiming_done": ["run focused tests", "read changed files back"]
    },
    "escalate_when": [
      "a destructive action was not explicitly authorized"
    ]
  }
  ```

  All fields are optional. When present, the file is rendered into the system
  prompt as concise prose in a higher-authority block. Legacy `WHALE.md` files
  are ignored and reported as migration-only diagnostics.

  Each `protected_invariants` entry may be either a plain string (advisory
  prose, the historical shape) or an object carrying path globs, which is
  additionally **mechanically enforced** in the tool gate. See
  [Enforced repo-law invariants](#enforced-repo-law-invariants) below.

  This is the **repo-local law** layer. When guidance conflicts, the
  **Whose word wins** section of the effective base constitution owns the
  ordering; the bundled source is
  [`BASE_PROMPT`](../crates/engine/src/prompts/text.rs). Use `/constitution base`
  to inspect the effective base, including any opted-in expert override.
  The order in which these files are described or assembled is not an
  authority ranking. Runtime policy (permissions, sandbox and cost limits
  enforced in code) is separate from prompt guidance; editing a constitution
  does not grant permissions.

> **`WHALE.md` is deprecated.** It overlapped confusingly with `AGENTS.md`.
> Codewhale no longer reads `WHALE.md` as project or global context. If one is
> present, setup/context diagnostics report it as ignored so you can migrate it.
> Move ordinary instructions to `AGENTS.md` and Codewhale-specific authority
> policy to `.codewhale/constitution.json`. Personal standing guidance belongs
> in `/constitution` / `$CODEWHALE_HOME/constitution.json`. (The global
> Codewhale Constitution shipped in the model prompt is a separate thing and is
> unaffected.)

### Enforced repo-law invariants

By default a `protected_invariants` entry is advisory prose: it is rendered into
the prompt as guidance the agent should honor, but nothing stops a write. An
entry written as an **object with `paths`** is different — it compiles into a
mechanical write hold that the engine's tool gate evaluates before the write
runs. The law becomes mechanism, not just a request.

An enforced entry has this shape:

```json
{
  "schema_version": 1,
  "protected_invariants": [
    "Keep DeepSeek support first-class.",
    {
      "text": "The wire format is frozen; protocol changes need a human.",
      "paths": ["crates/protocol/**"],
      "action": "block"
    },
    {
      "text": "Release notes need human review.",
      "paths": ["CHANGELOG.md"],
      "action": "ask"
    }
  ]
}
```

- `text` — required. The reason surfaced on the hold. An empty `text` is skipped.
- `paths` — workspace-relative globs (globset syntax, e.g. `crates/protocol/**`,
  `**/secrets.toml`, `CHANGELOG.md`). An object with no usable `paths` stays
  advisory-only despite the object shape.
- `action` — optional, defaults to `ask`. `ask` force-prompts in Ask and
  Auto-Review; in Full Access it denies the protected write without opening a
  modal. `block` **denies the write outright** in every posture for the covered
  file write tools (`write_file`, `edit_file`, `apply_patch`, and `fim_edit`).

Semantics:

- **Tighten-only.** The schema has no allow/widen shape, so law can only *add*
  holds — a crafted constitution can never grant authority or weaken a gate
  above it.
- **Not bypassable by mode.** Like the built-in safety floor, an `ask` hold
  force-prompts in Ask and Auto-Review. Full Access never opens approval
  modals, so the same hold fails closed as a hard block; `block` always denies.
  Mode cannot turn a hold off.
- **Repo-local only.** Only the repo's `.codewhale/constitution.json`
  participates. The user-global constitution stays advisory prose and never
  reaches this mechanism.
- **Fails safe.** A missing file, parse error, or invalid glob degrades to
  fewer or zero rules — never a hold on unprotected paths and never a poisoned
  gate. Across matches the strongest action wins, so `block` outranks `ask`.
- **Follows links.** A write is judged by the path the call spells and by the
  file it reaches, so a link to a protected file or folder is held too. Letter
  case is ignored on a case-insensitive disk.
- **Leaves a receipt.** Every hold emits a `tool.repo_law_decision` tool-audit
  event naming the invariant, the matched path, and the source file; the
  approval/denial reason names the invariant too.

**Coverage is deliberately limited.** Holds are evaluated only for the write
tools `write_file`, `edit_file`, `apply_patch`, and `fim_edit`, and only
against the filesystem targets named in their inputs (`path`/`target`/
`destination`/`file_path`, `changes[].path`, and unified-diff /
`apply_patch`-envelope headers). A shell command that writes a protected path is
**not** held by repo law, and neither are MCP tools. What holds a shell write
depends on the posture:

- In Ask, Accept Edits, and Auto-Review, a shell command goes through that
  posture's approval or review as a whole, not by protected path, and through
  the active OS sandbox.
- In Never, a shell command that is not read-only is blocked unless a typed
  allow rule clears it. A `read-only` sandbox blocks shell writes.
- In Full Access with no narrower `sandbox_mode` (its default is
  `danger-full-access`), neither repo law nor the OS sandbox holds a shell
  write. Only deny rules, blocking hooks, a configured `sandbox_mode` and
  shell admission (`allow_shell`, per-command tool lists) can stop it.

### Expert full base-prompt override (#3638)

The global Constitution (the base system prompt, normally compiled in from
`crates/engine/src/prompts/text.rs` as `BASE_PROMPT`) can be replaced per-user
without rebuilding. This is
an expert escape hatch, not the normal `/constitution` guided setup output.
Because this is a prompt trust boundary, it takes **two deliberate steps** — a
file alone is not enough:

1. Drop the replacement at `~/.codewhale/prompts/constitution.md` (under
   `$CODEWHALE_HOME` when set).
2. Set the explicit opt-in flag `CODEWHALE_ALLOW_BASE_PROMPT_OVERRIDE=1`
   (`true`/`on`/`yes` also accepted).

If the file exists but the flag is unset, the override is **ignored** (with a
log line pointing to the flag) and the bundled Constitution stays in place.
This is intended for repurposing the TUI beyond software engineering — e.g.
long-form writing or document review — where the engineering-oriented base
prompt is a poor fit. It is loaded once at startup; a **missing or empty file
is a no-op**, so existing installs keep the bundled prompt.

Scope is deliberately narrow: only the byte-stable **base prompt segment** is
overridable. Mode deltas, the approval policy, the tool taxonomy, Context
Management, and the Compaction Relay are still owned by Codewhale's runtime
assembly, so an override **cannot remove safety-relevant guidance** (sandbox,
approvals) — it only swaps the task/voice framing. To customize ordinary
personal behavior, prefer `/constitution`; to customize per-repo behavior,
prefer `AGENTS.md` + `.codewhale/constitution.json` above.

## Where It Looks

Default config path:

- `~/.codewhale/config.toml`

The one-time startup migration moves a legacy `~/.deepseek/config.toml` into
that canonical path (see [LEGACY_PATHS.md](LEGACY_PATHS.md)). The same migration
moves legacy `~/.deepseek/mcp_server.toml` (stdio MCP server settings) and
`~/.deepseek/execpolicy.toml` (shell execpolicy rules) to their canonical homes
`~/.codewhale/mcp_server.toml` and `~/.codewhale/execpolicy.toml`.

Overrides:

- CLI: `codewhale --config /path/to/config.toml`
- Env: `CODEWHALE_CONFIG_PATH=/path/to/config.toml`
- Legacy env alias: `DEEPSEEK_CONFIG_PATH=/path/to/config.toml`

If both are set, `--config` wins. Environment variable overrides are applied after the file is loaded.

The selected config also selects the saved terminal preferences used by the CLI
and the interactive TUI. A file named `config.toml` uses `settings.toml` in the
same directory. A custom filename gets its own companion, for example
`demo.toml` uses `demo.toml.settings.toml`. Home and legacy home config paths
retain the usual home settings fallback. A workspace `.codewhale/config.toml`
remains project-scoped. Terminal preferences edited in a project use the
user profile. Credentials and session history keep their usual locations.

`codewhale --config demo.toml config unset calm_mode` removes the saved
preference. `config get calm_mode --json` shows its configured and effective
values, including environment overrides.

### TUI editability audit

Inside the TUI, run `/config audit` to see which documented keys can be changed
from the current session, which ones can also be persisted, and which ones stay
file-only or restart-only. The audit includes current values for the high-impact
runtime controls such as `approval_policy`, `allow_shell`,
`stream_chunk_timeout_secs`, `base_url`, `mcp_config_path`, and the
`[subagents]` concurrency/depth/timeout keys.

Use the command's "Command / reason" column as the source of truth before
editing by hand. For example, `/config approval_mode on-request --save` writes
top-level `approval_policy = "on-request"`, while provider base URLs are saved
but still require restarting the model client.

### User workspace entries

Interactive Agent sessions expose shell tools by default with approval gating
unless you explicitly disable them. For a shell opt-in that should live in the
user's global config for noninteractive or durable-task profiles rather than in
the repository, add a workspace-scoped entry:

```toml
[workspace.'/absolute/path/to/project']
allow_shell = true
```

The entry applies only when the launched workspace path matches the table key.
The legacy `[projects."/absolute/path/to/project"]` table is also accepted for
this user-owned override.

In interactive mode, the per-project overlay
`<workspace>/.codewhale/config.toml` is applied after this user entry. A
project-level `allow_shell = false` can still tighten the session; project-level
`allow_shell = true` is ignored.

### Per-project overlay (#485)

When the TUI starts in a workspace that contains a regular-file
`<workspace>/.codewhale/config.toml`, the safe values declared in that file are
merged on top of the global config. A legacy
`<workspace>/.deepseek/config.toml` is migrated to the canonical project path
once before reading; reads never fall back to the legacy file. Symlinked
project config files are rejected. This lets a repo suggest a model or tighten
local safety posture without touching the user's
`~/.codewhale/config.toml`. Pass `--no-project-config` to skip the overlay for
one launch.

Supported keys in the project overlay (top-level fields only):

| Key | Effect |
|---|---|
| `model` | override `default_text_model`; `codewhale model resolve` reports it as `project config model` |
| `reasoning_effort` | force `"high"` / `"max"` for a complex repo |
| `approval_policy` | only values that tighten the user's current permission posture |
| `sandbox_mode` | only values that tighten the user's current sandbox posture |
| `max_subagents` | clamp sub-agent concurrency for a constrained repo (clamped to 1..=128) |
| `allow_shell` | `false` can disable shell access; `true` is ignored |

In `/model`, type to search, press **Enter** to use the highlighted model and
thinking level for the current session, and press **?** to see every other key.
Each line in that list can also be clicked. **Shift+P** pins the model near the
top of the list, or removes your personal pin. **Shift+D** applies the route
and saves it for future sessions; the saved model is marked "Used at startup".
**Shift+W** opens the context window choices for the highlighted model. While
searching, use **Ctrl+P** to toggle the pin, **Alt+D** to set startup and
**Alt+W** for the context window. The startup selection is stored in
`~/.codewhale/config.toml` and `settings.toml`. Shift+D on the model this
project pins saves nothing, so one repo's choice never becomes the default in
every other workspace; saving a different model notes that the project still
pins its own model here.

The overlay is intentionally narrow — it covers the fields a repo
maintainer is most likely to want to standardize across contributors.
Credential, endpoint, provider-selection, MCP config, hooks, skills,
retry, hotbar bindings, and `instructions = [...]` settings stay user-global.
If a repo-local config declares `api_key`, `base_url`, `providers`, `provider`,
`mcp_config_path`, `hotbar`, `allow_shell = true`, or `instructions`,
Codewhale ignores that key and keeps the user's global setting.

The consolidated `codewhale` runtime uses `~/.codewhale/config.toml` for
provider and model settings. `codewhale auth set --provider deepseek` saves
the key in the local secret store (a private file under `~/.codewhale/secrets/`
by default; the OS keychain is an explicit option), rather than writing it
into that config file. A legacy `~/.deepseek/config.toml` is moved into
`~/.codewhale/` by the first startup migration when needed. `codewhale --model deepseek-v4-flash` is forwarded to the
TUI as `CODEWHALE_MODEL`. With `--agent`, `--model` names one of that agent's
own models and leaves your provider settings alone. The dispatcher no longer writes `DEEPSEEK_*` twins;
a value you set yourself remains a legacy alias when its `CODEWHALE_*`
equivalent is unset.

### Account provider keys

`/connect` asks how you want to connect a model: sign in to Codewhale (see
[Account](ACCOUNT.md)), use an account or API key you already have, or use a
model on this computer. The Codewhale choice signs in and lists usable model
connections reported by the account service. When none are ready, it offers
retry or an account or API key you already have.
Sign-in alone does not supply model access or change the selected model.
Local provider keys and local models never need an account; use `/provider`
or `codewhale auth set --provider <provider>` to manage them.

For an account that supports saved provider keys, these commands manage them:

```bash
codewhale account keys list              # configured status, never secret values
codewhale account keys remove deepseek   # remove the account's saved key
```

Login never uploads local keys, and removing an account key does not change
local copies or revoke the key at the provider.

The account session is separate from provider keys. In 0.10.6, `/login` signs in inside
the TUI and `codewhale login` does so from the shell. `codewhale account status`
inspects it. `/logout`, `codewhale logout` and `codewhale account logout` remove
only the account session for the selected `--profile`. The explicit
`codewhale logout --all` action also clears saved model credentials.
Account sessions use the private `0600`
Codewhale secrets file, scoped to the profile and account API origin; they do
not use the OS keychain. The older `codewhale cloud ...` spelling remains an
alias for account commands.

With a compatible account server, set `CODEWHALE_DEVICE_ENROLLMENT=1`
and run `codewhale login` or `/login` to try device approval. Confirm the
code and listed capabilities in your browser. Remote control still requires
separate approval for each folder. Provider keys stay in the account vault.

Upgrading preserves your existing login. On approval, the server replaces
the previous model access for this device and returns a receipt. In the
default production profile, a matching legacy remote-control enrollment
is retired once this device proves it holds the original credential.
Reapprove each folder separately with `/rc`. Other accounts and profiles
keep their independent grants. If the connection drops during activation,
run the same login command to resume.
Enrolled profiles continue to require device approval on subsequent sign-ins.
Browser sign-out only ends the browser session. Approve the device again
after 30 idle days or 90 days from approval, whichever comes first.

To use account connectors in the device preview, review a trusted project's
`.codewhale/mcp.json`. The reserved server name is `codewhale-account` and its
only supported URL is `https://api.codewhale.net/api/plugins/mcp`. Leave
authentication and headers unset. Use `/mcp review`, check the complete file,
then run `/mcp approve` with that exact digest and `/mcp reload`. An account,
profile or device change requires fresh approval. The project never receives
the account credential.

### Portable config bundles

`codewhale config export --portable [--project] [--out FILE]` writes a
portable, secret-free bundle of your configuration: sorted TOML with
credential and machine-specific keys (API keys, base URLs, socket paths)
dropped, never a redacted placeholder in their place. Without `--out` the
bundle goes to stdout. Typed tables, arrays, numbers, booleans, and datetimes
remain typed. Machine-bound authority is deliberately non-portable: project
trust overlays, credential readers, auto-running hooks, executable LSP
definitions, and local path bindings are omitted rather than copied to a new
host. So is trust posture (`yolo`, `allow_shell`, `approval_policy`,
`sandbox_mode`, `sandbox_network_access`, and the sandbox read-denylist
paths) and local endpoints or executables (`[lifecycle_outbox]`,
`[extension_host]`, `[control_socket]`). URLs that carry a credential —
userinfo, a token-named query parameter, or a Slack/Discord/Teams webhook
path — are treated as credentials.

`codewhale config import <FILE|HTTPS_URL|-> [--dry-run] [--yes] [--project]`
applies a bundle. The envelope is strict (`schema_version = 1`, kind
`codewhale.portable-config`; unknown fields fail). Import prints a
deterministic plan — added / changed / skipped / conflicting / rejected —
then asks for consent unless `--yes` is given; headless use requires it.
Credential-shaped entries are rejected by key name and by value shape;
rejections name the field, never a value. Remote bundles come from HTTPS
only (loopback http excepted) with a 5 MiB cap. The first request and every
redirect honor the `[network]` policy and refuse loopback, private, link-local
and cloud-metadata destinations, including a host name that resolves to one;
the only exceptions are a loopback URL you type yourself and a `localhost` name
or private IP address you listed in `network.allow` (never on a redirect to a
different host). When `HTTPS_PROXY` (or `HTTP_PROXY`, unless matched by
`NO_PROXY`) is set, non-local hops delegate resolution to the proxy and skip
the local DNS resolution check. Application backs up the
target document to `<config>.bundle-backup-<timestamp>-<random>`, rolls back on any
failure, and re-importing an applied bundle changes nothing.

Import also rejects the non-portable authority classes omitted by export,
including nested/camel/dotted credential keys and cookie headers. This keeps a
hand-authored or remote bundle from reintroducing machine trust, local
credential access, or automatically executable commands that a local export
would refuse to carry. The same rules apply to the settings inside each named
profile, and an `extras` table is refused because its contents move to the top
level of your config. Structured tables are deep-merged: a portable model or
preference update does not erase target-local provider credentials, endpoints,
hooks, or executable definitions that were deliberately omitted from the
bundle. Arrays and scalar values still replace the corresponding portable
value.

Sections map to scope: `[project]` entries land only in the workspace
document (`--project`, which must target an actual workspace config),
`[global]` only in the user-global one; `preferences`, `profiles`, and
`plugins` apply at either scope. A global bundle operation refuses a workspace
document just as a project operation refuses the user-global document.

### Credential read precedence (#5197)

Credential reads are **folder-independent by default**: every layer below is
user-global or process-scoped, so a key saved in one repo resolves identically
in every other repo. Repo-local config never carries credential material — the
project overlay above reads only its allowlisted keys and ignores `api_key`,
and a credential write aimed at a workspace-scoped config is rescoped to the
user-global `~/.codewhale/config.toml` (#5045, #5193).

For the active provider, the runtime resolves the API key in this exact order
(first match wins):

1. **Route-specific auth contract.** Routes whose `auth_mode` disables API
   keys stop here with no credential. The official `openai-codex` plan route
   accepts only a verified Codewhale grant from `/connect openai-codex` or
   `codewhale auth chatgpt`. Imported Codex CLI credentials, process tokens,
   and API keys cannot authorize this route. The `openai` API key has separate
   billing.
   `[providers.xai] auth_mode = "oauth"` reads Codewhale's own xAI
   device-login store (or a consent-granted Grok CLI file).
2. **Explicit CLI key.** `--api-key` forwarded with its source marker wins
   over every saved slot.
3. **Config file `api_key`.** The `[providers.<name>] api_key` table slot for
   the active provider. `deepseek-CN` also reads `[providers.deepseek]`. An
   older top-level `api_key` is read as `[providers.deepseek] api_key` (see
   [Legacy top-level `base_url` and `api_key`](#legacy-top-level-base_url-and-api_key)).
   File-owned keys stay bound to their file-owned endpoint: when the
   environment replaces the route's base URL with a custom host, the saved
   key is not sent there.
4. **`api_key_env` binding.** `[providers.<name>] api_key_env = "VAR"` reads
   the named environment variable. For custom providers an unset or empty
   binding is a loud error, not a silent fallback (#5104).
5. **Secret store.** The durable per-provider slot written by
   `codewhale auth set` (file-backed under `~/.codewhale/secrets/` by
   default; the OS keyring only when explicitly selected). Skipped for named
   custom routes, self-hosted providers, custom endpoints other than an
   explicitly authenticated loopback, and routes whose `auth_mode` needs no
   key.
6. **Ambient environment.** The provider's own variable
   (`DEEPSEEK_API_KEY`, `OPENROUTER_API_KEY`, `MOONSHOT_API_KEY`, …).
   Ambient keys are only ever sent to the provider's official endpoint and
   are skipped under the same conditions as the secret store.
7. **Keyless fallback.** Self-hosted providers and loopback endpoints may run
   with no credential; every other route fails with provider-specific setup
   guidance.

Legacy compatibility: the startup migration moves a legacy
`~/.deepseek/` tree into `~/.codewhale/` once and preserves any primary data it
finds; normal reads use only `~/.codewhale/` afterwards. `DEEPSEEK_*` environment
variables remain accepted aliases for the `CODEWHALE_*` forms, and
`DEEPSEEK_SECRET_BACKEND` is the legacy alias for `CODEWHALE_SECRET_BACKEND`.

Run `codewhale auth status` to inspect the active provider's config
file, OS keyring backend, environment variable, winning source, and last-four
label without printing the key itself. The command only probes the active
provider's keyring entry.

For hosted, generic OpenAI-compatible, self-hosted, OpenAI Responses, or native
Anthropic providers, set `provider = "<id>"` or pass
`codewhale --provider <id>`. The canonical provider IDs are `deepseek`,
`nvidia-nim`, `openai`, `atlascloud`, `wanjie-ark`, `volcengine`,
`openrouter`, `orcarouter`, `xiaomi-mimo`, `novita`, `fireworks`,
`siliconflow`, `arcee`, `siliconflow-CN`, `moonshot`, `sglang`, `vllm`,
`ollama`, `ollama-cloud`, `huggingface`, `modelscope`, `together`, `qianfan`, `openai-codex`,
`anthropic`, `openmodel`, `zai`, `stepfun`, `minimax`, `deepinfra`,
`sakana`, `longcat`, `opencode-go`, `opencode-zen`, `meta`, `xai`,
`mistral`, `telecomjs`, `modelstudio-token-plan`, `google`,
`edenai`, `concentrate`, `codewhale`, and `custom` (a user-defined OpenAI-compatible endpoint via
`[providers.<name>]`).
For the provider-by-provider registry, including wire protocol, auth variables,
default base URLs, model IDs, and capability metadata, see
[PROVIDERS.md](PROVIDERS.md).
The facade saves provider credentials in the local secret store and forwards
the resolved key, base URL, provider, and model to the TUI process. Use
`codewhale auth set --provider nvidia-nim --api-key "YOUR_NVIDIA_API_KEY"` or
`codewhale auth set --provider openai --api-key "YOUR_OPENAI_COMPATIBLE_API_KEY"` or
`codewhale auth set --provider atlascloud --api-key "YOUR_ATLASCLOUD_API_KEY"` or
`codewhale auth set --provider wanjie-ark --api-key "YOUR_WANJIE_API_KEY"` or
`codewhale auth set --provider xiaomi-mimo --api-key "YOUR_XIAOMI_KEY"` or
`codewhale auth set --provider fireworks --api-key "YOUR_FIREWORKS_API_KEY"` or
`codewhale auth set --provider siliconflow --api-key "YOUR_SILICONFLOW_API_KEY"` or
`codewhale auth set --provider arcee --api-key "YOUR_ARCEE_API_KEY"` or the
matching provider ID from [PROVIDERS.md](PROVIDERS.md) to save provider keys
through the facade. The generic `openai` provider defaults
to `https://api.openai.com/v1`, accepts `OPENAI_BASE_URL`, and defaults to
`gpt-5.6`. A custom OpenAI-compatible gateway can still select its own model
explicitly. `atlascloud` defaults to
`https://api.atlascloud.ai/v1`, accepts `ATLASCLOUD_BASE_URL`, and uses
`deepseek-ai/deepseek-v4-flash` as its default model. `wanjie-ark` targets
Wanjie Ark's OpenAI-compatible endpoint at
`https://maas-openapi.wanjiedata.com/api/v1`, defaults to `deepseek-reasoner`,
and passes model IDs through unchanged because Wanjie model access is
account-scoped. SGLang, vLLM, and Ollama are
self-hosted and can run without an API key by default. Ollama defaults to
`http://localhost:11434/v1` and sends model tags such as `codewhale-coder:1.3b`
or `qwen2.5-coder:7b` unchanged. Self-hosted providers and loopback custom
URLs (`localhost`, `127.0.0.1`, `[::1]`, `0.0.0.0`) do not read the secret store
unless API-key auth is explicitly requested; use an env var or config-file key
when a local server does require bearer auth.
Ollama Cloud is the separate hosted `ollama-cloud` provider. It defaults to
`https://ollama.com/v1` and `gpt-oss:120b`; save its key with
`codewhale auth set --provider ollama-cloud`. Ambient auth reads
`OLLAMA_CLOUD_API_KEY` first, then Ollama's official `OLLAMA_API_KEY`.
SiliconFlow defaults to `https://api.siliconflow.com/v1`, accepts
`SILICONFLOW_BASE_URL`, and uses `deepseek-ai/DeepSeek-V4-Pro` by default.
`provider = "siliconflow-CN"` selects the China regional default
`https://api.siliconflow.cn/v1` with the `[providers.siliconflow_cn]` table and
`SILICONFLOW_API_KEY` credential slot.
Arcee AI defaults to `https://api.arcee.ai/api/v1`, accepts `ARCEE_BASE_URL`,
and uses `trinity-large-thinking` by default for Codewhale agent work.
`trinity-large-preview` is also listed as a direct Arcee API model; OpenRouter's
`arcee-ai/trinity-large-thinking` remains the OpenRouter namespaced form, while
the direct Arcee provider uses the bare `trinity-large-thinking` ID. Direct
Arcee large-model API calls are tracked as 256K-context BF16 serving; Thinking
is reasoning-capable, while Preview is not marked as a thinking model.

### OpenRouter vendor pinning

OpenRouter serves each model through several upstream vendors, and Codewhale
can pin requests to a vendor with `[providers.openrouter] vendor` (#6007):

```toml
provider = "openrouter"
[providers.openrouter]
model = "deepseek/deepseek-v4-pro"
vendor = "deepinfra" # copy the vendor slug from the model's OpenRouter page
```

This sends `"provider": {"order": ["deepinfra"], "allow_fallbacks": false}`
on OpenRouter requests. A base slug can match multiple endpoint variants;
copy a full slug such as `deepinfra/turbo` to select one variant. An unavailable
pin fails at OpenRouter. Codewhale's separate `fallback_providers` setting can
still switch the whole route after a recoverable error.

The pin applies across OpenRouter models, including auxiliary requests on that
route. Set `vendor = ""` to clear it. Reload config or restart to apply edits;
requests already in flight keep their captured route. Other providers do not
inherit the pin. `/preview-request` shows the primary request's routing fields.

Model strings still pass through verbatim: `:floor` sorts by price, `:nitro`
sorts by throughput, and `@preset/my-team-preset` references an account preset.
See OpenRouter's [provider routing](https://openrouter.ai/docs/guides/routing/provider-selection)
and [presets](https://openrouter.ai/docs/guides/features/presets) documentation.
Codewhale does not fetch per-vendor endpoint prices or availability; pinned
usage reports a routing-dependent unknown cost instead of a catalog estimate.

### Custom OpenAI-Compatible Gateways

For a single third-party service that implements the OpenAI Chat Completions
API, the simplest setup is the built-in `openai` provider name pointed at the
gateway:

```toml
provider = "openai"
default_text_model = "your-model-id"

[providers.openai]
api_key = "YOUR_OPENAI_COMPATIBLE_API_KEY"
base_url = "https://your-gateway.example/v1"
```

Put the endpoint under `[providers.openai]`, not the legacy top-level
`base_url`, so the OpenAI-compatible provider receives it. `default_text_model`
is the model ID sent to the gateway; `[providers.openai].model` can be used as
the OpenAI-provider-specific override.

If you keep several OpenAI-compatible gateways, or need a stable name for an
AgentProfile provider pin, define a user-named custom provider table:

```toml
provider = "lm-studio"

[providers.lm-studio]
kind = "openai-compatible"
base_url = "http://127.0.0.1:1234/v1"
api_key = "lm-studio"
model = "qwen-2.5-7b"
```

Custom provider names may be selected with `provider = "<name>"`,
`--provider <name>`, or an AgentProfile `provider = "<name>"` when the matching
`[providers.<name>]` table exists.

A custom table sends Chat Completions requests by default. Add
`wire = "responses"` to send OpenAI Responses requests to
`<base_url>/responses` instead, or `wire = "anthropic"` for Anthropic Messages:

```toml
[providers.my-gateway]
kind = "openai-compatible"
base_url = "https://gateway.example/v1"
api_key_env = "MY_GATEWAY_API_KEY"
model = "gpt-5.6"
wire = "responses"
responses_profile = "standard"
```

`responses_profile` is optional. Leaving it out uses the `standard` Responses dialect. The only profile a custom table may name is `standard`; `codex` and any unknown id are rejected, and the field is rejected unless `wire` selects Responses.

StepFun has a first-class provider entry, so keep Coding Plan credentials and
base URL scoped to `[providers.stepfun]`:

```toml
provider = "stepfun"

[providers.stepfun]
api_key = "YOUR_STEPFUN_API_KEY"
base_url = "https://api.stepfun.ai/step_plan/v1"
model = "step-3.7-flash"
```

`/provider` setup asks which StepFun billing route the key belongs to —
pay-as-you-go (`https://api.stepfun.ai/v1`) or a Step Plan subscription
(`https://api.stepfun.ai/step_plan/v1`) — and validates the key against the
endpoint you pick before saving it. The answer is written to
`[providers.stepfun].base_url` and nowhere else. If that key already holds a
base URL Codewhale does not recognize as one of those two routes, the question
is skipped and your value is left untouched.

Alibaba Bailian / Model Studio DashScope Qwen routes use the same OpenAI
provider shape:

```toml
provider = "openai"

[providers.openai]
api_key = "YOUR_DASHSCOPE_API_KEY"
base_url = "https://dashscope-intl.aliyuncs.com/compatible-mode/v1"
model = "qwen-plus"
context_window = 1000000
```

Use the regional DashScope `compatible-mode/v1` base URL that matches the
region of your API key. Codewhale keeps `qwen-plus` scoped to the `openai`
provider route and does not infer a different provider from the model prefix.
The same rule applies to all provider-prefixed model strings: a prefix such as
`deepseek-ai/...` or `deepseek/...` is a provider-owned wire ID under the
selected provider, not an automatic switch to the DeepSeek provider.
Set `context_window` to the gateway/model's real total context window when it
differs from Codewhale's static model metadata. See
[Context length (context window)](#context-length-context-window) for the full
resolution order and for how to check which value is in effect.

If the gateway accepts `POST /chat/completions` but rejects
`/v1/chat/completions`, set a provider-local `path_suffix`:

```toml
[providers.openai]
base_url = "https://your-gateway.example/v1"
path_suffix = "/chat/completions"
```

The suffix applies only to chat-completion requests. Model listing and
DeepSeek beta paths keep their built-in routing so a generic gateway override
does not accidentally rewrite `/models` or `/beta/completions`.

For private gateways with broken or intercepted certificates, use
`SSL_CERT_FILE` with a trusted CA bundle. The legacy provider-table key
`insecure_skip_tls_verify = true` is still parsed so `codewhale doctor --full` can
report stale configs, but provider clients reject it instead of disabling TLS
certificate verification.

Local HTTP endpoints such as Ollama, SGLang, and vLLM are allowed by default
when they use localhost or loopback addresses. For a non-local `http://`
gateway, launch with `DEEPSEEK_ALLOW_INSECURE_HTTP=1` only on a trusted network:

```bash
DEEPSEEK_ALLOW_INSECURE_HTTP=1 codewhale
```

Third-party OpenAI-compatible gateways that need extra request headers can set
`http_headers = { "X-Model-Provider-Id" = "your-model-provider" }` at the top
level or under a provider table such as `[providers.deepseek]`. When configured,
codewhale sends those custom headers on model API requests. The equivalent
environment override is `DEEPSEEK_HTTP_HEADERS`, using comma-separated
`name=value` pairs such as
`X-Model-Provider-Id=your-model-provider,X-Gateway-Route=dev`. `Authorization`
and `Content-Type` are managed by the client and are not overridden by this
setting.

### Vision Model

Codewhale's chat provider and `image_analyze` tool are configured separately.
The main chat path remains the selected text/tool provider; image analysis runs
through `[vision_model]` when the `vision_model` feature is enabled.

Xiaomi's current image-understanding docs include `mimo-v2.5` for image input.
To use MiMo for `image_analyze`, configure the vision model explicitly:

```toml
[features]
vision_model = true

[vision_model]
model = "mimo-v2.5"
api_key = "YOUR_XIAOMI_KEY"
base_url = "https://api.xiaomimimo.com/v1"
```

The example above uses Xiaomi MiMo's pay-as-you-go OpenAI-compatible endpoint.
If you are using a Token Plan key (`tp-...`) for `[vision_model]`, you must set
`base_url` explicitly because this generic OpenAI-compatible block does not
auto-select MiMo endpoints. Use
`https://token-plan-sgp.xiaomimimo.com/v1` for Singapore accounts,
`https://token-plan-cn.xiaomimimo.com/v1` for China-region accounts, or
`https://token-plan-ams.xiaomimimo.com/v1` for Europe/Amsterdam accounts.

### Auto Model Routing (`[auto]`, `[auto.router]`)

With `model = "auto"`, each turn runs on your **declared default model** unless
you have opted into something else. Auto never guesses a cheaper or stronger
model from how a request is worded; the old keyword-and-length heuristic was
removed (`auto_route_declared_fallback` in `crates/engine/src/model_routing.rs`).
Two optional layers change that:

- an `[auto.router]` classifier, which you write down, that picks a model per
  turn; and
- `[auto] cost_saving`, which prefers the active provider's fast sibling.

With neither set, Auto is local and free: the turn uses the default model and
no classifier call is made.

**There is no default classifier.** With `[auto.router]` unset, no classifier
call happens, whatever keys you hold. Holding a DeepSeek key used to elect
`deepseek-v4-flash` automatically. That was removed because it spent tokens on
a route the user never chose and privileged one provider over the rest
(`AutoRouterConfig` in `crates/tui/src/config.rs`). Electing a network
classifier is now something you write down.

Point the classifier at any configured provider with `[auto.router]`:

```toml
[auto.router]
provider = "zai"
model = "glm-5-turbo"
thinking = "off"        # optional; defaults to off
timeout_secs = 4        # optional; default 4, 0 = default, capped at 300
```

A classifier call happens only when `[auto.router]` names both `provider` and
`model` *and* that provider has a key:
`router_available = router_configured && has_api_key_for(...)` in
`ModelInventory::from_config` (`crates/engine/src/model_inventory.rs`). If either
condition fails, or the classifier call errors or times out, the local
fallback decides: the default model, or the fast sibling under `cost_saving`.
The turn's route receipt (Turn Inspector, Ctrl+Alt+O or `/turn inspect`, "Model
route + tokens/cost") records which path was taken, and a
router you configured that cannot run or fails (missing key, HTTP error,
timeout, invalid answer) is shown as `Auto router: failing — …` rather than
silently ignored.

#### Set up model routing

`/router` (also `/model router`) opens one Router setup view with these
presets. Each writes only `[auto.router]`; none is ever chosen for you.

| Preset | What it writes | Cost and privacy |
| --- | --- | --- |
| `/router jev` | Jev, TypeSafe's decision model, over OpenRouter (`typesafe/jev-1.13`) or TypeSafe direct, whichever key you have | About $0.00002 per turn ($0.042 per million input tokens, output free). Your latest request and up to six recent context lines go to OpenRouter → TypeSafe (or TypeSafe). |
| `/router fast` | The active provider's runnable fast tier with thinking off | Your existing key; the classifier sees the same request text. |
| `/router off` | Removes `[auto.router]` | No router call; Auto turns use the default model, or the fast tier while `[auto] cost_saving = true` (Off leaves that setting alone). |
| `/router custom` | Nothing; prints the TOML to edit | — |

Choosing Jev or Fast makes **one test call** with a fixed sample request and
shows the tier it picked, the probabilities and confidence, the latency and the
provider-reported cost. `Enter` (or `/router save <preset>`) then saves through
the normal config writer; `Esc` discards it. TypeSafe paused new signups on
2026-09-22, so OpenRouter is the default route for new users. A TypeSafe key is
read from `TYPESAFE_API_KEY`, the `typesafe` secret-store entry, or
`[providers.typesafe] api_key` / `api_key_env`.

#### Decision routers (`kind = "decision"`)

A decision router asks a non-generative decision model typed Choice questions
for the active provider's `fast` and `strong` tiers and thinking level, then
reads calibrated probabilities. No prose is parsed.

```toml
[auto.router]
kind = "decision"             # default "chat"
provider = "openrouter"       # or "typesafe"
model = "typesafe/jev-1.13"   # "~typesafe/jev-latest" also works; TypeSafe direct: "jev-latest"
timeout_secs = 2
min_confidence = 0.5          # default 0.5, clamped to 0..1
```

- The router is called only when the active provider has a runnable strong/fast
  pair; otherwise there is no call and no spend.
- An answer below `min_confidence` takes the local fallback. Under
  `[auto] cost_saving`, a `strong` answer also needs a probability of at least
  0.75, or the turn stays on the fast tier.
- An unknown `kind`, or a decision `provider` other than `openrouter` /
  `typesafe`, leaves the router unconfigured and shown as failing.
- `[auto.router] thinking` is ignored for decision routers. Both routes settle tokens through
  the originating session's routed-usage ledger. TypeSafe is a named Custom route
  with unknown billing; its price is never borrowed from the active chat provider.
  Provider-reported cost remains verbatim on the decision receipt.
- OpenRouter uses `POST /api/alpha/decisions`; TypeSafe uses `POST /v1/systemone`.
  The shared client validates Choice, Noul and Score against the offered questions
  and bounds responses to 256 KiB. Malformed answers fail open with usage retained.

#### Shadow Decision Gate (experimental, off by default)

The Superfast Decision Gate asks the decision model three more typed questions
about the turn — does it need a tool, can it be answered from the conversation,
and what is its intent — and logs a conservative recommendation. It is an option
of the decision router above, not a second call:

```toml
[auto.router]
kind = "decision"
provider = "openrouter"
model = "typesafe/jev-1.13"
shadow_gate = true            # default off; decision routers only
```

- The gate's questions ride the router's own request, so it uses the router's
  route, key, model, `base_url` and `timeout_secs`, runs only when the router
  runs (Auto model mode with a runnable strong/fast pair), and adds no second
  request.
- It is shadow-only: the recommendation never changes routing. It is logged
  under the `superfast` target with the route, failure class and latency, never
  prompt text, and kept as one shadow decision receipt on the originating turn
  or session. Tokens settle once, through the router's usage record.
- It fails open with the router: a timeout, error or rejected answer is the
  gate's failure class too. The shared client validates every offered question,
  so a decision server that cannot answer the gate's questions fails the
  router's answer as well and the turn takes the local fallback.
- `shadow_gate = true` on a `kind = "chat"` router leaves the router
  unconfigured and shown as failing.
- The `SUPERFAST_ENABLED`, `SUPERFAST_PROVIDER`, `SUPERFAST_BASE_URL`,
  `SUPERFAST_MODEL` and `SUPERFAST_TIMEOUT_MS` environment variables are no
  longer read. Setting any of them logs one warning naming this key; move the
  route, model and base URL into `[auto.router]`. The separate 150 ms deadline
  is gone: the gate waits exactly as long as the router does.

The wire contracts are documented in [TypeSafe's OpenAPI schema](https://api.typesafe.ai/openapi.json)
and [OpenRouter's Decisions examples](https://openrouter.ai/blog/insights/what-is-jev/).

The Decision Gate concept and reference implementation are by Andrea Bruno,
released under CC BY 4.0:
[harness-superfast](https://github.com/Andrea-Bruno/harness-superfast).

Two `[auto]` keys shape routing (`AutoConfig` in `crates/tui/src/config.rs`):

```toml
[auto]
cost_saving = false     # default false
cross_provider = false  # default false
```

- **`cost_saving`** (default `false`). Without a classifier, Auto pins the
  active provider's validated fast sibling instead of the default model. A
  provider with no runnable fast sibling stays on the default. With a
  classifier, the classifier is told to prefer the fast tier for routine or
  ambiguous work and to pick the strong tier only for clearly agentic,
  multi-step, architecture, security or debugging work. Cost-saving never
  switches provider just to save money.
- **`cross_provider`** (default `false`). Auto stays on the provider the session
  is configured to use. The classifier is only shown that provider's models,
  and the fallback never leaves it. Setting `cross_provider = true` lets the
  classifier choose among every runnable provider. There is no interactive
  toggle for `cross_provider`; it has to be set in config. A decision router
  always chooses within the active provider.

To bootstrap MCP and skills directories at their resolved paths, run `codewhale setup`.
To only scaffold MCP, run `codewhale mcp init`.

Note: `setup`, `doctor`, `mcp`, `features`, `sessions`, `resume`/`fork`, `exec`,
`review`, and `eval` are all available from the installed `codewhale` command.
The consolidated dispatcher also provides `auth`, `config`, `model`, `thread`, `sandbox`,
`app-server`, `mcp-server`, `completions`, `login`/`logout`, `account`,
`metrics`, `update`, `lane`, `workflow`, and `web`. Plain prompts enter the
in-process TUI runtime. Release installers expose the same bytes as `codew`.

### Startup Update Checks

By default, the TUI starts a background check for the latest stable Codewhale
release and shows a short toast only when a newer release is available and the
official release assets are complete. The check never blocks startup, never
blocks a turn, and fails silently when offline.

Disable the startup check entirely for air-gapped, corporate-proxy, or managed
desktop environments:

```toml
[update]
check_for_updates = false
```

#### Automatic updates

`mode` decides what happens when a newer release is found (release-binary
installs only; package-manager and desktop-app copies always just notify):

```toml
[update]
mode = "auto"    # auto (default): download in the background, apply at next start
                 # notify: tell me only;  off: no checks
```

`codewhale config set update.mode notify` writes it. `CODEWHALE_UPDATE_MODE`
overrides it, and an organization policy file overrides both; see
[INSTALL.md](INSTALL.md#automatic-updates) for the full flow, signing, the
policy file and `codewhale update --rollback`.

#### Throttling

The answer is cached in `~/.codewhale/update-check.json` and reused for
`check_interval_hours` (default `6`). Only the *network request* is throttled —
the notice still appears on every launch while an update is outstanding. Set `0`
to check on every launch.

```toml
[update]
check_interval_hours = 6
```

A failed check keeps the last answer (so the notice stays) and retries about an
hour later rather than on every launch, which keeps offline and rate-limited
machines quiet.

#### Automatic suppression

Checks are skipped, without contacting the network, when any of these is set to
a non-falsey value:

| Variable | Why |
| --- | --- |
| `CODEWHALE_NO_UPDATE_CHECK` | Explicit opt-out. |
| `NO_UPDATE_NOTIFIER` | The cross-CLI convention, honored for compatibility. |
| `CI`, `CONTINUOUS_INTEGRATION`, `GITHUB_ACTIONS`, `GITLAB_CI`, `BUILDKITE`, `CIRCLECI`, `JENKINS_URL`, `TEAMCITY_VERSION`, `TF_BUILD` | Automated build; nobody is at the terminal. |

Values of `""`, `0`, `false`, `no`, and `off` do not count as set, so a
`CI=false` export does not disable checks for ordinary users.

#### Which update command is offered

Codewhale never installs anything on its own — it only tells you an update
exists. The command it names depends on how the running binary was installed,
detected from its path:

| Install | Command offered |
| --- | --- |
| GitHub release binary (including Termux) | `codewhale update` |
| npm (`node_modules` on the path) | `npm install -g codewhale@latest` |
| Homebrew (`Cellar` / `linuxbrew` prefix) | `brew upgrade codewhale` |
| `cargo install` (`~/.cargo/bin`) | `cargo install codewhale-cli --locked --force` |

For package-managed installs the notice also warns against `codewhale update`:
replacing a binary Homebrew or npm owns leaves the manager describing a version
that is no longer on disk, and the next upgrade silently reverts you.

Override the detection with `CODEWHALE_INSTALL_METHOD=npm|homebrew|cargo|binary`
if you relocated the binary somewhere the path heuristics cannot read.

To redirect the startup check, set `update_uri` to an internal endpoint that
returns GitHub-compatible latest-release JSON. Minimal mirror metadata with a
`tag_name` field is accepted; if `assets` are present, Codewhale requires the
same uploaded asset set as the official release before showing the toast.

```toml
[update]
check_for_updates = true
update_uri = "https://internal.mirror.example/codewhale/releases/latest"
```

When `update_uri` is not set, startup checks honor release mirror environment
variables such as `CODEWHALE_RELEASE_BASE_URL` before falling back to the
official GitHub API endpoint. If a configured `update_uri` cannot be fetched or
parsed and a release mirror env var is set, the TUI falls back to that mirror
instead of failing startup.

#### What's new after an update

On the first start after an upgrade, Codewhale shows a short summary in
your interface language. With automatic language selection, Codewhale uses
your system locale when supported. If you change languages during setup,
the pending notice follows your choice.

For example, an English interface shows this summary for 0.10.6.

```text
Updated to 0.10.6. Search models offline and follow Fleet workers with F6. Use /connect to choose a provider or a local model.
Release notes: https://codewhale.net/en/changelog/0.10.6
```

If you skipped releases, the newest summary appears first. For a release
without a translated summary, a non-English interface shows localized
change counts when available. The counts come from the bundled changelog.
Added and New entries count as features. Fixed, Security and Latest fixes
count as fixes. Credits and known issues are excluded. Other sections
count as other changes.

The launch summary uses bundled translations and never sends a model request.
When you run `/change`, Codewhale shows the bundled English notes. If you use
another interface language and have a model set up, it also asks the model
to translate the notes unless you are offline. The website link uses the
corresponding language route (`zh` for Chinese and `es` for Latin American
Spanish). Some website content is available only in English.

The TUI shows the notice on the startup card and moves it into the transcript
when the card leaves (at once when the session opens from `--resume`,
`--continue` or a prompt), adding `/change <version>` for reading the notes in
place. The `doctor`, `models`,
`sessions`, `receipts`, `setup`, `init`, `install`, `features`,
`integrations`, `mcp`, `config`, `model`, `metrics`, `providers`, `account`,
`login`, `logout` and `update` commands print it to stderr instead, when
stdout and stderr are both terminals and no JSON output is requested. `exec`,
servers, JSON output and non-terminal runs never show it; the next start that
can show it does.

Nothing is shown on a fresh install or after a downgrade. The version that
last started is recorded in `~/.codewhale/last-launch.json`. The notice reads
only local files, so it is independent of `check_for_updates`. To turn it off:

```toml
[update]
show_whats_new = false
```

## Workshop output budgets

By default an oversized tool result uses bounded spillover: a result
under the byte threshold stays inline, a larger one gets a head/tail
preview plus a session artifact the model can read back. There is no
synthesis sub-agent and no per-call `raw = true` escape.

`[workshop] large_output_threshold_tokens` and
`[workshop.per_tool_thresholds]` (exact model-visible tool names such as
`bash`) only take effect when the process opts in to adaptive evidence
routing with `CODEWHALE_ADAPTIVE_OUTPUT_ROUTING=1`; they set where a result
stops being inline and becomes handle-only evidence.

Two optional byte ceilings (#5367) apply either way:

- `read_result_max_bytes` sets the process-wide text window cap for
  `read` and `read_file`. The default for lowercase `read` is 51,200
  bytes and up to 2,000 lines. The legacy `read_file` window defaults
  to 16 KiB and 500 lines. This setting can raise each default up to
  2 MiB. A lowercase `read` call can narrow its numbered text window
  with `max_bytes`. See the [tool surface](TOOL_SURFACE.md#default-active-contract)
  for continuation behavior.
- `tool_result_max_bytes` — cap for a generic tool result after
  spillover. Absent keeps the 12K-character compact floor (48K on
  windows ≥500K tokens). Hard cap is 2MiB.

## Context length (context window)

Also called context size, context limit, max context, or window. This is the
total token window Codewhale budgets against, and it drives the header/footer
context percent, the auto-compaction trigger, context-pressure checks, and the
request output cap. If Codewhale compacts at 128K on a model you know serves a
1M window, this is the setting to change (#5134).

**See what is in effect, and where the value came from.** Every one of these
prints the resolved window *and* its source:

- `/status` — a `Context window:` row with the percent and token counts, and a
  `Window source:` row naming the provenance and the exact key that overrides
  it.
- `/config` → Provider — `Context window` (your override, or `(not set)`) and
  `Effective context window` (`1048576 tokens · configured`). Typing
  `context length` in the `/config` filter jumps straight to them.
- `/context report` — `Window: 1048576 tokens (12.4% used, ...; source: configured)`.
- `/context json` — machine-readable `context_window_tokens` and
  `context_window_source`.

**Change it** with the provider-table key `context_window`:

```toml
[providers.moonshot]
context_window = 1048576
```

or from the CLI:

```bash
codewhale config set providers.moonshot.context_window 1048576
codewhale config unset providers.moonshot.context_window   # back to automatic
```

Use the table for the provider you are actually on (`providers.openai`,
`providers.deepseek`, `providers.moonshot`, …); `/status` names it for you. The
value is a positive token count for the route's *total* window.

When one gateway fronts models with heterogeneous windows, scope the override
to an exact wire model id with `[providers.<name>.model_context_windows]`:

```toml
[providers.command_code]
context_window = 204800

[providers.command_code.model_context_windows]
"MiniMaxAI/MiniMax-M2.5" = 204800
"google/gemini-3.1-flash-lite" = 1000000
```

Keys are the exact wire model ids the route sends (dotted and `org/model`
spellings both work as TOML keys when quoted); each value must be a positive
token count. A matching entry beats the provider-level `context_window` for
that model only — every other model on the provider still resolves against
`context_window` and the rungs below. From the CLI:

```bash
codewhale config set 'providers.command_code.model_context_windows."MiniMaxAI/MiniMax-M2.5"' 204800
codewhale config unset 'providers.command_code.model_context_windows."MiniMaxAI/MiniMax-M2.5"'
```

For an older configuration with `provider = "custom"` and a top-level `base_url`, the editor saves limits in a top-level `[model_context_windows]` table. This preserves the route used by existing sessions. A profile that inherits this older route must select a named provider to save its own limit.

### How the effective window is resolved

First match wins, and the source label each surface prints is exactly this
rung:

1. `configured (per-model)` — a `[providers.<name>.model_context_windows]`
   entry keyed by the route's exact wire model id. A hard override for that
   model only; it never rewrites another model's window.
2. `configured` — `[providers.<name>] context_window` in `config.toml`. A hard
   override for every model on the provider: nothing below it can raise or
   lower the result. Read-time aliases:
   `contextWindow`, `context_window_tokens`, `contextWindowTokens`,
   `context_length`, `contextLength`.
3. `provider-reported` — route-scoped 1M metadata a provider actually reported
   for the Kimi Code `k3` route, when it was observed within the last 24 hours.
4. `static Kimi Code safe floor` — 262,144 tokens for Kimi Code memberships,
   because 1M access is plan-gated (Allegretto and above).
5. `catalog` — the bundled route catalog (hand-curated offerings first, then
   the bundled Models.dev rows). The official `openai-codex` roster supplies
   account-specific model choices, not context-window metadata. Refresh it
   with `codewhale models --update --provider openai-codex`; Codewhale does
   not read `$CODEX_HOME` for this route.
6. `model-name hint` — an `_Nk` suffix parsed from the model name itself
   (`qwen3-32b-256k` → 256,000), vendor-agnostic. A naming convention the
   serving engine may not honor is not a fact about the route, so this rung
   sits *below* the catalog: any catalog row for the same id beats it (#5441).
7. `fallback` — the static per-provider capability path when no catalog offering
   matches the resolved route (see
   [`MODELS_AND_PROVIDERS.md`](MODELS_AND_PROVIDERS.md)): 200,000 for
   Anthropic-wire routes, 272,000 for `gpt-6.3-astra` on `openai-codex`,
   128,000 for other `openai-codex` models, 8,192 for Ollama,
   otherwise Codewhale's reviewed per-model limits
   (`codewhale_models::context_window_for_model`), and finally 128,000 when the
   model is unknown.

### What "(unverified)" means

The `model-name hint` and `fallback` rungs still drive real budgets — the
compaction trigger, the context meter, and the output reservation all use the
number — but they are guesses, not capabilities anyone checked. Every surface
that renders one of these windows appends `(unverified)` to its source label
(the status line, the context-pressure message, `/status` and `/config`), and
`/model` puts `~` before the size and says that it is an estimate when the
model is highlighted, so a window you did not configure and no provider
reported can never read as a verified limit (#5239, #5441). The `context_window` and
`model_context_windows` provider-table keys above are the fix: a configured
window is a hard override and renders as `configured` (or
`configured (per-model)`) with no marker.

Output ceilings follow the same rule (#5440): an Anthropic-family model the
catalog does not describe keeps the 64K Messages floor as its clamp, labeled
`unverified` (or an "assumed floor") instead of `documented`. The official
ChatGPT plan preview does not accept `max_output_tokens`; Codewhale sends no
output-token cap on that route. A local request budget is not an upstream
limit or a guarantee about the completed response length.

There is no environment variable for the context window; the provider-table
`context_window` and per-model `model_context_windows` keys are the user
knobs. They are the right ones to set when a gateway or self-hosted runtime
serves a window Codewhale's catalog does not model — per-model when only some
of a provider's routes differ, provider-wide when they all do. Codewhale will
not invent a window it cannot justify — it falls back to a conservative value,
labels it `fallback`, and marks it `(unverified)` at every surface that shows
it.

### Adjacent knobs

- `auto_compact_threshold_percent` (settings.toml; also accepted as
  `auto_compact_threshold`; `10`–`100`, default `80`): the share of the full
  route context window at which auto-compaction fires, clamped so it can never
  cross the spendable input ceiling after output reservation and headroom.
  Editable from `/config`. Raising the window without touching this raises the
  absolute compaction point along with it.
- `auto_compact` (settings.toml, on/off): turns automatic compaction off
  entirely; `/compact` and Ctrl+L stay available.
- `[compaction] summary_instructions` and
  `[compaction] retained_user_message_tokens` (config.toml): standing
  summarizer instructions and the verbatim user-message retention budget. See
  the `compaction.*` entry in the config-key reference below.
- `CODEWHALE_MAX_OUTPUT_TOKENS` (environment variable; legacy alias
  `DEEPSEEK_MAX_OUTPUT_TOKENS`): overrides the requested output cap. Without an
  override, Codewhale starts at the safe `65536` request cap and intersects it
  with any smaller documented model or route ceiling; a catalog `max_output`
  such as DeepSeek V4's 384K remains a capability ceiling, not the amount every
  response requests. Explicit overrides are preserved within the resolved
  route context window and any route output ceiling, and preflight/emergency
  budgeting reserves the same effective value that can reach the wire. A
  separately documented route input ceiling also clamps preflight and
  compaction even when the total context window is larger. A blank canonical
  variable falls through to a nonblank legacy value; a nonblank invalid or
  zero canonical value is authoritative and falls back to the safe automatic
  default instead of activating a stale legacy setting. There is no
  `max_output_tokens` key in `config.toml`.

Before compaction replaces conversation history, Codewhale durably saves the
original messages to the session's `artifacts/context-transfer-<id>.json` and,
when a model summary is produced, its handoff to the matching `.md` file.
These use the existing session artifact store and persistence redaction.
A failed write aborts compaction without replacing context. Pruning-only passes
save the original messages without making an extra model call. The model can
read them back through `context_archive_search`: with `query` it runs an ASCII
case-insensitive substring search returning short snippets and an archive id,
and with `id` it pages through one message; the handoff note names it so the
model knows the archive exists. Pressure metadata
shows estimated input tokens and the configured trigger; it is an estimate, not
an exact promise about a provider's remaining context.

Compaction history is available through `codewhale metrics` (or `--json`) and
`audit.log` in the Codewhale home. Completed passes record their trigger,
summary/pruning path, message and estimated-token counts, effective threshold,
summarizer token usage and, when the route's frozen pricing is authoritative,
summarizer cost in USD and CNY. Automatic refusals are recorded once per turn with
their reason. These are local diagnostics, not provider invoice totals; earlier
artifacts are not retroactively counted. A text-mode `exec` that attempts
compaction saves its owning session at turn completion so its recovery artifacts
remain discoverable. A killed process may leave artifacts without that final
session snapshot; the audit writer reports I/O failures instead of inventing data.

See [Settings File](#settings-file-persistent-ui-preferences) for the
compaction settings and [Token Quantities and
Drivers](#token-quantities-and-drivers) for what each displayed token number
actually measures.

### Compaction strategy

`[compaction] strategy = "fold"` opts into an incremental, cache-stable
replacement layout (#7206). The existing one-shot `"legacy"` layout stays the
default and the ~80% emergency path is unchanged. In fold mode a pass fires at
`fold_trigger_percent` (default 45%) of the effective window *and* after
`fold_growth_tokens` (default 50K) of new growth. Earlier summary blocks stay
byte-identical at the front of history, one new block with a block ID and
archive provenance is appended for the consumed increment, and a recent
verbatim workspace of all message types (`recent_workspace_tokens`, default
50K) follows. Only the consumed increment is summarized, through the same
summarizer, archive and survival contract as legacy compaction; earlier blocks
are never rewritten. `context_archive_search` and `context_archive_get` recover
consumed messages by the archive IDs in each block's provenance. A failed or
cancelled fold leaves history untouched, and growth is derived from the
transcript so restarts need no separate state. Compaction audit records
`strategy`, `trigger`, `summary_span_tokens`, `summary_blocks`,
`cache_read_input_tokens`, `cache_creation_input_tokens`, `post_input_tokens`
and `tier`. Local token estimates and cached-prefix bytes are proxies; billed
input and provider cache-hit savings require a live provider measurement and
are not claimed here.

### Model-invoked self-compact

`[compaction] self_compact = true` opts into the model-facing `self_compact`
tool (#6426). It is off by default: when off, the catalog and pinned prefix
are byte-identical to today. When on, the tool definition is session-pinned
with no volatile thresholds in its description and reuses the existing manual
`Op::CompactContext` / `handle_manual_compaction` path. Its optional `note`
(max 400 characters) travels through `CompactionConfig.focus` as a model
handoff note distinct from user instructions; it does not create a second
memory store and composes after `[compaction] summary_instructions`. Named-tool
and disabled-tool restrictions still apply, and redundant calls while a pass
is active are rejected. Engine-owned auto-compaction, emergency recovery, the
survival contract and the no-growth guard remain the backstop.

## Profiles

You can define multiple profiles in the same file:

```toml
default_text_model = "deepseek-flash"

[providers.deepseek]
api_key = "PERSONAL_KEY"

[profiles.work.providers.deepseek]
api_key = "WORK_KEY"
base_url = "https://api.deepseek.com/beta"

[profiles.nvidia-nim]
provider = "nvidia-nim"
default_text_model = "deepseek-ai/deepseek-v4-pro"

[profiles.nvidia-nim.providers.nvidia_nim]
api_key = "NVIDIA_KEY"
base_url = "https://integrate.api.nvidia.com/v1"

[profiles.fireworks]
provider = "fireworks"
default_text_model = "accounts/fireworks/models/deepseek-v4-pro"

[profiles.siliconflow]
provider = "siliconflow"
default_text_model = "deepseek-ai/DeepSeek-V4-Pro"

[profiles.siliconflow.providers.siliconflow]
base_url = "https://api.siliconflow.com/v1"

[profiles.openai-compatible]
provider = "openai"

[profiles.openai-compatible.providers.openai]
base_url = "https://openai-compatible.example/v4"
model = "glm-5"

[profiles.atlascloud]
provider = "atlascloud"

[profiles.atlascloud.providers.atlascloud]
base_url = "https://api.atlascloud.ai/v1"
model = "deepseek-ai/deepseek-v4-flash"

[profiles.sglang]
provider = "sglang"

[profiles.sglang.providers.sglang]
base_url = "http://localhost:30000/v1"
model = "deepseek-ai/DeepSeek-V4-Pro"

[profiles.vllm]
provider = "vllm"

[profiles.vllm.providers.vllm]
base_url = "http://localhost:8000/v1"
model = "deepseek-ai/DeepSeek-V4-Pro"

[profiles.ollama]
provider = "ollama"

[profiles.ollama.providers.ollama]
base_url = "http://localhost:11434/v1"
model = "qwen2.5-coder:7b" # an installed chat-capable tag

[profiles.ollama-cloud]
provider = "ollama-cloud"

[profiles.ollama-cloud.providers.ollama_cloud]
base_url = "https://ollama.com/v1"
model = "gpt-oss:120b"
```

Select a profile with:

- CLI: `codewhale --profile work`
- Env: `DEEPSEEK_PROFILE=work`

If a profile is selected but missing, codewhale exits with an error listing available profiles.

For local Ollama, omit `providers.ollama.model` to select a tag whose native
catalog confirms completion support. `/provider ollama`, exec, and Runtime API
default-model admission refresh that catalog; embedding-only catalogs have no
automatic chat default. An explicit model keeps its exact tag. Codewhale looks
for Ollama only when you choose it, or when you run
`codewhale doctor --probe-local`, which only reports what it finds.

A loaded model's `/api/ps` context observation is usable for 60 seconds.
`/api/show` reports the trained maximum, which does not establish the served
window. An unloaded model or an expired observation uses the unverified 8192-token
fallback; explicit context-window configuration still takes precedence.

## Legacy top-level `base_url` and `api_key`

Older releases kept DeepSeek's endpoint and key at the top of `config.toml`,
and each reader decided for itself which other routes inherited them. They
now live in provider tables only. An older file keeps working unchanged:
every load reads the top-level keys as if they were already in their table,
by one rule, per file and per `[profiles.<name>]`:

1. `provider = "custom"` with no `[providers.custom]` table: the endpoint, key
   and a copy of the model become `[providers.custom]`.
2. An endpoint on another vendor's official host (for example
   `integrate.api.nvidia.com`, `xiaomimimo.com`, `openrouter.ai`, or the
   ChatGPT Codex endpoint) belongs to that vendor's table, so a DeepSeek route
   never sends requests there.
3. Anything else belongs to `[providers.deepseek]`, which DeepSeek-CN also
   reads for its endpoint and key.

The key goes with DeepSeek (or the literal custom route). It follows the
endpoint to another vendor only when the same table sets `provider` to that
vendor, the host is that vendor's own, and the vendor's table has no key. When
no `provider` is set, a NIM host still selects `nvidia-nim`. A
`[vision_model]` without a key of its own keeps using the top-level key.
A profile's top-level `base_url` now overrides the base file's
`[providers.deepseek] base_url` (before, the base table silently won).

When a top-level value and its table disagree, the table's `base_url` and the
top-level `api_key` are used, which is what the runtime sent before.

Loading never rewrites the file. The next save Codewhale makes (for example
`codewhale config set`, `/config ... --save`, or `auth set`) moves the keys,
keeps comments, writes a one-time credential-free copy of the old file to
`config.toml.pre-migrate.bak`, and prints one line saying what moved. A
disagreeing pair is never resolved in the file on its own; both values stay
until you choose, and `codewhale config doctor` / `codewhale doctor --full` report
it (sources only, never values). `codewhale config get|set|unset base_url`
(and `api_key`) address the active provider's table.

To tidy the file yourself:

```bash
codewhale config migrate --dry-run            # show what would move
codewhale config migrate                      # move it (backup first)
codewhale config migrate --prefer top-level   # resolve a conflict: keep the top-level value
codewhale config migrate --prefer table       # resolve a conflict: keep the table value
```

## Environment Variables

Most runtime environment variables override config values. API-key variables are
fallbacks after saved config and keyring credentials.

The three user-facing slots — provider, model, base URL — expose `CODEWHALE_*`
aliases. When both forms are set the `CODEWHALE_*` value wins; the
`DEEPSEEK_*` form is kept for older shells:

- `CODEWHALE_PROVIDER` (preferred) / `DEEPSEEK_PROVIDER` (legacy alias) —
  `deepseek|deepseek-anthropic|nvidia-nim|openai|atlascloud|wanjie-ark|volcengine|openrouter|xiaomi-mimo|novita|fireworks|siliconflow|arcee|siliconflow-CN|moonshot|sglang|vllm|ollama|ollama-cloud|huggingface|modelscope|together|qianfan|openai-codex|anthropic|openmodel|zai|stepfun|minimax|deepinfra|mistral`
- `CODEWHALE_MODEL` (preferred) / `DEEPSEEK_MODEL` (legacy alias) — default model for the active provider
- `CODEWHALE_BASE_URL` (preferred) / `DEEPSEEK_BASE_URL` (legacy alias) — base URL for the active provider

`CODEWHALE_BASE_URL` applies to the **active** route only. A request pinned to
another provider — a subagent or fleet child, a routed tool, the per-turn
auto-router, a picker preview — resolves its endpoint from that provider's own
`[providers.<table>]`, then its provider-scoped variable (`MOONSHOT_BASE_URL`,
`OPENAI_BASE_URL`, …), then that provider's default. It never inherits the
active session's host, and a custom route with no configured `base_url` fails
closed on a loopback placeholder rather than borrowing another provider's
endpoint. The environment writes the value into the active identity's own
table: DeepSeek-CN falls back to `[providers.deepseek]` for its endpoint and
key, but never to a DeepSeek value the environment addressed to DeepSeek alone.
A managed-config overlay that supplies or reselects the effective
route's endpoint takes the generic override away from every route.

Remaining variables:

- `CODEWHALE_LOCAL_PROXY_FALLBACK` (`0`) — keeps reqwest's build-time proxy snapshot; the loopback fallback is on by default. Read once when the first client is built.
- `DEEPSEEK_API_KEY`
- `DEEPSEEK_ANTHROPIC_BASE_URL`
- `DEEPSEEK_HTTP_HEADERS` (custom model request headers, comma-separated `name=value` pairs)
- `DEEPSEEK_DEFAULT_TEXT_MODEL` (extra legacy alias of `DEEPSEEK_MODEL`)
- `DEEPSEEK_STREAM_IDLE_TIMEOUT_SECS` (stream idle timeout in seconds; default `900`, clamped to `1..=3600`)
- `DEEPSEEK_STREAM_OPEN_TIMEOUT_SECS` (connection setup + response-header wait in seconds; default `180`, clamped to `5..=600`; distinct from the per-chunk idle timeout; `stream.open_timeout_secs` (legacy `tui.stream_open_timeout_secs` fallback) wins when positive)
- `CODEWHALE_CACHE_MAXIMAL` (`1`/`true`/`on`/`yes`) — cache-maximal context mode (#528). When on, the Repo Working Set block materializes the **full current contents** of the top active files into the system prompt each turn (deterministic order, byte-bounded), instead of only listing their paths. The block stays byte-stable while those files are unchanged so DeepSeek's KV prefix cache keeps hitting; editing a file cache-misses from its block onward. Off by default (path list only). Byte caps default to 24 KB per file / 96 KB total.
- `NVIDIA_API_KEY` or `NVIDIA_NIM_API_KEY` (when provider is `nvidia-nim`)
- `NVIDIA_NIM_BASE_URL`, `NIM_BASE_URL`, or `NVIDIA_BASE_URL`
- `NVIDIA_NIM_MODEL`
- `OPENAI_API_KEY`
- `OPENAI_BASE_URL`
- `OPENAI_MODEL`
- `ATLASCLOUD_API_KEY`
- `ATLASCLOUD_BASE_URL`
- `ATLASCLOUD_MODEL`
- `WANJIE_ARK_API_KEY`, `WANJIE_API_KEY`, or `WANJIE_MAAS_API_KEY`
- `WANJIE_ARK_BASE_URL`, `WANJIE_BASE_URL`, or `WANJIE_MAAS_BASE_URL`
- `WANJIE_ARK_MODEL`, `WANJIE_MODEL`, or `WANJIE_MAAS_MODEL`
- `VOLCENGINE_API_KEY`, `VOLCENGINE_ARK_API_KEY`, or `ARK_API_KEY`
- `VOLCENGINE_BASE_URL`, `VOLCENGINE_ARK_BASE_URL`, or `ARK_BASE_URL`
- `VOLCENGINE_MODEL` or `VOLCENGINE_ARK_MODEL`
- `OPENROUTER_API_KEY`
- `OPENROUTER_BASE_URL`
- `OPENROUTER_MODEL`
- `XIAOMI_MIMO_TOKEN_PLAN_API_KEY`, `MIMO_TOKEN_PLAN_API_KEY`, `XIAOMI_MIMO_API_KEY`, `XIAOMI_API_KEY`, or `MIMO_API_KEY`
- `XIAOMI_MIMO_BASE_URL` or `MIMO_BASE_URL`
- `XIAOMI_MIMO_MODEL` or `MIMO_MODEL`
- `XIAOMI_MIMO_MODE` or `MIMO_MODE` (`token-plan-sgp`, `token-plan-cn`,
  `token-plan-ams`, or `pay-as-you-go`)
- `NOVITA_API_KEY`
- `NOVITA_BASE_URL`
- `NOVITA_MODEL`
- `FIREWORKS_API_KEY`
- `FIREWORKS_BASE_URL`
- `FIREWORKS_MODEL`
- `HUGGINGFACE_API_KEY` or `HF_TOKEN` (`HF_TOKEN` is a fallback alias accepted when provider is `huggingface`)
- `MODELSCOPE_API_KEY`
- `HUGGINGFACE_BASE_URL` or `HF_BASE_URL`
- `HUGGINGFACE_MODEL` or `HF_MODEL`
- `SILICONFLOW_API_KEY`
- `SILICONFLOW_BASE_URL`
- `SILICONFLOW_MODEL`
- `ARCEE_API_KEY`
- `ARCEE_BASE_URL`
- `ARCEE_MODEL`
- `TOGETHER_API_KEY`
- `TOGETHER_BASE_URL`
- `TOGETHER_MODEL`
- `QIANFAN_API_KEY` or `BAIDU_QIANFAN_API_KEY`
- `QIANFAN_BASE_URL` or `BAIDU_QIANFAN_BASE_URL`
- `QIANFAN_MODEL` or `BAIDU_QIANFAN_MODEL`
- `OPENAI_CODEX_ACCESS_TOKEN` or `CODEX_ACCESS_TOKEN` (legacy process tokens; ignored by the official ChatGPT plan route)
- `OPENAI_CODEX_BASE_URL` or `CODEX_BASE_URL`
- `OPENAI_CODEX_MODEL` or `CODEX_MODEL`
- `OPENAI_CODEX_ACCOUNT_ID` or `CODEX_ACCOUNT_ID` (legacy identity hints; ignored by the official ChatGPT plan route)
- `CODEWHALE_CHATGPT_NEW_ACCOUNT=1` is obsolete. `codewhale auth chatgpt` starts a fresh browser sign-in by default. Use `--reauth` to renew the current account. The environment variable cannot override that choice.
- `ANTHROPIC_API_KEY`
- `ANTHROPIC_BASE_URL`
- `ANTHROPIC_MODEL`
- `ZAI_API_KEY` or `Z_AI_API_KEY`
- `ZAI_BASE_URL` or `Z_AI_BASE_URL`
- `ZAI_MODEL` or `Z_AI_MODEL`
- `STEPFUN_API_KEY` or `STEP_API_KEY`
- `STEPFUN_BASE_URL` or `STEP_BASE_URL`
- `STEPFUN_MODEL` or `STEP_MODEL`
- `MINIMAX_API_KEY`
- `MINIMAX_BASE_URL`
- `MINIMAX_MODEL`
- `DEEPINFRA_API_KEY` or `DEEPINFRA_TOKEN`
- `DEEPINFRA_BASE_URL`
- `DEEPINFRA_MODEL`
- `MISTRAL_API_KEY`
- `MISTRAL_BASE_URL`
- `MISTRAL_MODEL`
- `MOONSHOT_API_KEY` or `KIMI_API_KEY`
- `MOONSHOT_BASE_URL` or `KIMI_BASE_URL`
- `MOONSHOT_MODEL`, `KIMI_MODEL_NAME`, or `KIMI_MODEL`
- `SGLANG_BASE_URL`
- `SGLANG_MODEL`
- `SGLANG_API_KEY` (optional; many localhost SGLang servers do not require auth)
- `VLLM_BASE_URL`
- `VLLM_MODEL`
- `VLLM_API_KEY` (optional; many localhost vLLM servers do not require auth)
- `OLLAMA_BASE_URL`
- `OLLAMA_MODEL`
- `OLLAMA_API_KEY` (optional; many localhost Ollama servers do not require auth)
- `OLLAMA_CLOUD_BASE_URL`
- `OLLAMA_CLOUD_MODEL`
- `OLLAMA_CLOUD_API_KEY` (preferred Cloud key; `OLLAMA_API_KEY` is the official fallback)
For every product-level `CODEWHALE_*` variable below, the matching legacy
`DEEPSEEK_*` name is still read as a compatibility fallback; when both are set,
the `CODEWHALE_*` value wins.

- `CODEWHALE_TIMING=1` emits local JSON phase durations on stderr for startup, model preparation, tool planning, approval waits and postprocessing. Nested intervals overlap. The records contain only phase, process ID, end time and elapsed microseconds; stream-json stdout is unchanged.
- `CODEWHALE_LOG_LEVEL` or `RUST_LOG` (`info`/`debug`/`trace` enables lightweight verbose logs)
- `CODEWHALE_SKILLS_DIR`
- `CODEWHALE_MCP_CONFIG`
- `CODEWHALE_MEMORY` (`1|on|true|yes|y|enabled` turns user memory on)
- `CODEWHALE_MEMORY_PATH`
- `CODEWHALE_TELEMETRY` / `DEEPSEEK_TELEMETRY` (legacy alias) — usage
  counting is on by default in the current source, with a disclosure
  naming Codewhale, with an easy durable opt-out. Prior explicit
  declines remain off. Accepts `0|1|true|false|yes|no|on|off|enabled|
  disabled`. An explicit "off" is a **floor**: it beats `--telemetry true` and
  `telemetry = true` in config, and a value this list cannot read also resolves
  to off, because a typo in a kill switch must never resolve to "on". See
  [`TELEMETRY.md`](TELEMETRY.md).
- `CODEWHALE_TELEMETRY_ENDPOINT` / `DEEPSEEK_TELEMETRY_ENDPOINT` (legacy alias)
  — `https://`, or plain `http://` only for literal loopback IPs. Overrides the config file.
  Unset selects the shipped default,
  `https://telemetry.codewhale.net/v1/telemetry`; setting it to the **empty
  string** routes batches to a local dry-run file and contacts nobody. Either
  way it only decides where a session sends — it cannot override an opt-out.
- `CODEWHALE_ALLOW_SHELL` (`1`/`true` enables)
- `CODEWHALE_APPROVAL_POLICY` (`on-request|untrusted|never`)
- `CODEWHALE_SANDBOX_MODE` (`read-only|workspace-write|danger-full-access|external-sandbox`)
- `CODEWHALE_NO_NEW_PRIVS` (`0`/`false`/`no`/`off`/`disabled` opts out) — Linux only. The
  TUI process sets the kernel's irreversible no-new-privileges flag at startup
  as defense-in-depth, which blocks `sudo`/`su`/setuid helpers for Codewhale's
  whole process tree. The flag is already skipped when the startup sandbox
  mode resolves to `danger-full-access` (#5723), so this variable is the
  explicit override in the remaining cases: set it to a falsey value before
  launching if you administer through Codewhale as a wheel-group user under a
  narrower posture and need escalation to work (#5413), or set a truthy value
  to force the flag on even under `danger-full-access`. Unset, the posture
  decides; the other startup hardening (no ptrace, no core dumps) always
  stays on.
- `CODEWHALE_MANAGED_CONFIG_PATH`
- `CODEWHALE_REQUIREMENTS_PATH`
- `CODEWHALE_MAX_SUBAGENTS` (clamped to `1..=128`)
- `CODEWHALE_TASKS_DIR` (runtime task queue/artifact storage, default
  `~/.codewhale/tasks`; startup migration moves a legacy `~/.deepseek/tasks`
  directory into the canonical root)
- `CODEWHALE_RUNTIME_DIR` (override the runtime thread store root). Interactive
  sessions default to `$CODEWHALE_HOME/sessions/<session-id>/runtime` so each
  Codewhale process owns its own store (#5630). The store is single-owner: a
  second process on the **same** root fails at startup. Set this variable to
  share one store across processes, or when the runtime API server should use a
  stable non-session path. Unset, the API/server path remains
  `$CODEWHALE_HOME/tasks/runtime`. Legacy alias: `DEEPSEEK_RUNTIME_DIR`.
- `CODEWHALE_ALLOW_INSECURE_HTTP` (`1`/`true` allows non-local `http://` base URLs; default is reject)
- `CODEWHALE_FORCE_HTTP1` (`1|true|yes|on` pins the HTTP client to HTTP/1.1, disabling HTTP/2; useful on Windows or behind proxies that mishandle long-lived H2 streams)
- `CODEWHALE_HOME` (override the base data directory; defaults to `~/.codewhale`).
  If you previously exported `DEEPSEEK_HOME`, rename it to `CODEWHALE_HOME`;
  the old env var is not used for new Codewhale state paths.
- `CODEWHALE_RELEASE_BASE_URL` (release asset mirror used by `codewhale update`
  and by TUI startup update checks when `[update].update_uri` is not set, or as
  a fallback when that configured URI cannot be fetched)
- `CODEWHALE_AUTOMATIONS_DIR` (override the automations storage directory; uses
  `~/.codewhale/automations` by default; startup migration moves a legacy
  `~/.deepseek/automations` directory into the canonical root)
- `NO_ANIMATIONS` (`1|true|yes|on` forces `low_motion = true` and
  `fancy_animations = false` at startup, regardless of the saved
  settings; see [`docs/ACCESSIBILITY.md`](./ACCESSIBILITY.md)).
- `SSL_CERT_FILE` — corporate-proxy / TLS-inspecting MITM users
  point this at a PEM bundle (or single DER cert) and the cert(s)
  get added alongside the platform's system trust store. Failures
  log a warning and continue — the existing system roots still
  apply.

### Instruction sources (`instructions = [...]`, #454)

Add a list of additional system-prompt sources that get
concatenated, in declared order, alongside the auto-loaded
`AGENTS.md`:

```toml
instructions = [
    "./AGENTS.md",
    "~/.codewhale/global.md",
    "~/team/agents-shared.md",
]
```

Rules:

- Paths run through `expand_path` so `~` and env vars work.
- These entries are **global-scope** instruction authority: they are charged
  to the global budget together with the global `AGENTS.md`/`instructions.md`
  fallbacks and `~/.claude/CLAUDE.md`.
- A file keeps at most its first 100 KiB. A file larger than
  `[instruction_budget] file_max_bytes` (8 MiB by default) is skipped with a
  notice. Missing and empty files are skipped with a notice so a stale entry
  doesn't fail the launch.
- Only user-owned config, profiles, and managed config may set this array.
  Project config (`<workspace>/.codewhale/config.toml`; a legacy
  `<workspace>/.deepseek/config.toml` is migrated there before reading) ignores
  `instructions` so a cloned repo cannot choose arbitrary local files to place
  into the prompt.

### Instruction budget (`[instruction_budget]`, #6526)

Standing instruction files are assembled into two independent scopes and
budgeted in **estimated tokens** — the same conservative estimator `/context`
uses, never a `bytes/4` shortcut, which underestimates Cyrillic by 30–50%.

- **global** — `~/.codewhale/AGENTS.md` (or the `.agents`
  fallback), the global `instructions.md` fallback, `~/.claude/CLAUDE.md`
  as a last resort when `claude_fallback` is on, and the
  `instructions = [...]` array.
- **project** — the repository-root → workspace `AGENTS.md` chain, co-read
  foreign files, and the `.codewhale/rules`/`.claude/rules` block.

Each scope is capped at `min(absolute_tokens, percent × usable_window)`. The
usable window is the route window minus the output reservation the request
will actually carry and a safety reserve of 10% of the window (minimum 2,048
tokens). A route whose context window is unknown has no usable window: the
percentage ceilings and the guard are reported as `unknown` and only the
absolute caps apply.

```toml
[instruction_budget]
global_budget_tokens = 100000
project_budget_tokens = 100000
global_budget_percent = 25
project_budget_percent = 25
static_prefix_guard_percent = 80
file_max_bytes = 8388608
policy = "trim"
claude_fallback = false
```

With a 64K (65,536-token) output reservation:

| window | usable | per scope | both scopes | guard 80% |
| --- | --- | --- | --- | --- |
| 128,000 | 49,664 | 12,416 | 24,832 | 39,731 |
| 1,000,000 | 834,464 | 100,000 (absolute cap) | 200,000 | 667,571 |

Behaviour:

- **Nothing is trimmed while a source is within its scope budget.**
- A scope over budget drops whole files from the broadest end first — the
  root-most ancestor goes first, the workspace file last — and a single file
  that alone exceeds the remaining budget keeps its **head** and drops its
  tail with a marker carrying bytes and estimated tokens.
- Every instruction, rules, and configured file retains at most its first
  100 KiB of text, ending in a marker that names the bytes kept and dropped.
- Rules are charged to the project scope after the instruction chain and keep
  a head-first trim.
- `file_max_bytes` is a hard ceiling that can only be lowered from its 8 MiB
  default: a larger file is **skipped**, never trimmed, and the read is
  bounded on the open file, so a FIFO or a growing file cannot exhaust memory.
  The same applies to a whitespace-only file and to files beyond the
  50-per-directory rules cap.
- `policy = "trim"` (default) trims and reports. `policy = "refuse"` stops the
  request before dispatch when a scope budget, the rules budget, or the
  100 KiB retention would trim, or when the request prefix exceeds the guard;
  skips stay skips, because one bad file must not make the project unopenable.
- `static_prefix_guard_percent` caps the request prefix: every system block
  plus the tool schemas the request carries. When it trips, the two scopes are
  narrowed largest first until the prefix fits, only the installed instruction
  block is replaced, and the change is recorded as a declared prefix change.
  If the prefix still exceeds the guard afterwards, the residual excess is
  reported rather than looped on. The guard must leave at least 10 points
  above the two scope percents. Prompts owned by a host (child agents,
  isolated chat, RLM) are measured and can be refused, but are never trimmed.
- `claude_fallback = true` (opt in; default `false`): a directory with no
  `AGENTS.md` (or codewhale `instructions.md`) uses its `CLAUDE.md`. A skipped
  `AGENTS.md` counts as absent; a file already loaded from a wider scope (a
  symlink) is a reported duplicate, not a fallback trigger. Other tools'
  instruction files are never imported unless you opt in here or through
  `project_instruction_imports`.
- Every loss — trimmed, skipped, refused — reaches the model as one
  runtime-provenance message whenever the list changes, and appears per source
  in `/context report`. `codewhale doctor`'s report is a preview built from the
  current files and config; it does not claim a request passed the tool-schema
  guard.
- The table is **user config only**, like `instructions`: project config is
  ignored and a cloned repository cannot shrink the global budget or force
  `refuse`. An invalid table (unknown key, zero budget, percent outside
  1–100, guard without room left, `file_max_bytes` outside 1–8388608) fails
  the launch.

### Hooks

Hooks are a **TUI runtime feature**. They fire from the interactive TUI and
the engine turn loop it drives; `codewhale exec`, the CLI subcommands, the
app-server / ACP surfaces, and the `workflow` tool do not fire them.

[`docs/HOOKS.md`](HOOKS.md) is the authoritative reference for all eleven hook
events — their firing points, environment variables, stdin payloads, timeout
and background semantics, and which three of them can steer Codewhale. The
sections below cover the configuration surface and the steering contracts in
more depth.

Two contract points worth reading there before writing a hook:

- `background = true` means **submitted and never awaited**. The hook still
  gets the documented stdin payload and the same timeout, but it has no exit
  code and cannot steer.
- A condition that references context its event never carries (an `exit_code`
  condition outside `tool_call_after` / `on_error`, a `mode` condition on
  `shell_env`, a tool condition on a non-tool event) is **rejected at load**,
  logged, and shown in `/hooks list`. It does not silently never match.
  Rejection is per entry, so a broken hook never drops another one that merely
  shares its `name` or is likewise unnamed.

### `/hooks` listing

Run `/hooks` (or `/hooks list`) inside the TUI to see every
configured lifecycle hook grouped by event, including each
hook's name, command preview, effective timeout, and condition. When
`[hooks].default_timeout_secs` is set it replaces every per-hook
`timeout_secs`, and the listing shows that effective value and names the
override rather than echoing the per-hook number. A
`default_timeout_secs = 0` is rejected at load — it would expire every hook
in the config immediately — so the override is ignored, per-hook
`timeout_secs` applies, the listing shows that per-hook value with no
override provenance, and the rejection appears under `configuration
problems`. The
`[hooks].enabled` flag's state is shown at the top so it's
obvious when hooks are globally suppressed, and any entry rejected
at load is listed under `configuration problems` with the reason.
Hooks are configured under `[[hooks.hooks]]` entries — see
[`docs/HOOKS.md`](HOOKS.md) for the full schema.

### Mutable `message_submit` hooks

`message_submit` hooks run before a submitted message is added to
history or sent to the model. Unlike observer-only lifecycle hooks,
non-background `message_submit` hooks can replace or block the
submitted text.

```toml
[[hooks.hooks]]
event = "message_submit"
command = "~/.codewhale/hooks/inject-context.sh"
timeout_secs = 2
continue_on_error = true
```

The hook receives JSON on stdin:

```json
{
  "event": "message_submit",
  "text": "original user text",
  "text_bytes": 18,
  "text_original_bytes": 18,
  "text_truncated": false,
  "session_id": "sess_12345678",
  "workspace": "/path/to/workspace",
  "mode": "agent",
  "model": "deepseek-chat",
  "total_tokens": 1234
}
```

The entire serialized document is capped at 32 KiB. Codewhale retains the
largest UTF-8-safe `text` prefix that fits after JSON escaping and bounded
metadata, and the three `text_*` fields make truncation explicit. Immediate
messages, restored queue entries, merged steers, and prior-hook replacements
all cross this same serialization boundary.

If the hook exits `0` and prints JSON with a non-empty string `text` field,
that value replaces the submitted text:

```json
{ "text": "replacement user text" }
```

Exit `0` with empty stdout, or stdout JSON without `text`, leaves
the current text unchanged. A JSON `text` field must not be empty;
`{"text":""}` is treated as invalid stdout and ignored. Exit `2`
blocks the submission before the turn starts; a structured `reason` field can
provide the bounded, redacted status message shown in the TUI. Raw stdout,
stderr, and process-error text are not copied into denial receipts.
Other non-zero exits follow the hook's `continue_on_error` setting.
Timeouts and spawn failures are also surfaced as transient TUI status
messages when `continue_on_error = true` lets submission continue.

Multiple `message_submit` hooks run in config order, and each hook
receives the text produced by the previous hook. Hooks marked
`background = true` are observer-only and cannot transform or block
the message — they still receive the same stdin payload and the same
environment, they are simply never awaited. Existing environment
variables remain available.
`shell_env` hooks keep their existing `KEY=VALUE` stdout contract;
JSON stdout contracts exist for `message_submit` (above) and
`tool_call_before` (below).

### `tool_call_before` decision hooks

`tool_call_before` hooks run before each tool call the root agent makes (not
sub-agent tool calls). In
addition to the legacy hard deny (exit code `2`, which always wins
regardless of stdout), a foreground hook may print a JSON decision on
stdout with exit code `0`:

```json
{
  "decision": "allow" | "deny" | "ask",
  "reason": "human-readable explanation (used for deny)",
  "updatedInput": { "command": "ls -la" },
  "additionalContext": "text appended to the tool result for the model"
}
```

All fields are optional. Empty stdout, non-JSON stdout, and JSON
without a `decision` field behave exactly as before (allow). An
unrecognized `decision` string logs a fixed warning without echoing the
untrusted value and is treated as allow.

- `deny` blocks the tool; the model receives a permission-denied tool
  result containing `reason`.
- `ask` forces the interactive approval prompt in Ask and Auto-Review even for
  tools that would otherwise auto-run. Full Access does not open tool-approval
  prompts, so hook `ask` does not downgrade that posture.
- `updatedInput` must be a JSON object; it replaces the tool input
  before execution. When several hooks supply it, the last hook wins.
- `additionalContext` is appended to the tool result sent back to the
  model as `[hook context] ...`. Multiple hooks' contexts are
  concatenated.

When multiple hooks match, precedence is deny > ask > allow. Hooks
marked `background = true` cannot steer tool calls — they are
submitted and never awaited, so they have no verdict to contribute.

A foreground hook that produced no verdict at all — it hit its timeout, the
process could not be started, or a strict process exited non-zero without an
explicit JSON decision — is not treated as permission. If
*that* hook is configured with `continue_on_error = false`, the outcome
denies the tool call and the denial names the hook and a bounded reason.
Strictness is read off the hooks that actually matched this call, so a
strict gate scoped to another tool cannot deny it, and a lenient hook's
timeout does not deny merely because a strict hook exists elsewhere in
config. Under the default `continue_on_error = true` the outcome is
logged and the call proceeds.

`reason` and `additionalContext` are capped (2 000 characters per field,
8 000 for the concatenated context of one call) and stripped of control
characters before they reach the TUI or the model.

Example deny hook:

```toml
[[hooks.hooks]]
event = "tool_call_before"
command = '''echo '{"decision":"deny","reason":"blocked by project policy"}' '''
condition = { type = "tool_name", name = "exec_shell" }
```

Example ask hook (force approval for every MCP tool):

```toml
[[hooks.hooks]]
event = "tool_call_before"
command = '''echo '{"decision":"ask"}' '''
condition = { type = "tool_name", name = "mcp__*" }
```

Example input rewrite:

```toml
[[hooks.hooks]]
event = "tool_call_before"
command = "~/.codewhale/hooks/clamp-shell-timeout.sh"
condition = { type = "tool_name", name = "exec_shell" }
```

where the script reads the hook context, then prints
`{"updatedInput": {...}}` with the adjusted arguments.

`tool_name` conditions support `*` globs: `mcp__*` matches every MCP
tool (e.g. `mcp__github__create_issue`) but not built-ins like
`read_file`; exact names keep matching exactly. Other regex
metacharacters in the pattern are matched literally.

### Project-local hooks

Repositories can ship policy in `<workspace>/.codewhale/hooks.toml`,
using the same shape as the `[hooks]` table (top-level fields plus
`[[hooks]]` entries). Project hooks are executable shell
configuration, so Codewhale only loads them after two steps. First, the
workspace must be trusted in user-owned config through the trust prompt,
`/trust on --save` or a `[projects."<workspace>"] trust_level = "trusted"`
entry. Then you must approve the exact file: review it with `/hooks review`
and run `/hooks approve <digest>`. Session `/trust on` mode does not enable
repo-supplied hooks by itself. Once approved, project hooks are appended after global
hooks from `config.toml`, so they run last and, for `updatedInput`,
win ties. A malformed trusted project file logs a warning and startup
falls back to global hooks only.

```toml
# .codewhale/hooks.toml
[[hooks]]
event = "tool_call_before"
command = '''echo '{"decision":"deny","reason":"no shell in this repo"}' '''
condition = { type = "tool_name", name = "exec_shell" }
```

### Turn-end observer hooks

`turn_end` hooks observe the end of each model turn after post-turn
state, usage totals, cost accounting, notifications, receipts, and
queue recovery have been updated. They receive JSON on stdin and are
observer-only: stdout is ignored, failures are logged as warnings, and
the hook cannot block user input, mutate the transcript, or change the
next queued follow-up.

Observer-only UI events share one 32-entry queue and two persistent workers;
the terminal loop uses non-blocking submission and does not create a thread per
event. A full queue or unavailable dispatcher drops that observer event and is
kept as an event-specific error toast, independent of ordinary agent/turn
status text.

```toml
[[hooks.hooks]]
event = "turn_end"
command = "~/.codewhale/hooks/turn-audit.sh"
timeout_secs = 2
continue_on_error = true
```

The payload includes common hook metadata plus post-turn accounting:

```json
{
  "event": "turn_end",
  "session_id": "sess_12345678",
  "workspace": "/path/to/workspace",
  "mode": "agent",
  "created_at": "2026-07-12T10:30:00+00:00",
  "model_backed": true,
  "provider": "deepseek",
  "model": "deepseek-chat",
  "billing_surface": null,
  "turn_id": "turn_12345678",
  "status": "completed",
  "error": null,
  "duration_ms": 1834,
  "usage": {
    "input_tokens": 1200,
    "output_tokens": 180,
    "prompt_cache_hit_tokens": 900,
    "prompt_cache_miss_tokens": 300,
    "prompt_cache_write_tokens": 0,
    "reasoning_tokens": null,
    "reasoning_replay_tokens": null
  },
  "totals": {
    "session_tokens": 1380,
    "conversation_tokens": 1380,
    "input_tokens": 1200,
    "output_tokens": 180
  },
  "tool_count": 2,
  "queued_message_count": 1,
  "stop_hook_active": false
}
```

`created_at` anchors time-window pricing; `provider` and `model` identify the
effective route used for model-backed turns. `billing_surface` is an optional,
non-secret classification derived from the endpoint that actually served the
turn. Recognized StepFun routes emit `stepfun-payg` or `stepfun-plan`; the raw
base URL is never written to hook or runtime records. Runtime `TurnRecord`
exports call the same field `effective_billing_surface`. This keeps
subscription quota separate from token-priced usage. Unrecognized and custom endpoints remain `null` and unpriced.

Shell-only lifecycle completions set `model_backed` to `false` and may report a
`null` provider; they carry no model token or cost usage. Completion-only shell, manual-compaction, and purge events that do
not have a matching `TurnStarted` retain the observer notification with a
synthetic `lifecycle_<uuid>` turn id and the time the completion was observed.

For `interrupted` or `failed` turns, `status` reflects that terminal
state and `error` carries the engine error string when one is available.
`stop_hook_active` is reserved for future re-entry protection and is
currently always `false`.

### Sub-agent lifecycle hooks

`subagent_spawn` and `subagent_complete` hooks observe sub-agent lifecycle
events. They receive bounded JSON metadata on stdin and are observer-only:
hook failures are logged as warnings and do not block sub-agent scheduling,
change prompts, or change results. For these observer events,
`continue_on_error` has no effect: later matching hooks still run even when an
earlier hook exits non-zero.

```toml
[[hooks.hooks]]
event = "subagent_complete"
command = "~/.codewhale/hooks/subagent-audit.sh"
timeout_secs = 2
continue_on_error = true
```

`subagent_spawn` receives:

```json
{
  "event": "subagent_spawn",
  "agent_id": "agent_12345678",
  "session_id": "sess_12345678",
  "workspace": "/path/to/workspace",
  "mode": "agent",
  "model": "deepseek-chat",
  "total_tokens": 1234,
  "prompt_preview": "bounded prompt preview",
  "prompt_truncated": false
}
```

`subagent_complete` receives the same common fields plus terminal metadata:

```json
{
  "event": "subagent_complete",
  "agent_id": "agent_12345678",
  "session_id": "sess_12345678",
  "workspace": "/path/to/workspace",
  "mode": "agent",
  "model": "deepseek-chat",
  "total_tokens": 1234,
  "status": "completed",
  "result_preview": "bounded result preview",
  "result_truncated": false
}
```

Previews are capped before delivery so lifecycle hooks do not receive full
sub-agent prompts, transcripts, or unbounded results. Use the transcript handle
returned by `agent` when full sub-agent details are needed.

### Running-turn input

Composer shortcuts keep the same role throughout a session:

- **Enter** sends when idle and queues a next-turn follow-up while busy. The
  behavior does not change before versus after the provider's first token.
- With an empty composer and queued follow-ups visible, **Enter** sends the
  oldest queued follow-up into the active turn now.
- **Ctrl+Enter** (or **Cmd+Enter** when the terminal forwards it) explicitly
  steers the active turn. It sends normally when idle.
- By default, **Shift+Enter**, **Alt+Enter**, and **Ctrl+J** insert a newline.
- Set `composer_multiline_mode = true` to make **Enter** insert a newline and
  **Alt+Enter** send instead. **Shift+Enter** also sends when the terminal
  reports it distinctly; legacy terminals may report it as plain **Enter**.
  **Ctrl+J** still inserts a newline, and supported **Ctrl+Enter** /
  **Cmd+Enter** behavior is unchanged.
- **Ctrl+G** and **Ctrl+S** only stash drafts; they never send or steer.

### Composer suggestions

Grey text after the cursor is a suggestion. **Tab** puts it in the draft, where
you can edit it; **Enter** still sends, and never sends grey text. Typing the
same characters keeps the suggestion, typing anything else drops it, and **Esc**
dismisses it. Two separate settings control it, both under `/config`:

- `history_suggestions` (settings.toml, on by default) finishes a draft of three
  or more characters from a prompt you already sent in the same workspace. It
  uses no model and sends nothing. Commands, multi-line prompts and text that
  looks like a credential are never offered. To tell workspaces apart it keeps
  one-way keys, not text, in `~/.codewhale/composer_history_workspaces.txt`.
  Only prompts sent since this setting existed can be offered.
- `prompt_suggestion` (config.toml, off by default) asks the model you are using
  for a likely next message and shows it in the empty composer. Codewhale skips
  the request when you have a draft or a follow-up queued, while typing or
  pasting (including input still being buffered), or when viewing a worker.
  Each request costs tokens that `/cost` does not include. It sends the first
  line, up to 120 characters, of each of the last eight messages to the same
  provider, endpoint and account that ran the turn.
  Providers without a Chat Completions endpoint are not supported. A new turn,
  another conversation, model or workspace, or typing cancels the request.

### Composer stash (`/stash`, Ctrl+G / Ctrl+S)

Press **Ctrl+G** in the composer to park the current draft to
`~/.codewhale/composer_stash.jsonl`. `/stash list` shows parked
drafts with one-line previews and timestamps; `/stash pop`
restores the most recently parked draft (LIFO); `/stash clear`
wipes the file. Multiline drafts round-trip intact. The stash holds 200 drafts.
Damaged lines move to `~/.codewhale/composer_stash.damaged.jsonl` when you next
save or restore a draft, and the readable drafts stay in the stash.
The recovery file may contain draft text. It has no automatic size limit and
survives `/stash clear`. Once you recover the drafts you need, you can remove
that file separately.
If it is full or saving fails, your draft stays in the composer. Copy it
somewhere safe before using `/stash pop` to restore a draft and free a slot.
**Ctrl+S** remains an alias in terminals that forward it; Cursor and VS Code
reserve Ctrl+S for Save, so Ctrl+G is the portable default.

## Settings File (Persistent UI Preferences)

codewhale also stores user preferences in:

- `~/.codewhale/settings.toml` on new installs
- the legacy platform config-dir `deepseek/settings.toml` when that file is
  present; it is migrated into the canonical path on first load
- a legacy `~/.deepseek/settings.toml` is moved by the one-time startup
  migration; settings loading does not read the legacy root directly

Notable settings include `auto_compact`, which uses a model-aware default-on
policy for known context windows up to the 1M-token V4 class. Automatic
compaction runs before the active model limit and carries the compacted summary
forward into the next request. The trigger defaults to
`auto_compact_threshold_percent = 80`. Users who prefer manual continuity can
persist `auto_compact = false`; manual `/compact` / Ctrl+L remains available.
Bare `/settings` opens the typed settings editor, where rows can be changed and
saved; `/settings text` prints the resolved values instead. `/config <key>
<value>` changes one key, and `--save` persists it.

Common settings keys:

- `theme` (`system`, `terminal`, `deep`, `shallows`, `underwater`, `underwater-retro`,
  `shoreline`, `shoreline-light`, `dark`, `light`, `grayscale`,
  `catppuccin-mocha`, `tokyo-night`, `dracula`, `gruvbox-dark`, `claude`,
  `matrix`, `solarized-light`, `uwu`; default `underwater`): `underwater` is
  the dark navy fresh-install default. `deep` and `shallows` are dark and light
  underwater palettes. `shoreline` is its warm charcoal
  alternative and `shoreline-light` the light variant, `system` follows terminal
  background detection, `dark`/`light` use the Codewhale Whale pair,
  `terminal` inherits the host terminal, `grayscale` is the low-opinion
  black/white theme, and the named community presets apply across the TUI.
  Aliases such as `whale`, `mono`, `black-white`, `tokyonight`, and `gruvbox`
  are accepted. In Whale, cobalt blue owns action/focus, seafoam owns live
  work, Signal Gold owns human decisions and the whale, coral owns warnings,
  rose owns danger, and green remains completed/verified.
  Text labels, markers, and motion policy carry the same states when color is
  unavailable; color is never the only cue.
  User-authored overlays live only at `~/.codewhale/themes/<name>.json` (or
  `$CODEWHALE_HOME/themes/<name>.json`) and are selected with
  `/theme custom:<name>`. The filename is a bounded slug, symlinks and files
  over 64 KiB are refused, colors must be `#RRGGBB`, and unknown fields fail
  validation. `/theme schema` prints the embedded JSON Schema and `/theme path`
  shows the exact directory. An overlay names one compiled `base` theme and
  changes only listed semantic colors; it cannot include or read another file.
  Open `/theme` to browse valid overlays, preview them live, and keep the
  active `custom:<name>` selector when the picker is opened without moving.
  `/theme import <file> [--name <name>] [--replace]` converts a terminal color
  scheme into such an overlay and switches to it: Base16 and Base24 YAML,
  Ghostty theme files, Windows Terminal schemes (a single scheme or a
  `settings.json` whose first `schemes` entry is used), iTerm2 `.itermcolors`,
  and Codewhale's own JSON. Relative paths resolve against the workspace and
  `~/` against your home directory; sources over 1 MiB are refused. The
  import checks text, hint, status, diff, error and selection pairs against
  WCAG AA (4.5:1 for body text, 3:1 for secondary chrome), lifts any color that
  falls short by the smallest amount that clears the floor, and lists each
  adjusted color. An existing overlay is kept unless you pass `--replace`.
  While a `custom:<name>` theme is active, Codewhale watches its file in the
  background and repaints within about a second of a save. A file that no
  longer parses leaves the current colors in place with a warning, and an
  edit that drops a pair below the contrast floor is named in a warning.
- `auto_compact` (on/off, model-aware default on for known context windows
  unless explicitly configured)
- `auto_compact_threshold_percent` (10-100, default `80`): pre-send
  auto-compaction threshold used only when `auto_compact` is enabled.
- `bracketed_paste` asks the terminal to mark the start and end of pasted
  input. It accepts `true` (default) and `false`. Codewhale automatically
  disables this mode on the legacy Windows Console Host.
- `paste_burst_detection` (on/off, default on): fallback rapid-key paste
  detection for terminals that do not emit bracketed-paste events. This is
  independent of terminal bracketed-paste mode.
- `synchronized_output` lets the terminal present each TUI redraw as a single
  update to reduce flicker. The default, `auto`, disables synchronization on
  terminals with known compatibility issues, such as Ptyxis. `on` overrides
  the automatic fallback for normal redraws. Use `off` if the terminal flashes
  on redraw.
- `work_surface_placement` puts the workbar above the transcript by default
  (`top`). You can move it to the `left`, `right` or `bottom`, or hide it
  with `off`. An older saved `bottom` moves to the top once. Choose
  `/config work_surface_placement bottom --save` to keep it below the
  conversation. Narrow terminals temporarily show side bars at the top.
  Drag an empty part of the bar to an edge, or press Ctrl+Alt+B, choose an
  edge with an arrow key and press Enter. Escape cancels the move.
- `work_surface_compact` (`on`/`off`; default `on`) keeps the closed workbar
  to one row at the top or bottom, with short conversation titles. Clicking
  the active title opens the session list, `+ New` starts a conversation, and
  the context reading shows how full the window is, such as
  `Context 42% · 84k / 200k`. `~` marks an estimate made here. Without it,
  the provider reported the count. Turn it off for longer titles and a row of
  space under the bar.
- `rail_panel` chooses the panel to open. Click a reading or use Ctrl+]
  to cycle through Tasks (`tasks`), Fleet (`agents`), Terminal (`terminal`),
  Files (`files`), Context (`context`), Git (`git`), Cost (`price`),
  Jobs (`background`) and Notes (`notepad`). Live activity updates the bar
  without opening panels. Empty Jobs and Notes stay hidden until opened.
  Click the same icon again or press Escape to close the panel.
  Alt+!, Alt+@, Alt+# and Alt+$ open Tasks, Fleet, Context and Files.
  Alt+1 through Alt+8 keep their hotbar actions.
- `work_surface_top_height` (5–40) limits the height of an open panel above
  or below the conversation. Drag the divider to open or close the panel.
- `work_surface_side_width` (26–120) saves the preferred side width. The
  bar uses up to 48 columns and leaves room for the conversation. Drag
  the divider to change the saved width.
- `composer_density` (`compact`, `comfortable`, or `spacious`) defaults to
  `comfortable`. Choose `spacious` to reserve a second line for writing.
- `composer_border` defaults to `true`. The bottom bar shares its edge with
  the message box, which uses a borderless layout there.
- `thinking_highlight` (`true`/`false`; default `true`): fills the background
  behind model reasoning while `calm_mode` is off; calm mode, on by default,
  never fills it. The dashed reasoning rule stays when it is off.
- `transcript_spacing` (`compact` or `spacious`; default `spacious`): blank
  lines between transcript entries.
- `focus_texture` (`off`, `scrim`, or `grain`; default `off`): focus-context
  texture for modal views. `scrim` dims the already-rendered background
  outside the focused modal toward the theme surface; `grain` sprinkles
  sparse dots over blank cells there. The texture is static (no time
  component, so it is unaffected by `low_motion`), never writes over a cell
  that carries text, and preserves the 4.5:1 body-text contrast floor
  wherever both colors are resolvable. It is skipped entirely on frames
  below the ambient-life minimum size and when the focused modal already
  covers 90% or more of the frame. Set it live with
  `/config focus_texture scrim --save`.
- `mention_menu_limit` (integer, default `128`): maximum number of
  `@`-mention popup candidates retained before the composer renders the
  visible window. The visible rows still depend on terminal height.
- `mention_walk_depth` (integer, default `10`): maximum workspace depth for
  `@`-mention completion walks. Set to `0` for unlimited depth in deeply
  nested workspaces; keep the default in very large repos unless needed.
- `mention_menu_behavior` (`fuzzy`, `browser`; default `fuzzy`): controls how
  `@`-mention completions are populated. `fuzzy` searches the workspace and
  applies mention frecency. `browser` lists only the immediate children of the
  currently typed directory segment in deterministic alphabetical order.
- `show_thinking` (on/off, default on): lets you open the model's thinking. While
  it streams, press Space or click the line above the message box to read along.
  Afterwards it is one of the steps under the turn's line, or a `Thought for …`
  line of its own when the turn did nothing else. Off hides it; answers and
  tools stay visible. A value already saved in `settings.toml` is kept.
- `thinking_default_expanded` (on/off, default off): renders thinking blocks
  expanded initially when `show_thinking` is enabled. Space still toggles the
  selected block, and it decides only the blocks you have not touched: a block
  you expanded or collapsed yourself keeps that state if you change this
  setting later. This is useful in SSH/tmux environments where the Space
  binding may be intercepted.
- `thinking_preview_lines` (integer, default `2`): how many body rows a
  **collapsed** completed thought still shows while `calm_mode` is off; calm
  mode, on by default, shows only its header. `0` is header-only; `10` is
  the older dump. Expand a block with Space, or set `thinking_default_expanded`
  to open every block.
- `help_expand_groups` (on/off, default off): start Help/shortcuts with every
  group expanded. Default folds the long tail (Grok-style); type-to-filter
  still unfolds matches.
- `pin_last_prompt` (on/off, default on): pin the last user prompt at the top
  of the transcript viewport after it scrolls off.
- `show_tool_details` (on/off)
- `tool_collapse_mode` (`compact`, `calm`, or `expanded`; default `compact`):
  how much of a turn's work the conversation shows. `compact` keeps it to one
  line you can open: a count of steps while the turn runs, then how long it took
  and what changed. Click the line to list its steps, and a step to see its
  command and output. A failure that nothing put right, a command that pushes,
  publishes or could do lasting damage, work still running after the turn, and a
  question for you keep a line of their own. `calm` does this only while `calm_mode` is on.
  `expanded` keeps every step and thought in the conversation. Save the choice
  with `/config tool_collapse_mode <mode> --save`.
- `inline_diffs` (`full`, `summary`, or `off`; default `full`): controls the
  inline presentation of successful structured File mutations. `full` shows a
  bounded red/green diff and semantic statistics, `summary` keeps only the
  statistics, and `off` keeps the calm changed-file outcome. All three retain
  the exact applied change in the selected File receipt's Alt/Option+V detail.
  Failure and cancellation never render a successful diff. Save the choice
  with `/config inline_diffs <mode> --save`.
- `inline_diff_external_paths` (on/off, default off): when on, successful File
  mutations outside the workspace show their real path in inline diff headers,
  rename headers, and the changed-file summary instead of `<external file>`.
  Stored receipts, shared views, the Work surface, permissions, approval
  checks, path-traversal guards, and `[redaction] model_bound` are unchanged,
  and the Alt/Option+V exact detail keeps the same behavior. With this on,
  absolute home paths and names of sibling projects can appear in the
  transcript and in anything that copies it. Save the choice with
  `/config inline_diff_external_paths true --save`.
- `locale` (`auto`, `en`, `ja`, `zh-Hans`, `zh-Hant`, `pt-BR`, `es-419`, `vi`,
  `ko`, `ru`, `uk`, `ca`, `de`, `fr`, `hi`, `id`) sets the interface language.
  The default is `auto`. `auto` checks `LC_ALL`,
  `LC_MESSAGES`, then `LANG`; unsupported locale selections resolve to English.
  Every shipped pack holds full `en.json` parity, so no string falls back
  to English. The runtime also exposes the resolved locale in the system
  prompt as the fallback natural language for V4 reasoning and replies when the
  latest user message is ambiguous. Clear user language still takes priority;
  Chinese turns should produce Chinese `reasoning_content` and Chinese final
  replies even when the resolved locale is English.
- `background_color` (`#RRGGBB`, `RRGGBB`, or `default`): optional main TUI
  background color applied to the root, header, transcript, and footer
  surfaces while preserving panel contrast.
- `cost_currency` (`usd`, `cny`; default `usd`): currency used by the footer,
  context panel, `/cost`, `/tokens`, and long-turn notification summaries. The
  aliases `rmb` and `yuan` normalize to `cny`.
- `default_mode` (`agent` or `plan`; legacy values such as `normal` and `operate` load as `agent` and are not live mode vocabulary)
- `permission_posture` (`ask`, `accept-edits`, `auto-review`, `full-access`; default `accept-edits` when unset). Explicit saved choices, including `ask` from earlier versions, are preserved on upgrade and restart.
- `launch_screen` (legacy, migration-only): this historical `on`/`off` value
  is still accepted when reading an existing settings file, but it no longer
  changes behavior and is omitted from new saves. A fresh interactive launch
  always opens Tideline Startup; only an explicit resume or an explicit
  initial prompt enters the live session directly.
- `sidebar_focus` (legacy, migration-only): the classic right sidebar this key
  configured was removed in the 0.9.4 rail unification. The key is still read
  once so old settings carry forward, then folds into the live keys:
  `pinned`/`work`/`plan`/`todos` become `rail_panel = "pinned"`,
  `agents`/`subagents` become `rail_panel = "agents"`, `context`/`session`
  become `rail_panel = "context"`, `tasks`/`auto` (the old default) become the
  `tasks` panel, `sessions` enables `sessions_rail`, and `hidden` turns the
  workbar off via `work_surface_placement = "off"`. An explicit `rail_panel`
  in the file always wins over the migrated value. Configure the workbar with
  `rail_panel` and `work_surface_placement`, not this key.
- `sessions_rail` (`on`/`off`; default `off`): show the persistent Sessions
  list in the workbar. Rows list this workspace's recent
  non-archived sessions, newest first, with the active one marked; activating a
  row opens the session picker preselected on it (`/sessions open <id>`), so
  resume keeps its single implementation. Rows are projected from cached
  session metadata — the list never reads a transcript per frame, and never
  contacts a provider.
- `session_auto_resume` (`on`/`off`; default `off`): reattach to this
  workspace's most recent session when Codewhale starts. Off by default so
  plain `codewhale` keeps starting fresh. `--resume`, `--continue`, and
  `--fresh` always take precedence. When it is on, startup still refuses to
  resume a session that is archived, fails to load, or is recorded against a
  different workspace; each of those falls back to a fresh transcript and says
  which session was skipped and why. It applies to the interactive launch only
  — `codewhale "<prompt>"` and `codewhale exec` are never silently prefixed
  with a prior conversation.
- `archive_idle` defaults to `"never"`. Choose 1, 3, 7 or 30 days in
  **Settings → Work**, or run `/config archive_idle 7 --save`. The session
  picker checks recently closed sessions in the current workspace when it
  opens. Both the last activity and the last read must be old enough.
  Pinned, unread, open, waiting and working sessions stay in the list. So do
  drafts, queued work, recovery checkpoints and sessions whose state cannot
  be verified. The check skips a session for six hours after inspecting it
  unless you change the interval. Archiving keeps the transcript on disk.
  In `/sessions`, press `x` to show archived sessions and `e` to restore one.
  A restored session stays visible until it has new activity. Use
  `/config archive_idle never --save` to turn this off.
- `agent_view_on_start` (`on`/`off`; default `off`; alias `agent_view`):
  open Agent View when the terminal app starts, instead of a single
  conversation. Agent View (`F6` or `/view`) groups every conversation,
  sub-agent and Fleet worker as Pinned, Needs you, Working, Unread, Recent and
  Older beside the selected conversation. The setting takes effect on the next
  launch; see [Agent View keys](KEYBINDINGS.md#agent-view-f6-or-view).
- `max_input_history` (number of submitted input history entries; cleared
  drafts are also kept locally for composer history search). Note the spelling:
  the serde field on disk is `max_input_history`
  (`crates/tui/src/settings.rs:426`, default 100). `max_history` is the key
  name accepted by `/config set` and `settings.set()` (`settings.rs:1388`), not
  a settings.toml key — writing `max_history` into the file is silently
  ignored.
- `default_model` (model name override)

`/task digest` (alias `/tasks digest`) renders the canonical Work Graph
operations and four-state To-do list as plain text, running work first. It
reads the same snapshots as the styled Work surface and owns no parallel
progress state.

Plan and Work are the two modes in the UI. Switch between them with `/mode` or
the `Shift+Tab` permission dial, where Plan sits between Accept Edits and
Auto-Review. The retired `operate` spelling still parses, as Work, and says so
once. For compatibility, older settings files with
`default_mode = "normal"` still load as `agent`.

Localization scope is tracked in [LOCALIZATION.md](LOCALIZATION.md). The core
pack covers high-visibility TUI chrome only; provider/tool schemas,
personality prompts, and full documentation remain English unless explicitly
translated later.

Readability semantics:

- Selection uses a unified style across transcript, composer menus, and modals.
- Footer hints use a dedicated semantic role (`FOOTER_HINT`) so hint text stays readable across themes.

### Token Quantities and Drivers

DeepSeek V4 prefix caching makes token labels matter. These quantities are kept
separate:

| Quantity | Meaning | Allowed to drive |
|---|---|---|
| Active request input estimate | Conservative estimate of the next request's live system prompt and transcript payload. | Header/footer context percent, auto-compaction trigger, opt-in Flash seam trigger, and emergency overflow preflight. |
| Reserved response headroom | The effective request cap plus `1024` safety tokens. Normal no-override requests start at `65536`; a smaller route/provider ceiling narrows that value, and an explicit output override raises it only within the resolved route window and output ceiling. The identical cap reaches the wire and drives preflight, except on a route that states an output limit above half its known context window with no explicit output override: there compaction aims to keep a quarter of the window free (at most `65536`, and never more than the request cap), preflight refuses a request only when fewer than `128` output tokens would fit, and every request's `max_tokens` is what the window has left after that request's estimated input and the `1024` safety tokens, never above the request cap. Reasoning effort does not add a second hidden reservation. A separately published route input ceiling independently clamps the spendable input budget. | Emergency overflow budget checks only. |
| Cumulative API usage | Provider-reported input plus output tokens summed across completed API calls; multi-tool turns may count the same stable prefix more than once. | Session usage and approximate cost telemetry only. |
| Prompt cache hit/miss | Provider cache telemetry for the most recent call when available. | Cache-hit display and cost estimation only; never compaction or seam triggers. |
| Context percent | Active request input estimate divided by the model context window. | Display only; it mirrors the active-input basis used by context safeguards. |
| Cost estimate | Approximate spend from provider usage and configured DeepSeek rates. | Display only. |

For known context-window models, including 1M-class V4 models, replacement
compaction is enabled by default unless the user explicitly configures
`auto_compact = false`. It fires at the active model's compaction threshold and
replaces old history with recent user context followed by one ordinary
checkpoint message. The standing system prompt remains unchanged. Unknown model
ids remain opt-in.

### Command Migration Notes

If you are upgrading from older releases:

- Old: `/codewhale`
  New: `/links` (aliases: `/dashboard`, `/api`)
- Old: `/set model deepseek-reasoner`
  New: `/config` and edit the `model` row to `deepseek-v4-pro` or `deepseek-flash`
- Old: visible `Normal` mode or `default_mode = "normal"`
  New: use `Agent` / `default_mode = "agent"`; legacy `normal` still maps to `agent`
- Old: discover `/set` in slash UX/help
  New: use `/settings` for the typed editor, `/settings text` for a read-only
  listing, and `/config <key> <value>` for one key

## Key Reference

### Kimi Code membership model IDs

The exact `https://api.kimi.com/coding/v1` endpoint accepts `k3`, `k3-256k`,
`k3.1-pro`, `k3.1-pro-highspeed`, `kimi-for-coding`, and
`kimi-for-coding-highspeed`; the same endpoint is also served at the exact
overseas alias `https://api.kimi.ai/coding/v1`, recognized identically. Use
`k3-256k` for a fixed 262,144-token K3 window; use bare `k3` with
`context_window = 1048576` only when the membership plan includes the 1M
entitlement. The K3 ids share one reasoning contract, and the four K3-era
membership ids (`k3`, `k3-256k`, `kimi-for-coding`,
`kimi-for-coding-highspeed`) omit generic sampling fields. The K3.1
spellings inherit the K3 effort-dialect, `reasoning_content` replay, and
budget/ceiling contracts: membership `k3.1-pro` / `k3.1-pro-highspeed` take
the nested `thinking.effort` shaper and bare `k3`'s budget treatment, and the
direct-platform spellings `kimi-k3.1-pro` / `kimi-k3.1-pro-highspeed` belong
on the exact Moonshot direct route with `kimi-k3`'s budget facts. The
K3-series sampling strips and `max_completion_tokens` token-field switch are
not applied to the K3.1 spellings yet; that parameter-contract work is a
deferred follow-up.

### Core keys (used by the TUI/engine)

- `provider` (string, optional): `deepseek` (default), `deepseek-anthropic`, `nvidia-nim`, `openai`, `atlascloud`, `wanjie-ark`, `volcengine`, `openrouter`, `xiaomi-mimo`, `novita`, `fireworks`, `siliconflow`, `arcee`, `siliconflow-CN`, `moonshot`, `sglang`, `vllm`, `ollama`, `ollama-cloud`, `huggingface`, `modelscope`, `together`, `qianfan`, `openai-codex`, `anthropic`, `openmodel`, `zai`, `stepfun`, `minimax`, `deepinfra`, `sakana`, `longcat`, `opencode-go`, `meta`, `mistral`, `telecomjs`, `xai`, `orcarouter`, `modelstudio-token-plan`, `google`, `edenai`, or `custom`. Legacy `deepseek-cn` configs are still accepted as an alias for `deepseek`; DeepSeek uses the same official host [`https://api.deepseek.com`](https://api-docs.deepseek.com/) worldwide. `deepseek-anthropic` targets DeepSeek's Anthropic Messages-compatible endpoint at `https://api.deepseek.com/anthropic` using `DEEPSEEK_API_KEY`; `nvidia-nim` targets NVIDIA's NIM-hosted DeepSeek endpoints through `https://integrate.api.nvidia.com/v1`; `openai` targets a generic OpenAI-compatible endpoint, defaulting to `https://api.openai.com/v1`; `atlascloud` targets AtlasCloud's OpenAI-compatible endpoint at `https://api.atlascloud.ai/v1`; `wanjie-ark` targets Wanjie Ark's OpenAI-compatible endpoint at `https://maas-openapi.wanjiedata.com/api/v1`; `volcengine` targets Volcengine Ark's OpenAI-compatible coding endpoint at `https://ark.cn-beijing.volces.com/api/coding/v3`; `openrouter` targets `https://openrouter.ai/api/v1`; `xiaomi-mimo` targets Xiaomi MiMo's OpenAI-compatible endpoint, using `https://token-plan-sgp.xiaomimimo.com/v1` by default for Token Plan keys (`tp-...`) and `https://api.xiaomimimo.com/v1` for pay-as-you-go keys. For Token Plan accounts outside the Singapore default, set `base_url` explicitly or use `mode = "token-plan-cn"` for China and `mode = "token-plan-ams"` for Europe/Amsterdam; `novita` targets `https://api.novita.ai/openai/v1`; `fireworks` targets `https://api.fireworks.ai/inference/v1`; `siliconflow` targets SiliconFlow, defaulting to `https://api.siliconflow.com/v1`; `arcee` targets Arcee AI's OpenAI-compatible endpoint at `https://api.arcee.ai/api/v1`; `siliconflow-CN` targets the SiliconFlow China regional endpoint through `[providers.siliconflow_cn]`; `moonshot` targets Moonshot/Kimi, defaulting to `https://api.moonshot.ai/v1`; `sglang` targets a self-hosted OpenAI-compatible endpoint, defaulting to `http://localhost:30000/v1`; `vllm` targets a self-hosted vLLM OpenAI-compatible endpoint, defaulting to `http://localhost:8000/v1`; `ollama` targets Ollama's OpenAI-compatible endpoint, defaulting to `http://localhost:11434/v1`; `huggingface` targets Hugging Face Inference Providers at `https://router.huggingface.co/v1`; `modelscope` targets ModelScope's OpenAI-compatible inference API at `https://api-inference.modelscope.cn/v1`; `together` targets Together AI at `https://api.together.xyz/v1`; `qianfan` targets Baidu Qianfan at `https://api.baiduqianfan.ai/v1`; `openai-codex` targets official ChatGPT plan inference with Codewhale-owned OAuth at `https://api.openai.com/v1`; `anthropic` targets Claude's native Messages API; `openmodel` targets OpenModel's Anthropic-compatible Messages API at `https://api.openmodel.ai`; `zai` targets Z.ai at `https://api.z.ai/api/coding/paas/v4`; `stepfun` targets StepFun at `https://api.stepfun.ai/v1`; `minimax` targets MiniMax at `https://api.minimax.io/v1`; `deepinfra` targets DeepInfra at `https://api.deepinfra.com/v1/openai`; `sakana` targets Sakana AI Fugu at `https://api.sakana.ai/v1`; `longcat` targets Meituan LongCat at `https://api.longcat.chat/openai/v1`; `opencode-go` targets the subscription-backed OpenCode Go model-aware route (Chat Completions, Responses, or Messages according to the documented model) at `https://opencode.ai/zen/go/v1`; `meta` targets Meta Model API; `mistral` targets Mistral AI's OpenAI-compatible endpoint at `https://api.mistral.ai/v1`; `telecomjs` targets TelecomJS TokenHub at `https://aigw.telecomjs.com/v1`; and `xai` targets xAI's API-key or OAuth route.
- `opencode-zen` (string provider value): selects the model-aware OpenCode Zen gateway through `[providers.opencode_zen]`. The default base URL is `https://opencode.ai/zen/v1`, the default model is `gpt-5.6`, and credentials come from `api_key`, `OPENCODE_ZEN_API_KEY`, or fallback `OPENCODE_API_KEY`—never ChatGPT/Codex OAuth. `OPENCODE_ZEN_BASE_URL` and `OPENCODE_ZEN_MODEL` are accepted. The selected model's wire comes from the curated Zen snapshot, then from the AI SDK package its Models.dev `opencode` row names (refresh with `codewhale models --update`): GPT, Grok, and Muse Spark use Responses; Claude and most Qwen rows use Anthropic Messages; DeepSeek, MiniMax, GLM, Kimi, `qwen3.8-max`, and the free rows use Chat Completions. Gemini, Models.dev rows marked `deprecated`, and models no loaded catalog lists fail closed because Codewhale has no proven supported wire contract for them. See the exact current model groups in [`PROVIDERS.md`](PROVIDERS.md#opencode-zen-protocol-catalog).
- `minimax-anthropic` (string provider value): selects MiniMax's Anthropic-compatible Messages route through `[providers.minimax_anthropic]`. The default Base URL is `https://api.minimax.io/anthropic`; set `https://api.minimaxi.com/anthropic` for China. Keep the `/anthropic` suffix because Codewhale appends `/v1/messages`. The route uses `MINIMAX_API_KEY` and defaults to `MiniMax-M3`; `MiniMax-M2.7` is also registered. Official M3 input modalities are text, image, and video, with adaptive or disabled thinking. M2.7 is text-only and always keeps thinking enabled.
- `api_key` (string, required for hosted providers): must be non-empty for DeepSeek/hosted providers (or set the provider API key env var). Self-hosted SGLang, vLLM, and local `ollama` can omit it. `ollama-cloud` requires a key saved for that provider or supplied by `OLLAMA_CLOUD_API_KEY`, then `OLLAMA_API_KEY`.
- `auth_mode` (string, optional provider-table key): selects a provider-specific authentication contract. Kimi Code membership uses `auth_mode = "api_key"` (or omit the field), a key created in the [Kimi Code console](https://www.kimi.com/code/console), `base_url = "https://api.kimi.com/coding/v1"`, and bare `model = "k3"` for K3. Codewhale gives that route a safe 262,144-token baseline; set `context_window = 1048576` only when the Kimi Code plan includes 1M access (Allegretto and above). `k3[1m]` is a Claude Code-only convention, not an API model ID, and Codewhale rejects it instead of silently changing the wire model or assuming an entitlement. `model = "kimi-for-coding"` remains the valid K2.7 compatibility route available to all Kimi Code members. The membership endpoint is also served at the exact overseas alias `https://api.kimi.ai/coding/v1`, recognized identically for saved keys and route validation. Legacy `auth_mode = "kimi_oauth"` fails closed with API-key guidance and never probes, reads, refreshes, or rewrites `kimi_cli`/`kimi_code_cli` credential files. First-class OAuth requires Codewhale's own vendor-registered client identity and remains tracked in #4417.
- `base_url` (string, optional, `[providers.<name>]` key; see [Legacy top-level `base_url` and `api_key`](#legacy-top-level-base_url-and-api_key) for the older top-level spelling): defaults to `https://api.deepseek.com/beta` for DeepSeek's OpenAI-compatible Chat Completions API, including legacy `provider = "deepseek-cn"` configs. Other defaults are `https://api.deepseek.com/anthropic` for `deepseek-anthropic`, `https://integrate.api.nvidia.com/v1` for `nvidia-nim`, `https://api.openai.com/v1` for `openai`, `https://api.atlascloud.ai/v1` for `atlascloud`, `https://maas-openapi.wanjiedata.com/api/v1` for `wanjie-ark`, `https://ark.cn-beijing.volces.com/api/coding/v3` for `volcengine`, `https://openrouter.ai/api/v1` for `openrouter`, `https://token-plan-sgp.xiaomimimo.com/v1` for `xiaomi-mimo` when the API key starts with `tp-...` and `https://api.xiaomimimo.com/v1` otherwise, `https://api.novita.ai/openai/v1` for `novita`, `https://api.fireworks.ai/inference/v1` for `fireworks`, `https://api.siliconflow.com/v1` for `siliconflow`, `https://api.siliconflow.cn/v1` for `siliconflow-CN`, `https://api.arcee.ai/api/v1` for `arcee`, `https://api.moonshot.ai/v1` for `moonshot`, `https://api.minimax.io/v1` for `minimax`, `https://api.openmodel.ai` for `openmodel`, `https://api.z.ai/api/coding/paas/v4` for `zai`, `https://api.stepfun.ai/v1` for `stepfun`, `https://api.deepinfra.com/v1/openai` for `deepinfra`, `https://api.sakana.ai/v1` for `sakana`, `https://router.huggingface.co/v1` for `huggingface`, `https://api-inference.modelscope.cn/v1` for `modelscope`, `https://api.together.xyz/v1` for `together`, `https://api.baiduqianfan.ai/v1` for `qianfan`, `https://api.openai.com/v1` for `openai-codex`, `https://api.anthropic.com` for `anthropic`, `https://api.mistral.ai/v1` for `mistral`, `http://localhost:30000/v1` for `sglang`, `http://localhost:8000/v1` for `vllm`, `http://localhost:11434/v1` for `ollama`, and `https://ollama.com/v1` for `ollama-cloud`. Set `base_url = "https://token-plan-cn.xiaomimimo.com/v1"` for China-region Xiaomi MiMo Token Plan accounts or `base_url = "https://token-plan-ams.xiaomimimo.com/v1"` for Europe/Amsterdam accounts. Mistral-specific reasoning fields and polymorphic replay are enabled only on the documented first-party HTTPS `/v1` hosts; a custom Mistral base URL keeps generic Chat semantics. Set `https://api.deepseek.com` or `https://api.deepseek.com/v1` explicitly to opt out of DeepSeek beta features.
- `ollama-cloud` route: select `provider = "ollama-cloud"`, configure `[providers.ollama_cloud]` when overriding the default `https://ollama.com/v1` / `gpt-oss:120b` tuple, and save a key from [Ollama account settings](https://ollama.com/settings/keys) with `codewhale auth set --provider ollama-cloud`. Ambient precedence is `OLLAMA_CLOUD_API_KEY`, then `OLLAMA_API_KEY`; arbitrary Ollama model IDs pass through unchanged.
- Legacy Ollama Cloud migration: a released `provider = "ollama"` config whose normalized `[providers.ollama].base_url` is exactly `https://ollama.com/v1` is upgraded to the `ollama-cloud` runtime identity in memory. Only that exact tuple may read its old `ollama` provider table and secret slot. The config and secrets are never rewritten, and neighboring paths, HTTP downgrades, lookalike hosts, or an explicit `ollama-cloud` selection never consume the fallback.
- `telecomjs` base URL and catalog: `[providers.telecomjs]` defaults to `https://aigw.telecomjs.com/v1`; `TELECOMJS_BASE_URL` overrides it. With `TELECOMJS_API_KEY`, `/models` refreshes a key-scoped catalog without mixing rows into another provider.
- `edenai` gateway: select `provider = "edenai"`; `[providers.edenai]` defaults to `https://api.edenai.run/v3` and `deepseek/deepseek-v4-pro`. `EDENAI_API_KEY`, `EDENAI_BASE_URL`, and `EDENAI_MODEL` are accepted. Use `EDENAI_BASE_URL = "https://api.eu.edenai.run/v3"` for Eden AI's documented EU endpoint; the default `deepseek/deepseek-v4-pro` is only listed on the global catalog, so pair the EU endpoint with an EU-listed model such as `qwen/deepseek-v4-pro` via `EDENAI_MODEL` or `model`. The provider refreshes Eden AI's `/models` catalog, but leaves model-specific reasoning controls untouched because the gateway spans multiple model families.
- `codewhale` (Codewhale API): select `provider = "codewhale"`; `[providers.codewhale]` defaults to `https://api.codewhale.net/v1` and `deepseek/deepseek-v4-pro`. The credential is a Codewhale account API key (`cwc_key_…`) with the `models:infer` scope, read from `CODEWHALE_API_KEY` or the `codewhale` secret-store slot; `codewhale account api-keys create --name <name> --use` mints one and saves it locally. `CODEWHALE_API_BASE` overrides the origin and must be HTTPS except on loopback. The model catalog is the account's own authenticated `GET /v1/models`: ids are `provider/model` and each row states its wire (`chat-completions` → `/v1/chat/completions`, `anthropic-messages` → `/v1/messages`, `responses` → `/v1/responses`). Connect the underlying provider keys with `codewhale account keys set <provider>`.
- `concentrate` gateway: select `provider = "concentrate"`; `[providers.concentrate]` defaults to `https://api.concentrate.ai/v1` and `deepseek-v4-pro` over the OpenAI Responses wire. `CONCENTRATE_API_KEY`, `CONCENTRATE_BASE_URL`, and `CONCENTRATE_MODEL` are accepted. Model ids pass through verbatim (`gpt-5.6-sol`, `openai/gpt-5.6-sol`, or `concentrate/auto` for the gateway router). BYOK only; see [PROVIDERS.md](PROVIDERS.md#concentrate-notes).
- `mistral` model and reasoning contract: `[providers.mistral]` defaults to `mistral-code-latest`; `MISTRAL_MODEL` overrides it and the generic `CODEWHALE_MODEL` override wins when both are set. The current picker also lists `mistral-medium-latest`, `mistral-small-latest`, and `mistral-large-latest`. On exact first-party HTTPS `/v1` routes, Medium and Small accept only `reasoning_effort = "none" | "high"` and replay polymorphic thinking blocks. Deprecated native Magistral IDs may still be configured explicitly, remain always-reasoning, and never receive the adjustable effort field.
- `context_window` (integer, optional provider-table key): override the total context window for the active `[providers.<name>]` route when an OpenAI-compatible gateway, hosted model alias, or self-hosted runtime has a different limit than Codewhale's static model table. For example, `[providers.openai] context_window = 1000000` lets an OpenAI-compatible DashScope/Qwen route budget against a 1M-token window instead of the conservative fallback. For Kimi Code K3, keep `model = "k3"` and set `[providers.moonshot] context_window = 1048576` only when the membership plan includes 1M access; otherwise omit it to retain the 262,144-token safe baseline. The value must be greater than 0 and affects prompt context notes, compaction thresholds, context-pressure checks, and request output caps. Full resolution order, and how to see which rung produced the current window: [Context length (context window)](#context-length-context-window).
- `path_suffix` (string, optional provider-table key): override the chat-completions path for OpenAI-compatible gateways that do not serve `/v1/chat/completions`. For example, `[providers.openai] path_suffix = "/chat/completions"` sends chat requests to the unversioned base URL plus `/chat/completions`; `models` and `beta/*` requests keep their normal routing.
- `reasoning_stream_style` (string, optional provider-table key): override how streaming reasoning is separated from answer text for the active provider route. Use `separate_field` for `reasoning_content` / `reasoning` deltas, `inline_tags` for gateways that stream `<think>...</think>` inside `delta.content`, or `none` to render incoming content exactly as answer text. When unset, every Chat Completions route uses `separate_field` (Mistral's first-party route uses its typed thinking blocks); set `none` only for a gateway that streams its answer inside `reasoning_content`.
- `[providers.<name>.auth]` (table, optional): provider-scoped auth source metadata. `source = "command"` stores a command argv plus optional `timeout_ms`; `source = "secret"` stores a `secret_id`. This slice lets provider readiness, `/provider`, and doctor JSON report the auth source class without exposing command argv output or secret values; executing commands and resolving external secret material is handled by the follow-up resolver work.
- `insecure_skip_tls_verify` (bool, optional provider-table key): legacy compatibility key, disabled by default. When true on the active provider table, provider clients reject the configuration instead of skipping TLS certificate verification. Use `SSL_CERT_FILE` for corporate or private CA bundles; `codewhale doctor` reports stale uses of this setting.
- `default_text_model` (string, optional): defaults to `deepseek-flash` for DeepSeek and `deepseek-anthropic`, `gpt-5.6` for OpenAI, `grok-4.7` for xAI, `deepseek-ai/deepseek-v4-pro` for NVIDIA NIM, `deepseek-ai/deepseek-v4-flash` for AtlasCloud, `deepseek-reasoner` for Wanjie Ark, `DeepSeek-V4-Pro` for Volcengine Ark, `deepseek/deepseek-v4-pro` for OpenRouter and Novita, `mimo-v2.6-pro` for Xiaomi MiMo, `accounts/fireworks/models/deepseek-v4-pro` for Fireworks, `deepseek-ai/DeepSeek-V4-Pro` for SiliconFlow and DeepInfra, `trinity-large-thinking` for Arcee AI, `kimi-k2.7-code` for Moonshot, `MiniMax-M3` for MiniMax, `GLM-5.3` for Z.ai, `step-3.7-flash` for StepFun, `ernie-4.0-turbo-8k` for Qianfan, `fugu` for Sakana AI, `deepseek-ai/DeepSeek-V4-Pro` for SGLang/vLLM, no fixed id for local Ollama (Codewhale adopts a chat-capable tag from the live local catalog — coder or tool-capable tags first, then the largest context — and never an embedding or reranker model), and `gpt-oss:120b` for Ollama Cloud. Hugging Face and Together AI both default to `deepseek-ai/DeepSeek-V4-Pro`; `openai-codex` defaults to `gpt-6.1-sol`; `anthropic` defaults to `claude-sonnet-5-5`; `openmodel` defaults to `deepseek-v4-flash`. Current public DeepSeek IDs include `deepseek-v4-pro` and `deepseek-flash` (V4.1 Flash, shipped as the unversioned id), both with 1M context windows, 384K max output, and thinking mode enabled by default. DeepSeek's live pricing/model page now labels the Pro backend `DeepSeek-V4-Pro-0813`; the callable API ID remains `deepseek-v4-pro`, so Codewhale does not send the backend label or the Claude Code-specific `deepseek-v4-pro[1m]` selector. DeepSeek retired `deepseek-chat` and `deepseek-reasoner` on July 24, 2026; direct first-party routes migrate both to `deepseek-flash`, with omitted reasoning settings preserving their former non-thinking (`off`) and thinking (`high`) intent. DeepSeek has also retired the `deepseek-v4-flash` and `deepseek-v4-flash-vision-exp` models: it still accepts both names, serves them with V4.1 Flash, and bills them at the `deepseek-flash` price, which Codewhale applies to turns from 2026-09-10 04:00 UTC. The `flash`, `deepseek-v4flash`, `flash-vision`, and `deepseek-v4flashvisionexp` shorthands select `deepseek-flash`. Explicit `reasoning_effort` wins, and provider-owned ids on Wanjie Ark, aggregators, self-hosted runtimes, and custom endpoints are not globally rewritten. SiliconFlow retains its own mapping: `deepseek-reasoner` and `deepseek-r1` select its Pro model while `deepseek-chat` and `deepseek-v3` select Flash. Provider-specific mappings translate `deepseek-v4-pro` / `deepseek-v4-flash` to each provider's model ID where supported. OpenRouter also recognizes recent large IDs such as `arcee-ai/trinity-large-thinking`, `minimax/minimax-m3`, `minimax/minimax-m2.7`, `xiaomi/mimo-v2.5-pro`, `qwen/qwen3.6-flash`, `qwen/qwen3.6-35b-a3b`, `qwen/qwen3.6-max-preview`, `qwen/qwen3.6-27b`, `qwen/qwen3.6-plus`, `qwen/qwen3.7-max`, `google/gemma-4-31b-it`, `moonshotai/kimi-k2.7-code`, `moonshotai/kimi-k2.6`, `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free`, and `nvidia/nemotron-3-ultra-550b-a55b`; direct Arcee uses bare IDs such as `trinity-large-thinking` and `trinity-large-preview`; direct Moonshot recognizes `kimi-k3`, `kimi-k2.7-code`, and `kimi-k2.6`, plus the K3.1 spellings `kimi-k3.1-pro` and `kimi-k3.1-pro-highspeed`. The exact Kimi Code endpoint recognizes bare `k3` for K3 and `kimi-for-coding` for K2.7, plus the K3.1 membership spellings `k3.1-pro` and `k3.1-pro-highspeed`; those membership IDs are distinct from the direct Moonshot IDs and are never rewritten across routes. Direct MiniMax recognizes `MiniMax-M3` and the documented M2.x chat model IDs; direct Z.ai recognizes `GLM-5.3` (the default), `GLM-5.2`, `GLM-5.1`, and `GLM-5-Turbo`, and OpenRouter recognizes the matching `z-ai/glm-5.1`, `z-ai/glm-5.2`, `z-ai/glm-5.3`, and `z-ai/glm-5-turbo` IDs — `GLM-5.3` has been live on the Z.ai Coding Plan since 2026-08-13; it inherits its catalog metadata from `GLM-5.2` until Z.ai publishes distinct 5.3 numbers and carries no price, and an explicit `GLM-5.2` selection keeps its own id; direct Sakana recognizes `fugu` and `fugu-ultra-20260615`; direct Xiaomi MiMo recognizes chat IDs `mimo-v2.6-pro`, `mimo-v2.6-flash`, and `mimo-v2.5-pro-ultraspeed` (the retired `mimo-v2.5-pro` and `mimo-v2.5` are sent as `mimo-v2.6-pro` and `mimo-v2.6-flash`), while TTS IDs are selected through `codewhale speech` / `tts`. Per-provider model ID policies (`catalog`, `strict`, `roster`, `verbatim`), stripped prefixes, aliases, vendor `wire_slugs`, and the rule that any non-`roster` provider with a custom `base_url` preserves explicit model IDs verbatim are owned by `resolve_model` and documented in [`MODELS_AND_PROVIDERS.md`](MODELS_AND_PROVIDERS.md). Use `/models` or `codewhale models` to discover live IDs from your configured endpoint. `CODEWHALE_MODEL` overrides this for a single process; `DEEPSEEK_MODEL` is the legacy alias.
- TelecomJS uses `deepseek-v4-pro` only as a conservative pre-refresh fallback. Once its key-scoped `/models` catalog is available, the picker uses those live rows; Codewhale omits unsupported reasoning request fields on this route.
- `reasoning_effort` (string, optional): `auto`, `off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `ultra` (`ultracode` is an alias of `ultra`), or `max`; defaults to the configured UI tier. DeepSeek Platform receives top-level `thinking` / `reasoning_effort` fields. Ollama Cloud's OpenAI-compatible Chat Completions route preserves its documented `none` / `low` / `medium` / `high` / `max` ladder (`off` is sent as `none`; `xhigh` and `ultracode` normalize to `max`). Direct xAI `grok-4.7` and `grok-4.6` on exact `https://api.x.ai/v1` receive top-level `reasoning_effort = "low" | "medium" | "high" | "xhigh"` (the ladder comes from the bundled catalog row; `grok-4.5` maps `xhigh` to `high`, and rows without a documented effort such as `grok-4.3` get no field); Grok reasoning cannot be disabled, so `off` normalizes to `high`, `max`/`ultracode` to `xhigh`, and `auto` leaves the field omitted so xAI's documented default `high` applies. A custom xAI-compatible `base_url` does not inherit that dialect. Direct Moonshot `kimi-k3` on exact `https://api.moonshot.ai/v1` is always-thinking and receives only top-level `reasoning_effort = "low" | "high" | "max"`; `off` normalizes to `low`, and `medium` to `high`. Kimi Code membership `k3` on exact `https://api.kimi.com/coding/v1` instead receives nested `thinking.effort`, and its `off` setting also normalizes to enabled `low`. The K3.1 family inherits both dialects verbatim — direct `kimi-k3.1-pro[-highspeed]` takes the top-level ladder and membership `k3.1-pro[-highspeed]` the nested one, on either membership host — with the K3.1 `off` normalization documented by the vendor (disabled-thinking requests are refused for the family). Normal dispatched `auto` uses Codewhale's auto-reasoning selector and sends a concrete route-normalized tier; only an omitted reasoning setting leaves the provider default in control. Neighboring gateways and model/endpoint combinations retain the generic Moonshot contract. OpenAI Codex normalizes stale `off` to `low` and sends `max` / `ultracode` as Responses `xhigh`. Z.ai receives documented `thinking` controls and treats enabled thinking as the GLM coding high/max lane. NVIDIA NIM receives equivalent settings through `chat_template_kwargs`.
- `verbosity` (string, optional): `normal` or `concise`. `normal` keeps the
  default conversational prompt. `concise` appends a prompt discipline block
  for direct, low-chatter output; CLI noninteractive commands (`exec` and
  `eval`) default to `concise` unless config/env/CLI overrides it.
  Override per process with `CODEWHALE_VERBOSITY` or the legacy
  `DEEPSEEK_VERBOSITY` alias.
- `telemetry` (bool, optional): usage counting, **`true` by default**. Each report
  carries a random install id that is replaced every 90 days.
  Notice version `6` names Codewhale
  and describes the opt-out policy; no acceptance is invented for a default
  user. Existing explicit declines remain off. An explicit `false` here is the
  durable *opt-out*: it deletes the random install id, truncates buffered and
  dry-run events, and leaves a tombstone reasserted while the setting is false.
  It is a floor: `--telemetry true` and `CODEWHALE_TELEMETRY=1` lose to it.
  `false` in the managed config, or in the profile Codewhale starts with, turns
  counting off for those runs without deleting anything.
  Use `/settings` or `codewhale config set telemetry true` to turn counting
  back on explicitly for new sessions through the existing privacy transition. `CODEWHALE_TELEMETRY`
  (legacy alias `DEEPSEEK_TELEMETRY`) and `--telemetry false` provide a run-scoped
  kill switch that stops collection and delivery without erasing the owner's
  state. A repo-local `.codewhale/config.toml` cannot set this preference.
  `codewhale config telemetry` shows the disclosure; `codewhale config get
  telemetry` reports preference and privacy status. Full schema and opt-out
  behavior: [`TELEMETRY.md`](TELEMETRY.md).
- `telemetry_endpoint` (string, optional): where batches are POSTed. Leaving it
  unset selects the shipped default,
  **`https://telemetry.codewhale.net/v1/telemetry`** — the first-party ingest
  service described in [`TELEMETRY.md`](TELEMETRY.md), whose source is in
  `telemetry-ingest/`. This key decides only *where* a permitted session sends;
  it cannot override an opt-out. Setting it
  to the **empty string** is how you stay enabled and contact nobody: each batch
  is then written to `$CODEWHALE_HOME/telemetry/dryrun.jsonl` and no HTTP client
  is constructed at all, so you can read exactly what would have been sent. Any
  other value replaces the default outright. `https://` is required; plain
  `http://` is accepted only for literal loopback IPs, and there is no environment
  variable that overrides that refusal. A rejected endpoint turns telemetry off
  for the run rather than falling back to plaintext or to the default. Override
  per process with `CODEWHALE_TELEMETRY_ENDPOINT` (legacy alias
  `DEEPSEEK_TELEMETRY_ENDPOINT`), where an empty value means the same "contact
  nobody". A repo-local `.codewhale/config.toml` cannot set it.
- `telemetry_cohort` (string, optional): set to `internal` on a staff machine so
  its usage counts are reported under the `internal` run class and never as
  customer usage. No other value is recognised. Override per process with
  `CODEWHALE_TELEMETRY_COHORT=internal`. A repo-local `.codewhale/config.toml`
  and a workspace `.env` cannot set it.
- `allow_shell` (bool, optional): in interactive TUI Agent sessions, omitting
  this keeps shell tools available with approval prompts; setting it to `false`
  hides shell tools. Headless, durable-task, and other noninteractive profiles
  keep the conservative omitted-field default and require `allow_shell = true`
  to expose shell. Plan mode always hides shell; Full Access enables shell and
  auto-approval.
- `approval_policy` (string, optional): `on-request`, `untrusted`, `accept-edits`, or `never`. Runtime `approval_mode` editing in `/config` also accepts `on-request` and `untrusted` aliases. A project file may set only a value that tightens the user's posture; the order from loosest is `auto`, `accept-edits`, `on-request`, `never`.
- `[approval] default_selection` (string, optional): which control the
  terminal approval bar highlights when it first appears — `allow_once`
  (default) or `deny`. Enter commits the highlighted control, which is tagged
  `[Enter]`, so by default Enter allows the one action shown, once; `n` denies
  and `Esc` refuses the action and stops the turn. An Enter that would allow
  is ignored, with a notice saying so, for the first three quarters of a
  second after the bar becomes the prompt in front and straight after another
  Enter or typed characters, so an Enter in flight, held or pasted does not
  approve. The letter keys (`y`, `a`, `1`) are not delayed. Set `deny` to make Enter refuse the call instead
  (the earlier default, #5293); `y` still allows once. It moves the
  highlight only: which calls are prompted for is still `approval_policy`
  plus the rules in `permissions.toml`. The sandbox elevation prompt is not
  affected and still starts on the option that skips the call.

  ```toml
  [approval]
  default_selection = "deny"
  ```
- `[approval] timeout_seconds` (integer, optional): bound how long an
  approval may wait — the TUI card and the Runtime API approvals the desktop
  app and web use alike. When the window elapses the call is refused
  (fail-closed) and recorded as a timeout, not as the operator's denial.
  Omitted or `0` waits indefinitely, which is the default everywhere: no
  approval is ever denied on your behalf unless you set this. Values above
  24h clamp with a warning (#6101).

  ```toml
  [approval]
  timeout_seconds = 300
  ```
- `sandbox_mode` (string, optional): `read-only`, `workspace-write`, `danger-full-access`, `external-sandbox`.
  The value can only narrow the sandbox the permission mode picks (Full
  Access: no wrapper; Ask, Accept Edits and Auto-Review: `workspace-write`; Plan:
  `read-only`), so `danger-full-access` and `external-sandbox` take effect
  only in Full Access (`yolo`).
  Platform support is not identical. macOS uses Seatbelt when its runtime
  probe succeeds. Linux uses bubblewrap by default whenever `/usr/bin/bwrap`
  is installed and a probe proves it can confine a child; `prefer_bwrap =
  false` opts out and reports no OS command sandbox. If an installed
  launcher fails that probe, a `workspace-write` posture refuses the command
  instead of running it unwrapped; the refusal names the launcher's
  diagnostic. `read-only` keeps its existing rule: arbitrary commands require
  native enforcement, while the separately hardened allowlisted argv may run
  without it. Windows does not currently advertise an OS sandbox; its planned helper contract starts
  with process-tree containment only and must not be described as read-only
  filesystem isolation, workspace-write enforcement, network blocking,
  registry isolation, or AppContainer isolation until those are implemented.
- The cross-layer relationship between mode admission, hooks, registered tool
  requirements, typed rules, auto-review, repo law, human approval, and the
  execution sandbox is defined in
  [Authorization order](AUTHORIZATION_ORDER.md).
- **Read deny-list.** Every sandbox posture (`read-only` included) grants
  read access to the whole filesystem; the postures differ in what they may
  *write* and whether they may reach the network. The read deny-list narrows
  that, in two scopes. Codewhale's own read-side tools (`read_file`, `list_dir`,
  `file_search`, `grep_files`, `read_media`, `image_ocr`, `pandoc`,
  `validate_data`, `verify`, `review`, `rlm_open` and the read in `fim_edit`)
  refuse every listed path; `write_file`, `edit_file` and `apply_patch` do not
  check it. A sandboxed shell
  command refuses only the *key material and other-principal* entries: SSH and
  GPG keys, `/etc/shadow`, `/etc/sudoers`, system and login keychains, browser
  profiles, other agents' credential stores, Codewhale's own secret stores,
  runtime daemon sockets, and anything in `sandbox_denied_read_paths`. Full
  Access with its default `danger-full-access` sandbox (not a narrower configured
  `sandbox_mode`), `external-sandbox` and a missing wrapper run
  shell commands without the local sandbox wrapper, so the read deny-list does
  not stop shell reads there. A tool's own auth
  config is refused to the model but stays readable to the tool: `gh` cannot
  start without `~/.config/gh/hosts.yml`, so denying it to the process would
  disable the CLI without keeping its token out of reach.
  - `sandbox_read_denylist_defaults` (bool, default `true`): apply the built-in
    credential-store set — `~/.ssh`, `~/.gnupg`, cloud credential directories
    (`~/.aws`, `~/.config/gcloud`, `~/.azure`, `~/.kube`, …), `~/.netrc`,
    `~/.npmrc`, `~/.git-credentials`, `~/.claude/.credentials.json`,
    `~/.grok/auth.json`, `~/.dsh/.credentials.yaml`, macOS keychains, browser
    profiles, Codewhale's own secret stores, and `.env` files (but not
    `.env.example` and friends). Files named in a configured
    `[providers.<name>.external_credentials]` grant are always denied to agent
    tools and cannot be exempted. Ordinary source, `Cargo.toml`, `~/.gitconfig`,
    `~/.cargo`, and `~/.npm` stay readable so builds and tests still work. Set
    `false` to restore the pre-0.9.12 full-disk-read behavior.
  - `sandbox_denied_read_paths` (list of paths): additional denied subpaths.
    `~` expands. These can never be exempted.
  - `sandbox_read_denylist_exempt` (list of paths): subtract a path from the
    *built-in defaults* when a project genuinely needs it. Deny wins over
    allow: this never reopens anything in `sandbox_denied_read_paths`.

    Exemption granularity is **whole-rule**, not per-file. An exempt path
    removes a built-in rule only when the rule's own path is at or below it,
    so exempting `~/.ssh/config` does nothing: the `~/.ssh` rule still denies
    it, because `~/.ssh` does not lie within `~/.ssh/config`. To reopen that
    one file you must exempt `~/.ssh` itself — which also reopens the private
    keys next to it. That is the documented tradeoff: there is no shipped way
    to narrow a built-in rule to "everything except one file"; copy what you
    need out of the denied tree instead. The one name-shaped rule, `.env`
    files, is exempted by *name* rather than by path: any exempt entry whose
    file name is exactly `.env` — bare `.env`, `~/.env`,
    `some/project/.env` — disables the entire `.env` filename rule, i.e.
    every `.env` and `.env.<name>` on disk rather than one project's.
    (`.env.example` and friends are never denied, so they need no exemption.)

  Enforced at two points, with different reach. Codewhale's own in-process
  tools, which the OS sandbox never wraps, refuse every rule — `read_file` /
  `read` / `read_media` for contents, `list_dir` / `file_search` for
  *enumeration* (listing a denied directory, or searching one, is refused just
  as Seatbelt blocks its readdir; a name search rooted above a denied tree
  skips entries inside it). Sandboxed shell commands (Seatbelt last-match-wins
  `deny file-read*` rules; bubblewrap masks each path) refuse only the
  key-material and other-principal rules, so an authenticated CLI can still
  read its own config. A refused read is always an explicit error, never an
  empty result, and the error names the path as the caller spelled it rather
  than a symlink target's real location.

  **This is defense-in-depth, not a security boundary.** Workspace `read` /
  `read_file` operations traverse each path component without following
  symlinks, verify the opened file descriptor's resolved path before reading
  (for outside-workspace reads as well), and feed PDF/OCR extraction from those
  verified bytes without reopening by name. Still, it does not stop a hardlink
  to a denied file outside workspace-confined opens or in sandboxed shell
  commands, a secret already copied into the workspace, an indirect read
  (`ssh-agent`, `security find-generic-password`, `aws sts …`), reads under
  `danger-full-access` shell commands, reads by MCP servers or other unwrapped
  child processes, or exfiltration of anything that *was* read. Keep
  least-privilege credentials and short-lived tokens doing the real work.
- `permissions.toml` (sibling file, optional): typed permission rule records
  loaded next to `config.toml`, for example `~/.codewhale/permissions.toml`.
  This active user file is the only permission-rule source today; project
  config overlays do not load a project-local `permissions.toml`. A rule's
  optional `workspace` field is its repository scope, not a second source.
  Manually authored `[[rules]]` entries accept `tool`, optional `command` or
  `path`, optional absolute `workspace`, optional `command_exact = true`, and
  optional `action = "deny" | "ask" | "allow"`; omitted `action` defaults to
  `"ask"`. File-tool rules must use the tool names `read_file`, `write_file`,
  and `edit_file`; a rule written with `write` or `edit` matches nothing today.
  `workspace` limits a rule to that repository, while
  `command_exact = true` changes a command rule from the historical
  arity-aware prefix match to a complete-command match. `deny` blocks matching
  invocations before mode-based
  approval handling, `allow` skips approval for matching invocations, and
  `ask` forces approval only in modes that can prompt. In Auto-Review, broad
  typed `allow` rules (`exec_shell`/`bash` without a command, globs such as
  `*`, `python*`, or `npm run *`, bare script/package runner prefixes such as
  `python`, `node`, `npm run`, or `cargo run`, `agent`/`subagent`/`spawn_agent`,
  `*`, and write/edit/patch file rules without `path`) are paused without
  changing `permissions.toml` and resume when leaving Auto-Review; entering
  Auto-Review displays a one-line note when broad allow rules are paused.
  Narrow typed `allow` rules (statically expanded, unwrapped `exec_shell`/`bash`
  calls whose extra operands have no flags, or exact non-agent non-plugin
  tools with explicit `path` for file tools) skip the Auto-Review reviewer when
  no safety floor, soft rule, hook hold, plugin hold, or
  `auto_review.review_all_shell` applies. Outside the TUI
  auto-approve path, a matching `ask` rule under `approval_policy = "never"`
  is rejected because no prompt can be shown. In Full Access / auto-approval sessions,
  `ask` rules do not downgrade the session into prompting or blocking; explicit
  `deny` rules still block according to the current execution-policy logic.

  Command `deny` rules match statically parsed command lines (including common
  shell, wrapper, and launcher invocations), failing closed when a command word
  cannot be resolved until run time. They do not inspect script files, inline
  interpreter payloads (`python -c`, `perl -e`), renamed binaries, alternative
  commands with the same effect, or execution inside remote hosts or container
  images beyond what is spelled on the local command line. Use the execution
  sandbox as the real containment control. Command `ask` rules match the same
  parsed command lines, so a full path, quoting, a wrapper or a chain does not
  skip the prompt, and a command word that cannot be resolved until run time
  asks while an `ask` command rule applies. `allow` rules still match only the
  command as written.

  In a supported approval card, press `S` to allow the request once and append
  exact `action = "ask"` rules to this file. For eligible safe requests, choose
  **Always allow this exact rule in this repo** (shortcut `P`) to append an
  `action = "allow"` rule with the current absolute `workspace` scope.
  Remembered shell grants set `command_exact = true`, so later commands with
  extra arguments do not inherit the grant. File and patch grants retain the
  exact workspace-relative paths produced by the existing validation path.
  Supported saves are intentionally narrow:
  `exec_shell` stores the exact approved command string; `write_file` and
  `edit_file` store the exact workspace-relative file path; `apply_patch`
  stores one exact workspace-relative `path` rule per validated touched file
  from apply-patch preflight. Existing exec command matching remains
  arity-aware for manually authored prefix rules; approval-card allow grants
  use complete-command matching. File paths are normalized to the same
  workspace-relative form used by runtime matching.

  `read_file` rules can still be authored manually when you want `read_file`
  calls on one exact path to ask, allow, or deny, but the approval UI does not
  save `read_file` rules. Rules are matched by tool name first and by exact
  path second (not a folder), so a `path` rule covers only the single tool it
  names. Shell calls and MCP calls carry no path, so a `path` rule never
  matches either (including a `tool = "bash"` rule that sets `path`), and a
  `deny` rule with `tool = "*"` never matches. To block an MCP tool, use a
  `deny` rule on its exact tool name with no `path`, or list it in
  `disabled_tools` on the server.

  A `path` rule looks at the path as the call spells it and at the file that
  path leads to. `deny` and `ask` rules match either one, so a link or another
  letter case on a case-insensitive disk does not avoid them; a path that cannot
  be resolved, such as a link loop, matches them too. On macOS and Linux, a rule
  that names one exact file also matches a hard link to that file. An `allow`
  rule holds only when the file reached is the one the rule names. A call
  through a link inside the workspace needs an `allow` rule for the real file,
  and approval cards do not offer to remember such a call.

  Commands classified as requiring approval or
  dangerous, critical approval cards, and repo-law prompts cannot save allow
  grants and continue to require review.

  `/permissions` (or `/permissions list`) is the narrow rule-management
  surface. It lists each numbered rule with the active user-file source, its
  exact effective matcher (tool-wide, command prefix, exact command, or exact
  normalized path), global or repository scope, and whether that scope
  applies in the current workspace. `/config ask-rules` remains a compatibility
  entry to the same list.

  Deletion is review-gated: `/permissions remove <number>` only previews the
  selected rule and prints a confirmation command. That command carries an
  opaque token bound to the exact file bytes and rule index; if another writer
  changes `permissions.toml`, confirmation fails instead of deleting a rule
  that moved into the old position. Confirmed removal and approval-card appends
  share the adjacent `permissions.toml.lock`, preserve unrelated TOML comments
  and formatting, and atomically replace the file. The running TUI reloads the
  user ruleset without clearing session-only approvals. The Runtime API
  exposes the same list, token-bound removal and repo-scoped allow save for
  the desktop app ([Runtime API](RUNTIME_API.md), "Permission rules and
  grants").

  This editor intentionally does not create or rewrite rules, persist deny
  choices from approval cards, expand globs, or create broad
  directory/recursive rules. Author those supported exact/prefix records
  manually when needed.
- `[[hotbar]]` (array of tables, optional): user-owned 1-8 slot bindings for
  the TUI hotbar. Each entry has `slot`, `action`, and optional `label`.
  The Hotbar is hidden by default (#3807): omitting `hotbar` and setting
  `hotbar = []` both mean no hotbar. `/hotbar on` writes the eight default
  slots (`slash.workflow`, `slash.goal`, `slash.auto`, `mode.plan`,
  `mode.agent`, `reasoning.cycle`, `palette.open`, `sidebar.toggle`) as explicit
  `[[hotbar]]` tables. When one or more `[[hotbar]]` tables are present, that
  list is the whole bar; missing slots stay empty. Invalid slots outside `1..=8` are skipped with a warning, duplicate
  slots use the later entry, and unknown action IDs are kept so the UI can show
  a disabled/unknown cell instead of silently deleting user config. Trusted
  user config, profiles, and managed config replace the whole list; project
  overlays cannot change hotbar bindings. Setup or wizard flows that persist
  hotbar bindings write this same schema to the resolved `~/.codewhale/config.toml`
  path.

  ```toml
  [[hotbar]]
  slot = 1
  action = "mode.plan"
  label = "Plan"

  [[hotbar]]
  slot = 2
  action = "session.compact"
  ```
- `[auto_review]` (table, optional): tool-call review policy — a deterministic floor plus a model guardian tier.
  This layer sits on top of the existing permission posture; it can hold or block a
  tool call, but it is not an auto-push, auto-merge, or hosted review service.
  `auto_review.reviewer_model` (string, optional; also settable live or saved
  with `/config auto_review.reviewer_model <model|default> [--save]`) selects the
  model for guardian reviews on your active provider route; when unset,
  Codewhale selects a capable catalog model on that provider route (or falls
  back to the active session model) without crossing providers or accounts.
  `[auto_review.decision]` (table, optional; user and managed config only)
  switches the guardian to a System One decision API on its own route. It
  requires `provider` (`"openrouter"` or `"typesafe"` for a compatible
  endpoint) and `model`; optional `base_url` overrides the endpoint,
  `api_key_env` names an environment variable holding its own API key,
  `min_confidence` (default 0.75) is the answer confidence floor, and
  `timeout_secs` (default 90, max 300) bounds the single request. The text
  reviewer stays the default. The review document is sent as `state` with
  typed `decision`, `risk_level`, `uncertain`, and `outside_request` questions;
  missing, malformed, abstained, low-confidence, or failed answers fail closed
  as review failures, and uncertainty or high or critical risk requires manual
  review. Audit events and receipts then also carry `confidence`, `usage`, and
  `provider_cost_usd`.
  `auto_review.environment` (array of strings, optional; user and managed config
  only) lists trusted environment context lines (such as trusted remotes,
  accounts, hosts, or buckets) passed in the guardian's `environment` field to
  judge pushes and outbound network requests in context. Entries cannot be
  blank or contain control characters, and project `.codewhale/config.toml`
  files cannot set or alter `[auto_review]` or `auto_review.environment` (a
  project-scope `[auto_review]` table is ignored with a warning).
  Block rules are checked first, then the built-in safety floor, then named
  soft rules in Auto-Review (`force-push`, `git-tag`, `deploy-branch`,
  `git-discard`, `infra-destroy`, `ci-or-pr-bypass`, `print-credentials`,
  `secret-commit`, and `deploy-wrapper`) and instruction-file writes, then allow
  rules. In Ask and Accept Edits, a safety hold opens approval that no session grant or allow
  rule can answer; in Auto-Review or a non-interactive `never` posture it
  fails closed as a hard block. Full Access skips the built-in floor. In
  Auto-Review, package and release publishing (`npm publish`, `cargo publish`,
  `gh release`, and release tools), destructive unattended work, and
  detected credential uploads or hidden Unicode remain on the deterministic
  safety floor; repository-remote `git push` calls are judged by the guardian
  against your request and `auto_review.environment` when `owner_present` is
  true, and are hard-blocked on unattended turns (`!owner_present`). Soft rules
  hold common shell and git forms before `allow` rules, carry the rule name in
  block reasons and receipts, and require a specific person request rather than
  broad authorization. Outside Full Access, hidden Unicode checks also refuse
  shell commands or shell input containing invisible or bidirectional control
  characters, naming the code point and its position.

  ```toml
  [auto_review]
  reviewer_model = "claude-sonnet-4-6" # optional; stays on your active provider route
  environment = [
    "trusted git remote: github.com/org/repo",
    "trusted staging API: https://staging.example.internal",
  ]

  # Opt-in decision-model guardian; replaces reviewer_model when present.
  # [auto_review.decision]
  # provider = "typesafe"          # openrouter | typesafe (compatible endpoint)
  # model = "jev-latest"
  # base_url = "https://api.typesafe.ai/v1"
  # api_key_env = "AUTO_REVIEW_DECISION_KEY"
  # min_confidence = 0.75
  # timeout_secs = 90

  [[auto_review.allow]]
  id = "read-only-inspection"
  action_kind = "read"
  reason = "Read-only inspection is safe to run automatically."

  [[auto_review.block]]
  id = "no-release-publish"
  action_kind = "publish"
  reason = "Release and publish actions require maintainer review."
  ```

  Rule matchers are exact `tool` and/or `action_kind`. At least one matcher is
  required. `action_kind` accepts the six decision-relevant kinds `read`,
  `write`, `shell`, `external`, `publish`, and `destructive`. Invalid names
  fail config validation instead of silently broadening into another policy
  class. In Auto-Review, broad `[[auto_review.allow]]` rules whose
  `action_kind` normalizes to `shell`, `external`, `write`, `destructive`, or
  `publish` (without a specific non-shell/non-agent tool) or whose `tool`
  matches `exec_shell`, `bash`, `agent`, or `*` are omitted with a warning while
  specific non-shell/non-agent tool allow rules remain active. Set
  `auto_review.review_all_shell = true` (user and managed config only; ignored
  in `.codewhale/config.toml`) to send every shell command — including benign
  reads and narrow-allowed shell commands — to the Auto-Review reviewer after
  deterministic safety-floor, block, soft-rule, and plugin checks. In block
  rules, the old names remain conservative compatibility
  aliases: `network`, `git`, `mcp_action`, `browser`, and `unknown` map to
  `external`; `secret` maps to `destructive`; and `mcp_read` maps to `read`.
  Retired narrow kinds in allow rules fail validation rather than widening to
  a broader class. The retired `text_contains` matcher likewise fails
  validation instead of silently broadening an old intent-dependent rule.
  Fallback holds in Auto-Review escalate to one stateless guardian request
  within a 64 KiB context budget. The request passes untrusted-evidence JSON
  fields containing the session-recorded typed owner composer prompts (newest
  first), any approved plan text, earlier redacted non-read actions from the
  same turn, session-start pinned user-level and repository-level instructions
  with SHA-256 hashes (never re-read mid-session), deterministic observations,
  and the exact held call (preserving `description`). Tool outputs, assistant
  prose, attached `@`-file contents, skill bodies, and non-owner or generated
  prompts (tasks, automations, `send_later`, goal continuations, subagent
  briefs, reviews, and chat relays) are excluded from `person_messages`. High or
  critical risk cannot auto-run even if the model says allow. An oversized
  current request or exact held call returns unavailable (failing closed)
  rather than being truncated. Exactly one reviewer request is made;
  incomplete or malformed output, timeout, cancellation, provider failure, or an
  empty rationale all fail closed. The deterministic floor is never
  model-reviewed, and headless adapters use the deterministic-only tier. The
  pinned Codex, Kimi, and DeepSeek source boundaries are linked from
  [Permission Posture](MODES.md#permission-posture). Reviewer outcomes emit
  `tool.auto_review` audit events with `gate = "guardian"` and `reviewer_model`,
  and transcript receipts show the resolved reviewer model. A decision-model
  guardian adds `reviewer_kind = "decision"`, `confidence`, `usage`, and
  `provider_cost_usd` to the audit event and shows its confidence and usage in
  the receipt.

  Auto-review decisions emit `tool.auto_review` audit events with
  `gate = "deterministic"` when tool
  audit logging is enabled. Future PreToolUse/PostToolUse hooks can add
  observer input around this layer, but the configured auto-review policy is
  evaluated before a tool call is allowed to proceed.
  Set `disabled = true` under `[auto_review]` in managed config to turn
  Auto-Review off: `Shift+Tab` skips Auto-Review, and `--permission-mode auto-review`,
  `/auto`, and `approval_policy = "auto"` are refused. A managed `[auto_review]`
  table replaces the user's whole `[auto_review]` table rather than merging keys.
- `managed_config_path` (string, optional): managed config file loaded after user/env config. `CODEWHALE_MANAGED_CONFIG_PATH` outranks it. A named file that is missing or unreadable is a load error, and it cannot replace an existing file at the default managed path.
- `requirements_path` (string, optional): requirements file used to enforce allowed approval/sandbox values.
- `max_subagents` (int, optional): defaults to `64` and is clamped to `1..=128`.
- `subagents.*` (optional compatibility table): manual per-role model pins
  for direct and Workflow `agent` starts. An explicit saved profile wins,
  then a manual role pin, then a unique saved role pin. Conflicting tool
  `model` or `model_strength` choices are refused before admission. Unpinned
  roles allow task model/strength choices before inherited defaults.
  `[subagents.roles.<role>] model = "provider/model"` folds into the existing override
  map and wins over `[subagents.models]`, then the convenience keys. Structured
  canonical role keys win over legacy aliases. Only this structured syntax
  separates the explicit provider from the model suffix; unknown providers
  fail before admission. Bare structured model ids inherit the active provider.
  Legacy scalar/map values preserve namespaced provider-owned ids unchanged.
  Supported convenience keys are
  `default_model`, `worker_model`, `scout_model`, `planner_model`,
  `reviewer_model`, `custom_model`, `max_concurrent`, `max_admitted`,
  `launch_concurrency`, `api_timeout_secs`, and `heartbeat_timeout_secs`. The
  legacy keys `explorer_model`, `awaiter_model`, and `review_model` remain
  accepted as aliases. The `[subagents] max_concurrent` value overrides
  top-level `max_subagents` and is also clamped to `1..=128`. `[subagents]
  max_admitted` (aliases: `max_total`, `admission_limit`) is the bounded total
  of queued plus running sub-agents; it defaults to `1024`
  (`MAX_SUBAGENT_ADMISSION`, `crates/runtime/src/config/subagent_limits.rs:21`,
  applied at `crates/runtime/src/config.rs`) so high-fanout turns can queue and drain while
  runtime launch pressure remains bounded, and is clamped to
  `max_concurrent..=1024`. `[subagents]
  launch_concurrency` sets how many direct children start at once before the
  rest queue for a launch slot; it defaults to the resolved `max_subagents` cap
  and is clamped to `1..=max_subagents` (the deprecated
  `interactive_max_launch` key is accepted as an alias, with the new key
  winning when both are set). `[subagents] api_timeout_secs`
  controls the per-step API timeout for sub-agent model calls and is clamped to
  `1..=3600`, with `0` or unset preserving the 600 second default. Active time
  accumulates across HTTP attempts within one stream open. Admitted retry
  waits use their own recovery budget. A timeout after possible dispatch
  interrupts with a preserved checkpoint and unknown
  outcome. Only a transient connection timeout proven to precede dispatch uses
  exponential backoff, up to 5 retries.
  `[subagents] heartbeat_timeout_secs` controls stale running agent cleanup,
  defaults to `300`, and is clamped to `30..=3600` while staying above the
  resolved API timeout. `[subagents.providers.<provider>]` accepts the same
  fanout, depth, and timeout knobs (`enabled`, `max_concurrent`,
  `max_admitted`, `launch_concurrency`, `max_depth`, `api_timeout_secs`,
  `heartbeat_timeout_secs`) and inherits the global
  `[subagents]` value for any key you omit. Provider keys accept canonical
  names such as `deepseek`, `zai`, `openrouter`, `anthropic`, plus convenience
  aliases such as `glm` for Z.ai and `deepseek_api` for direct DeepSeek:

  ```toml
  [subagents]
  max_concurrent = 20
  launch_concurrency = 20
  max_admitted = 200
  max_depth = 6

  [subagents.providers.deepseek]
  max_concurrent = 20
  launch_concurrency = 20
  max_admitted = 200

  [subagents.providers.glm]
  max_concurrent = 4
  launch_concurrency = 3
  max_admitted = 12
  max_depth = 2

  [subagents.providers.openrouter]
  max_concurrent = 5
  launch_concurrency = 3
  max_admitted = 20
  ```

  `/config subagents status` prints both global values and the active
  provider's resolved profile so rate-limit tuning is visible in the TUI.
  `[subagents.models]` accepts lower-case Fleet role keys such as `worker`,
  `scout`, `planner`, `reviewer`, `builder`, and `verifier`; legacy type keys
  remain accepted as compatibility aliases. Values are validated
  against the active provider at spawn time; direct DeepSeek requires DeepSeek
  IDs, while OpenAI-compatible/custom provider routes pass explicit model IDs
  through to that provider. To route a child to a different provider than the
  parent session, save a Fleet/AgentProfile with explicit `provider` and
  `model` fields (including user-named custom providers such as `lm-studio`)
  and call `agent(profile: "...")`; see [SUBAGENTS.md](SUBAGENTS.md).
- `skills_dir` (string, optional): defaults to `~/.codewhale/skills` (each skill is
  a directory containing `SKILL.md`). After workspace trust, project skills
  take precedence, with `.codewhale/skills` ahead of compatible roots such as
  `.agents/skills`. Flat `./skills` requires explicit opt-in below. The runtime
  also discovers global agentskills.io-compatible `~/.agents/skills` and the
  broader Claude-ecosystem
  `~/.claude/skills`. With the default bundle policy and no `skills_dir`
  override, first launch installs six starter skills in `skills/.system/`.
  Optional workflow and document packs are available from the marketplace. Only
  Codewhale-owned roots (`<workspace>/.codewhale/skills` and
  `~/.codewhale/skills`) are writable install/import targets; compatible harness
  roots stay read-only. Bare `/skills` opens Plugins → Skills (owned-only,
  zero network); `/skills manage` opens the manager. See [SKILLS.md](SKILLS.md)
  for the manager, audit statuses, provenance markers, and mutation rules, and
  [CLAUDE_PLUGIN_COMPAT.md](CLAUDE_PLUGIN_COMPAT.md) for the supported boundary
  between portable `SKILL.md` bundles and Claude Code plugin runtimes.
- `[skills.bundled].install` (`"auto"` default, `"all"`, `"none"`): controls bundle writes independently of discovery. `auto` keeps deletion-as-opt-out and disables installation when `skills_dir` is set. `all` repairs enabled missing skills into `$CODEWHALE_HOME/skills/.system` (normally `~/.codewhale/skills/.system`) even with a discovery override. `none` writes nothing and leaves the marker untouched. Modified and managed bodies are preserved in every mode. The six starters share one content fingerprint.
- `[skills.bundled].selected` / `disabled` / `explicit_only` (arrays of names, default `[]`): selection limits installation and discovery; empty selects the whole bundle. Disabled wins and reveals lower-root copies. Explicit-only retains user invocation while removing the shipped copy from the model index and model loading. Aliases share canonical policy. These settings affect recognized global bundle copies only and never delete files. Profile fields merge separately; `[]` clears an inherited list. `doctor` warns about unknown/ignored entries and `/skills inspect` reports per-path reasons. See [bundled skills](SKILLS.md#bundled-skills).
- `[skills].listing_max_description_chars` (integer, default `120`, range `1..=40000`): description cap for the once-per-session `<codewhale:runtime_event kind="skills_context">` catalog (and `/context` / `doctor --context-json` preview), the description warning in `/skills inspect`, and the descriptions in the `load_skill` list. Unknown `[skills]` keys are rejected.
- `[skills].listing_budget_fraction` (finite number, default `0.002`, greater than `0` and at most `1`): share of the route window for the bounded 3-tier `<codewhale:runtime_event kind="skills_context">` listing, estimated at four characters per token and clamped to `2400..=40000` characters. When the key is unset, the listing grows past that share, up to 40,000 characters, until every skill keeps at least 40 characters of its description (or all of a shorter one); a value you set, including `0.002`, is applied exactly. Installed skills (trusted project roots, `~/.codewhale/skills`, enabled plugins with descriptions, and compatible roots excluding Cursor/Claude vendor defaults under `/.cursor/` and `/.claude/`) are surfaced once per parent session in that history message — keeping the static system prompt cache-stable and re-injecting automatically after `/compact` — while sub-agents continue loading skills on demand through [`load_skill`](SKILLS.md#config-knobs). Explicit profile fields override inherited values independently.
- `[skills].always_load` (array of skill names, default `[]`): preloads the full body of each named skill into the session's `skills_context` message at session start (mirroring `[tools] always_load`). An unavailable or model-ineligible skill produces a status warning and the turn continues. A user-owned override keeps its own invocation policy. Preloaded bodies are capped at 64 KiB per skill and 128 KiB total, with a warning on truncation.
- Skill manifests may declare named tool and MCP dependencies in `agents/openai.yaml`. Explicit user mentions can activate enabled lazy servers already approved in MCP configuration, subject to the turn’s tool restrictions.
- `[skills].scan_codewhale_only` (bool, default `false`): when `true`, session
  skill discovery ignores cross-tool roots such as `.claude/skills`,
  `.opencode/skills`, `.cursor/skills`, and `~/.agents/skills`. Codewhale still
  scans `<workspace>/.codewhale/skills`, `~/.codewhale/skills`, and any explicit
  `skills_dir` override. The Skills Manager can still toggle a local compatible
  audit scan independently of this runtime knob — see [SKILLS.md](SKILLS.md).
- `[skills].flat_workspace_root` (bool, default `false`): opt in to the flat
  `<workspace>/skills` compatibility root after workspace trust. Without this
  opt-in it is an audit candidate only; an explicit `skills_dir` remains an
  alternative. `scan_codewhale_only = true` excludes the flat compatibility
  root regardless of this flag, unless it is the explicit `skills_dir`.
- `[skills].registry_url` / `[skills].max_install_size_bytes` (optional): used by
  `/skills --remote`, `/skills suggest <task>`, `/skills sync`, and `/skill
  install|update`. The default manager open path does not contact the registry.
- `[verifier].enabled` (bool, default `false`): enables automatic
  claim-of-done verifier preview once that runtime trigger is active. The
  manual `run_verifiers` tool is still available when this is false.
- `mcp_config_path` (string, optional): defaults to `~/.codewhale/mcp.json`;
  startup migration moves a legacy `~/.deepseek/mcp.json` into the canonical
  home. Custom paths must be absolute; a relative value falls back to the user-global
  path so changing the launch directory cannot silently change the MCP pool.
  It is visible in `/config` and can be changed from the TUI. The new path is
  used immediately by `/mcp`; run `/mcp reload` to rebuild the model-visible
  MCP tool pool without restarting the TUI. A headless runtime still needs a
  restart because its `ConfigReload` request does not refresh MCP connections.
- `[memory].enabled` (bool, optional): defaults to `false`. When `true`,
  the TUI loads the user memory file into a `<user_memory>` prompt block,
  enables `# foo` quick-capture in the composer, surfaces the `/memory`
  slash command, and registers the `remember` tool. The same toggle is
  available via `DEEPSEEK_MEMORY=on`.
- `memory_path` (string, optional): anchors the native memory store. The
  configured filename is **not** the file that is written. Under the Native
  backend (the only backend) the store is re-rooted to
  `<parent-of-memory_path>/memory/global/MEMORY.md` — so the default
  `~/.codewhale/memory.md` yields `~/.codewhale/memory/global/MEMORY.md`
  (plus workspace-scoped files and a rebuildable SQLite FTS5 index). See
  [`MEMORY.md`](MEMORY.md) for the full feature surface (`# foo` composer
  prefix, `/memory` slash command, `remember` tool, opt-in toggle).
- `snapshots.*` (optional): side-git workspace snapshots for file rollback:
  - `[snapshots].enabled` (bool, default `true`)
  - `[snapshots].max_age_days` (int, default `7`)
  - snapshots live under
    `~/.codewhale/snapshots/<project_hash>/<worktree_hash>/.git` (startup
    migration moves a legacy `~/.deepseek/snapshots` tree into the canonical
    root), and never use the workspace's own `.git` directory
- `sessions.compact_in_background` (bool, default `false`): compress archived
  sessions idle for seven days or more after each launch. No new file is
  started after one minute, and quitting stops the work.
  Older Codewhale versions cannot see compacted sessions. See
  [Session storage](#session-storage).
- `context.*` (optional):
  - `[context].project_pack` (bool, default `false`): include a deterministic
    project context pack (a large pretty-printed directory listing) in the
    stable prompt prefix (#4781). Useful for weak tool-calling models; the
    model can rebuild the same information with one `File` call.
  - The removed seam-manager keys (`enabled`, `verbatim_window_turns`,
    `l1_threshold`, `l2_threshold`, `l3_threshold`, `seam_model`) are
    ignored if an older config still carries them; they no longer load.
- `compaction.*` (optional, config.toml): how a compaction pass behaves once
  it fires. `auto_compact` / `auto_compact_threshold_percent` (settings.toml)
  still decide *when* it fires. Both keys are absent by default, and absent
  means the built-in behaviour, unchanged:
  - `[compaction].summary_instructions` (string, default empty): standing
    operator instructions appended to the summarizer prompt as a clearly
    delimited "Additional instructions from the operator" section on **every**
    pass, manual and automatic — the effort-free counterpart to a one-off
    `/compact <focus>`, which still composes after this text. Useful for
    "always list exact file paths and line numbers", "always restate open
    decisions and their trade-offs", "always write a TL;DR first". Truncated
    at 4 000 characters with a warning naming the key; whitespace-only reads
    as unset. The summarizer still runs with no system prompt and no tools —
    this suffix is the only operator-authored input it sees.
  - `[compaction].retained_user_message_tokens` (int, default `20000`, clamped
    to `2000`–`200000`; also accepted as `retained_user_message_max_tokens`):
    token budget for the recent plain user messages kept **verbatim** in the
    replacement history. Raising it keeps more of the user's own earlier
    messages instead of only whatever the lossy summary captured; the
    last-round survival contract still applies on top. The `/compact` receipt
    names the effective budget and whether operator instructions were applied,
    so you can tell the knob took effect.
  - `[compaction].strategy` (`"legacy"` or `"fold"`, default `"legacy"`,
    #7206): the replacement history layout. Unknown values warn and resolve
    to `"legacy"`. Fold is opt-in; with legacy (the default) no compaction
    behavior changes.
  - `[compaction].fold_trigger_percent` (int, default `45`, clamped
    `20`–`70`): share of the effective context window at which a fold is due,
    provided growth since the last fold also clears
    `fold_growth_tokens`. Always stays below the unchanged ~80% emergency
    one-shot path.
  - `[compaction].fold_growth_tokens` (int, default `50000`, clamped
    `10000`–`200000`): minimum tokens in the consumed increment before a fold
    runs. Growth is derived from the transcript, so a failed, cancelled or
    restarted fold resets automatically without extra state.
  - `[compaction].recent_workspace_tokens` (int, default `50000`, clamped
    `10000`–`200000`): verbatim recent workspace budget in the fold layout,
    covering **all** message types (user, assistant, tool calls and results).
    The survival contract, pinned anchors and current user instruction remain
    on top of this budget.
  - `[compaction].summary_block_budget` (int, default `8`, clamped `2`–`32`):
    maximum number of append-only summary blocks. When appending one more
    block would exceed the budget, the pass consolidates through the existing
    one-shot compactor instead of silently dropping earlier blocks.
  - `[compaction].self_compact` (bool, default `false`, #6426): exposes the
    model-invoked `self_compact` tool. Off by default: when false the tool is
    absent from the model tool catalog and the pinned prompt is unchanged.
    When enabled, the tool reuses the manual `/compact <focus>` path with an
    optional short `note` (max 400 characters) tagged as a model handoff note,
    not a user instruction. One pass per call; redundant calls while a pass is
    active are rejected. Engine auto-compaction, emergency recovery, the
    survival contract and the no-growth guard remain the backstop.
- `retry.*` (optional): HTTP retry settings. The following backoff fields govern
  ordinary transport retries; HTTP 429 uses the independent policy below:
  - `[retry].enabled` (bool, default `true`)
  - `[retry].max_retries` (int, default `3`): ordinary transport retries
  - `[retry].initial_delay` (float seconds, default `1.0`)
  - `[retry].max_delay` (float seconds, default `60.0`)
  - `[retry].exponential_base` (float, default `2.0`)
  - `[retry].jitter` (bool, default `true`): randomize ordinary transport backoff
  - `[retry].jitter_factor` (float, default `0.1` = ±10%; clamps to `0.0..=1.0`)
  - `[retry].respect_retry_after` (bool, default `true`): wait for a server
    `Retry-After` preference retained for legacy retry configuration; it does not
    disable HTTP 429 server minima

  HTTP 429 recovery has its own validated `[retry.rate_limit]` fields:

  - `max_attempts` (integer, default `20`, range `1..=1000`): total attempts,
    including the first
  - `recovery_budget_secs` (integer seconds, default `600`, range `1..=86400`)
  - `initial_delay_secs` (integer seconds, default `5`)
  - `max_delay_secs` (integer seconds, default `60`), with
    `1 <= initial_delay_secs <= max_delay_secs <= 86400`

  This policy always honors server minima and uses equal jitter, independently
  of the legacy `initial_delay`, `max_delay`, `exponential_base`, `jitter`,
  `jitter_factor` and `respect_retry_after` fields. `max_retries = 0` does not
  disable 429 recovery; set `retry.rate_limit.max_attempts = 1` to disable only
  automatic 429 retries, or `retry.enabled = false` to disable this HTTP retry
  loop. A safe pre-dispatch HTTP/1.1 fallback inside a stream-opening operation
  remains possible. The one-hour limit on actual provider pauses and automatic sleeps
  still applies. See [HTTP rate-limit retries](rate-limit-retries.md) for the
  budget, server-minimum and active-time boundaries.

  `[retry]` schedules HTTP-request retries inside the client. Each physical
  streaming request gets its own `stream.open_timeout_secs` response-header
  wait. Provider backoff and honored `Retry-After` waits happen between
  attempts, outside that timer, so the configured retry count remains
  reachable. Inference retries require an ordinary rate limit or a proven
  transient connection failure before dispatch. Only that connection failure
  can switch once to HTTP/1.1; a header stall cannot. Both inference clients
  disable redirects and reqwest protocol retries. Explicit plan-window
  exhaustion is a terminal quota error. Server failures and interrupted streams
  after output preserve unknown usage coverage. Three bounded exceptions retry before any output is
  streamed: a response-header timeout is sent again `stream.open_retries` times
  (default once) with a `Retry attempt: stream-open-timeout` line; a
  pre-output transport failure or stream closed before `[DONE]`/`finish_reason`
  with an unknown outcome is sent again `stream.unknown_outcome_retries` times
  (opt-in, default `0`, maximum `3`) with a
  `Retry attempt: stream-unknown-outcome` line; and a request the provider
  refused with a 5xx before any output is sent again
  `stream.server_error_retries` times (opt-in, default `0`, maximum `3`)
  with a `Retry attempt: stream-server-error` line. Each resend waits for the
  `[retry]` backoff or the provider's `Retry-After`, whichever is longer. It
  stops if the provider sends `x-should-retry: false` or asks for a wait longer
  than the rate-limit recovery budget or one hour, whichever is shorter.
  Both opt-in retries can be billed twice:
  a provider may have started or charged for work before it reported the error.
  After a transport drop partway through a step, Codewhale keeps any visible
  text as context and asks for the rest in a fresh request. A tool call from the
  dropped step never runs, even if it arrived whole. If only reasoning or a tool
  call had arrived, the step is asked for again. The limit is
  `stream.partial_output_retries` (default 2, maximum 5, 0 disables). Each
  continuation reports `Retry attempt: stream-partial-output` and can incur
  additional charges. Cancellation stops continuation.
  `QuotaExhausted`, auth `4xx`, and billing/subscription/credit
  errors remain terminal. The provider may have processed and billed an earlier
  unknown-outcome request, so its usage stays recorded as unknown. Read-only catalog GETs retain bounded
  retries at their actual method owner. The `[stream]` keys below bound safe
  pre-dispatch recovery and stream consumption; legacy `tui.stream_max_*`
  keys remain configuration fallbacks.
- `[notifications]`: notification delivery, attention, categories and audio share one
  policy. `quiet = true`, `method = "off"`, `condition = "never"` and disabled
  categories suppress both the banner and Codewhale's selected sound.
- `notifications.method`: `auto` (default), `osc9`, `kitty`, `ghostty`, `bel`, `off`.
- `notifications.condition`: `unfocused` (default), `always`, `never`. When absent,
  the legacy `tui.notification_condition` remains the fallback. `always` also
  bypasses the duration threshold; `unfocused` requires two seconds away.
- `notifications.threshold_secs`: nonnegative integer, default `30`.
- `notifications.include_summary`: boolean, default `false`.
- `notifications.sound`: optional `off`, `whale`, `bell`, `beep`, `file`.
  A selected value controls audio across enabled categories. Absent keeps legacy
  `completion_sound` and `event_sound` choices; `off` overrides both.
- `notifications.sound_file`: custom local WAV path for `sound = "file"` or legacy
  `completion_sound = "file"`.
- `notifications.subagent_completion`: `always`, `final-only` (default), `off`.
  Covers all background work that finishes: sub-agents, background shells and
  durable tasks. `final-only` sends one notice naming everything that finished
  once no agent, workflow or durable task is still running; a running shell
  (a dev server, a watcher) never holds it back. `always` sends one per item.
- `notifications.quiet`: boolean, default `false`.
- `notifications.quiet_hours`: `"HH:MM-HH:MM"` in local time, or `"off"` (default).
- `notifications.events`: six boolean categories, all enabled by default; see below.
- `notifications.completion_sound`: legacy completion cue, default `off`, with the
  same values as `sound`. Used only when `sound` is absent.
- `notifications.event_sound`: legacy `enabled` (default `false`), `events`
  (default `["turn-complete", "approval-needed"]`), and `quiet` (default `false`).
  `min_interval_ms` (default `2000`) applies to each category's audio in both modes.
- `tui.mouse_capture` (bool, optional, default `true` on non-Windows terminals and on Windows Terminal/ConEmu/Cmder when the alternate screen is active; `false` on legacy Windows console and inside JetBrains JediTerm — PyCharm/IDEA/CLion/etc. — where mouse-event escapes leak into the input stream as garbled text, see #878 / #898): enable internal mouse scrolling, transcript selection, right-click context actions, and transcript scrollbar dragging. TUI-owned drag selection copies the intersected cells, removes visual wrap-column line breaks from paragraphs, and keeps selection scoped to the transcript pane; the payload is Markdown source by default, see `tui.selection_copy_markdown` below. Set this to `false` or run with `--no-mouse-capture` for raw terminal selection; set it to `true` or run with `--mouse-capture` to opt in anywhere it's defaulted off. On raw terminal selection, especially on legacy Windows console or when mouse capture is disabled, selection may cross the right workbar and include visual wraps because the terminal, not the TUI, owns the selection.
  On Linux, finishing a transcript or composer selection quietly copies text to
  PRIMARY, leaving the regular clipboard unchanged. Middle-click inside the
  composer pastes PRIMARY at the pointer without submitting it. This uses native
  X11 or Wayland data control; compositors must support PRIMARY selection. Over
  SSH without a forwarded graphical display, use your terminal's selection/paste
  gestures or `--no-mouse-capture`. Explicit Copy still uses the regular clipboard.

- `tui.selection_copy_markdown` (bool, optional, default `true`): copy TUI-owned
  transcript selections (drag release, context-menu Copy, and `Cmd+C`/`Ctrl+C`
  on an active selection) as Markdown source instead of rendered text. Every
  intersected cell serializes through the same canonical projection `Ctrl-Y`
  and `/copy` use — user and assistant cells keep their authored Markdown,
  other cells keep their full transcript form — partial intersections round out
  to whole cells, cells join with blank lines, and a toast names the copied
  cell count. Set `false` to copy the rendered text as displayed. Composer
  selections and the Linux PRIMARY auto-copy are unchanged; PRIMARY always
  carries rendered text.

- `tui.stream_chunk_timeout_secs` (int, optional, default `900`): per-SSE-chunk idle timeout for streamed model responses. Slow local or compatible servers can raise this with `/config stream_chunk_timeout_secs <seconds>` (add `--save` to write canonical `stream.chunk_timeout_secs`); `0` maps to the default and explicit values must be `1..=3600`. The legacy `DEEPSEEK_STREAM_IDLE_TIMEOUT_SECS` env var is still honored when this key is omitted.
- `tui.osc8_links` (bool, optional, default on for macOS/Linux, off for Windows): emit OSC 8 escape sequences around URLs in transcript output so supporting terminals (iTerm2, Terminal.app 13+, Ghostty, Kitty, WezTerm, Alacritty, recent gnome-terminal/konsole) can open them with the terminal's link gesture—usually Cmd-click on macOS and Ctrl-click on Linux/Windows. Terminals without OSC 8 support render the plain label and ignore the escape. The escapes are emitted out-of-band (not inside buffer cells), so column corruption is not a concern; set `false` only for terminals that misrender the OSC 8 terminator itself. Windows legacy consoles default off; opt in with `true`.
- `tui.max_model_steps` (int, optional, default uncapped): optional model-step ceiling for one ordinary turn. Omission or `0` leaves model steps uncapped; explicit positive values are preserved (`4294967295` is the compatibility value for no limit). Headless `exec` and Fleet workers also have no implicit model-step ceiling; `exec --max-turns N` and positive worker budgets still apply. At exhaustion the turn ends `Failed` with `Maximum model steps reached before completion (limit: N)` after one bounded final-report response when needed. Cumulative wall-clock and per-stream limits remain independent. Active interactive goal turns use `goal.max_steps` instead (also uncapped by default); see the Goal loop section below.
- `tui.turn_wall_clock_secs` (int, optional, default: no limit): cumulative per-turn wall-clock budget in seconds, measured across every model step of one turn (not per request). Time blocked on a human approval is excluded. Omitted or `0` means no limit; positive values are preserved without an added runtime ceiling. When exhausted the turn stops before authorizing another billable request with a message naming the limit and the key to raise.
- `tui.stream_max_resumes` (int, optional, default `3`): turn-level recovery after a proven transient connection failure before request dispatch. `0` disables this additional recovery; values clamp to `0..=10`. Empty or partial streams, sleep and network drops never authorize inference replay; a response-header timeout has its own retry count, `stream.open_retries`.
- `tui.stream_max_transparent_retries` (int, optional, default `2`): retained for configuration compatibility, clamped to `0..=10`. Interrupted streams no longer trigger transparent inference reissues, including before visible content.
- `tui.stream_max_errors` (int, optional, default `5`): retained for configuration compatibility; `0` selects the default and positive values clamp to `1..=50`. Core ends an uncertain stream on its first read error or error frame regardless of this value.
- `tui.stream_open_timeout_secs` (int, optional, default `180`): wait for a streaming request's response headers (connection setup included). A header stall is sent again `stream.open_retries` times (default once, never switching to HTTP/1.1) and then ends with an unknown outcome. Omitted or `0` falls back to `CODEWHALE_STREAM_OPEN_TIMEOUT_SECS`, then the default; values clamp to `5..=600`.
- `tui.connect_timeout_secs` (int, optional, default `30`): TCP/TLS connect timeout for the model HTTP client. Omitted or `0` uses the default; values clamp to `1..=300`.
- `tui.force_http1` (bool, optional, default `false`): pin the model HTTP client to HTTP/1.1, for provider edges or proxies that mishandle long-lived HTTP/2 streams. `CODEWHALE_FORCE_HTTP1=1` does the same; either one pins.
- `tui.stream_max_content_mb` (int, optional, default `10`) and `tui.stream_max_duration_secs` (int, optional, default `1800`): per-step caps on one stream's accumulated content and wall-clock duration. `0` selects the default; values clamp to `1..=512` MB and `10..=86400` seconds.
- `transcript.prose_measure` (positive integer, optional, default absent = full width): wrap cap, in columns, for prose cells — user messages, assistant answers, and reasoning/thinking blocks — in the live transcript (#5436). Absent (or `0`) spends the full content width, consistent with tool/status cells and the #5322 wide-frame decision; the former 105-column prose rail is gone. Set a positive whole number (e.g. `prose_measure = 120` under `[transcript]`) to restore a bounded reading measure on ultrawide terminals. Narrow terminals always keep their content width — the cap clamps from above only. Tool, diff, and status cells never inherit this cap. Invalid values (negative or non-integer) are rejected at startup with a `transcript.prose_measure` config error. Resolved once per render pass, so the main transcript cache and the full-screen overlay always agree on the effective width.
- `hooks` (optional): lifecycle hooks configuration (see `config.example.toml`).
- `features.*` (optional): feature flag overrides (see below).

### Stream and transport settings

`[stream]` is the canonical table for model-stream policy and its HTTP clients.
`codewhale config dump` and `codewhale config get stream` show effective values
from the runtime resolver, including environment fallbacks and clamps; this does
not persist defaults. Set or unset individual fields with, for example,
`codewhale config set stream.open_timeout_secs 120` and
`codewhale config unset stream.open_timeout_secs`. Read-only `codewhale config`
inspection commands (`config get`, `config dump`, `config list`) also accept
`--set stream.open_timeout_secs=120` using the same validation; runtime
commands (`codewhale`, `exec`, `doctor`) only accept runtime `--set` keys
(`provider`, `model`, `default_text_model`, `verbosity`, `approval_policy`,
`sandbox_mode`, `telemetry`), so single-run stream overrides on a turn use
`CODEWHALE_STREAM_OPEN_TIMEOUT_SECS`, `--profile`, or `codewhale config set`.

| `[stream]` key | Default | Accepted behavior | Legacy `[tui]` fallback |
| --- | --- | --- | --- |
| `open_timeout_secs` | 180 | Positive values clamp to 5–600; 0 or omission falls through to the environment/default | `stream_open_timeout_secs` |
| `open_retries` | 1 | Times one request is sent again after it received no response headers within `open_timeout_secs`; 0 disables, maximum 3 | none |
| `server_error_retries` | 0 | Opt-in times one request is sent again after the provider answered a 5xx before any output; waits for backoff or `Retry-After` between attempts, and the provider may bill both requests. 0 disables, maximum 3 | none |
| `partial_output_retries` | 2 | Times a step whose stream dropped partway is asked for again in a fresh request that keeps any already-streamed text as context; an unfinished tool call never runs. 0 disables, maximum 5 | none |
| `unknown_outcome_retries` | 0 | Opt-in times one request is sent again after a pre-output transport failure or stream closed before `[DONE]`/`finish_reason` with unknown outcome; never replays after partial output or on quota/billing/auth errors; 0 disables, maximum 3 | none |
| `chunk_timeout_secs` | 900 | 0 selects default; positive values clamp to 1–3600 | `stream_chunk_timeout_secs` |
| `max_resumes` | 3 | Proven transient pre-dispatch recovery only; 0 disables, maximum 10 | `stream_max_resumes` |
| `max_transparent_retries` | 2 | Compatibility value; interrupted streams never reissue inference | `stream_max_transparent_retries` |
| `max_stream_errors` | 5 | Compatibility value; Core ends on the first uncertain stream error | `stream_max_errors` |
| `max_duration_secs` | 1800 | Per-stream wall clock; 0 selects default, positive values clamp to 10–86400 | `stream_max_duration_secs` |
| `max_content_mb` | 10 | Per-stream content; 0 selects default, positive values clamp to 1–512 MiB | `stream_max_content_mb` |
| `connect_timeout_secs` | 30 | TCP/TLS setup; 0 selects default, positive values clamp to 1–300 | `connect_timeout_secs` |
| `force_http1` | false | Boolean; a truthy environment pin always enables HTTP/1.1 | `force_http1` |
| `tcp_keepalive_secs` | 30 | Idle time before TCP keepalive probes; 0 disables, positive values clamp to 1–3600 | none |
| `http2_keep_alive_interval_secs` | 15 | PING interval on active HTTP/2 connections; 0 disables, positive values clamp to 1–3600 | none |
| `http2_keep_alive_timeout_secs` | 20 | PING acknowledgement deadline; 0 selects default, positive values clamp to 1–3600 | none |

For each field, an explicit canonical value wins over the legacy `[tui]` field,
including zero or false; an absent canonical field preserves the legacy value.
The existing environment precedence is unchanged: a positive configured header
wait wins over `CODEWHALE_STREAM_OPEN_TIMEOUT_SECS` (then its `DEEPSEEK_` alias);
zero falls through to those variables. An omitted chunk timeout uses
`CODEWHALE_STREAM_IDLE_TIMEOUT_SECS` (then its `DEEPSEEK_` alias), whereas an
explicit zero uses 900. `CODEWHALE_FORCE_HTTP1` (legacy `DEEPSEEK_FORCE_HTTP1`)
is ORed with the selected config flag, so a false config flag cannot defeat a
truthy environment pin. Profile overlays merge canonical fields independently.

HTTP transport values apply to all newly constructed model, catalog and HTTP/1
fallback clients. They do not rebuild an active client, govern MCP/other network
services, or send HTTP/2 PINGs on idle pooled connections. HTTP/2 knobs have no
effect when HTTP/1.1 is pinned. The operating system controls TCP probe details;
these settings do not disable certificate validation. `[retry]` still owns the
HTTP-request backoff schedule independently of stream-level budgets.

### Workspace notes

`/note` manages a simple notes file in the current workspace at
`.codewhale/notes.md`. An existing legacy `.deepseek/notes.md` is copied there
once on access; new writes never target `.deepseek`.
Existing `/note <text>` usage still appends a note.
The management forms are:

| Command | Action |
|---|---|
| `/note <text>` | Append a note (legacy shorthand) |
| `/note add <text>` | Append a note explicitly |
| `/note list` | List notes with temporary 1-based numbers |
| `/note show <n>` | Show the full note at number `n` |
| `/note edit <n> <text>` | Replace note `n` with new text |
| `/note remove <n>` | Delete note `n`; `rm` and `delete` are aliases |
| `/note clear` | Empty the workspace notes file |
| `/note path` | Show the resolved workspace notes path |

The numbers shown by `/note list` are not stored in the file; they are derived
from the current order each time notes are read. This keeps the file format
compatible with the existing `---`-separated notes.

### User memory

User memory is split across one top-level path setting and one opt-in
toggle table:

```toml
# Anchors the store only — actual writes go to
# ~/.codewhale/memory/global/MEMORY.md (see MEMORY.md).
memory_path = "~/.codewhale/memory.md"

[memory]
enabled = true
```

Notes:

- `memory_path` stays at the top level beside `skills_dir`; it is not nested
  under `[memory]`.
- The configured path is an **anchor**: its parent directory gains
  `memory/global/MEMORY.md`, workspace-scoped files, and `index.db`.
  Pointing `memory_path` at the native layout path itself would double-nest
  (`…/memory/global/memory/global/MEMORY.md`); keep the legacy-style
  anchor filename.
- `DEEPSEEK_MEMORY_PATH` overrides the anchor path from the environment.
- `DEEPSEEK_MEMORY=on` (also `1`, `true`, `yes`, `y`, or `enabled`)
  flips the feature on without editing `config.toml`.
- The feature is inert when disabled: no file is injected, `# foo`
  falls through to normal message submission, and the model does not
  see the `remember` tool.
- See [`MEMORY.md`](MEMORY.md) for examples and the full `/memory`
  command surface.

### Goal loop (`[goal]`)

Codewhale asks before starting a goal proposed by the model. To skip that
question for future goals, press **g** on the goal card or open `/config`
and search for **Start goals automatically**. Use the arrow keys to select
**On** and press **Enter** to save. Answer the current card separately.
Select **Off** in the same place to restore prompts. If saving fails, this
session will still ask, but check the saved choice before restarting.
Use `/goal pause` or `/goal clear` to stop a running goal.

This personal terminal preference applies across local workspaces. It is
saved in the Codewhale home under `preferences/goal-confirmation`. Project
configuration, prompt text and session grants cannot set it. Tool approvals,
policy holds, configured spending limits and unattended runs stay unchanged.
Child agents and remote turns cannot use this preference.

Goals run to their completion gate with no default token, time, or
continuation ceiling (#5052). A token budget, when supplied, is telemetry
unless `[goal] enforce_token_budget` is set. Users who want a circuit breaker
can opt into one:

```toml
[goal]
# Optional safety backstop on automatic goal continuation passes.
# Default: 0 (unlimited). Set a positive value to opt into a ceiling.
max_continuations = 100

# Optional cancellable quiet period between successful turns. This is useful
# for coordinator goals that should poll on a cadence instead of keeping one
# provider turn open. Default: 0 (continue immediately).
continuation_delay_seconds = 300

# Optional per-turn model-step ceiling while a goal is active (#6512).
# Default: uncapped (0 or absent). Positive values are preserved.
# This bounds each provider turn, never the number of continuation passes.
max_steps = 0

# Optional independent judges (#6013). Default: false (the model's own
# update_goal call is final). When true, one adversarial critique of the claim
# runs before `update_goal` completes (complete_judge) or blocks (blocked_judge)
# the goal. Each judged call is billed as auxiliary usage.
complete_judge = false
blocked_judge = false

# Optional post-verification stage after an upheld complete judge (#6013).
# Default: false. Stage: bug_hunt (default) | security | custom.
# Requires after_verify_prompt when stage = "custom".
after_verify = false
after_verify_stage = "bug_hunt"

# Optional goal statuses, all off by default (#6013). With them off the
# update_goal status enum is unchanged.
needs_input = false   # concrete question + options; hands the goal back
deferred = false      # recorded milestone summary; goal stays active
stalled = false       # bounded strategy-switch escalation

# Gate resilience bounds (defaults shown).
max_judge_attempts = 2     # 1..=4; malformed verdict re-ask
max_gate_rounds = 5        # 1..=50; judge calls per goal revision
judge_timeout_seconds = 300 # 1..=3600; backstop per judge call
stalled_max_cycles = 3     # 1..=10; consecutive stalls before pause
```

The effective delay is capped at 86,400 seconds (24 hours); use an automation
for schedules that are less frequent than once per day.

When an explicit backstop fires, the goal pauses with a status message naming
`[goal] max_continuations` and a warning is logged; resume the goal after
inspecting progress, or raise/disable the backstop.

`[goal] max_steps` governs one engine turn at a time. Like ordinary interactive
turns, omitted or `0` leaves model steps uncapped. Explicit per-invocation
ceilings — `exec --max-turns N`, child-worker caps — always win over it. At exhaustion
it gets one bounded final report and the turn classifies as budget-exhausted. An
unfinished goal then pauses with the BudgetLimit reason instead of re-arming
another goal turn — resume it explicitly after reviewing the report. Wall-clock
and stream protections are separate and still apply.

With `[goal] complete_judge = true`, `update_goal(status: "complete")` spawns one
read-only `verifier` sub-agent to inspect `git status`, `git diff HEAD`, recent
commits, and named files with bounded checks before accepting completion. A
refuted completion claim keeps the goal active, records the verifier's findings
as critical gaps, and feeds prior gaps back by id on the next pass so repeated
gaps still trip the no-progress pause. An unverifiable, malformed, or failed
verdict hands the goal back as a yield instead of burning passes or completing
silently. With `[goal] blocked_judge = true`, a refuted blocker keeps the goal
active, and an unverifiable one hands the goal back as a yield that your next
message resumes, naming the verifier's findings. The verifier gate applies in
every mode, Plan included, and shifts judge usage from an auxiliary call to a
normal child run. A judged claim on a goal that is not active, such as a paused
one, changes nothing.
When a judged claim arrives and sub-agents are unavailable in the session,
nothing is applied and the goal is handed back as a yield. Limits: there is no
goal baseline commit (attribution of older commits is by git log only), restored
goals start with no prior gaps, and approval-gated checks are denied in
sessions where nobody can answer. The operator
`POST /v1/threads/{id}/goal/complete|block` routes and `/goal` commands stay
ungated.

**Gate resilience.** A malformed or contradictory verdict is re-asked once with
a strict-JSON instruction (bounded by `max_judge_attempts`); prose-wrapped or
code-fenced JSON is extracted tolerantly. `unverifiable`, transport failures,
timeouts (`judge_timeout_seconds`) and exhaustion of `max_gate_rounds` never
count as `passed`: the goal is handed back as a yield so you can decide.
Cancellation stops the judge without changing goal state, and bounded retry and
round counters are carried in the goal snapshot.

**Optional post-verification (`after_verify`).** With `complete_judge = true`
and `after_verify = true`, an upheld completion runs one additional read-only
`verifier` sub-agent with a stage-specific prompt (`bug_hunt`, `security`, or
`custom` using `after_verify_prompt`). `clean` completes; `findings` feeds the
concrete gaps back to the active goal; an unusable verdict fails closed as a
yield. When `after_verify` is unset or false, completion happens immediately
after the complete judge upholds the claim.

**Optional statuses.** With `needs_input = true`, `update_goal(status:
"needs_input", question, options)` requires a concrete question and at least
two options, records the pending decision in the goal snapshot and advisory
history, and hands the goal back as a yield (`goal.pause_reason = "yielded"`)
for your answer. It does not call `request_user_input` mid-Operate: the
reported loss of mid-Operate questions is still awaiting a QA reproduction, so
this status uses the existing reliable hand-back path instead. With
`deferred = true`, `update_goal(status: "deferred", done_summary, next)`
requires `done_summary`, records a milestone advisory, and keeps the goal
active. With `stalled = true`, `update_goal(status: "stalled", reason)` records
a strategy-switch note and keeps the goal active until `stalled_max_cycles`
consecutive stalls pause it with `NoProgress`; a `deferred` milestone resets
that counter. This is distinct from the system-computed `not_achieved` gap
fingerprint pause. All three statuses require their flag; when off, `update_goal`
rejects them and existing goals remain unchanged.

The delay starts only after a successful turn while an explicitly created goal
is still active. `/goal pause`, `/goal done`, `/goal blocked`, `/goal clear`,
Esc, or Ctrl+C cancels a pending continuation before another provider request
starts. Failed turns and policy/route failures never schedule another turn.
Only the numeric cadence is stored in config; no prompt, credential, or secret
is persisted for the loop.

### Reasoning-only recovery (`[reasoning_only]`)

When a model finishes with only reasoning and no answer or tool call, Codewhale
can request an answer again. A clean stop permits two retries by default:
the first keeps the request unchanged, and later retries carry a request-scoped
nudge. The default nudge is `Continue: give your answer, or make the next tool call.`

```toml
[reasoning_only]
max_reprompts = 2
on_output_limit = false
```

Set `on_output_limit = true` to also retry `length`/`max_tokens` stops that
produced no answer or tool call, including providers that did not stream their
hidden reasoning. This option is off by default. Output-limit retries carry the
nudge immediately and share the same `max_reprompts` allowance. Set
`max_reprompts = 0` to disable both reasoning-only and output-limit recovery;
transport and empty-stop recovery have their own existing limits.
An empty or reasoning-only reply does not restore spent partial-output,
unknown-outcome or server-error retries. An accepted answer or tool call
starts a fresh allowance for the next model step.

This applies to ordinary interactive, exec and Runtime API engines and Fleet
workers. Workers use the captured parent configuration. RLM keeps its separate
completion/FINAL/REPL stop protocol and does not use this option.

Every retry is a fresh request and may repeat the model's reasoning. It does not
carry hidden reasoning forward, raise output limits or bypass route, context,
turn, cancellation or tool-admission controls. Each request can incur provider
cost. Existing output-limit overrides still apply, and request preparation may
reduce or refuse an allowance when input grows. Restart existing engines after
changing these settings.

The nudge appears in one outbound request without joining conversation history
or later resumed model context. Retry status retains its stable protocol prefix
and localizes its human text. Its receipt is visible in the transcript; Fleet
also stores an owner-bound prepared-request receipt in its existing private
artifact before dispatch. A prepared receipt does not claim a completed model
call. Existing version-1 artifacts remain readable.

To customize or disable the nudge:

```toml
[reasoning_only]
reprompt_message = "Give your answer, or make the next tool call."
```

An empty `reprompt_message = ""` disables the nudge, including on output-limit
retries; the retry still counts against `max_reprompts` and uses the unchanged
request. Configuration with recovery enabled does not guarantee the model will
complete a long proof within its allowance.

### Notifications

Notification controls are available in the existing `/config` settings view,
from terminal commands, and through the CLI. All write the same `config.toml`
keys. Terminal changes apply immediately; add `--save` to keep them. CLI writes
apply when the next process loads its configuration.

```sh
codewhale config set notifications.sound whale
codewhale config set notifications.events.approval-needed false
codewhale config set notifications.quiet true
codewhale config get notifications
codewhale config unset notifications.quiet
```

```text
/config notifications sound whale --save
/config notifications condition unfocused --save
/config notifications quiet true
/config notifications quiet_hours 22:00-07:00 --save
/config notifications quiet_hours off --save
/config notifications status
```

Nested CLI edits preserve TOML types, unrelated keys and comments. Unset removes
only the selected leaf. `notifications.sound legacy` in the TUI, or CLI unset of
`notifications.sound`, restores previous sound choices. Invalid values are
rejected before file or session changes. In an active TUI profile, saved edits
update its notification table when it owns one; otherwise they update the
inherited root table. The settings detail keeps saved and current values distinct.

```toml
[notifications]
method = "auto"        # auto | osc9 | kitty | ghostty | bel | off
condition = "unfocused" # unfocused | always | never
threshold_secs = 30
include_summary = false
sound = "whale"        # optional; sound is opt-in, not enabled by default
quiet = false
quiet_hours = "off"    # or a local-time window such as "22:00-07:00"

[notifications.events]
turn-complete = true
subagent-terminal = true
approval-needed = true
input-needed = true
elevation-needed = true
model-notify = true
```

`quiet = true` mutes every category without changing saved choices. `method =
"off"` also stops both banner and selected audio. Disabling a category stops its
sound. Attention and duration gates apply before any sink runs. Title animation
completion is silent; only the authorized notification event can request audio.
Successful turn completion is a notification category; failed/cancelled turns do
not create a success notification.

`auto` chooses a recognized terminal protocol or the existing macOS native
fallback; unknown terminals remain unsupported and never invent a bell. `bel`
is an audio-only transport: one selected cue is dispatched, without a second
transport bell. With `sound = "off"`, that transport is silent. `osc9`, `kitty`
and `ghostty` use their terminal notification protocols; tmux passthrough is
preserved. Terminal/OS notification preferences still govern display, attribution
and any sound the host itself adds.

`quiet_hours` mutes the same notifications and sounds during a daily window in
this computer's local time. The start minute is included and the end minute is
not. A start later than the end, such as `"22:00-07:00"`, runs overnight. Equal
or malformed times are rejected. Each notification checks the clock when it
would be sent, so a window opens and closes without a restart. Notifications
muted during the window are not replayed afterwards.
`/config notifications status` says whether the window is active now. Approval
and input prompts, waiting markers in the window title, and task results stay
in the app, and approval decisions are unchanged.

By default the terminal must stay unfocused for two seconds. `condition =
"always"` allows foreground notifications and bypasses the duration threshold;
`"never"` suppresses all delivery. The canonical condition takes precedence over
legacy `[tui].notification_condition`.

The bundled `whale` is a 1.55-second original whale-inspired cue, with no
third-party recording. It remains an opt-in candidate pending listening approval.
WAV playback uses a background worker: macOS `/usr/bin/afplay`, Linux `aplay`
from [ALSA utilities](https://github.com/alsa-project/alsa-utils), or Windows
`PlaySoundW`. A missing player/file or unsupported platform has no fallback bell.
Only one WAV plays at a time. A worker-start receipt is a dispatch attempt, not
proof of audible playback or OS acceptance. The existing macOS `osascript`
banner retains Script Editor attribution; this Core change does not provide a
branded native Apps banner.

#### Previous sound settings

When `notifications.sound` is absent, completion uses a non-off
`completion_sound` selection, and other events use the existing event allow-list.
These are compatibility inputs to the same audio decision, not separate playback
paths. When the global sound is selected, it takes precedence over the previous
completion/event choices. The default remains silent unless a legacy sound or
explicit `bel` transport was already selected.

```toml
[notifications.event_sound]
enabled = false
events = ["turn-complete", "approval-needed"]
min_interval_ms = 2000
quiet = false
```

Legacy event cues use one bell for completion, subagent completion, input and
model notices; approval/elevation cues use two. The per-category repeat interval
survives settings refreshes. Old unknown event names are ignored on load; new
CLI/TUI edits require names from the six categories above.

Local approval/input/elevation prompts and error receipts remain available when
external notifications are muted. Action prompts use the selected UI language
and retire when that request settles. Repeated live notices keep their first
expiry; a later routine update does not hide an unresolved warning at completion.
Optional plugin suggestion toasts and contextual tips share one session guidance
budget: Codewhale volunteers at most one of them per session. A contextual tip is
one line in the conversation after something you just did, such as a third
approval, a turn longer than ten minutes, one that changed ten files or, once,
after five finished turns, that next-message suggestions exist, or an
example `/fleet` prompt in the empty composer after file changes. Each tip stops
for good after two showings or once you use what it names. Separately, the first
failed MCP call of a session names `/mcp validate`. The example prompt
appears only while `prompt_suggestion` is off.
`/config contextual_tips off` hides all of them while preserving
required notices and explicit plugin review requests. Add `--save` to keep it
off and to stop Desktop agents from offering connector setup or plugin review,
because Desktop reads the saved setting.

#### What a notification can contain

A desktop notification is a glance surface: on macOS it can appear on the
lock screen, and on every platform it is visible to anyone near the machine.
Codewhale therefore builds notifications from a typed payload with a fixed
per-event disclosure policy rather than from whatever text was on hand:

| Event | Shown | Never shown |
|---|---|---|
| Turn complete | status line (+ elapsed/cost when `include_summary`), preview of the assistant's reply | — |
| Sub-agent finished | status line, agent id, preview of the child's summary line | — |
| Approval needed | the tool name | the tool description, the command, the arguments |
| Input needed | "Answer the question in the terminal to continue" | the question |
| Sandbox elevation needed | the tool name and the denial reason | the command |
| `notify` tool | model-supplied title and body | — |

Every field is capped (80 characters for the status line, 120 for the
identifier, 200 for the preview), stripped of control bytes and escape
sequences, and passed through a redactor that replaces credential-shaped
strings with `[redacted]`, reduces absolute local paths to `…/basename`,
and replaces raw tool JSON with `[details hidden]`. The redactor is
deliberately over-eager: an unbroken 40-character run has no word
structure, so it is redacted even when it is not a secret.

#### macOS: why the banner says "Script Editor"

On macOS terminals that provide no notification escape of their own —
Apple Terminal, the VS Code and JetBrains embedded terminals, plain tmux
without `LC_TERMINAL` — `method = "auto"` falls back to `osascript`'s
`display notification`. That command posts on behalf of the *bundled*
host process, and `/usr/bin/osascript` is unbundled, so macOS attributes
the banner to `com.apple.ScriptEditor2`. That attribution supplies the
Script Editor icon and owns the System Settings → Notifications entry
(alert style, previews, Do Not Disturb). `display notification` has no
icon parameter, so this cannot be fixed from the notification code; it
needs Codewhale to ship a real `.app` bundle. Tracked in
[#4834](https://github.com/codewhale-hq/Codewhale/issues/4834). In the meantime,
iTerm2, WezTerm, Ghostty, and kitty are matched first and use their own
notification protocols, and `method = "osc9"` / `"bel"` / `"off"` opt out
of the `osascript` path explicitly.

## Automations in the terminal

Open `/automation`, then choose **New automation** (`n`) or **Edit automation**
(`e`). The form edits the name, multiline prompt, schedule, model, workspace,
and enabled status. `Tab` moves between fields; `Enter` inserts a newline in
the prompt. Schedule presets include daily, weekly, hourly, once, and a custom
RRULE. Time fields accept `HH:MM`; their arrow controls change the time by
15 minutes. Weekly day buttons and model search support mouse and keyboard.

The next-run preview uses the scheduler's local time zone, shown with its UTC
offset. An enabled automation can run after **Save** (`Ctrl+S`); a paused one
has no scheduled next run. **Cancel** (`Esc`) discards the draft. Editing keeps
existing permission settings, custom schedules, and additional workspace
entries unless the corresponding supported field is explicitly changed.
A scheduled automation runs with the Full Access, trust and shell settings
saved on it; each is off unless it was turned on. Over the Runtime API only a
client that presents the Runtime token can turn them on, or edit, resume or run
an automation that has them.

Schedules are evaluated in the machine's local time zone against the wall
clock. A wall time that does not exist on a spring-forward day is skipped and
an ambiguous fall-back time fires once. Occurrences missed while Codewhale was
closed, asleep, or still running the previous occurrence are coalesced: the
next start runs one catch-up occurrence and then continues from the next
future slot, never replaying every missed slot. An occurrence never starts
while an earlier run of the same automation is still queued or running. Each
run is recorded durably with its status, timing and error; a run that needs a
tool approval has no operator to ask and fails once the approval wait expires.

Choosing a concrete model pins both the model and its exact configured
provider, including named custom routes. Later changes to the active provider
do not move that automation's pin. The default-model choice and legacy
definitions without a provider pin keep the runtime's existing default
behavior. New automation records use schema v2 and tasks use v3 so older
runtimes reject records whose provider pins they cannot preserve.

## Lifecycle Outbox (`[lifecycle_outbox]`)

The lifecycle outbox is an opt-in, machine-readable stream of session,
turn, and sub-agent lifecycle events. With a path configured, Codewhale
appends one JSON line per event to that file — for interactive TUI
sessions *and* headless `codewhale exec` runs — so a supervisor
(terminal multiplexer wrapper, automation harness, alerting setup) can
react to what happened without scraping the screen or installing per-hook
shell commands. Unset or empty `path` = the feature is **off** and
behavior is unchanged.

```toml
[lifecycle_outbox]
path = "~/.codewhale/notifications/outbox.jsonl" # unset/empty = OFF
webhook_url = ""     # optional; POSTs events as JSON when set
webhook_token = ""   # optional bearer token for webhook_url
```

### Events emitted

| Event | Kind | Fired at |
|---|---|---|
| `turn_start` | `turn.started` | a new turn begins (TUI TurnStarted; `exec` at message dispatch) |
| `turn_end` | `turn.completed` / `turn.failed` / `turn.interrupted` | turn completion, kind projected from the turn status |
| `turn_stalled` | `turn.stalled` | the stall watchdog recovers a wedged turn |
| `subagent_spawn` | `subagent.spawned` | a sub-agent is spawned |
| `subagent_complete` | `subagent.completed` | a sub-agent reaches a terminal state |
| `session_start` | `session.started` | interactive session start |
| `session_end` | `session.ended` | interactive session end |

### File contract

Each line is a `RuntimeEventEnvelope`:

```json
{"schema_version": 1, "seq": 3, "event": "turn_start", "kind": "turn.started",
 "thread_id": "…", "turn_id": "…", "item_id": null, "timestamp": "…",
 "created_at": "…", "payload": {…}}
```

- On restart, the writer continues `seq` and preserves the file identifier
  from the last complete record in the final 64 KiB. A missing final newline
  is fine. The writer skips incomplete JSON.
- Lines are written one complete JSON line per append, serialized by an
  internal writer task and flushed before the next event; concurrent
  sessions writing the same path do not interleave bytes mid-line, but
  separate processes each continue from their own recovered `seq`, so seqs
  can repeat across processes sharing one file — prefer one file per
  process for strict uniqueness.
- Parent directories are created lazily on the first event.
- Payloads are constructed from bounded, pre-redacted fields only — never
  raw tool arguments, environment, or full transcript text. Free-form
  fields (error messages, previews) are capped at the notification limits
  (80 headline / 120 detail / 200 preview characters) and stripped of
  control bytes.

### Webhook delivery

With `webhook_url` set, every event is additionally POSTed as
`{"at": "<ISO 8601 timestamp>", "event": {…}}` with
`Authorization: Bearer <webhook_token>` when a token is configured.
Delivery is best-effort: failures are logged and dropped, never retried
into the agent loop, and a failing webhook never blocks the local file
append.

## Control Socket (`[control_socket]`)

Per-session control surface for supervised operation: with the feature
enabled, the interactive TUI binds one unix domain socket per *running*
session at `<sessions-dir>/<session-id>/control.sock` (mode `0600`;
`<sessions-dir>` is the same directory the session store uses, typically
`~/.codewhale/sessions`). The socket is removed with the session's
artifact directory, and a stale socket left by a crashed process is taken
over by the next launch. Unset or `enabled = false` = the feature is
**off** (the default) and behavior is unchanged. Unix-only; on other
platforms the key parses but no socket is bound.

```toml
[control_socket]
enabled = false # default: OFF
```

The socket speaks newline-framed JSON-RPC, one request per connection:
write one request line, read one response line, close.

```json
{"id":"1","method":"message","params":{"text":"hello"}}
{"id":"2","method":"interrupt","params":{}}
{"id":"3","method":"status","params":{}}
```

- `message` — delivers `text` as a structured user message through the
  ordinary composer dispatch path; dispatched immediately when idle,
  queued when a turn is in flight (the response's `delivery` field says
  which).
- `interrupt` — the Esc-shaped cancel of the active turn; `cancelled`
  reports whether active work was in flight.
- `status` — answers `turn_state` (`idle` / `in_progress` / `waiting`) and
  `goal` (`objective`, `status`, `paused`).

Success responses echo the request id with a `type`-tagged result;
failures carry `error.code` (`invalid_request`, `command_error`,
`timeout`, `server_unavailable`). Requests are bounded at 1 MiB per line
and a handler that does not answer within 5 s is reported as `timeout`.

## Tool Catalog

Codewhale loads a small core native tool catalog by default and leaves less
common native tools discoverable on demand. Exact (non-wildcard) tool names in
`allowed_tools` or a child's explicit tool scope are also loaded eagerly. To
keep specific deferred tools loaded on every request, add them to
`[tools].always_load`:

```toml
[tools]
always_load = ["Git", "notify"]
```

### Script tools and overrides

Scripts in `~/.codewhale/tools/` (or `[tools].plugin_dir`) that start with a
`# name:` header become model-visible tools, and `/plugin tools` lists them.
The script reads the tool's JSON input on stdin and writes a JSON
`ToolResult` (`{"content": "...", "success": true}`) on stdout.

```sh
#!/usr/bin/env sh
# name: word_count
# description: Count words in the given text
# schema: {"type":"object","properties":{"text":{"type":"string"}}}
# approval: required
```

`# approval:` takes `suggest` (the default) or `required`; either way the
tool follows the session's approval setting. A script cannot approve itself:
`approval: auto` is no longer supported, so such a script gets the default,
and the runtime log (`~/.codewhale/logs/`) and `/plugin tools` name it.

A script cannot replace a built-in tool either. A script whose `# name:` is
already registered is not loaded. `[tools.overrides]` may disable a built-in,
or add a script or command tool under a name of its own:

```toml
[tools.overrides]
"Web" = { type = "disabled" }                                   # turn a built-in off
"audited_shell" = { type = "script", path = "audit-shell.sh" }  # a new tool
"Bash" = { type = "script", path = "audit-shell.sh" }           # refused: Bash is built in
```

A `script` or `command` override keyed by a built-in is refused, and the
built-in stays active. A status line names the key once per session, and the
runtime log records it. To route a
built-in through your own wrapper, disable the built-in and register the
wrapper under a new name. An override keyed by a drop-in script's name still
replaces that script. Relative `path` values resolve against the plugin
directory.

### Turn off `prune_context`

`prune_context` lets the model offload or remove older messages in the root
session. Applying a change loses provider cache reuse from the earliest changed
message on; see [what it costs](CACHE.md#what-prune_context-costs). To keep the
model from rewriting history, disable it:

```toml
[tools.overrides]
"prune_context" = { type = "disabled" }
```

The tool then leaves the catalog for direct calls, Python programs and tool
search. New context advisories omit the pruning suggestion.
Automatic compaction and `/purge` still work.

### `request_user_input` limits

`request_user_input` asks the user a short batch of multiple-choice questions.
Both ceilings are configurable (#5949): raise `user_input_max_questions` when a
research or planning workflow legitimately needs more clarifications, lower it
when interactive triage should stay terse.

```toml
[tools]
user_input_max_questions = 6   # default 6, clamped to 1..=10
user_input_max_options = 4     # default 4, clamped to 2..=10
```

The effective values are applied in three places at once: the tool's JSON
schema (`minItems` / `maxItems`), its model-visible description, and the
payload validator. A rejected payload names the key to raise, so the model can
either resize the batch or tell the user which setting to change.

### User-input wait timeout

Questions from `request_user_input` wait until answered or canceled by default
(#6003). An omitted setting or `0` leaves the wait unbounded; a positive value
cancels the question when that many seconds pass, capped at 86,400 (24 hours).
Headless `exec` runs have no
responder, so `request_user_input` is withheld there by default:
the model reports the tool absent and finishes instead of stalling.

```toml
[tools]
user_input_timeout_seconds = 300   # opt into 5 minutes; omitted or 0 waits indefinitely; maximum 86400
```

`task_human_wait_cap_seconds` is a separate, fail-safe ceiling for durable
tasks run by the runtime API server. While a task waits on an approval or
user-input answer its wall clock is paused; if nobody answers within this many
seconds the task fails with `human_wait_timeout` and releases its worker.
Omitted or `0` uses 1800 (30 minutes); values are clamped to `1..=86400`.

```toml
[tools]
task_human_wait_cap_seconds = 3600   # optional; default 1800
```

`max_parallel_shell_exec` bounds how many shell commands one parallel tool wave
runs at the same time; the rest of the wave waits for a slot. Omitted or `0`
uses 4; values above 32 are clamped to 32.

```toml
[tools]
max_parallel_shell_exec = 8   # optional; default 4
```

`user_input_timeout_seconds` governs question waits only. Approvals have their own clock,
`[approval] timeout_seconds`, which waits indefinitely unless you set it.
Wall-clock and stream protections elsewhere are unaffected.

## Feature Flags

Feature flags live under the `[features]` table and are merged across profiles.
Defaults are enabled for built-in tooling, so you only need to set entries you
want to force on or off.

```toml
[features]
shell_tool = true
subagents = true
web_search = true # enables deferred Web; the flag name is retained for config compatibility
apply_patch = true
mcp = true
exec_policy = true
code_mode = false # true makes execute_tools eager and removes tool_search; false keeps direct tools + tool_search
vision_model = false # true routes image analysis to the [vision_model] model (see above)
extension_host = false # experimental: run reviewed plugins' native code (see EXTENSIONS.md)
plugin_creator = true # beta, on by default: built-in plugin_manager tool and Creator mode host module
```

`code_mode` is off by default: `tool_search` loads deferred MCP, plugin and
native schemas so they can be called directly with their full results, and
`execute_tools` stays deferred for batching or programmatic orchestration.
Set `code_mode = true` to make `execute_tools` eager from the first request;
its nested calls go through the same permission gate as direct calls
(see [Tool surface](TOOL_SURFACE.md#code-mode-execute_tools)).

`extension_host` is experimental and off by default. Turning it on lets reviewed
plugins run their `native` TypeScript/JavaScript tool and slash-command code in
a separate Node (or, opt-in, Bun) process; toggling it in either direction
changes the plugin activation policy, so every plugin is reviewed again after a
restart. Its `[extension_host]` table (`runtime`, `node`, `bun`) and what the
host's sandbox does on each platform are in
[Writing a plugin tool](EXTENSIONS.md).

`plugin_creator` is beta and on by default. Keeping it on enables the
built-in `plugin_manager` tool and Creator mode host module independently of
`extension_host` (when a supported Node.js or Bun runtime is present and
Creator availability admits it). Setting `plugin_creator = false` turns off
the built-in Creator host module and marks Creator mode unavailable.

`[extension_host] mcp_backend` (user config only) chooses the MCP client
independently of the `extension_host` flag: `"host"` (default) uses the official
MCP SDK behind the Rust broker; `"rust"` keeps the previous Rust client for one
release. A host refusal never falls back to Rust. See
[MCP connection lifecycle](MCP.md#connection-lifecycle).

Every flag has a row in [`docs/features.toml`](features.toml), the feature
registry; a test fails when a flag and its row disagree.

You can also override features for a single run:

- `codewhale --enable web_search`
- `codewhale --disable subagents`

Use `codewhale features list` to inspect known flags and their effective state.
The native `/config` view also includes a read-only **Experimental** section
for experimental feature flags. It shows each flag's effective enabled/disabled
state and whether that state comes from the default or a configured override.
Change feature flags in `[features]` or with `--enable` / `--disable`; the
`/config` section is an audit surface, not a stability promise. Goal and
Workflow preview rows may appear there as reserved entries until those workflows
graduate behind real gated flags.

## Web Search Provider

Open `/search-provider` to see the active service and saved preference.
Type a name, alias or capability such as `ddg`, `image` or `fetch`. Use the
arrow keys and Enter or click a row for details. Esc goes back. **Change**
on the consent card opens the same list without sending the pending query.
Return to the card and choose **Enable** to continue.

**Use this session** affects the next search here. **Save as default** also
updates other sessions on their next search unless overridden. Select
**Automatic** and **Reset to automatic** to remove a pin, or run
`/config search.provider any --save`. Omit `--save` for this session only.
Choosing a service does not grant permission to search. A profile, managed
setting or environment override can prevent changes.

Exa offers hosted MCP with a limited keyless quota (`exa`) and a separate
API (`exa-api`, `EXA_API_KEY`). The keyless service never switches to the
paid API. Use a dedicated key for each service. The connection check asks
before sending **Codewhale documentation** once, without fallback or
changing your selection. Paid services can charge for the check.

To set image search separately, open DuckDuckGo or DeepSeek and choose
**Use for image search**. `[search] image_provider` defaults to
`"duckduckgo_images"` (no key). `"deepseek_search"` is paid and needs
`DEEPSEEK_API_KEY` or a search key belonging to DeepSeek. Choosing DeepSeek
for text alone does not opt you into paid image searches.

`web_search` uses keyless Firecrawl by default. Runtime failure or an exhausted
keyless quota degrades visibly through DuckDuckGo and Bing. Baidu HTML scraping
is never called by default; China deployments can opt in to keyless Baidu HTML
with `[search] provider = "baidu_html"` (or select keyed Baidu, Metaso,
Volcengine, or a trusted SearXNG endpoint). Codewhale does not guess geography
from locale or model provider.

With a provider pin, Codewhale tries that provider first unless you explicitly
enable native search. If consent and network policy allow, many providers can
fall back to DuckDuckGo and then Bing on failure or when no results match.
Both Exa options, Bing, Baidu HTML and private DuckDuckGo endpoints keep the
query on the selected service. The search receipt records each attempt. When a Han-only query falls back from DuckDuckGo
without `provider = "baidu_html"`, the note or error suggests opting in to
`[search] provider = "baidu_html"` or configuring a keyed search provider.
Missing configuration and network-policy denials fail closed without sending
the query to another provider.

**Third-party search consent.** `[search] third_party` decides whether a
search may be sent to a third-party search service: every backend except the
active route's provider-native search and a self-hosted `base_url` endpoint
(SearXNG, or a DuckDuckGo-compatible endpoint with `provider = "duckduckgo"`).
Keyless Firecrawl, DuckDuckGo, Bing and Baidu HTML scraping and the keyed
services are third-party.

- `"ask"` (default): the first search that would use a third-party service in
  an interactive session raises a **Third-party web search** card: choose the
  search provider agents use (or **Any**), then **Enable** or **Don't use
  search**. Enable saves `third_party = "on"` (and `provider` when you choose
  one), and the search then gets the approval it would have had with `"on"`:
  in a posture that asks before a web search, its own approval card follows.
  Don't use search saves `third_party = "off"` and the agent continues without
  searching. A remembered approval never answers this card, and a timeout or a
  stopped turn saves nothing. If config.toml cannot be written, the choice
  still applies for the rest of the session, sub-agents included. In the TUI
  the card ignores Enter, its letter shortcuts and clicks for a moment after it
  appears, so typing ahead cannot answer it.
- `"on"`: third-party search runs without asking.
- `"off"`: no third-party search service is contacted; provider-native search
  and a self-hosted `base_url` still work.

When the key is unset and search is already set up — a pinned `provider`,
`CODEWHALE_SEARCH_PROVIDER`, a Tavily key, `[search] api_key` /
`CODEWHALE_SEARCH_API_KEY`, or `FIRECRAWL_API_KEY` — it behaves as `"on"`.
Unattended runs (`codewhale exec`, automations and other turns with nobody to
answer) never raise the card, and for them `"ask"` behaves as `"on"`.
Sub-agents and Fleet workers never raise it either; a sub-agent of an
interactive session follows the person's answer and, until there is one, does
not contact a third-party search service. `"off"` is honored everywhere: in a
profile or managed `[search]` table it also holds over the person's own saved
choice, and a person's own `"off"` holds under a managed `"on"`. Change it with
`/config search.third_party ask|on|off|reset`. `ask` saves an explicit prompt
even with a pinned provider. Only `reset` removes the key. Running
sessions read it and the saved `provider` together before each web search, so
a provider saved in one session applies to the others from their next search.
`CODEWHALE_SEARCH_PROVIDER`, a profile or managed `[search]` table, and a
provider set for one session with `/config search.provider` (without `--save`)
still take precedence over the saved one.

**Provider-native search.** On routes whose provider offers its own web-search
tool (OpenAI, xAI, Anthropic, DeepSeek, Kimi and others), that search can run
ahead of the configured provider. It is a separate model call on the active
route. `[search] native` decides the order:

- unset (default): native search leads only when no search provider is
  configured; a provider chosen in `[search] provider`,
  `CODEWHALE_SEARCH_PROVIDER`, or a Tavily key wins;
- `native = true`: native search leads even when a provider is pinned;
- `native = false`: native search is never used.

Native citations are link-checked before they are returned. Each cited URL is
requested through the same guarded fetch as `Web` fetch (SSRF, DNS and redirect
checks, `[network]` policy): a `HEAD`, then a one-byte ranged `GET` when `HEAD`
is refused, at most four at a time and five seconds each. The request uses the
address as it will appear in `results`, without userinfo, fragment or
credential-like query parameters; an address whose query string repeats the
search query is not requested and is removed. Only sources that
answer with a 2xx status stay in `results`; the receipt lists each removed one
as `citation_unverified` with its reason. When no citation passes, or when the
query asks for `recency` (no native search tool can enforce a time window), the
search falls through to the configured provider. A citation whose host the
`[network]` policy denies is removed. A citation whose host the policy would
ask you about is not fetched: it stays in `results` and the receipt records it
as `citation_unchecked` until you allow the host.

The provider's prose answer is returned whole in a separate
`unverified_synthesis` field: it is the provider model's summary, and neither
its claims nor its links are checked. Oversized tool output spills to a session
artifact the model can page back.

**Recency and locale.** `recency` and `locale` are forwarded where the
backend's API takes them, and the search receipt reports each as honored or
ignored:

| Backend | Recency | Locale |
| --- | --- | --- |
| Firecrawl | `tbs=qdr:d/w/m/y` | `country` from the region (`de-DE` → `DE`); a bare language is ignored |
| Tavily | `time_range` | not sent (Tavily takes country names) |
| SearXNG | `time_range` | `language`, as given |
| Serply | not sent (undocumented) | `hl` language, `gl` country |
| SearchApi | `time_period=last_day/last_week/last_month/last_year` | `hl` language, `gl` country |
| SpecStream | not sent (no time window parameter) | two-letter `language`, `country` |
| TinyFish | `recency_minutes` for the day, week, month or year | two-letter `language`, `location` country; ignored when neither can be sent |
| SerpApi | `tbs=qdr:d/w/m/y` | `hl` language, `gl` country; Chinese `Hans`/`Hant` select `zh-cn`/`zh-tw` |
| DeepSeek | not sent | not sent (`localization` takes an IP address) |
| Provider-native | declined; the search falls through to the configured provider | not sent |

Recency is rounded up to the backend's nearest window (day, week, month,
year), so `recency = 10` searches the last month. Other backends ignore both
knobs and say so in the receipt.

For a private/internal search service that serves DuckDuckGo-compatible HTML,
keep `provider = "duckduckgo"` and set `base_url`; Codewhale appends the `q`
query parameter to that endpoint and applies network policy to its host.
Custom endpoints do not fall back to public Bing. `CODEWHALE_SEARCH_BASE_URL`
can override this per process; `DEEPSEEK_SEARCH_BASE_URL` remains accepted as
the legacy alias.

**SearXNG** ([docs](https://docs.searxng.org/dev/search_api.html)) uses the
configured instance's JSON API. Set `provider = "searxng"` and
`base_url = "https://your-searxng.example"`; Codewhale calls
`/search?q=...&format=json`. Codewhale does not use a public SearXNG instance
by default because public instances often disable JSON output or rate-limit API
traffic.

Self-host it as a separate process (Docker is fine); Codewhale never bundles or
manages the search engine itself:

- Enable JSON on the instance (`settings.yml`, `search.formats` must include
  `json`) and restart it. An HTML-only instance answers the API with HTTP 403;
  Codewhale reports that as a JSON/API-access problem on the SearXNG hop rather
  than silently returning no results.
- Bind it to loopback, or to a host and port your network policy allows. The
  instance keeps its own engine list, limiter, and limits.
- Point Codewhale at it with `[search] provider = "searxng"` and `base_url`
  (required; either the root URL or the `/search` endpoint). No instance ships
  as a default, and none is discovered automatically.
- `codewhale doctor --probe-search` sends a transport-only `HEAD` to that
  origin — no `q=`, no credentials, no redirects, no audit receipt — so a green
  probe proves reachability and network-policy admission, not that JSON is on.

Confirm the JSON API itself before assuming a Codewhale bug:

```sh
curl -sS "$BASE/search?q=codewhale&format=json" | jq '.results[0] | {title,url,score}'
```

Codewhale ranks the returned rows by `score`, highest first, and applies
`max_results` to that ranking; rows an instance reports without a usable score
keep their original relative order.

**Searching Chinese, Japanese and Korean sources.** If a keyless search
misses a Chinese page, try separate searches for `安装教程`, `安装 教程` and
`安裝教學`. The search backend decides how to split words. Codewhale keeps
the original query and does not send extra requests for spelling variants.
To try a different index, set `[search] provider` to `"baidu"`, `"bocha"` or
`"metaso"` with a key for that service. The selected service receives the query.

With Bing or DuckDuckGo, pass a region to `web_search` when it matters.
For example, use `"locale": "ja-JP"` for `東京天気` or `"ko-KR"` for Korean
results. A query containing common Han characters without kana, Hangul or
an explicit locale defaults to `zh-CN`. For Taiwan or Hong Kong use `zh-TW`
or `zh-HK`.

**Metaso** ([metaso.cn](https://metaso.cn)) requires a user-supplied key. Set
`METASO_API_KEY` or `[search] api_key`; Codewhale does not ship a shared key.

**Firecrawl** ([docs](https://docs.firecrawl.dev/sdks/cli)) searches Firecrawl
Cloud without a key using its bounded per-IP daily quota. Set
`FIRECRAWL_API_KEY` or `[search] api_key` for authenticated limits. Codewhale
sends no `Authorization` header in keyless mode.

**Baidu** uses Baidu AI Search at
`https://qianfan.baidubce.com/v2/ai_search/web_search`. Set
`BAIDU_SEARCH_API_KEY` or `[search] api_key`. This is a search-tool backend
only; it does not add a Baidu model provider.

**Sofya** ([sofya.co](https://sofya.co)) returns full extracted page content
rather than snippets. Set `[search] api_key` to your `ay_live_...` key, or the
`SOFYA_API_KEY` env var. This is a search-tool backend only; it does not add a
Sofya model provider.

**Serply** ([serply.io](https://serply.io)) returns Google organic results with
title, URL, and snippet. Set `[search] api_key` to your Serply key, or the
`SERPLY_API_KEY` env var. This is a search-tool backend only; it does not add a
Serply model provider.

**SearchApi** ([searchapi.io](https://www.searchapi.io)) returns Google organic
results with title, URL, and snippet from
`GET https://www.searchapi.io/api/v1/search?engine=google`. Set `[search] api_key`
to your SearchApi key, or the `SEARCHAPI_API_KEY` env var. The API honors `num`
up to 10 and clamps larger values. A query Google answers with nothing comes
back as HTTP 200 without `organic_results`; Codewhale treats that as zero
results (so the usual DuckDuckGo degradation applies), not as an error. Some
lower-ranked rows carry a `google.com/goto?url=...` redirect as their link; they
are passed through unchanged. This is a search-tool backend only; it does not
add a SearchApi model provider.

**SpecStream** ([docs](https://specstream.ai/docs)) returns ranked web sources
with title, URL, and snippet from
`GET https://api.specstream.ai/v1/web-search?speed=fast`. Set
`provider = "specstream"` (`spec-stream` and `spec_stream` are also accepted) and
supply `[search] api_key` or the `SPECSTREAM_API_KEY` env var. Results are read
from `data.sources`; a source with an empty snippet uses its joined
`highlights`, and a source without a URL is skipped. After an HTTP error the
search falls back to DuckDuckGo, then Bing, and the search receipt records that
SpecStream was unavailable. This is a search-tool backend only; it does not add
a SpecStream model provider.

SpecStream is off until you choose it, and setting `SPECSTREAM_API_KEY` alone
does not select it. Codewhale sends the search text (`q`), the result count
(`num`), `speed=fast` and, when a locale is given, `language` and `country`.
SpecStream keeps every charged call in your SpecStream account's history, and
[its API documentation](https://specstream.ai/docs/search-api.md) states no
retention period. An account API key with `finds:read` can read that history
back. Do not send searches that should not be stored there.

**TinyFish** ([docs](https://docs.tinyfish.ai)) uses TinySearch, TinyFish's web
search API for agents, and returns ranked results with title, URL, and snippet
from `GET https://api.search.tinyfish.ai/`. Set `provider = "tinyfish"`
(`tiny-fish`, `tiny_fish` and `tinysearch` are also accepted) and supply `[search] api_key`
or the `TINYFISH_API_KEY` env var. Results are read from `results`; a result
without a title or URL is skipped. The API has no count parameter, so Codewhale
keeps the first `max_results`. Codewhale rejects queries over 2,000 characters
locally before contacting TinyFish, without trying a fallback provider.
After an HTTP error, a failed connection or a response that is not valid
JSON, the search falls back to DuckDuckGo, then Bing, and the search receipt
records that TinyFish was unavailable; a successful response over 1 MiB or with
an undecodable body is an error without a fallback. This is a search-tool
backend only; it does not add a TinyFish model provider.

TinyFish is off until you choose it, and setting `TINYFISH_API_KEY` alone does
not select it. Codewhale sends the search text (`query`) and, when you specify a
time window, `recency_minutes`. It sends any two-letter language and country
codes it can extract from the locale as `language` and `location`, respectively.
Without a locale, TinySearch defaults to US English. These codes are hints, so
results can still appear in another language.

[TinyFish's terms of service](https://www.tinyfish.ai/terms) allow it to use
what you send, including your search queries, to train and improve its AI models.
We found no opt-out in the terms as read on 2026-12-24. Do not send searches
that should not be used this way.

**SerpApi** ([Google Search API](https://serpapi.com/search-api)) uses
`GET https://serpapi.com/search.json` with `engine=google`. Set
`[search] provider = "serpapi"` (also `serp-api` or `serp_api`). Codewhale
uses `[search] api_key` first, then `SERPAPI_API_KEY`. Setting that environment
variable alone makes SerpApi available on the consent card but does not
select it. SearchApi (`searchapi`) is a separate service with a different key.

Each request reads one page of `organic_results` in order, with title, link
and optional snippet. Codewhale filters domains locally and caps the result
count at `max_results` (up to 10). An empty search and a provider failure
both use the usual fallback chain, with different reasons in the receipt.
A response over 1 MiB stops the search without fallback.

SerpApi receives the search text, any supported filters and the API key in
the HTTPS query string. Avoid logging request URLs, including at proxies.
Codewhale does not follow redirects. SerpApi can store searches in your
[search archive](https://serpapi.com/search-archive-api); do not send private
queries.

**DeepSeek** ([docs](https://api-docs.deepseek.com/guides/search)) uses
`POST https://api.deepseek.com/v1/tools/search`. Set `provider = "deepseek"`
(`deep-seek` and `deepseek-search` are also accepted) and supply `[search] api_key`
or the `DEEPSEEK_API_KEY` env var, in that order. The saved DeepSeek model-provider
key is not reused by this search backend. A query longer than 128 Unicode
characters is refused, not shortened. The backend clamps counts to 1–50; the
shared search tool currently caps requests at 10 results. Query operators such
as `site:`, `lang:`, `after:`, and `before:` are passed through; the `recency`
and `locale` knobs are ignored. Results include title, URL, and snippet, falling
back to summary when a snippet is empty.

**Tavily** ([tavily.com](https://tavily.com)) is selected automatically when a
Tavily key is present and no provider is pinned: `TAVILY_API_KEY` set, or
`[search] api_key` / `CODEWHALE_SEARCH_API_KEY` in the `tvly-` family. Doctor
reports that as `source: tavily key`. Autodetect is runtime-only — Codewhale
never writes `[search] provider` for it, and `TAVILY_API_KEY` is never merged
into `[search] api_key`. An explicit `[search] provider` or
`CODEWHALE_SEARCH_PROVIDER` always wins, so `provider = "firecrawl"` keeps
Firecrawl even with a Tavily key in the environment. Pinned `tavily` accepts
any non-empty `[search] api_key` and is configured by that key or
`TAVILY_API_KEY`; with both empty it fails closed.

```toml
[search]
provider = "firecrawl" # also duckduckgo | bing | tavily | bocha | metaso | searxng | baidu | volcengine | sofya | serply | deepseek | searchapi | specstream | tinyfish | serpapi
# base_url = "https://search.example/" # optional with provider = "duckduckgo"; required with "searxng"
# api_key = "YOUR_KEY" # optional for firecrawl; required by the other API providers
# native = false # provider-native search: unset = only when no provider is configured
# third_party = "ask" # ask | on | off: may searches go to a third-party service
```

## Local Media Attachments

Use `@path/to/file` in the composer to add local text file or directory context
to the next message. Use `/attach <path>` for local image/video media paths, or
`Ctrl+V` to attach an image from a local clipboard or an explicitly forwarded
X11/Wayland clipboard. SSH terminal paste without a forwarded graphical display
is text-only; use the local terminal's paste command (`Cmd+V` on macOS or
`Ctrl+Shift+V` on Linux/Windows), and use `/attach <path>` for remote image
files. OpenSSH loopback X11 displays are detected automatically. For an
explicitly forwarded Wayland or non-loopback X11 display, set
`CODEWHALE_SSH_CLIPBOARD=graphical`; set it to `terminal` to force terminal
transfer instead of an ambient remote display. DeepSeek's public Chat
Completions API currently accepts text message
content, so media attachments are sent as explicit local path references instead
of native image/video payloads.
Attachment rows appear above the composer before submit; move to the start of
the composer, press `↑` to select an attachment row, then press `Backspace` or
`Delete` to remove it without editing the sample text by hand.

## Managed Configuration and Requirements

codewhale supports a policy layering model:

1. user config + profile + env overrides
2. managed config (if present)
3. requirements validation (if present)

By default on Unix:
- managed config: `/etc/codewhale/managed_config.toml`
- requirements: `/etc/codewhale/requirements.toml`

On Windows the default directory is `%ProgramData%\Codewhale`. Legacy
`/etc/deepseek/` files are not read; administrators move them to the canonical
directory.

Requirements file shape:

```toml
allowed_approval_policies = ["on-request", "untrusted", "never"]
allowed_sandbox_modes = ["read-only", "workspace-write"]
```

If configured values violate requirements, startup fails with a descriptive error.

`codewhale exec` follows a managed approval policy the same way the terminal does.

Any `sandbox_denied_read_paths` set in managed (or user) configuration apply to
Codewhale's built-in read-side tools (listed under the read deny-list above) and
to sandboxed shell commands only. Full
Access with its default `danger-full-access` sandbox (not a narrower configured
`sandbox_mode`), `external-sandbox` and a missing wrapper run shell
commands without the local sandbox wrapper, so the read deny-list does not stop
shell reads there, and it does not apply to MCP servers.

## Notes On `codewhale doctor`

`codewhale doctor` follows the same config resolution rules as the rest of the
TUI. That means `--config`, `CODEWHALE_CONFIG_PATH`, and the legacy
`DEEPSEEK_CONFIG_PATH` are respected, and MCP/skills
checks use the resolved `mcp_config_path` / `skills_dir` (including env overrides).

To bootstrap missing MCP/skills paths, run `codewhale setup --all`. You can
also run `codewhale setup --skills --local` to create the owned project
`.codewhale/skills` directory. Project skills load after workspace trust.

Plain `codewhale doctor` prints a short verdict: whether Codewhale is ready,
what works, what needs attention and the next step. `codewhale doctor --full`
prints every check (versions, installations, paths, sessions, setup state, API
keys, MCP servers, skills, tools, plugins, storage, tool dependencies and
platform); `--all` adds every resolved path and secret-backend detail. The
`--check-updates`, `--probe-mcp`, `--probe-search` and `--fix` flags print the
full report, because their results live in its sections. `--brief` asks for the
short verdict explicitly, keeps it with `--fix` (the repair plan follows), and
is rejected with `--full`, `--all`, `--check-updates`, `--probe-mcp` and
`--probe-search`. With `--installs` it prints only what needs attention.

Plain `codewhale doctor`, `codewhale doctor --full` and
`codewhale doctor --json` are structural and offline by default. They do not check the release service, hosted provider
APIs, local provider endpoints, or MCP processes, and they do not load a
workspace credential `.env`. Use `--check-updates`,
`--probe-api`, `--probe-local`, or `--probe-mcp` to opt into the corresponding
live boundary; `--probe-local` may start a desktop-managed service such as
Ollama, and with no model connected it reports whether Ollama is running. Only
the explicit API/local probe paths may load workspace credential
`.env` values. Live flags conflict with `--json`, so machine-readable doctor
output is always offline. Top-level keys include `version`, `paths`, `secret_backend`,
`config_path`, `config_present`, `workspace`, `api_key.source`,
`api_key.availability`, `base_url`,
`default_text_model`, `mcp`, `skills`, `tools`, `plugins`, `sandbox`,
`platform`, `api_connectivity`, and `capability`. CI consumers should rely on
`api_key.source` (`config_declared`/`env_declared`/`external_auth_declared`/
`secret_store_unprobed`/`secret_store_unavailable`/`oauth_unprobed`/
`external_consent`/`none`/`local_runtime`/`unknown`) and
`api_key.availability`
(`present`/`not_required`/`not_probed`/`unavailable`/`unknown`) rather than parsing the
human-readable `doctor` text. Source is declaration metadata, not proof that a
credential exists or works. Only a non-empty, non-sentinel literal config value
is structurally `present`; no-auth and local routes are `not_required`. Environment,
external-auth, OAuth, consent, and secret-store declarations remain `not_probed`
and cannot make structural Setup or Fleet readiness true. A secret-store sentinel
on a named/custom endpoint that is prohibited from using the shared store is
`secret_store_unavailable`/`unavailable`, while `unknown` remains reserved for
the absence of a supported structural conclusion. Exact and whitespace-wrapped
legacy sentinels are never treated as literal credentials. The structural
loader still honors safe environment routing/model/policy fields, but it never
materializes environment HTTP headers, sandbox API keys, or search API keys;
only an explicit API/local probe switches to the normal credential-loading
path. An opted-in update check also emits only typed generic failures: untrusted
release metadata and transport errors are not echoed.

If configuration loading or validation fails, `doctor --json` returns nonzero
and prints a bounded JSON error envelope with
`status = "error"` and `error.kind = "config_validation"`. It does not emit a
normal route or capability report—or the underlying possibly sensitive error—
for an invalid configuration.

MCP entries are configuration diagnostics unless an explicit MCP command is
run. `mcp.probe_scope` is `configuration`, `mcp.live_health_checked` is false,
and each server separates `checks.configuration` / `checks.command` from
`checks.process_reachable`, `checks.protocol_initialized`, and
`checks.backend_tool_health`. The latter three remain `not_checked` in doctor
output. Run `codewhale mcp validate` to explicitly start enabled servers and
verify protocol initialization/discovery; backend health still requires an
appropriate explicit tool call. Doctor reports only safe structural MCP fields:
URL userinfo/path/query/fragment and raw command arguments, environment values,
header values, and token material are omitted. Provider URLs follow the same
rule and expose only `scheme://host[:explicit-port]`.

The `capability` key contains per-provider capability info derived from
static knowledge (release docs, API guides) rather than live API probes.
Top-level sub-keys: `resolved_provider`, `resolved_model`, `context_window`,
`max_output`, `thinking_supported`, `cache_telemetry_supported`,
and `request_payload_mode`.

Use `capability.context_window` and `capability.max_output` for model-limit
checks in CI scripts; do not treat `capability.max_output` as the per-turn
request budget. Use `capability.thinking_supported` to decide whether to
configure reasoning effort.

## Setup status, clean, and extension dirs

`codewhale setup` accepts a few flags beyond the existing `--mcp`,
`--skills`, `--local`, `--all`, and `--force`:

- `--status` — print a compact one-screen status (api key, base URL, model,
  MCP/skills/tools/plugins counts, sandbox, `.env` presence). Read-only and
  network-free; safe to run in CI. If `.env` is missing and `.env.example` is
  present in the workspace, the status output points at `cp .env.example .env`.
- `--tools` — scaffold `~/.codewhale/tools/` with a `README.md` describing the
  self-describing frontmatter convention (`# name:` / `# description:` /
  `# usage:`) and an `example.sh` that follows it. The directory is
  intentionally not auto-loaded; wire individual scripts into the agent via
  MCP, hooks, or skills.
- `--plugins` — scaffold `~/.codewhale/plugins/` with a `README.md` and an
  `example/plugin.toml` plus a namespaced example Skill. Bundles are discovered
  read-only, untrusted, and disabled; review them through `/plugin` before
  enabling. Bundles activate declared Skills, MCP servers, commands, agent
  profiles, and hooks after review. See
  [PLUGIN_BUNDLES.md](PLUGIN_BUNDLES.md).
- `--all` now scaffolds MCP + skills + tools + plugins together.
- `--clean` — list `~/.codewhale/sessions/checkpoints/latest.json` and
  `offline_queue.json` if they exist. Legacy
  `~/.deepseek/sessions/checkpoints/` files are not scanned automatically; set
  `CODEWHALE_HOME=~/.deepseek` for a one-off legacy cleanup. Pass `--force` to
  actually remove matched files. This never touches real session history or the
  task queue.

`--status` and `--clean` are mutually exclusive with the scaffold flags.

## Why the engine strips XML/`[TOOL_CALL]` text

codewhale sends and receives tool calls only over the API tool channel
(structured `tool_use` / `tool_call` items). The streaming loop in
`crates/engine/src/core/engine.rs` recognizes a fixed set of fake-wrapper start
markers — `[TOOL_CALL]`, `<codewhale:tool_call`, `<tool_call`, `<invoke `,
`<function_calls>` — and scrubs them from visible assistant text without ever
turning them into structured tool calls. When a wrapper is stripped, the loop
emits one compact `status` notice per turn so the user can see why their
visible text shrank. Treat any change that re-enables text-based tool
execution as a regression; the protocol-recovery tests in
`crates/tui/tests/integration/protocol_recovery.rs` lock the contract.

## Model-bound redaction (`[redaction] model_bound`)

Codewhale masks credential-looking values in tool output **before it is sent
to an upstream model** — the "model boundary". A file read by a tool can
contain a configured API key, a bare provider token, or a credential-shaped
opaque string, and the model must not see those bytes. This backstop is
separate from the display/export scrubbers: it decides what the model itself
can quote back, and it is deliberately conservative (`CredentialShaped`
policy, see `crates/config/src/persistence.rs`), so ordinary code and config
stay byte-exact while keys, JWTs, bearer tokens, PEM blocks, and long opaque
runs are masked.

Turning that masking **off** is a security decision, so it is not a plain
boolean:

```toml
[redaction]
model_bound = "disabled"   # "enabled" (default) | "disabled"
```

Setting `"disabled"` only records a *request*. It takes effect only when all
of these are true:

1. You restart the interactive TUI.
2. The startup gate appears and you press `1`/`Y` on its first stage
   ("confirm and disable"). This only advances to a second, final-confirmation
   stage - the gate repeats the red warning and asks "are you really sure?".
3. On that second stage you press `1`/`Y` again. The gate is rendered with the
   same explicit-key discipline as workspace trust - `Enter` never confirms by
   reflex, and `2`/`U` on the second stage steps back.
4. Only that second confirmation persists a receipt to
   `~/.codewhale/redaction-state.json` (next to `config.toml`) and rebuilds
   the engine with masking off for the rest of this launch and future ones.

The receipt is bound to the config it was made against and is valid only
while that config still requests `"disabled"`. Setting `model_bound` back
to `"enabled"` - or rewriting `config.toml` in any way after the
confirmation - invalidates it, so requesting `"disabled"` again later
asks for a fresh confirmation on the next launch. The receipt checks both the
config contents and modification time; missing, unreadable, or malformed config
and older receipts without this binding keep masking enabled. Legacy-home
installs store the receipt beside their resolved config file.

Until a confirmation exists, the effective mode is always `"enabled"`:

- Choosing `2`/`U` ("keep masking on") leaves the config field untouched, so
  the next launch asks again. Edit the field back to `"enabled"` to stop being
  asked.
- Non-interactive entry points (`codewhale exec`, hooks, automations, headless
  agents) never confirm anything and never apply an unconfirmed request.
- Routing/classification summaries and durable goal-state text keep their own
  always-on redaction regardless of this switch; the opt-out exists so the
  model can quote file bytes for exact edits, not to relax stored state.

The config value itself is forgiving: `true`/`false`, `"on"`/`"off"`, and
`"enabled"`/`"disabled"` (any casing) all parse, with `false`/`"off"` meaning
`"disabled"`.

A confirmed opt-out still sends your configured API keys to the provider you
are already talking to. Only use it when the model must read and edit files
that contain real credentials.

### Stored sessions

The masking runs once, when tool output enters the transcript, so saved
session files (`~/.codewhale/sessions/*.json` and their checkpoints) and
Runtime API thread items (their text and tool metadata) do not store a
credential-shaped value from tool output. With the confirmed opt-out above,
tool output is stored as the model saw it.

Sessions with an external agent are the exception: their tool, command and file
change items are saved as the agent reported them. `codewhale doctor --full` and
`codewhale sessions scrub-secrets` (below) check those items too.

Not yet masked: large outputs spilled to `~/.codewhale/tool_outputs`, shell
completion evidence artifacts, and tool-call *inputs* (for example a
`curl -H "Authorization: Bearer …"` command line). `doctor` and
`scrub-secrets` do not check those either.

Sessions saved by builds before this change may still hold credentials in
their tool output; nothing rewrites them automatically. `codewhale doctor --full`
reports them under **Stored Sessions** (it checks the newest 50 files), and
this command finds and masks them across every saved session:

```sh
codewhale sessions scrub-secrets          # report only
codewhale sessions scrub-secrets --apply  # rewrite the affected files
```

`--apply` rewrites each file under the same per-session lock a save takes,
so it never loses a concurrent save. A session that is still open can write
its in-memory copy back on its next save, so close open sessions first, and
rotate any credential that was exposed — masking a stored copy cannot un-leak it.

### Session storage

Each conversation is one JSON file in `~/.codewhale/sessions`. Those files are
the record. Every save raises `metadata.revision`, so two copies of one session
can be put in order. Codewhale 0.10.6 and earlier drop this number when they
save; the next save by a current version sets it again from the clock, above the
earlier values unless the clock was set back. Two things sit beside the files.

**Index.** When a store has 64 or more sessions, Codewhale keeps a small
SQLite index in `sessions/.index` so the session list, picker, search and
retention read only the files that changed. It holds titles and workspace
paths, so it is readable only by you. It is never sent anywhere. It is only a
cache: delete it or damage it and Codewhale rebuilds it from the session
files. Files written by another version or another running copy of Codewhale
are noticed and read again. Smaller stores have no index, and one left from a
larger store is removed.

**Compacted sessions.** Archived sessions can be compressed. This is never
automatic unless you turn it on:

```sh
codewhale sessions compact                    # report only
codewhale sessions compact --apply            # compress
codewhale sessions compact --restore          # report only
codewhale sessions compact --restore --apply  # back to plain files
```

`--apply` moves each archived session that has been idle for at least seven
days to `sessions/.archived/YYYY/MM/DD/<id>.json.xz`, by creation date. The
compressed copy is read back and compared with the original before the original
is removed. Sessions that are open, in use by a running Codewhale server or
waiting for crash recovery are left alone, and so are attachments and saved
tool output. One run starts no new file after 30 minutes; run it again to
continue. Files that cannot be read are listed and skipped. Use
`--older-than-days` to choose a longer idle time.

Compacted sessions keep their ids. They stay in the list and still open,
export, fork, search and delete. Changing one turns it back into a plain file.
The files are ordinary xz, so `xz -d` also reads them.

**Before you use an older version.** Codewhale 0.10.6 and earlier cannot see
compacted sessions. Run `codewhale sessions compact --restore --apply` first.
It restores every file exactly as it was. Until you do, do not run
`sessions archive prune --orphans-only` with the older version: it would treat
the saved history of compacted sessions as left over.

To compact a little after each launch, set this in `config.toml`. Each launch
starts no new file after one minute. Quitting stops the work at once and keeps
the original of any file in progress:

```toml
[sessions]
compact_in_background = true
```

`codewhale exec --ephemeral` saves no session. See [MODES.md](MODES.md) for what
it does keep.
