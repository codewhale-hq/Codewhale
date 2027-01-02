# Plugin bundles

> 阅读简体中文版：[zh_hans/PLUGIN_BUNDLES.md](zh_hans/PLUGIN_BUNDLES.md)。

Codewhale supports a deliberately small plugin-bundle boundary: a bundle may
contribute declarative Skills, MCP configuration, Commands, Agent profiles,
and Hooks through Codewhale's existing engines. Unsupported declarations stay
inventoried instead of disabling a mixed bundle. Discovery alone never
executes, enables, trusts, downloads, updates, or installs anything.

This document owns the bundle formats, discovery,
validation, and the trust/enable/runtime contract. [PLUGINS.md](PLUGINS.md)
owns how bits get onto and off disk — the `/plugin install`, `update`,
`uninstall`, and `suggest` on-ramp. Compatible Claude Code bundles use the same native adapters; their supported subset is
[CLAUDE_PLUGIN_COMPAT.md](CLAUDE_PLUGIN_COMPAT.md).
For a runnable native example and explicit OpenCode/DSH data conversion, see
[Write your first plugin](PLUGIN_AUTHORING.md).

## Discovery and precedence

Codewhale scans only its own roots, looking in each `<name>/` directory for a
manifest named `plugin.json` (the native Agent Plugins v1.0.0 format),
`kimi.plugin.json` (Kimi Code's format), `plugin.toml`
(the legacy Codewhale format, still fully readable),
`.claude-plugin/plugin.json` (Claude's format), or `.codex-plugin/plugin.json`
(Codex's format):

- User: `~/.codewhale/plugins/<name>/`
- Workspace: `<workspace>/.codewhale/plugins/<name>/`

A bundle that publishes multiple formats is read through `plugin.json` first,
then `kimi.plugin.json`, then the legacy `plugin.toml`, then
`.claude-plugin/plugin.json`, then `.codex-plugin/plugin.json`. When a `plugin.json` without
`extensions["net.codewhale"]`, or a `kimi.plugin.json`, sits beside a Claude
or Codex manifest, the parts of that manifest are added to it.
Open `/plugin` and use the [Computer Use switch](PLUGIN_MARKETPLACE.md#computer-use-across-versions)
to install and review Computer Use. The plugin updates independently of the Engine.
The switch starts off and only controls the installed user plugin.
The native Mac helper is installed separately for permission setup and the
computer-control indicator. See the [Computer Use guide](https://github.com/codewhale-hq/codewhale-cu-plugin).

User plugins take precedence over workspace plugins. Symbolic-link roots,
manifests, component paths, and nested component files fail closed.
Historical built-in snapshots and receipts remain untouched for older binaries;
the current Engine neither creates nor discovers a built-in Computer Use copy.
Install and review the user plugin once when upgrading from that layout.

New user and workspace bundles are always untrusted and disabled. Discovery is
read-only and does not inspect any other application's extension or credential
directories: ambient roots such as `.claude/plugins` or `.cursor/plugins` are
never scanned.

Pre-v0.9.1 `overrides.json` enablement was intentionally not imported as
trust; every bundle activates only through the content-hash and
`codewhale-plugin-capabilities-v3` activation-policy review below.

## Manifest

All supported encodings parse into the same internal manifest, so validation, hashing,
review, and runtime behavior are identical downstream. On-disk auto-migration
between them is deliberately not performed; `/plugin export <name>
<target-dir>` publishes a loaded bundle as a spec-valid Agent Plugins v1.0.0
directory without modifying the installed one.

### `plugin.json` (Agent Plugins v1.0.0)

The standard's manifest root is closed: `$schema`, `name`, and the optional
well-known fields (`version`, `displayName`, `description`, `author`, `homepage`,
`repository`, `license`, `privacyPolicyUrl`, `termsOfServiceUrl`, `keywords`,
`extensions`). An unknown root key is named in the review and has no effect.
Client-specific data lives under `extensions`, keyed by
reverse-domain namespace: unknown vendor namespaces are ignored, never
rejected — that is what lets a bundle authored for another client load here —
while unknown keys inside Codewhale's own `extensions["net.codewhale"]`
namespace are rejected rather than silently dropped.

Names follow the standard's rule: 1–64 lowercase ASCII letters, digits, or
internal single `-`/`.`, starting and ending alphanumeric, never `--` or `..`.
A `skills/` directory in the bundle root is picked up automatically; other
component locations, `capabilities`, `when`, and `display_name` ride in
`extensions["net.codewhale"]`.

MCP servers cannot live in `plugin.json` (the root is closed); they live in a
sibling `mcp.json` under `mcpServers`, with `stdio`, `streamable-http`, or
`sse` transports (`type` may be omitted and is inferred from `command` vs
`url`). Codewhale-only server options — timeouts, tool filters, env-backed
credentials, enablement — ride per-server under `extensions["net.codewhale"]`.
The `env` names `PLUGIN_ROOT` and `PLUGIN_DATA` are reserved by the standard.
Codewhale sets both for every server it starts from a `plugin.json` bundle, and
fills in `${PLUGIN_ROOT}` and `${PLUGIN_DATA}` in `args`, `env` and `cwd`. A server
that sets a value of its own is left out by name. See
[the folder names](CLAUDE_PLUGIN_COMPAT.md#connectors).

### `plugin.toml` (legacy Codewhale format)

```toml
schema_version = 1

[plugin]
name = "example"
version = "0.1.0"
description = "Example instruction and MCP bundle"
author = "Example Author"

[skills]
path = "skills"

[commands]
path = "commands"

[agents]
path = "agents"

[hooks]
path = "hooks"

[mcp_servers.local]
command = "node"
args = ["server.js"]
cwd = "mcp"

[mcp_servers.remote]
url = "https://example.invalid/mcp"

[capabilities]
network_hosts = ["example.invalid"]

[when]
os = ["macos", "linux", "windows"]
binaries = ["node"]
```

Legacy TOML names are 1–64 lowercase ASCII letters, digits, or internal
hyphens. A pre-versioned manifest without `schema_version` still parses, with
a migration warning from `/plugin validate` (and `0.0.0` displayed when
`[plugin].version` is missing). An unknown top-level table or field is a
parse error (`deny_unknown_fields`), reported by byte offset without echoing
manifest values.

### Validation

Component paths must be relative, contained, present, and free of symbolic
links or Windows reparse points (including junctions and mount points). The v1
schema rejects unknown MCP fields, ambiguous local/remote
transport combinations, unbounded lists/timeouts, and overlapping tool
filters.

In a JSON manifest one bad entry does not refuse the bundle. A server in
`mcp.json`, a path in a list or a skill that breaks these rules is left out by name
with its reason, and the rest is reviewed. A legacy `plugin.toml` is refused as a
whole.

Remote MCP URLs must use HTTPS, except for explicit loopback HTTP endpoints.
They cannot contain user information or a fragment, and a query may not carry a
credential (`plugin.toml` allows no query). A fixed header may not be a credential
or a header Codewhale controls (`plugin.toml` allows no fixed header):
authentication must name a source environment variable through
`env_headers` or `bearer_token_env_var`. A remote bundle that declares
`capabilities` must list exactly the normalized host set used by its endpoints in
`capabilities.network_hosts`, and for any other JSON manifest the review derives that
set; endpoint scheme, normalized host, port, and path
remain bound to the review. Redirects are limited and must retain that exact
normalized origin. Reviewed remote transports use an explicit no-proxy HTTP
client: plugin bundles never read or use ambient `HTTP_PROXY`, `HTTPS_PROXY`,
or `NO_PROXY` values, because proxy credentials and proxy observation are
outside the reviewed authority. User-authored MCP configuration keeps its
existing explicit proxy support.

Local stdio environment entries in a `plugin.toml` must use exact `${SOURCE_ENV}`
references. A JSON manifest may also use a fixed value, `${SOURCE_ENV:-value}` or a
mix of the two, unless the name or the value looks like a credential.
The review shows destination and source names, but never reads or prints a
variable's value. Plugin children inherit only Codewhale's base secret-scrubbed child
environment plus those reviewed mappings; credential-capable proxy variables
and the broader compatibility environment used by user-authored MCP
configuration are not inherited ambiently. Absolute arguments and parent
traversal are rejected; contained bundle entrypoints are frozen to their
staged paths before spawn.

Every stdio argument is shown losslessly as a JSON string during review.
Common credential-bearing flags and known literal token shapes are rejected
from argv; credentials must instead use a reviewed environment mapping.
For browser sign-in, declare only the remote URL. Once the person reviews the plugin
and starts sign-in, Codewhale handles discovery, login, refresh and credential storage.
The grant belongs to the reviewed bundle and endpoint. A manifest that declares
its own OAuth fields fails validation.

### Active and inactive component surfaces

Codewhale activates declarative `[skills]`, `[mcp_servers.*]`,
`[commands]`, `[agents]`, and `[hooks]` components from its content-addressed
runtime snapshot. Commands use markdown command files, Agents use Fleet TOML
profiles or Claude-style Markdown agent files, and Hooks use `HooksConfig` TOML files.
Hooks from a Claude plugin keep their own format and
[run in the OS sandbox](CLAUDE_PLUGIN_COMPAT.md#hooks); hooks from TOML files run
with your permissions, like the hooks in your own config. The review lists the event
and command of both. A component may name one file
or a directory of the corresponding files. Ordinary user/workspace commands
and Agent profiles keep precedence over plugin contributions; trusted project
hooks run after plugin hooks.

The manifest can additionally inventory the following inactive surfaces.
Those declarations stay hashed, reviewed, and displayed, but do not activate
and no longer disable the whole bundle:

```toml
[lsp]           # TOML alias: [lsp_servers]
path = "lsp"

[native]        # TOML alias: [native_extension]
path = "native/index.mjs"

[capabilities]
filesystem_roots = ["workspace"]
network_hosts = ["api.example.invalid"]
lifecycle_mutation = true
```

(In a `plugin.json` bundle the same tables ride under
`extensions["net.codewhale"]`.)

The accept/reject behavior is deliberately loud, never silent:

- Compatibility is per-component: `full` when every declared surface has an
  adapter (or the bundle is empty), `partial` when supported components can
  activate beside named inactive surfaces or parts that were left out, and `unsupported` when the bundle
  only declares surfaces Codewhale cannot activate yet. The same versioned
  activation policy (v3) drives those labels, the runtime adapters, and the
  capability hash. Executing LSP or native code must change that policy,
  which changes the capability hash and forces re-review. v1 and v2 trust
  receipts fail closed as `capabilities-changed`.
- **`native` under the experimental plugin host.** With
  `[features] extension_host` on, the policy becomes v4 and `native` is an
  active adapter: each entry is one `.mjs`, `.js` or `.mts` ES module file that the
  TypeScript plugin host imports. A directory or any other file reports
  an error in `/plugin validate` and review and prevents activation. Its tools
  always use `Required` approval;
  Full Access, Bypass, or an exact session grant for the reviewed build can
  satisfy that gate without a prompt. Toggling the flag
  re-reviews every plugin. See
  [tool rules](EXTENSIONS.md#tool-rules).
  The [plugin author guide](EXTENSIONS.md) includes a tested typed example,
  diagnostic workflow and Node's erasable-TypeScript restrictions.
- A **recognized-but-inactive** declaration (`lsp`, `native`, a non-empty
  `capabilities.filesystem_roots`, or
  `capabilities.lifecycle_mutation = true`) parses and is validated like any
  component (contained, present, link-free). It is counted in the inventory,
  hashed into the capability receipt, shown in review and
  `/plugin show <name> details` as inactive, and never executed (for `native`, only while the plugin host
  flag is off). A reviewed, trusted, applicable mixed bundle
  can still be enabled: supported declarative components become active, and
  the inactive surfaces stay named as inactive.
- An **all-unsupported** bundle can be reviewed and trusted, but `/plugin
  enable` fails closed and names the inactive surfaces. There is nothing
  Codewhale can honestly activate.
- An **unrecognized** section or field in Codewhale's own formats is a validation
  failure, not an inventory entry: unknown top-level TOML tables, unknown MCP
  server fields in `plugin.toml`, and unknown keys inside
  `extensions["net.codewhale"]` are all rejected outright. An unknown
  `plugin.json` root key is named in the review, and an `mcp.json` server with an
  unknown field is left out by name. Another vendor's `extensions` namespace is
  skipped, as the standard requires.
- A bundle whose every part was **left out** is refused, with the reasons.
- `capabilities.network_hosts` is not a future surface: it is enforced today,
  and must exactly match the normalized host set of the bundle's remote MCP
  endpoints (so it cannot be declared without them, or omitted with them).
- `capabilities.host_services` names the host services a bundle's native code
  asks to use (`workspace`, `llm`, `network`, `settings`, `catalog`,
  `terminal`, `remote`). It is hashed into the capability receipt only when it
  is not empty, so bundles that ask for nothing keep their review. Asking
  grants nothing: only a review that showed the services does, and this
  version offers none yet. See
  [Host services](EXTENSIONS.md#host-services).

A successful environment or health check is never treated as trust.

### A DeepSeek Harness package with Codewhale's own kinds

When a local folder has a DeepSeek Harness `package.json` (`dsh.bundle`), new local installs and previews take the DSH importer even when a sibling `plugin.json` is present. That sibling `plugin.json` may declare only Codewhale's own declarative kinds (`commands`, `agents`, and `hooks` under `extensions["net.codewhale"]`) plus standard root metadata, whose descriptive fields are ignored in favor of `package.json` and recorded in `CONVERSION.md` / diagnostics.

- **Identity and version:** `plugin.json`'s `name` must match the plugin name derived from `package.json`; `version`, if given in both files, must be equal.
- **No overlapping or forbidden declarations:** `skills`, `native`, `lsp`, `providers`, `capabilities`, `when`, `display_name`, and `icon` in `plugin.json`, a sibling `mcp.json`, a root `skills/` folder not declared by a DSH patch row, and any other manifest spelling (`kimi.plugin.json`, `plugin.toml`, `.claude-plugin/plugin.json`, `.plugin/plugin.json`, `.github/plugin/plugin.json`) are refused. Declaring `hooks` in `plugin.json` alongside a DSH hook-bridge row is also refused.
- **Project plugins unchanged:** project-scoped bundles under `.codewhale/plugins/<name>/` are still discovered by `plugin.json` alone; updating an already-installed `path:` Codewhale bundle keeps reading it by its Codewhale manifest even if `package.json` is added later.

## Review, trust, and enablement

Use the in-session command surface:

```text
/plugin list
/plugin validate example
/plugin show example
/plugin show example details
/plugin enable example
```

The first `enable` opens a two-page review. Page one says in plain words what
the bundle does, what it adds and everything it can access. Page two has the
source, component inventory, requested permissions, sanitized MCP endpoints,
full content and capability hashes, and inactive declarations. Confirming either
page runs the same exact command:

```text
/plugin trust example <full-content-sha256>.<full-capability-sha256>
```

Run that exact command only after reviewing the bundle. The confirmation token
uses both complete SHA-256 receipts rather than display prefixes. The
capability receipt is the v3 digest: it still hashes the complete inventory
and also binds this build's activation policy (which adapters are executable
versus inventoried-only). Trust first
copies the complete reviewed tree into a Codewhale-owned, content-addressed
runtime snapshot and records the matching receipt; it does not activate
anything.
Then run `/plugin enable example` again. Trust and enablement are separate:

- `/plugin disable example` stops contribution while preserving trust.
- `/plugin revoke example` removes trust while preserving the enablement bit;
  the bundle remains inactive until reviewed again.
- `/plugin reload` rebuilds the current workspace registry when files have
  changed on disk.
- `/plugin status [name]` shows the existing inventory or one bundle's state
  and diagnostics. `/plugin restage <name>` restores a missing runtime snapshot
  only when its source still matches the enabled review and current policy.
  It preserves the receipt and generation; an existing changed snapshot is
  refused and needs review.

Normal runtime loading also attempts that verified recovery for missing
snapshots. A failed automatic attempt keeps its reason and requires an explicit
retry for the same review. Recovery does not authorize changed source bytes.

From a shell, `codew plugins status [name] [--json]` inspects the same captured
plugin roots without carry-forward, cleanup or recovery writes. A built-in
whose review needs upgrade carry-forward can therefore appear unreviewed
until normal runtime loading. `codew plugins restage <name> [--json]` performs
an explicit verified repair. Use `/plugin reload` in an already running
terminal session to refresh its registry after a repair from another process.

The same review and state changes are available from a shell:

- `codew plugins trust <name> [--json]` prints the review that `/plugin trust`
  shows, with its bundle review token, and changes nothing. In a terminal it
  then asks once whether to trust.
- `codew plugins trust <name> --review-token <token> --yes` trusts without a
  prompt, and only if the bundle review token still matches the installed
  content and capability set. The token is `<content-hash>.<capability-hash>`
  and ties trust to that exact content. It is not a record that anyone read
  the review, and `plugins status --json` prints both of its halves. It is
  also not the host-service review token described in
  [EXTENSIONS.md](EXTENSIONS.md): the command never asks for that one.
- `codew plugins enable|disable|revoke <name> [--json]` make the same state
  changes as the slash commands. Trust never enables a bundle.

Every trust records who approved it, and `plugins status` shows it. Every
command the agent runs carries the agent's mark, the variable
`CODEWHALE_AGENT_PROJECT` set to the session's project, whatever the sandbox
or permission mode: shell commands, persistent terminal sessions, verifier and
test runs, code run in the Python kernel (`repl` blocks and RLM), and MCP
servers the agent starts with `start_mcp_server`. Under Auto-Review, shell and
verifier commands also set `CODEWHALE_AGENT_POSTURE=auto_review` alongside
`CODEWHALE_AGENT_THREAD_ID`, `CODEWHALE_AGENT_TURN_ID`, and
`CODEWHALE_AGENT_TOOL_CALL_ID`, recording the approver as the agent in
Auto-Review with that provenance instead of the plain command line. Processes
Codewhale starts that are not the agent's commands carry no mark: hooks, MCP
servers from your configuration, and `/plugin trust` typed in the terminal
app. With the mark, a trust or an `enable` is recorded as the
agent's, for that project only, including a prompt answered through a
terminal; it is never recorded as yours. The agent may trust only a plugin it
installed with `codewhale install` from a folder inside that project, read
from the bundle's `.installed-from` record; anything else is refused and left
to you. That record shows where the files came from, not who wrote them.
Without the mark, a `--yes` trust is recorded as the command line and grants
no host service, and a prompt answered in your own terminal is recorded as
yours.

The agent's shell commands that run `plugins trust` or `plugins enable` go
through the session's approval like any other shell command: Ask asks you,
Auto-Review's reviewer judges, and Full Access runs them, so a Full Access
agent can trust and enable a plugin it wrote, for its own project. The mark is
a label, not a lock: in Full Access the agent could remove it, which shows in
the command it runs. Where an OS sandbox applies, it keeps plugin state
read-only, so a trust from inside it fails when it writes. `disable` and
`revoke` are never held for you.

(`/plugin install`, `update`, and `uninstall` place, replace, and remove the
bits themselves and always drop into this same review — see
[PLUGINS.md](PLUGINS.md). `/plugin suggest` ranks installed bundles and
any locally added marketplace catalogs; sending a matching task can toast the
same next step without installing anything. Nothing is written into the
model's request to advertise a particular plugin. In Desktop the request
explains how to ask for a setup the task needs, unless `contextual_tips` is
off. The full offering policy is in
[PLUGINS.md](PLUGINS.md#how-codewhale-offers-plugins).)

Trust, enable, restage, disable, revoke, and reload rebuild the current workspace's
Skills, MCP, Commands, Agent profiles, and Hooks immediately. Each persisted
transition advances a per-bundle generation under a stable cross-process lock.
A generation change cancels in-flight MCP work, removes cached catalog
entries, terminates an idle plugin stdio child, and denies persisted queued
Skills carrying the older authority receipt.

The review distinguishes remote MCP endpoints from local stdio MCP servers.
Local stdio servers in native Codewhale manifests run with the user's
filesystem and network permissions. Imported local servers
[require an OS sandbox](CLAUDE_PLUGIN_COMPAT.md#connectors) and stay off
when it is unavailable. The review shows the command, argument count,
working directory, environment variable names and the applicable restrictions.
It keeps environment and header values private. MCP tool approval still applies after the
server starts.

Trust receipts live in `~/.codewhale/plugins/state.json`. Atomic owner-only
writes record the full content hash, capability hash, reviewed capability
inventory, generation, and review time, with the latest 32 reviews retained as
a bounded audit trail. Malformed or unsupported state is not overwritten: all
bundles fail closed until the state file is repaired or moved.

The content hash covers the manifest, complete bundle tree, and executable
shape in deterministic path order, including local MCP entrypoints and
companion assets. Staging is bounded, rejects symbolic links and unsupported
file kinds (plus every Windows reparse point and hard-linked files), uses an
atomic destination swap, and applies owner-only runtime permissions or ACLs
through validated object handles on Windows. The capability hash covers the
normalized component and permission inventory. A source or staged-content
edit, capability change, or unsafe runtime-root replacement invalidates the
receipt deterministically; an already-enabled bundle becomes inactive until
it is reviewed again. This is the same invalidation `/plugin update` relies
on: replaced bytes stop matching the receipt, forcing re-review.

## Runtime behavior

An active bundle must be enabled, trusted for its current hashes, applicable to
the host, and free of validation errors. A reviewed mixed bundle may be
active, but only supported components in the reviewed v3 activation mask are
consumable. Unsupported components remain listed, hashed, reviewed, and
inactive.

- Skills are exposed only as `<plugin>:<skill>`. The model-facing catalogue and
  `load_skill` use an in-memory snapshot bound to the reviewed staged tree,
  rather than reading a mutable source path at execution time. `load_skill`
  revalidates source, stage, receipt, workspace, and generation immediately
  before releasing content and fails closed on drift. Queued messages persist
  the same provenance and repeat that check at dispatch. `/skills inspect`
  identifies the reviewed bundle without exposing its mutable source path.
- MCP server names are exposed as
  `plugin-<plugin-name-byte-length>-<plugin>-<server>` so hyphens in either
  component cannot create an authority collision. Disabled or untrusted
  bundles are denied again at the headless MCP adapter. Authority is checked
  before connection, immediately before every lazy stdio spawn, after
  transport construction, and before each tool/resource/prompt operation.
  Persisted generation/enablement/trust state is also watched while an
  operation is in flight, so disable, revoke, or another cross-process state
  transition cancels the operation and terminates a plugin stdio child. Full
  source and staged-tree hashes are revalidated at dispatch/catalogue
  boundaries; the runtime does not continuously re-hash those trees during an
  already-running MCP call. Source or stage drift therefore fails the next
  boundary and drops the stale connection/catalogue entry, but is not claimed
  to interrupt a call already executing. Every failure includes instructions
  to reload, review, trust, and enable the bundle again.
- Commands load after ordinary user/workspace commands and saved workflows, so
  existing definitions keep precedence and collisions are visible. The
  palette hides a revoked command immediately; dispatch rechecks the full
  receipt before expanding its body and reports a visible denial on stale
  input.
- Agent profiles join the Fleet roster below explicit config, personal, and
  workspace profiles but above built-ins. Roster collisions retain the
  existing visible shadow record. Every Agent spawn rebuilds from the current
  registry and rechecks the selected plugin profile's authority before its
  prompt or route can be used.
- Hooks merge after global hooks and before trusted project hooks. Foreground
  Hooks recheck authority immediately before process spawn; background Hooks
  check before enqueue and again at dequeue so a queued, revoked Hook cannot
  start later.
- Plain launch, resume, fork, exec, and serve each construct an immutable
  workspace-scoped registry before constructing their plugin-backed catalogues.
- Constitution, repository instructions, permission rules, sandbox policy,
  and MCP tool approval continue to outrank plugin instructions.

`/plugin list`, `show`, `suggest`, and `validate` perform no network requests,
process launches, credential reads, or configuration writes. Reviews render
structural argv as lossless JSON strings and environment provenance without
values. Credential-bearing argv is rejected at manifest validation;
plugin-originated errors suppress URL query, authentication, argv, and
environment material. Legacy executable tools under `[tools].plugin_dir`
remain a distinct system and are listed under `/plugin tools`; they cannot
approve themselves or replace built-in tools (see
[CONFIGURATION.md](CONFIGURATION.md#script-tools-and-overrides)).

## Explicit non-goals

Federated marketplace catalogs (`/plugin marketplace add|list|show|remove|install`)
parse local Kimi-, Claude-, Codex-, and Codewhale-format catalog documents; see
the marketplace section below (`/plugin install` fetches
one reviewed source, and `/plugin suggest` ranks only what is already
installed), no ambient compatibility discovery, no automatic trust, no
plugin-managed OAuth credentials, no LSP adapter or MCP subscription adapter, no
native plugin runtime outside the experimental `extension_host` flag, no
foreign executable plugin runtime import, and no on-disk auto-migration of a
legacy `plugin.toml` to `plugin.json`. The explicit offline
[OpenCode/DSH converter](PLUGIN_AUTHORING.md#convert-an-existing-plugin) supports
selected portable Skills, static Streamable HTTP MCP declarations, and
explicitly packaged Node `.mjs`, `.js`, or `.cjs` MCP servers selected with `--stdio-root`.
Local source and dependencies are copied for the same native installation,
capability review, hash-bound trust and enable flow; conversion executes no
code or package manager. It does not migrate arbitrary bundles or reproduce
another client's runtime or policy.
The other capabilities above remain later work rather than implied support.

For a reviewed, fixed HTTP connector without credential fields, Codewhale
can handle [sign-in on the host](MCP.md#plugin-contributed-mcp). The Linear
and Notion workflows use this route. Review the service and tool list before
enabling a workflow. Installing it does not sign you in or approve a write.

## Marketplace catalogs (#5311)

`/plugin marketplace` reads LOCAL catalog documents in the real published
schemas (Kimi, Claude, Codex, Codewhale native; Codex via its policy markers)
and renders every candidate with an honest install plan:

```text
/plugin marketplace add <name> <path>   # parse a local catalog file (no network)
/plugin marketplace list                # catalogs + candidates + diagnostics
/plugin marketplace show <name>          # one catalog in detail
/plugin marketplace remove <name>        # forget a catalog (plugins unaffected)
/plugin marketplace preview <catalog> <candidate>
/plugin marketplace install <catalog> <candidate>
```

- `add` never fetches anything: it reads one local JSON file (≤4 MiB, regular
  files only, symlinks refused) and stores the parsed catalog next to the
  plugin state file.
- Catalog tiers and provenance (`official`, `curated`, …) are **display
  only** — they never grant trust, enablement, or installation.
- Foreign policies are visibly ignored: a Codex `INSTALLED_BY_DEFAULT` entry
  is listed with a `NO_AUTO_INSTALL` warning and nothing is installed until
  an operator runs the install verb.
- Catalog npm package declarations, `command:` sources and non-tarball URLs
  are listed as `not installable` with the reason. Explicit
  `/plugin install npm:package@1.2.3` and `codewhale install npm:package@1.2.3`
  instead fetch an exact-version npm registry tarball containing a native plugin
  manifest. They do not run npm lifecycle scripts or install dependencies; see
  [install sources](PLUGINS.md#sources).
- `install` routes through the same reviewed installer as `/plugin install`:
  the bundle lands disabled and untrusted, and enters the hash-bound trust
  review before anything activates.
