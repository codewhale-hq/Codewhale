# Claude Plugin Compatibility

> 阅读简体中文版：[zh_hans/CLAUDE_PLUGIN_COMPAT.md](zh_hans/CLAUDE_PLUGIN_COMPAT.md)

Codewhale treats Claude Code skill folders as instruction bundles when they are
plain `SKILL.md` directories, and it installs Claude plugins part by part. It does
not run Claude Code's own plugin runtime.

## Skill folders

- Workspace or global `.claude/skills/<name>/SKILL.md` directories discovered by
  the normal skill registry.
- GitHub or tarball installs that contain one selected skill directory such as
  `skills/<name>/SKILL.md`, `.agents/skills/<name>/SKILL.md`,
  `.claude/skills/<name>/SKILL.md`, or a nested package layout ending in
  `skills/<name>/SKILL.md`.
- Companion files inside the selected skill directory, such as `references/`,
  `examples/`, or scripts that are only used after the skill is explicitly
  loaded and trusted.

## Plugin packages

`/plugin install` keeps every part of a Claude plugin that can run and leaves the
rest out by name. Each left-out part is listed with its reason in the review you
see before you trust the plugin, in `/plugin show <name> details`, in
`codewhale plugins show`, and in the `diagnostics` of the plugins API. A plugin
with a left-out part is `partial`. When nothing in a plugin can run, the install
is refused and says why.

