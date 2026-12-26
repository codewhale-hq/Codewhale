# 在 Codewhale 中运行其他智能体

> 英文原文：[OTHER_AGENTS.md](../OTHER_AGENTS.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

外部智能体会话由安装在 Codewhale 所在电脑上的智能体 CLI 执行。Codewhale 保存会话、对话和审批记录；
外部智能体使用自己的账号、模型和工具执行每一轮。有可用的 ACP 时，Codewhale 通过
[Agent Client Protocol (ACP)](https://agentclientprotocol.com/) 连接；没有安装 ACP 适配器时，
`antigravity`（命令名 `agy`）、`claude`、`codex` 和 `grok`，以及自定义 CLI 条目，都可以回退到直接的非交互 CLI 模式 `cli`。
外部智能体不是 Codewhale 的模型提供商，也不是子智能体。如果你想让编辑器连接 **到** Codewhale，
请参阅 [Codewhale 的 ACP 适配器](../RUNTIME_API.md#acp-stdio-adapter-codewhale-serve---acp)。

交互式保存的 whale（产品代号）配置可设置 `whale.external_agent_id` 和 `whale.external_agent_transport = "acp"`。省略顶层 `model` 可使用智能体的默认模型，也可以保存智能体提供的模型 ID。打开或恢复会话后，Codewhale 会在第一条提示前核实模型。Fleet 工作进程需要可强制执行的委派工具权限，请为这些任务选择原生工作进程。

## 安装与登录

1. 在运行 Codewhale 的电脑上安装智能体，而不是只装在用来连接的设备上。
   [智能体注册表](../../crates/engine/src/fleet/agents.rs) 列出了可识别的智能体、最低版本和安装链接。
2. 在智能体自己的 CLI 中登录或配置模型，例如 OpenCode 的 `opencode auth login`。
   部分智能体也可以[在 Codewhale 中登录](#在-codewhale-中登录)。
   Codewhale 不会向外部智能体传递保存在 Codewhale 中的提供商密钥。
3. 确认服务器的 `PATH` 能找到智能体。使用 Claude Code、Codex 或 Muse Code 时，还需在 `PATH` 上安装对应的 ACP
   适配器，才能使用完整的 ACP 传输。没有安装 ACP 适配器时，`antigravity`（`agy`）、`claude`、
   `codex` 和 `grok` 仍可通过直接的 CLI 传输运行，无需下载适配器。Codewhale 不会下载这两种可执行文件。

Google 个人账号请使用 Antigravity CLI。Gemini CLI 条目可以发现已有的、具有受支持访问权限的安装。
[Google 账号迁移](https://developers.google.com/gemini-code-assist/docs/deprecations/code-assist-individuals)

| 智能体 | 安装适配器 |
| --- | --- |
| Claude Code | `npm i -g @agentclientprotocol/claude-agent-acp` |
| Codex | `npm i -g @agentclientprotocol/codex-acp` |
| Muse Code | `npm i -g @bex-co/muse-code-acp` |

### 在 Codewhale 中登录

如果发送消息或使用 `/model` 时需要登录，且智能体通过 ACP 提供了登录方式，终端界面会询问你想怎样登录。
在你选择之前，不会启动任何登录。

- **由智能体登录：** 智能体运行自己的登录流程，通常是在运行 Codewhale 的电脑上打开浏览器页面。
  按 Esc 取消，10 分钟后超时。
- **在终端登录：** Codewhale 会先显示完整命令，再把当前终端交给智能体自己的程序，直到它退出。
  此时 Ctrl+C 由智能体处理。

你的消息会回到输入框，登录后即可重新发送。登录信息由智能体自己保管：Codewhale 不读取、不保存、不复制，
并会丢弃“由智能体登录”过程中智能体输出和返回的内容。需要把密钥交给 Codewhale 的登录方式不会显示。
如果智能体没有提供登录方式，或使用 CLI 直连，请使用界面显示的登录命令。只把登录保存在内存中的智能体，
下次会话仍会要求登录。`codewhale exec` 不会启动登录。

## 启动会话

### 通过终端

在终端界面打开 `/model`。你可以选择 Codewhale 模型，也可以在 **智能体** 下选择已安装的外部智能体。输入 `agents`、`Antigravity` 或 `Devin` 可搜索。路由列会显示检测到的 ACP 或 CLI 传输方式。请在所选智能体自己的 CLI 中登录；如果智能体支持，也可以[在 Codewhale 中登录](#在-codewhale-中登录)。智能体尚未就绪时，列表会显示原因（如缺少适配器或版本过旧）和登录命令。

切回 Codewhale 模型后，终端会重新显示之前的 Codewhale 对话。即使更换了提供商，发送下一条消息时也会一并发送之前的对话。要开始新对话，请先用 `/new`。

在脚本中调用或直接启动时，可以用 `--agent <id>` 指定智能体，还可以加
`--agent-transport <acp|cli>` 来固定传输方式：

```bash
codewhale --agent antigravity --agent-transport acp
codewhale --agent devin --agent-transport acp
codewhale --agent opencode
codewhale --agent claude --agent-transport cli
codewhale exec --agent opencode "请概述这个项目，保持所有文件原样。"
codewhale exec --agent claude --agent-transport cli --output-format stream-json "请概述这个项目。"
```

用 `--model` 指定智能体提供的模型，例如 `codewhale --agent mistral-vibe --model mistral-5-0-nano`。省略这个选项时使用智能体的默认模型。进入会话后，用 `/model` 查看可用模型，用 `/model <name>` 切换模型。

通过 CLI 直连的智能体不提供模型列表。`/model <name>` 会把模型名传给智能体，`/model auto` 则恢复默认模型。自定义命令行智能体使用自身设置中指定的模型。

## 配置自定义外部智能体

除了 `CODEWHALE_CUSTOM_ACP_AGENTS`，你还可以在 `config.toml` 中用 `[[external_agents]]` 声明自定义外部智能体：

```toml
[[external_agents]]
id = "local-agent"
name = "Local agent"
binary = "local-agent"
args = ["acp"]
transport = "acp"
website = "https://example.com/local-agent"
```

要做直接的非交互 CLI 包装，请设置 `transport = "cli"`。`CODEWHALE_CUSTOM_ACP_AGENTS` 中的条目会覆盖同 `id` 的 `[[external_agents]]` 条目。

## 在 Fleet 智能体中使用外部智能体

Fleet 配置（`[fleet.profiles.<name>]`）和 Fleet 任务规范（`worker`）可以固定一个外部智能体及其传输方式：

```toml
[fleet.profiles.claude-reviewer]
slot = "reviewer"
role = "reviewer"
external_agent = "claude"
external_agent_transport = "cli"
```

任务级的 `worker.external_agent` 和 `worker.external_agent_transport` 会覆盖配置级的值。外部智能体会绕过 Codewhale 原生的提供商模型目录校验（外部智能体自己拥有模型），通过 `--permission-mode plan` 遵守只读权限，并把结构化的 `stream-json` 进度和终态回执流式写回 Fleet 账本。

### 通过 Runtime API

你可以直接通过 Runtime API 创建会话。在项目目录下打开 Bash，启动本地服务。请妥善保管令牌。

```bash
export CODEWHALE_RUNTIME_TOKEN="$(openssl rand -hex 32)"
codewhale app-server --http --host 127.0.0.1 --port 7878 &
server_pid=$!

base=http://127.0.0.1:7878
api() { curl -sS --fail-with-body -H @<(printf 'Authorization: Bearer %s\n' "$CODEWHALE_RUNTIME_TOKEN") "$@"; }
# 等服务启动后再执行。
api "$base/v1/agents/external"
```

这个辅助函数通过文件描述符把请求头交给 curl，令牌不会出现在其他用户可从进程列表读到的命令行中。它需要 bash 或 zsh，以及 curl 7.55 或更高版本。

从返回结果中选择标有 `"runnable": true` 的智能体 `id`。这表示 Codewhale 能找到并驱动它，
不代表它已登录。下面以 OpenCode 为例，用 `jq` 构造 JSON，项目路径有空格也能正常传入。

```bash
agent=opencode
thread=$(api "$base/v1/threads" -H 'Content-Type: application/json' \
  -d "$(jq -n --arg workspace "$PWD" --arg agent "$agent" \
    '{workspace:$workspace, permission_posture:"ask", executor:{kind:"acp", agent_id:$agent}}')")
thread_id=$(jq -er .id <<< "$thread")
api "$base/v1/threads/$thread_id/turns" -H 'Content-Type: application/json' \
  -d '{"prompt":"请概述这个项目，不要修改文件。"}'
api -N "$base/v1/threads/$thread_id/events"
```

事件流会持续输出更新。按 Ctrl+C 只是停止查看，不会取消这一轮。
用 `GET /v1/threads/{id}` 查看这一轮和待审批请求；用
`POST /v1/approvals/{approval_id}` 发送 `{"decision":"allow"}` 或
`{"decision":"deny"}`。要取消当前回合，调用 `POST /v1/threads/{id}/turns/{turn_id}/interrupt`。
用完后运行 `kill "$server_pid"` 停止服务。要恢复会话，用原来的 Codewhale 和智能体状态重启服务，
再用保存的会话 ID 调用 `POST /v1/threads/{id}/resume`。

不指定模型时，使用智能体自己的默认模型。如果智能体支持选择模型，可调用
`GET /v1/agents/external/{id}/options?cwd=...`，其中 `cwd` 是经过 URL 编码的项目绝对路径。
创建会话时，将智能体提供的选项值填入 `executor.config.model`。这里不使用 Codewhale 的模型 ID。

## Codewhale 能控制什么

- **审批：** Ask 模式会显示智能体通过 ACP 发来的审批请求。如果智能体有自己的放行规则，
  它可能不发请求就执行。Codewhale 不会对外部工具施加沙箱。请在智能体中配置权限，只运行你信任的智能体。
- **恢复：** 智能体支持 ACP resume 或 load 时，Codewhale 会恢复原来那条会话；
  否则会报告无法恢复，不会另开一条代替。
- **限制：** 外部会话不支持通过 Codewhale 追加指令（steer）、压缩上下文、分叉、输入图片，
  或为单轮更换模型。用量只在智能体主动报告时显示，Codewhale 不知道实际费用。

## 无法启动时

| 错误码 | 处理方法 |
| --- | --- |
| `not_installed` | 安装 CLI，检查服务器的 `PATH`。 |
| `adapter_missing` | 安装所需的 ACP 适配器，检查服务器的 `PATH`。 |
| `below_min_version` | 把 CLI 更新到提示的最低版本或更新版本。 |
| `no_acp` | 检查 CLI 或适配器的版本，以及能否以 ACP 模式启动。 |
| `needs_sign_in` | 如果终端界面提供登录方式，请选择一种；也可以在智能体自己的 CLI 中登录，然后重试。 |
| `sign_in_timed_out` | 重新开始登录，并在 10 分钟内完成。 |
| `sign_in_failed` | 查看智能体给出的原因，然后重试或使用它自己的 CLI。 |

请求字段、权限策略和事件格式请参阅
[Runtime API 契约](../RUNTIME_API.md#sessions-on-other-agents-external-agent-threads)。
