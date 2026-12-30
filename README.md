<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/wordmark-inverted.svg">
  <img src="brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale is an open-source coding agent, written in Rust, that you can use in a desktop app or in your terminal. Choose a hosted or local model, split a task across agents, and review their work.**

Download the [desktop app](https://codewhale.net/install#desktop) for macOS (Apple silicon or Intel) or Linux x64, or install the terminal app on macOS or Linux with this command (on Windows x64, use winget; see [Install](#install)):

```bash
curl -fsSL https://codewhale.net/install.sh | sh
```

[![Latest release](https://img.shields.io/github/v/release/codewhale-hq/Codewhale?label=release)](https://github.com/codewhale-hq/Codewhale/releases/latest)
[![CI](https://github.com/codewhale-hq/Codewhale/actions/workflows/ci.yml/badge.svg)](https://github.com/codewhale-hq/Codewhale/actions/workflows/ci.yml)
[![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/)
[![crates.io](https://img.shields.io/crates/v/codewhale-cli?label=crates.io)](https://crates.io/crates/codewhale-cli)
[![npm](https://img.shields.io/npm/v/codewhale?label=npm)](https://www.npmjs.com/package/codewhale)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Discord](https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/37gfS3ksug)

[Website](https://codewhale.net) · [Documentation](docs/README.md) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

[简体中文](docs/i18n/README.zh-CN.md) · [日本語](docs/i18n/README.ja-JP.md) · [Tiếng Việt](docs/i18n/README.vi.md) · [Bahasa Indonesia](docs/i18n/README.id.md) · [한국어](docs/i18n/README.ko-KR.md) · [Español](docs/i18n/README.es-419.md) · [Português](docs/i18n/README.pt-BR.md) · [Русский](docs/i18n/README.ru.md) · [Українська](docs/i18n/README.uk.md) · [Français](docs/i18n/README.fr.md) · [Deutsch](docs/i18n/README.de.md) · [繁體中文](docs/i18n/README.zh-TW.md) · [हिन्दी](docs/i18n/README.hi.md) · [Türkçe](docs/i18n/README.tr.md) · [Italiano](docs/i18n/README.it.md) · [Polski](docs/i18n/README.pl.md) · [العربية](docs/i18n/README.ar.md) · [Català](docs/i18n/README.ca.md)

<img src="web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 in a terminal after a real task on StepFun (step-5): it edited ls.py, waited for approval before running python3 -m unittest -v test_ls.py, ran 2 passing tests, and reported the result.">

<sub>Real session on published Codewhale v0.10.5 (fbfb04730783) running step-5 on StepFun in Accept Edits mode.</sub>

</div>

## What’s new in the 0.10.6 terminal app

- **Search models offline** — `codewhale models --search "hy4.1 flash"`
- **View conversations and workers** — `F6` · `/view`
- **Save a worker’s model to its role** — `/fleet workers` → `S`
- **Review compaction costs and tool failures** — `codewhale stats`
- **Turn Computer Use on or off** — `/plugin` → **Computer Use**
- **Switch ChatGPT accounts** — `/connect openai-codex`

[Upgrade notes and known issues](CHANGELOG.md#0106---2026-12-28) · `/change`

## Install

### Desktop app

Codewhale Desktop comes as a signed, notarized disk image for macOS (Apple
silicon or Intel) and as an apt package or AppImage for Linux x64. Download it
from [codewhale.net/install](https://codewhale.net/install#desktop). It
includes its own engine, so it does not need the terminal app, and it does not
add a `codewhale` command to your terminal. Codewhale Desktop has no Windows
download. On Windows, install the terminal app.

### Terminal app

The install script above puts checksum-verified `codewhale` and its short alias
`codew` in `~/.local/bin` on macOS and Linux. If your shell reports
`command not found`, add `~/.local/bin` to your `PATH`
([details](docs/INSTALL.md#put-it-on-your-path)). For a direct install, run
`codewhale update --check` to check for updates and `codewhale update` to install.
For a package manager install, update with the same package manager.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Prebuilt binaries cover Linux, macOS and Windows (x64 and arm64).
**Windows on ARM and early Windows 10 (version 1607) were not tested on real devices for 0.10.6.**
On Windows ARM64, use npm with native ARM64 Node.js. Scoop,
Nix, Homebrew on Linux, Android/Termux (preview), and manual downloads are in
[docs/INSTALL.md](docs/INSTALL.md); container images are in
[docs/DOCKER.md](docs/DOCKER.md). Use one install method per machine so two
binaries do not shadow each other on `PATH`.

## Quickstart

In the desktop app, choose the folder you want to work in, choose Trust folder
when Codewhale asks whether it can work with the files in that folder, connect
a model provider with its API key or choose Ollama while it is running on your
computer, then type a task in the message box
([each step](docs/INSTALL.md#desktop-app-first-run)).

In the terminal:

1. Commit or stash your work, then run `codewhale` from a git repository root.
2. Run `/connect` to choose a provider or local model. In the 0.10.6 terminal,
   you choose the first connection yourself. Use `/provider` or `F3` to change
   providers and `/model` to switch models. For an existing Codewhale account,
   use `codewhale login` or `/login` in 0.10.6.
3. Give it a task:

```text
Fix the failing tests and explain what changed.
```

At an approval prompt, pause to read the action. Press `d` for details,
`y` to allow it once or `n` to deny it. In 0.10.6, `a` highlights permission
for this conversation. Press `Enter` to confirm or `Esc` to go back.
Open Agent View with `F6` or `/view` to find conversations and workers
waiting for you. Use `/help` for other commands and keybindings.

## Capabilities

- **Providers and local models:** Anthropic, OpenAI, DeepSeek
  (`deepseek-flash` / V4.1 Flash when you choose DeepSeek,
  [details](docs/PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot,
  OpenRouter, xAI, OpenAI-compatible endpoints, and local runtimes via
  Ollama, vLLM, or SGLang. Set up routing with `/router` for
  `/model auto`, and inspect latency and cost with
  `/turn inspect`. See [Providers](docs/PROVIDERS.md).
- **Receipts and rollback:** `/receipts` (or `codewhale receipts --last` after
  exiting) records changed files, commands, web/MCP calls, sub-agents,
  approvals, and failures. `/undo` checks restore points and refuses
  to overwrite later edits. `/undo select` lets you choose where to rewind.
  `/restore` can overwrite later edits and requires `/trust on` or Full Access. See [Receipts](docs/RECEIPTS.md).
- **Sub-agents, Fleets, and workflows:** Carry multi-turn objectives with
  `/goal`, delegate work to [sub-agents](docs/SUBAGENTS.md), coordinate role-
  and model-specific [Fleets](docs/FLEET.md), or run repository-checked
  [workflows](docs/WORKFLOW_AUTHORING.md). You confirm each persistent goal
  an agent proposes, even in Full Access.
- **MCP, skills, hooks, and plugins:** Attach [MCP servers](docs/MCP.md),
  [skills](docs/SKILLS.md), [plugins](docs/PLUGINS.md), and lifecycle
  [hooks](docs/HOOKS.md). By default, `tool_search` loads deferred MCP tool
  schemas for direct calls. Use `execute_tools` for optional batching under
  the same approval rules.
  [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin)
  (macOS and Windows x64 preview) starts off. Open `/plugin` and select
  **Computer Use** to install the latest stable plugin, review its access
  and turn it on. Use the same switch to stop it.
  [Setup and updates](docs/PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Drop-in compatibility:** Reads `AGENTS.md` automatically. Opt into
  `CLAUDE.md`, `.cursorrules`, or `.github/copilot-instructions.md` via
  `project_instruction_imports` in [config.example.toml](config.example.toml).
  Import Claude Code settings and MCP servers with `/import-claude`, or install
  Claude Code plugins (skills, commands, agent profiles, MCP) and DeepSeek
  Harness (DSH) plugins with `/plugin install`
  ([details](docs/CLAUDE_PLUGIN_COMPAT.md)).

## Entry points

| Command | Purpose |
| --- | --- |
| `codewhale` | Interactive terminal app |
| `codewhale exec "…"` | Headless single-task runner for scripts and CI ([guide](docs/INSTALL.md#headless-scripts-ci); `--auto` uses Full Access unless sandboxed) |
| `codewhale web` | Local web client on `127.0.0.1` ([guide](docs/WEB.md)) |
| `codewhale review --pr N` | Advisory GitHub PR review; [GitHub bot setup](docs/GITHUB_ACTION.md#set-up-your-own-bot) runs it on your own key |
| `codewhale app-server --http` | Local HTTP [Runtime API](docs/RUNTIME_API.md) for threads, events, approvals, and per-turn diffs |
| `codewhale serve --acp` | Agent Client Protocol over stdio for editors such as Zed |

All entry points share one Rust engine ([architecture](docs/ARCHITECTURE.md)).
A community-maintained
[VS Code extension](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode)
([source](https://github.com/HengQuWorld/CodeWhale-VSCode)) connects to the
same engine. See the [latest release notes](https://github.com/codewhale-hq/Codewhale/releases/latest)
and [roadmap](docs/ROADMAP.md) for current release and desktop/cloud status.

## Permissions, sandboxing, and privacy

`Shift+Tab` cycles permission modes:
**Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` only
completes). **Accept Edits** (default) applies edits inside the git repository
and asks before commands. **Ask** asks before edits and shell commands. **Plan**
is read-only. **Auto-Review** uses rules and a reviewer model to approve
routine calls and block high-risk ones. **Full Access** skips routine tool approvals and
disables the OS sandbox (repository rules and managed policy still apply). See
[Modes](docs/MODES.md).

In Ask, Accept Edits, and Auto-Review, commands run inside an OS sandbox where
available: Seatbelt on macOS and bubblewrap on Linux (Windows has no OS sandbox
yet). Sandboxed commands and terminal sessions cannot read credential paths
such as `~/.ssh`, `~/.aws`, or `.env` files. Run `/preview-request` to inspect
a redacted outgoing request before sending it.

Provider keys are saved locally. You can choose to share selected keys with
cloud sessions. Signing in alone does not share them. Local models need no key.
`/cost` and the footer show session spend when pricing is known.

Aggregate telemetry is enabled by default (version, OS, session length/outcome,
built-in provider IDs, bundled public-catalog model IDs (custom, private, or
local models map to `other`), aggregate token totals, built-in tool call/error
counts, and feature/error counters; rotating 90-day random install ID; never
code, prompts, conversations, custom/private model names, file/repo/branch
names, credentials, or IP addresses). Inspect queued reports with
`codewhale config telemetry --show-pending`. To turn reporting off, run

```bash
codewhale config set telemetry false
```

At startup Codewhale also checks GitHub for a new release
(`CODEWHALE_NO_UPDATE_CHECK=1` to skip), and about once an hour it looks for new
models on `codewhale.net`, or on `models.dev` when that cannot answer
(`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` or `[catalog] auto_refresh = false` to
skip; suppressed automatically in CI and under `DO_NOT_TRACK`). Details: [authorization order](docs/AUTHORIZATION_ORDER.md),
[sandboxing](docs/SANDBOX.md), and [telemetry](docs/TELEMETRY.md).

## Documentation

These guides cover the 0.10.6 source. Check `codewhale --version` against the
[latest published release](https://github.com/codewhale-hq/Codewhale/releases/latest).

| Start here | Reference |
| --- | --- |
| [User guide](docs/GUIDE.md) | [Configuration](docs/CONFIGURATION.md) |
| [Installation](docs/INSTALL.md) | [Architecture](docs/ARCHITECTURE.md) |
| [Providers and local models](docs/PROVIDERS.md) | [Runtime API](docs/RUNTIME_API.md) |
| [Modes and permissions](docs/MODES.md) | [Plugin authoring](docs/PLUGIN_AUTHORING.md) |
| [Keybindings](docs/KEYBINDINGS.md) | [Receipts](docs/RECEIPTS.md) |
| [GitHub pull request review](docs/GITHUB_ACTION.md) | [All documentation](docs/README.md) |

## Contributing and license

<a href="docs/CONTRIBUTORS.md#everyone"><img src="docs/assets/contributors.png" width="760" alt="Codewhale contributor wall"></a>

The [contributor wall](docs/CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`)
tracks code, co-authored commits, carried-forward PRs, and credited reports.
Bug reports and feature proposals go to
[Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose),
questions to [Discussions](https://github.com/codewhale-hq/Codewhale/discussions),
and contribution guidelines plus layout are in [CONTRIBUTING.md](CONTRIBUTING.md)
([project structure](CONTRIBUTING.md#project-structure)). Join us on
[Discord](https://discord.gg/37gfS3ksug) or add `hunterbown` on WeChat for the
Whale Brothers group.

Codewhale started as `deepseek-tui` and remains backward-compatible with its
config and sessions. It is independently maintained and not affiliated with
DeepSeek or any other model provider.

[MIT](LICENSE). Third-party notices: [vendored sources](THIRD_PARTY_NOTICES.md)
and [adapted designs](docs/THIRD_PARTY_NOTICES.md).