| Part | What happens |
| --- | --- |
| `skills/`, `skills` paths, a single `SKILL.md` at the root | Kept. A skill without a `name` takes its folder's name. |
| `commands/`, `commands` paths and `source` entries | Kept, including subfolders. A command runs under its file name. Text written inside the manifest (`content`) is left out. |
| `agents/`, `agents` paths | Kept as agent profiles. `tools` and `disallowedTools` choose the closest Codewhale role, `effort` sets reasoning, and `sonnet`, `opus`, `haiku`, `fable` and `inherit` use the session's model. Other settings have no effect. An agent whose name is already in use is called `<plugin>.<name>`; `<plugin>:<name>` finds it too. |
| MCP servers in `.mcp.json`, in the manifest, or in a file the manifest names | Kept one by one. See [Connectors](#connectors). |
| Hooks in `hooks/hooks.json`, in the manifest, or in a file the manifest names | Kept one by one. See [Hooks](#hooks). |
| Language servers | Left out by name. The note says how to turn on the same server yourself, with `/lsp approve` or an `[lsp.custom]` entry in `config.toml`. |
| `userConfig` | Each setting is named with the environment variable that sets it. See [Settings](#settings). |
| Output styles, workflows, themes, monitors, `bin/`, default settings, message channels, `.mcpb` bundles | Left out. |
| Fields that only describe the plugin | Read, or ignored without a note. `1.0` becomes `1.0.0`, and a name with capitals or spaces is turned into a valid one. |
| Fields Codewhale does not know | Ignored, with a note. |

A path that leaves the package leaves out that entry, not the plugin. A symbolic
link anywhere in the package still refuses the whole plugin.

When a package has a root `plugin.json` or `kimi.plugin.json` and a
`.claude-plugin/plugin.json`, Codewhale reads both. The first gives the name,
version and description, and the parts of the two are joined. If the first cannot
be used, the Claude manifest is used alone. A `plugin.json` with
`extensions["net.codewhale"]` is a Codewhale plugin, and its Claude manifest is not
read.

A Codex plugin with `.codex-plugin/plugin.json` is read the same way. Its skills,
connectors and hooks are kept, Codex's own connector fields such as
`bearer_token_env_var` and `env_vars` included. Apps in `.app.json` are left out by
name, because they sign in through a ChatGPT account.

### Connectors

An MCP server is left out by name when it uses something Codewhale cannot
reproduce safely, and the others stay:

- WebSocket servers, `headersHelper` programs, and addresses that depend on an
  environment variable without a built-in value.
- A credential written into the package: in an argument, a header, an address or an
  `env` value. Use `${ENV_NAME}` in `env`, and `${ENV_NAME}` or
  `Bearer ${ENV_NAME}` in a header. The importer never reads the variable.
- An address over plain HTTP that is not on this computer.
- A program or script that is not in the package, or that would come from the
  plugin's data folder or from your project. Codewhale runs only what you reviewed.
- A start script that installs packages into the plugin's own folder, because that
  folder is read-only.

These folder names work in `command`, `args`, `env` and `cwd`. Codewhale fills them
in when the server starts, and also sets them in the server's environment:

| Name | Folder |
| --- | --- |
| `${CLAUDE_PLUGIN_ROOT}`, `${PLUGIN_ROOT}` | The reviewed copy of the plugin. Read-only. |
| `${CLAUDE_PLUGIN_DATA}`, `${PLUGIN_DATA}` | A private folder for this plugin, at `~/.codewhale/extension-host/data/plugins/`. Updates keep it, and uninstalling the plugin does not delete it. |
| `${CLAUDE_PROJECT_DIR}` | The project folder. Not available in `cwd`. |

A server that starts a program runs inside the OS sandbox. It can use the network,
can write in your project and in the plugin's data folder, and cannot read stored
credentials or Codewhale's own data. Package runners such as `npx` and `uvx` keep
their downloads in the plugin's data folder. A server that needs more, such as one
that opens a browser, keeps files in your home folder or uses Docker on Linux, may
not work there. On Windows and on Linux without bubblewrap, Codewhale keeps
these local servers off and explains why in the review. Remote HTTPS servers
are unaffected. A connector you add yourself with `/mcp add stdio` runs with
your own access. A `plugin.json` with `extensions["net.codewhale"]` and a
`plugin.toml` are Codewhale's own formats, and their servers run outside the sandbox.

A server starts in the plugin's own folder unless its `cwd` names another folder in
the plugin or in its data. Claude starts it in the project, so the review says when
a server may miss your project and gives the `/mcp add stdio` command that starts it
there.

`docker run -e NAME=${NAME}` becomes `-e NAME` with `NAME` in the server's
environment, so the value never appears on a command line.

Codewhale cannot sign in to a plugin's own remote server yet. Those servers stay in
the plugin with a note, and the note gives the `/mcp add` command that adds the same
address as your own connector, where sign-in works.

### Hooks

A plugin's command hooks run inside the OS sandbox. A hook can read your files
except stored credentials and Codewhale's own data, can write in your project and in
the plugin's data folder, and has no network. It does not inherit your exported
variables beyond basics such as `PATH`, `HOME` and `LANG`. On Windows, and on Linux
without bubblewrap, a plugin's hooks stay off and the plugin says so.

The review lists every hook with its event, its matcher and its full command. A
change to any file in the plugin asks for a new review before a hook runs again.

| Claude event | When it runs here | What its answer can do |
| --- | --- | --- |
| `PreToolUse` | Before a tool call of the main agent | Deny, ask for approval, change the input, add context. `allow` does not skip an approval. |
| `UserPromptSubmit` | When you send a message | Stop the message, or add context to it. |
| `SessionStart` | With the first message of a conversation | Add context to that message. |
| `PostToolUse`, `PostToolUseFailure` | After a tool call | Nothing. The answer is ignored. |
| `Stop`, `StopFailure`, `SubagentStart`, `SubagentStop`, `PreCompact`, `SessionEnd` | At the matching point | Nothing. A `Stop` hook cannot keep a turn going. |

The desktop app and web run `PreToolUse`, `PostToolUse` and `PostToolUseFailure`.
The others run in the terminal.

A hook gets the JSON that Claude Code sends, with Claude's tool names and input
fields: `bash` is `Bash`, `edit` is `Edit` with `file_path`, `old_string` and
`new_string`, and a patch arrives as one `Edit` or `Write` for each file. Matchers,
`if` rules, `timeout`, `args` and `onFailure: "block"` work. `transcript_path` is
empty.

Text that a hook adds is shown in the conversation and stored with your message,
marked with the plugin's name. `@` mentions in it are not opened.

These are left out by name: other events, handlers of the types `http`, `mcp_tool`,
`prompt` and `agent`, JavaScript hook `modules`, hooks for PowerShell, background
hooks on the three events that wait for an answer, and hooks for a tool that
Codewhale does not have.

### Settings

Codewhale has no form for a plugin's `userConfig`. It reads each setting from the
environment variable that belongs to that plugin only: `CODEWHALE_PLUGIN_<PLUGIN>__<NAME>`
in capitals, with `_` for each hyphen or dot in the plugin's name. The review gives
the exact name. Set the variable before you start Codewhale.

- `${user_config.name}` works in a connector's `env` and `headers`. In an argument
  or an address only the plugin's default is used.
- A plugin's hooks get every setting that is not secret, or its default, as
  `CLAUDE_PLUGIN_OPTION_<NAME>`, the name that Claude Code uses.
- A setting marked `sensitive` reaches only the connector that names it. It is never
  given to a hook, never put in an argument, and its value is never shown or stored.

The importer uses Codewhale's existing adapters, review hashes and enablement.
A Claude marketplace's labels or defaults grant no authority. Bundles are not
scanned from another application's plugin roots or activated automatically. It does
not run plugin build steps, dashboard servers or service processes, and it does not
borrow another application's credentials.

## One skill from an archive

`/skill install` remains a separate one-skill operation: it rejects multi-skill
plugin archives rather than silently selecting one directory and dropping other
components. Use `/plugin install` for the whole package.
For example, a hybrid package such as
[`deja-vu`](https://github.com/vshulcz/deja-vu/tree/2b1baf0f79249429564150c2a39653aec2861260/extensions/codewhale)
ships `.claude-plugin/plugin.json`, `.mcp.json`, `skills/`, and `commands/` for
`/plugin install`, while wiring host lifecycle hooks separately in
`~/.codewhale/config.toml`.
Hooks in `config.toml` are your own shell commands and run outside the sandbox and
outside plugin review, hashes and enablement, so read each hook command before
adding it.

See [PLUGIN_BUNDLES.md](PLUGIN_BUNDLES.md) for discovery, review and activation.
