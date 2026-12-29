<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale 是一款用 Rust 编写的开源编程智能体，可在桌面应用或终端中使用。你可以选择托管模型或本地模型，把任务分给多个智能体，再检查它们的成果。**

可下载适用于 macOS（Apple silicon 或 Intel）或 Linux x64 的[桌面应用](https://codewhale.net/install#desktop)，也可用以下命令在 macOS 或 Linux 上安装终端应用（Windows x64 请使用 winget，参见[安装](#安装)）：

```bash
curl -fsSL https://codewhale.net/install.sh | sh
```

[![Latest release](https://img.shields.io/github/v/release/codewhale-hq/Codewhale?label=release)](https://github.com/codewhale-hq/Codewhale/releases/latest)
[![CI](https://github.com/codewhale-hq/Codewhale/actions/workflows/ci.yml/badge.svg)](https://github.com/codewhale-hq/Codewhale/actions/workflows/ci.yml)
[![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/)
[![crates.io](https://img.shields.io/crates/v/codewhale-cli?label=crates.io)](https://crates.io/crates/codewhale-cli)
[![npm](https://img.shields.io/npm/v/codewhale?label=npm)](https://www.npmjs.com/package/codewhale)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](../../LICENSE)
[![Discord](https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/37gfS3ksug)

[网站](https://codewhale.net) · [文档](../README.md) · [更新日志](../../CHANGELOG.md) · [参与贡献](../../CONTRIBUTING.md)

[English](../../README.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<sub>本翻译为机器草稿，尚未经母语者审校。</sub>

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 在终端中使用 StepFun (step-5) 完成真实任务后的界面：它编辑了 ls.py，在运行 python3 -m unittest -v test_ls.py 前等待批准，2 项测试全部通过并汇报了结果。">

<sub>在已发布的 Codewhale v0.10.5 (fbfb04730783) 上使用 StepFun 的 step-5 以 Accept Edits 模式运行的真实会话。</sub>

</div>

## 终端版 0.10.6 新功能

- **离线搜索模型** — `codewhale models --search "hy4.1 flash"`
- **查看对话和工作智能体** — `F6` · `/view`
- **将工作智能体的模型保存到角色** — `/fleet workers` → `S`
- **查看上下文压缩费用和工具失败记录** — `codewhale stats`
- **开启或关闭电脑操作（Computer Use）** — `/plugin` → **Computer Use**
- **切换 ChatGPT 账号** — `/connect openai-codex`

[升级说明与已知问题](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## 安装

### 桌面应用

Codewhale Desktop 在 macOS（Apple silicon 或 Intel）上以经过签名和公证的磁盘映像提供，在 Linux x64 上以 apt 软件包或 AppImage 提供。请从 [codewhale.net/install](https://codewhale.net/install#desktop) 下载。它自带引擎，因此无需安装终端应用，也不会在终端中添加 `codewhale` 命令。Codewhale Desktop 没有 Windows 版下载。在 Windows 上，请安装终端应用。

### 终端应用

上方安装脚本会在 macOS 和 Linux 上将经过校验和验证的 `codewhale` 及其短别名 `codew` 安装到 `~/.local/bin`。如果终端提示 `command not found`，请将 `~/.local/bin` 加入 `PATH`（[详情](../INSTALL.md#put-it-on-your-path)）。直接安装的版本可用 `codewhale update --check` 检查更新，用 `codewhale update` 安装更新。通过包管理器安装的版本请用同一包管理器更新。

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

预编译二进制文件覆盖 Linux、macOS 和 Windows（x64 与 arm64）。
**0.10.6 未在 Windows on ARM 或早期 Windows 10（1607 版）的实机上测试。** 在 Windows ARM64 上，请用原生 ARM64 版 Node.js 和 npm 安装。
Scoop、Nix、Linux Homebrew、Android/Termux（预览版）与手动下载方式见 [docs/INSTALL.md](../INSTALL.md)，容器镜像见 [docs/DOCKER.md](../DOCKER.md)。每台机器请仅使用一种安装方式，以免 `PATH` 中出现两个相互覆盖的二进制文件。

## 快速开始

在桌面应用中，选择要工作的文件夹；当 Codewhale 询问能否使用该文件夹中的文件时，选择 Trust folder；用 API 密钥连接一个模型提供商，或在本机运行 Ollama 时选择 Ollama；然后在消息框中输入任务（[详细步骤](../INSTALL.md#desktop-app-first-run)）。

在终端中：

1. 提交或暂存当前改动，然后在 git 仓库根目录运行 `codewhale`。
2. 在 0.10.6 终端里，用 `/connect` 自行选择第一个提供商或本地模型。用 `/provider` 或 `F3` 更换提供商，用 `/model` 切换模型。已有 Codewhale 账号的用户可运行 `codewhale login` 或 `/login` 登录。
3. 输入任务：

```text
Fix the failing tests and explain what changed.
```

遇到审批请求时，先看清操作。按 `d` 查看详情，按 `y` 仅允许本次，按 `n` 拒绝。在 0.10.6 中，按 `a` 选中“在本次对话中允许”，再按 `Enter` 确认或 `Esc` 返回。用 `F6` 或 `/view` 打开智能体视图，查看哪些对话和 worker 在等你回应。其他命令和快捷键见 `/help`。

## 核心能力

- **提供商与本地模型。** 支持 Anthropic、OpenAI、DeepSeek（选择后默认 `deepseek-flash` / V4.1 Flash，[详情](../PROVIDERS.md#deepseek-v41-flash)）、Google、Mistral、Moonshot、OpenRouter、xAI、OpenAI 兼容端点，以及 Ollama、vLLM 或 SGLang 等本地运行时。用 `/router` 为 `/model auto` 设置路由，用 `/turn inspect` 查看耗时和费用。参见[提供商文档](../PROVIDERS.md)。
- **回执与回滚：** `/receipts`（或退出后运行 `codewhale receipts --last`）记录修改的文件、执行的命令、Web/MCP 调用、子智能体、审批记录与失败项。`/undo` 会检查还原点，拒绝覆盖后续修改。用 `/undo select` 选择回退位置。`/restore` 可能覆盖后续修改，需要 `/trust on` 或 Full Access。参见[回执文档](../RECEIPTS.md)。
- **子智能体、Fleet 与工作流：** 通过 `/goal` 跨回合跟踪目标，将任务委派给 [子智能体](../SUBAGENTS.md)，调度按角色与模型分工的 [Fleet](../FLEET.md)，或执行仓库内版本化的 [工作流](../WORKFLOW_AUTHORING.md)。即使在 Full Access 下，智能体提出的每一个持久目标都需要你确认。
- **MCP、技能、钩子与插件：** 连接 [MCP 服务器](../MCP.md)，加载 [技能](../SKILLS.md)、[插件](../PLUGINS.md) 与生命周期 [钩子](../HOOKS.md)。默认情况下，`tool_search` 按需加载 MCP 工具的参数定义，加载后即可直接调用。也可以用 `execute_tools` 批量调用，审批规则相同。[Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin)（macOS 和 Windows x64 预览版）默认关闭，需要你审查后手动启用。 打开 `/plugin` 即可安装最新稳定版、审核访问权限并开启或关闭插件。 [设置与更新](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **无缝兼容：** 自动读取 `AGENTS.md`。如需加载 `CLAUDE.md`、`.cursorrules` 或 `.github/copilot-instructions.md`，可在 [config.example.toml](../../config.example.toml) 中配置 `project_instruction_imports`。使用 `/import-claude` 导入 Claude Code 设置与 MCP 服务器，或通过 `/plugin install` 安装 Claude Code 插件（技能、命令、智能体配置、MCP）与 DeepSeek Harness (DSH) 插件（[详情](../CLAUDE_PLUGIN_COMPAT.md)）。

## 运行入口

| 命令 | 用途 |
| --- | --- |
| `codewhale` | 交互式终端应用 |
| `codewhale exec "…"` | 适用于脚本和 CI 的无界面单任务运行器（[指南](../INSTALL.md#headless-scripts-ci)；未配沙箱时 `--auto` 默认使用 Full Access） |
| `codewhale web` | 运行在 `127.0.0.1` 的本地 Web 客户端（[指南](../WEB.md)） |
| `codewhale review --pr N` | 建议性 GitHub PR 审查；[GitHub 机器人配置](../GITHUB_ACTION.md#set-up-your-own-bot) 使用你自己的密钥运行 |
| `codewhale app-server --http` | 本地 HTTP [Runtime API](../RUNTIME_API.md)，提供线程、事件、审批与每个回合的 diff 接口 |
| `codewhale serve --acp` | 通过 stdio 提供 Agent Client Protocol，适配 Zed 等编辑器 |

所有入口共享同一个 Rust 引擎（[架构说明](../ARCHITECTURE.md)）。社区维护的 [VS Code 扩展](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode)（[源码](https://github.com/HengQuWorld/CodeWhale-VSCode)）也连接到同一引擎。当前发布进展与桌面端/云端状态请见 [最新发布说明](https://github.com/codewhale-hq/Codewhale/releases/latest) 与 [路线图](../ROADMAP.md)。

## 权限、沙箱与隐私

按 `Shift+Tab` 切换权限姿态：**Ask → Accept Edits → Plan → Auto-Review → Full Access**（`Tab` 仅用于补全）。**Accept Edits**（默认）会直接应用 git 仓库内的文件修改，执行命令前询问。**Ask** 在编辑文件或执行 shell 命令前询问。**Plan** 为只读模式。**Auto-Review** 通过规则与审核者自动放行常规调用并拦截高风险操作。**Full Access** 跳过常规工具审批并关闭操作系统沙箱。仓库保护规则和托管策略仍然有效。详见[权限姿态](../MODES.md)。

在 Ask、Accept Edits 和 Auto-Review 模式下，命令会在可用的操作系统沙箱中运行：macOS 使用 Seatbelt，Linux 使用 bubblewrap（Windows 暂不支持 OS 沙箱）。沙箱中的命令和终端会话无法读取 `~/.ssh`、`~/.aws` 或 `.env` 等凭据路径。运行 `/preview-request` 可在发送前查看脱敏后的请求预览。

提供商密钥保存在本机。你可以选择与云端会话分享哪些密钥，仅登录不会分享密钥。本地模型无需密钥。价格已知时，`/cost` 和页脚会显示会话费用。

聚合遥测默认开启（版本、操作系统、会话时长与结果、内置提供商 ID、内置公开目录中的模型 ID（自定义、私有或本地模型记为 `other`）、汇总 token 数量、内置工具调用与错误计数、功能与错误计数；每 90 天轮换的随机安装 ID；绝不上传代码、提示词、对话内容、自定义/私有模型名称、文件/仓库/分支名称、凭据或 IP 地址）。用 `codewhale config telemetry --show-pending` 查看待发送的报告。运行以下命令可关闭使用统计。

```bash
codewhale config set telemetry false
```

启动时 Codewhale 还会检查 GitHub 是否有新版本（设置 `CODEWHALE_NO_UPDATE_CHECK=1` 可跳过），并大约每小时在 `codewhale.net` 上检查一次新模型，它无法应答时改用 `models.dev`（设置 `CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` 或 `[catalog] auto_refresh = false` 可跳过；在 CI 环境和 `DO_NOT_TRACK` 下自动禁用）。详情参见 [授权顺序](../AUTHORIZATION_ORDER.md)、[沙盒机制](../SANDBOX.md) 与 [遥测说明](../TELEMETRY.md)。

## 文档

这些指南基于 0.10.6 的源码。请运行 `codewhale --version` 并与[最新发布版](https://github.com/codewhale-hq/Codewhale/releases/latest)核对。

| 快速上手 | 参考文档 |
| --- | --- |
| [用户指南](../GUIDE.md) | [配置说明](../CONFIGURATION.md) |
| [安装指南](../INSTALL.md) | [架构设计](../ARCHITECTURE.md) |
| [提供商与本地模型](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [模式与权限](../MODES.md) | [插件开发](../PLUGIN_AUTHORING.md) |
| [快捷键](../KEYBINDINGS.md) | [回执说明](../RECEIPTS.md) |
| [GitHub PR 审查](../GITHUB_ACTION.md) | [全部文档](../README.md) |

## 贡献与许可证

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Codewhale 贡献者墙"></a>

[贡献者墙](../CONTRIBUTORS.md)（`scripts/release/contributor-wall.py`）记录所有代码提交、共同作者、延续合入的 PR 与署名反馈。Bug 反馈与功能建议请前往 [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose)，问题讨论请前往 [Discussions](https://github.com/codewhale-hq/Codewhale/discussions)，贡献规范与仓库结构见 [CONTRIBUTING.md](../../CONTRIBUTING.md)（[项目结构](../../CONTRIBUTING.md#project-structure)）。欢迎加入 [Discord](https://discord.gg/37gfS3ksug)，或添加微信 `hunterbown` 加入 Whale Brothers 交流群。

Codewhale 起源于 `deepseek-tui`，并保持对其配置和会话的向后兼容。本项目由社区独立维护，与 DeepSeek 或任何其他模型提供商无隶属关系。

采用 [MIT](../../LICENSE) 许可证。第三方声明见 [内嵌源码声明](../../THIRD_PARTY_NOTICES.md) 与 [改编设计声明](../THIRD_PARTY_NOTICES.md)。
