# Installing plugins

> 阅读简体中文版：[zh_hans/PLUGINS.md](zh_hans/PLUGINS.md)。

To create a bundle, start with [Write your first Codewhale plugin](PLUGIN_AUTHORING.md)
and its runnable Skills example.

This is the walkthrough for the `/plugin install` on-ramp.
[PLUGIN_BUNDLES.md](PLUGIN_BUNDLES.md) remains the contract for the bundle
format (`plugin.json`, compatible `kimi.plugin.json` or
`.claude-plugin/plugin.json`, `.codex-plugin/plugin.json`, or legacy `plugin.toml`), discovery, validation, and
the trust/enable lifecycle — this document covers how bits get onto disk in
the first place.

Everything you add to Codewhale is a plugin. A skill, an MCP connector and a hook
are each a plugin, or part of one, and each has a kind: Skill, Connector, Hook,
Command. A skill you set up by hand is a plugin of the kind Skill, a server you
configure is a plugin of the kind Connector, and a hook you configure is a plugin
of the kind Hook. They are managed under Plugins →
Skills, Connectors and Hooks in the terminal, and Customize › Skills, Connectors and
Hooks on the desktop. Their files, trust rules and commands (`/skills`, `/mcp`,
`/hooks`) do not change. Kind labels also appear on the
parts inside a plugin bundle's detail. "Connection" is the word for a model
provider or another agent; it is not a kind of plugin.

## Choose what to add

| What you need | Use | Starting point |
| --- | --- | --- |
| Reusable instructions that work through your existing tools | A plugin that adds a skill | `/skills`, then `/skill <name>`; [Skills](SKILLS.md) |
| A reviewed bundle of workflows, tools, commands or agent profiles | A plugin bundle | `/plugin marketplace list`; [first-party catalog](https://github.com/codewhale-hq/codewhale-plugin-marketplace) |
| Tools or context from a particular local process or remote service | A plugin that adds an MCP connector | `/mcp`; [MCP setup](MCP.md) |

A plugin can combine skills, Markdown commands, Fleet agent profiles, hooks,
MCP servers and AI-provider declarations. Tools come from an MCP server or an
experimental native plugin; there is no generic application-UI component in
the bundle manifest. Computer Use's Mac helper and Chromewhale's browser
extension have their own setup after plugin review.

An MCP connector is one of two kinds: a local process over stdio, or a remote URL over
Streamable HTTP. Legacy SSE is available when the server still supports it.
User-configured remote servers can use environment-backed credentials or the
host's OAuth login. A reviewed plugin can declare a remote URL alone to use
Codewhale's browser sign-in. Codewhale binds the grant to the reviewed plugin
and URL. An explicit credential mapping keeps that connector on its manual
setup path. Installation alone leaves the account disconnected.

A local stdio server that you configure directly or add through a native
Codewhale manifest runs with your operating system account's access.
Filesystem roots in a manifest do not restrict that process. Local servers
imported from other plugin formats [require an OS sandbox](CLAUDE_PLUGIN_COMPAT.md#connectors).
They stay off on Windows and on Linux without bubblewrap.

For example, configure [Cloudflare's public documentation server](https://developers.cloudflare.com/changelog/post/2026-10-22-cloudflare-mcp-servers-retire-sse/)
directly, or install the `cloudflare-docs` plugin when you also want its skill:

```sh
codewhale mcp add --from-catalog cloudflare-docs
codewhale mcp connect cloudflare-docs
codewhale mcp tools cloudflare-docs
```

`codewhale mcp catalog` lists the services that can be added this way; see
[Connector catalog](MCP.md#connector-catalog).

Choose one setup for that server. `connect` is a diagnostic connection; it does
not attach tools to an already running session. In an existing terminal session,
run `/mcp reload` after changing configuration.

## Bundle compatibility

| Format | Supported boundary |
| --- | --- |
| Native `plugin.json` or legacy `plugin.toml` | Reviewed declarative adapters above; [manifest contract](PLUGIN_BUNDLES.md) |
| Claude `.claude-plugin/plugin.json` | Skills, commands, agents, hooks and MCP servers; a part that cannot run is left out by name; [compatibility details](CLAUDE_PLUGIN_COMPAT.md) |
| Codex `.codex-plugin/plugin.json` | Skills, connectors and hooks; apps that need a ChatGPT account are left out by name |
| `kimi.plugin.json` | Skills, commands, agents and MCP servers; a part that cannot run is left out by name |
| Local DSH package | Explicit preview and exact-hash import through `/plugin import dsh`; experimental native runtime, not blanket DSH compatibility or release qualification; [current evidence and limits](DSH_PLUGIN_COMPAT.md) |

Native TypeScript plugins require `extension_host = true` under `[features]`
and fresh capability review. LSP, requested filesystem roots and lifecycle mutation
remain inventory-only. Third-party DSH plugins' complete workflows are not established by
an import succeeding. An imported DSH plugin's UI is served only on the seats the Engine admits ([details](DSH_PLUGIN_COMPAT.md#plugin-ui-dshclient)). Other applications' plugin
directories and credentials are not borrowed.

`/plugin suggest <task>` is a local, read-only companion: it ranks already
installed bundles (name, keywords, description, bundled skill names, declared
hosts) and available marketplace catalogs, including the bundled snapshot and
catalogs you have added with `/plugin marketplace add`.
It explains the match and gives the next review, enable, or catalog-install
step, but never installs, trusts, or enables a bundle on its own.

## Saved marketplace size

The combined list of catalogs in `marketplaces.json` can use up to 1 MiB.
Codewhale counts the file as it will be saved, including JSON formatting.
If a catalog would exceed the limit, Codewhale keeps the previous list.
Try a smaller catalog or remove one you no longer need before trying again.
This check leaves files that already exceed the limit untouched.

## How Codewhale offers plugins

Codewhale is helpful about plugins, not pushy. The rules:

- **The Plugins screen starts with what you have.** The filters are Installed,
  Marketplace, Skills, Connectors, Hooks and Command. Installed starts with the
  [Computer Use switch](PLUGIN_MARKETPLACE.md#computer-use-across-versions).
  It also lists your plugins, suggests tools such as Playwright and Chrome
  DevTools, and links to the full Marketplace. Suggestions omit plugins you
  already have or asked to hide. Choosing one shows what it does and what
  it can access. Nothing is downloaded or added until you confirm. Marketplace
  rows name the author and say why something can't be installed.
- **One proactive surface.** In the terminal, sending a task can show one quiet
  toast when the prompt matches an installed-but-idle plugin or a catalog
  candidate you do not have yet, for example `/plugin trust supabase` or
  `/plugin marketplace install <catalog> supabase`. Nothing appears while you
  type, and nothing is appended to your message to advertise plugins.
- **One switch.** With `contextual_tips` off, no plugin guidance appears
  anywhere. Required notices and your own `/plugin` commands still work. Saved
  with `/config contextual_tips off --save`, the switch covers Desktop too:
  agents are not told how to offer a setup, and an offer that arrives anyway is
  answered **Not now** without being shown.
- **One budget.** Plugin offers share the per-session guidance budget with
  other tips. In the interactive TUI the model can call
  `request_plugin_install` once per session to ask you to review a plugin the
  task needs; a second call fails. Exec, ACP, and runtime-API sessions do not
  get the tool.
- **Desktop asks in the conversation.** A Desktop agent can ask one question to
  connect a service from the connector list or to review a plugin from
  Codewhale's catalog, and Desktop shows it as a setup card. **Not now**
  settles that service or plugin for the session: a repeated offer is answered
  **Not now** without being shown. You can still set it up in Connectors or
  Plugins. Codewhale forgets the answer when it restarts. Computer Use is not
  set up this way: the card sends you to Settings to turn it on.
- **Built-ins are never advertised.** Inspect existing bundles in `/plugin list`
  and Plugins before installing another copy. Older CLI releases embedded
  Computer Use as a built-in. The current switch manages a user plugin.
  See [Computer Use across versions](PLUGIN_MARKETPLACE.md#computer-use-across-versions).
- **Specific terms only.** Generic words (accessibility, browser, chrome,
  docs, screenshot, web, wiki, …) and Codewhale's own vocabulary (agent, code,
  data, MCP, model, session, tool) never trigger an offer, so asking why an
  MCP server is stuck does not suggest a vendor's plugin. Distinctive names,
  phrases and domains still do. The matcher and the marketplace's
  `check-marketplace.mjs` share one stoplist.
- **Only what runs here.** Plugins whose `when.os` excludes this OS are not
  offered.
- **Review before acting.** A model-requested row offers Review. Its button
  opens the existing Plugins inventory: Installed for an installed bundle,
  Marketplace for a suggestion that is not installed. Nothing is installed,
  trusted, or enabled by that click. Choose the inventory's explicit action;
  trust still reviews the exact installed content before activation.
- **Reversible dismissal.** Esc clears a non-empty draft first, then hides the
  row for this session only. "Don't suggest again" is the explicit,
  persisted choice. `/plugin dismissals` lists both kinds, and
  `/plugin dismissals reset [<name>]` lets suggestions offer a plugin again.
- **Discovery is passive.** Find new plugins in these docs,
  `/plugin marketplace list`, Plugins, and the browser guide below.

Codewhale does not invent a remote plugin URL; missing plugins are suggested
only from available catalogs. On-disk bundle changes still toast
`/plugin reload` on send and between turns.

## Browser: pick one

Several options can drive a browser. They differ in whose browser it is and
what it can see.

| Option | Whose browser | Good for |
| --- | --- | --- |
| `chrome-devtools` MCP (`/mcp recommendations`) | A Chrome it drives, which can include signed-in pages | DevTools-level inspection and performance work |
| Playwright MCP (`/mcp recommendations`) | A fresh, isolated profile with `--isolated` | Scripted flows and testing without your identity |
| Computer Use browser tools (off until reviewed) | One it launches, in a profile of its own | Browser steps inside a wider desktop task |
| Chromewhale (developer preview, `codewhale-hq/codewhale-plugin-marketplace`) | Yours, already open, in your own Chrome profile; load unpacked | Reading or acting on the tab you are looking at, one granted site at a time |

None of these is offered to you proactively. Add the one that fits the job.

## Sources

`codewhale install <spec>`, `codewhale plugins install <spec>`, and
`/plugin install <spec>` use the same installer.
The shell entry does not start a model or require model credentials. Both keep
bundles disabled and untrusted until you explicitly review and enable them.

```sh
codewhale install git:github.com/example/plugin@v1.0.0
codewhale install npm:@example/plugin@1.0.0
codewhale install ./local-plugin
```

Git shorthand supports GitHub archives only; refs must be a single safe segment.
Use the existing HTTPS archive URL plus `#path=...` for a nested bundle.
Npm requires an exact version and a native plugin manifest in the tarball.
No git hooks, npm lifecycle scripts, dependency installation or Pi executable
extensions run. A ref names the requested revision, not an integrity signature;
review still binds the exact downloaded bytes. Tags can move: pin a commit for
immutable GitHub selection. Updates of version-pinned sources retain that version.
Network approval and archive safety checks are unchanged.

The original source forms remain available:

```text
/plugin install ./path/to/bundle            # local directory (copied)
/plugin install github:owner/repo           # GitHub archive of the default branch
/plugin install https://example.com/x.tar.gz  # direct tarball URL
```

There is no registry index and no `git clone` in v1 — tarball-only fetching
keeps the size cap and no-symlink guarantees of the installer. Downloads are
gated by the per-domain network policy: an unknown host returns a
"needs approval" error naming the host (`/network allow <host>`, then retry),
a denied host aborts without touching disk. Allowing a host never lets a
download reach a local or private address: every request and redirect refuses
loopback, private, link-local and cloud-metadata destinations, including a host
name that resolves to one.

The fetched tree must contain **exactly one** bundle root — a directory
holding a `plugin.json`, compatible `kimi.plugin.json`,
`.claude-plugin/plugin.json`, `.codex-plugin/plugin.json`, or legacy `plugin.toml`
manifest. Parts of a Kimi, Claude or Codex bundle that cannot run here are left out by name, with the reason in the
review. A bundle with nothing usable is refused. Bundles land in
the user plugins root at `~/.codewhale/plugins/<name>/`, where `<name>` is the
manifest's plugin name.

Claude bundles keep their metadata in `.claude-plugin/plugin.json` and their
components at the bundle root. The importer supports skills, commands, agents,
and MCP servers declared inline, in root `.mcp.json` (flat server map or an
`mcpServers` wrapper), or in a file the manifest names. Claude `http` transport maps to Streamable HTTP. Relative
sources in a `.claude-plugin/marketplace.json` catalog resolve from the marketplace
repository root. The whole bundle remains subject to the same review hashes and
path checks as native plugins.

Remote MCP headers can name credentials without embedding them: exact
`Bearer ${ENV_NAME}` authorization values become `bearer_token_env_var`, and
exact `${ENV_NAME}` header values become `env_headers`. Import reads no credential
values. A server with a literal credential or a compound template is left out.

Installing a remote MCP declaration does not complete its
authentication. Start sign-in from Codewhale after reviewing the imported
connector. If it names an environment variable, supply that credential through
the reviewed mapping. See
[what each part becomes](CLAUDE_PLUGIN_COMPAT.md#plugin-packages).

## What a plugin page shows

Opening a plugin, or reviewing it before you trust it, shows two pages. Use the
left and right arrow keys to move between them. The title shows which page you
are on, and the keys at the bottom name the other page.

- **Page one** is in plain words: what the plugin does, what it adds, what it
  can access and its status. It lists every program it starts, with the exact
  arguments, every address it connects to, and the names of the environment
  variables it reads or sends. Values are never shown. If a connector limits its
  tools, the page names them. Anything the plugin asks for that isn't used right
  now says so. If Codewhale found problems, or the plugin host could not run the
  plugin, the page says how many problems there are.
- **Page two**, Technical details, has the hashes, ids, source and paths, the
  full text of any problems, recent plugin host messages, the names of settings
  you configured, and connector settings such as timeouts and whether a
  connector is required.

`/plugin show <name>` prints page one, and `/plugin show <name> details` prints
the full technical text. The confirmation command is the same on both pages, and
you still press `y` twice to confirm. `codewhale plugins show` and its `--json`
output keep their technical form. The shell wording changed only for Agent Teams:
until you review it yourself, `codewhale plugins list`, `codewhale plugins show`
and the `review` text in `show --json` say it "comes with Codewhale" instead of
naming an unrecorded reviewer. The `list --json` fields are unchanged.

`/plugin marketplace preview` on a plugin you already trust shows its page and
asks for nothing, so looking at a running plugin leaves it on.

Agent Teams comes with Codewhale and is on by default, so its page says that
instead of naming a reviewer. It needs the plugin host. While the host is off,
Agent Teams does not run and its row says so.

## The guided flow

Installing never activates anything. The command places the bits, then drops
you straight into the standard capability review:

```text
/plugin install github:someone/neat-plugin
→ Installed plugin 'neat-plugin' to ~/.codewhale/plugins/neat-plugin.
  It is disabled and untrusted. Review its requested authority below…
  <full inventory, permissions, MCP authority render>
  /plugin trust neat-plugin <content-hash>.<capability-hash>

/plugin trust neat-plugin <paste the token>   # records the hash-bound receipt
/plugin enable neat-plugin                    # activates for this workspace
```

In `codewhale plugins show <name> --json` and `codewhale plugins status --json`,
`trust` describes whether
Codewhale accepts this installation. `approved_by` identifies the source of
the decision. `personal_review` is true only when a person approved this
version through a review prompt. An unattended command can grant trust
without recording a personal review.

This is the same review render and confirmation token as `/plugin trust
<name>` — trust is the strict hash-bound receipt flow, not an advisory marker.
If the bundle's content or declared capabilities change, the receipt stops
matching and the plugin goes inactive until you review again.

## Update and uninstall

```text
/plugin update <name>      # re-download, byte-compare, atomic swap if changed
/plugin disable <name>     # required before uninstall
/plugin uninstall <name>   # deletes the bundle and prunes its state entry
```

- `update` re-downloads the recorded source. Identical bytes are a no-op; a
  changed bundle is swapped atomically and its trust receipt is automatically
  invalidated (the hash no longer matches), so re-review is forced before the
  plugin can activate again. For a local install, it stages a fresh copy of the
  recorded source directory; keep that authoring directory available. Editing
  the installed copy does not update its source. See the
  [local authoring loop](PLUGIN_AUTHORING.md#4-iterate-and-review-changes).
- `update` retains the recorded repository revision, npm version, archive URL
  and bundle selector. Refreshing a catalog does not retarget that source. To
  select a newer catalog pin, follow
  [Changing an installed pin](PLUGIN_MARKETPLACE.md#changing-an-installed-pin).
- `uninstall` refuses enabled plugins (disable first), deletes the bundle
  directory, and removes its persisted trust/enablement entry.

## Shell CLI

Run the full plugin lifecycle from a shell without starting a session:

```sh
codewhale plugins install <spec> [--json]
codewhale plugins show <name> [--json]
codewhale plugins status [name] [--json]
codewhale plugins trust <name> [--review-token TOKEN --yes] [--json]
codewhale plugins enable <name> [--json]
codewhale plugins disable <name> [--json]
codewhale plugins update <name> [--json]
codewhale plugins uninstall <name> [--yes] [--json]
codewhale plugins revoke <name> [--json]
codewhale plugins restage <name> [--json]
```

- `install` uses the same installer as `codewhale install <spec>` and leaves the
  bundle disabled and untrusted.
- `show` prints the same capability review as `trust` without prompting or
  changing trust state.
- `update` re-reads the recorded source and reports `updated to <version>` or
  `already current` (or the network-approval message when a host needs
  approval).
- `uninstall` disables an enabled plugin first, then removes it. In a terminal
  it asks `Remove <name> <version>? [y/N]` unless `--yes` is given; without a
  terminal or with `--json`, `--yes` is required.

## Safety rules

- Every install carries an `.installed-from` provenance marker. The installer
  **refuses to overwrite or delete** a bundle that lacks it — hand-placed
  bundles under `~/.codewhale/plugins/` are never clobbered.
- Tarballs are size-capped and extracted into a private staging directory
  first; path traversal (`..`, absolute paths) and symlinks/hard links inside
  the bundle are rejected, and the destination only appears via an atomic
  rename after every check passes.
- Install pre-checks the name against builtin and workspace bundles so a
  higher-precedence bundle cannot silently shadow (or be shadowed by) the
  install.
- Newly installed bits are always **disabled and untrusted**; enablement only
  ever happens through the explicit trust review above.
- Bundled first-party plugins (such as `agent-teams`) materialize a read-only staged snapshot with their verified `CONVERSION.json` closure and authorize `GET /v1/apps/plugins/{selector}/ui` on a fresh profile before `plugins/state.json` exists, while honoring managed-policy blocks, `CODEWHALE_DISABLE_BUNDLED_AGENT_TEAMS`, and immediate `412` revocation on disable.

## Add a catalog

Use `/plugin marketplace add <alias> <source>` or send the same alias as
`name` and source as `path` to `POST /v1/apps/marketplaces`. A source can be
a file, a public HTTPS JSON document, or a GitHub document pinned to a full commit
such as `git:github.com/owner/repo@<40-hex-commit>/.claude-plugin/marketplace.json`.
Only the pinned repository form can resolve a remote catalog's relative plugin
folders. A standalone web catalog needs remote archive or package sources.

For a signed release use `signed:<Ed25519-public-key>:https://host/index.json`.
Obtain the unpadded base64url public key independently from the publisher.
The Engine checks the signed release, its seven-day maximum lifetime and every
archive's SHA-256 pin. Re-add the same source to refresh its candidates.
While a source is registered, the Engine refuses a lower sequence number or
different metadata at the same number. Removing it clears that history.

Network policy must already allow the catalog host. The URL must not contain
credentials or a query. Reading an index never installs, enables, trusts or
updates a plugin. Select a candidate, then review the downloaded bundle.
