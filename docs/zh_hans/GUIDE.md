# Codewhale 用户指南

> 英文原文：[GUIDE.md](../GUIDE.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-14。

本指南面向你使用 Codewhale 的第一个小时。它涵盖了主要工作流程、重要安全控制，以及当你需要完整参考时接下来该看什么。

Codewhale 有更深入的参考文档，涵盖安装、配置、提供商（provider）、模式、快捷键、工具和运维。请将本页当作引导式走查，需要每个选项时再顺着"下一步"链接往下看。

## 1. 欢迎使用 Codewhale

Codewhale 是一个编码智能体（agent），可在桌面应用或终端中使用。你在某个工作区里运行它，交给它一个任务，它就能用结构化工具检查文件、运行命令、编辑代码，并带回证据汇报结果。

与普通聊天模型的重要区别在于，Codewhale 是围绕 “驾驭框架”（harness） 构建的：

- 活动工作区和会话始终可见。
- 每个回合都按明确的模式与审批规则路由。
- 工具调用显示在对话记录里，工作不会藏在幕后。
- 会话可以保存、对话可以分叉，之后还能继续。
- 子智能体可以执行专注的后台工作。

你可以用 Codewhale 回答小问题：

```text
解释此仓库中的身份验证流程。
```

也可以用它做多步工作：

```text
找到失败的验证路径，提出修复方案，等我批准了再编辑文件。
```

对于新仓库，请从保守的方式开始。在要求 Codewhale 修改文件之前，先让它探索和规划。这样会为你提供一条可审查的路径，也更容易及早发现错误的假设。

下一步：[ARCHITECTURE.md](ARCHITECTURE.md) 讲解内部 harness 与运行时模型。

## 2. 首次启动

要使用桌面应用，请按安装指南中的[桌面应用](INSTALL.md#desktop-app)一节操作；本指南的其余部分介绍终端应用。

在 macOS 或 Linux 上首次安装时，使用官方 GitHub Release。安装器会核对发布文件的校验和，
并在 `codewhale` 和 `codew` 两个命令名下提供同一运行时：

```bash
curl -fsSL https://codewhale.net/install.sh | sh
```

Windows 用户请选择 [GitHub Releases](https://github.com/codewhale-hq/Codewhale/releases/latest)
中的对应安装器或压缩包。已有的直接安装先运行 `codewhale update --check`，再运行
`codewhale update`。npm 和 Cargo 是次要打包方式；没有兼容预编译资源的平台仍可使用
受支持的 Cargo 源码构建路径。目录已占用、包管理器安装及 PATH 配置请参阅
[安装与迁移指南](INSTALL.md#recommended-official-github-releases)。Android/Termux 使用专用的
[预览压缩包或源码构建路径](INSTALL.md#android--termux-arm64)。

当你想要隔离的运行时，也可以用 Docker。拉取 `ghcr.io/codewhale-hq/codewhale:latest`，
或[从源码构建](DOCKER.md#本地构建)。

```bash
docker volume create codewhale-home
docker run --rm -it \
  -e DEEPSEEK_API_KEY="$DEEPSEEK_API_KEY" \
  -v codewhale-home:/home/codewhale/.codewhale \
  -v "$PWD:/workspace" \
  -w /workspace \
  ghcr.io/codewhale-hq/codewhale:latest
```

把安装目录加入 PATH 后，从你希望它工作的仓库或目录启动 Codewhale：

```bash
codewhale
```

使用 GitHub 安装器的默认目录时，在把该目录加入 PATH 之前，可以通过
`"$HOME/.local/bin/codewhale"` 启动。

首次启动时，即使没有密钥或路由，Codewhale 也会直接打开输入框。没有密钥或路由时，要等连接提供商之后才会询问是否信任工作区；否则只在文件夹需要决定时询问。发送第一条消息时才会要求选择提供商：在你登录、使用自己的密钥或选择本机上的模型期间，消息会留在输入框中。提供商步骤也包含明确的离线路由。

此后所有可选内容都保持可用。用 `/setup` 打开渐进式设置与修复指南，用 `/settings` 打开完整的带类型编辑器，想在内置宪章之上添加自己的宪章时用 `/constitution`。本地化遥测选择只在工作区就绪后出现，不会阻塞输入框。

Codewhale 不会替你选择提供商。你也可以在首次启动之前或之后保存 API 密钥。以 DeepSeek 为例：

```bash
codewhale auth set --provider deepseek
```

你也可以通过环境变量提供 API 密钥：

```bash
export DEEPSEEK_API_KEY="your-key"
codewhale
```

新的 Codewhale 配置存放在 `~/.codewhale/config.toml`。首次启动会把旧版
`~/.deepseek/` 树一次性迁移到 `~/.codewhale/`，并告知你移动了什么；此后的读取
使用 `~/.codewhale/`。

用 `/constitution` 查看或更改常驻指引。设置完成后，运行一次 doctor 检查：

```bash
codewhale doctor
```

它会打印简短的结论：Codewhale 是否就绪、哪些部分正常、哪些需要处理，以及下一步该做什么。`codewhale doctor --full` 会打印每一项检查。

当你需要机器可读的报告用于提交 issue 时，用 JSON 形式：

```bash
codewhale doctor --json
```

两种形式默认都是离线的。
它们报告结构配置和字面上的未知/未探测凭据状态，不会加载工作区的 `.env` 凭据、打开 secret/OAuth 文件、探测钥匙串（keyring）、联系提供商或启动 MCP 服务器。只有有意需要该实时边界时，才使用 `--check-updates`、`--probe-api`、`--probe-local` 或 `--probe-mcp`。JSON 保持离线，不接受实时标志。

JSON 把凭据的 `source`（来源）与字面的 `availability` 分开报告。配置的环境、外部认证、OAuth、consent 和 secret-store 来源仍为 `not_probed`；它们的声明本身并不会让 Setup 或 fleet 就绪。只有结构上存在的字面配置值，或一条不需要凭据的路由，才能证明离线就绪。对于无法使用共享存储的路由上的旧版密钥存储哨兵（secret-store sentinel），会单独报告为 `secret_store_unavailable`/`unavailable`，而不是简单的"符合条件"或"未知"。

`doctor` 和 `doctor --json` 都还包含一项会话恢复诊断，它把旧会话文件名与当前存储对比，不读取会话内容，并报告以下之一：`isolated`、`no_legacy_sessions`、`migration_pending`、`migration_incomplete`、`migration_complete` 或 `scan_failed`。
使用 `migration_pending` 或 `migration_incomplete` 作为提示，完成上面提到的把旧
`~/.deepseek` 迁移到 `~/.codewhale` 的工作。显式设置 `CODEWHALE_HOME` 会抑制此环境检查
以及启动迁移。

下一步：[INSTALL.md](INSTALL.md) 涵盖各平台的安装路径，[CONFIGURATION.md](CONFIGURATION.md) 涵盖配置解析，[PROVIDERS.md](PROVIDERS.md) 涵盖提供商 ID 与凭据。

## 3. 你的第一个任务

先做一个范围明确的任务：打开已有的项目文件夹并启动 Codewhale：

```bash
cd /path/to/your/project
codewhale
```

把 `/path/to/your/project` 换成你的文件夹。选择 Plan，然后把下面的内容粘贴到输入框：

```text
阅读这个项目中的一个源文件，说明它的作用，并引用文件路径和支持说明的行号。
不要修改文件或运行命令。
```

模型会收到回答所需的文件内容。请自己打开它引用的文件，把引用的行与说明对照。当你能确认文件的作用，并且引用的证据支持回答时，这个任务就完成了。发现不一致时，请继续追问。如果设置失败或没有收到回复，请按[故障排查](INSTALL.md#13-troubleshooting)中的步骤操作。之后你可以配置 Fleet；第一个任务并不需要它。

然后在真实工作区里尝试一个只读任务：

```text
梳理仓库结构，并告诉我 CLI 入口点在哪里。
```

然后要一份有重点的计划：

```text
我想为空的配置值添加一个小型验证。
检查相关代码，并在编辑任何内容之前提出最小的安全更改。
```

当你准备好做编辑时，把验收标准说具体：

```text
落实你提出的验证。
将更改范围限制在配置解析内，添加或更新最窄的测试，并运行相关的检查。
```

好的首批提示词（prompt）包含四个要素：

- 你想要的结果。
- 你关心的文件、功能或行为。
- 哪些不在范围内。
- 什么算"验证通过"。

例如：

```text
修复配置加载器中错误的提供商报错信息。
不要更改提供商注册表。添加回归测试，并且只运行 config 包的测试。
```

如果你不确定 bug 在哪，直说：

```text
调查为什么 `codewhale doctor` 报告了错误的提供商。
暂时不要编辑文件。返回可能的原因、证据和提议的补丁计划。
```

面对不熟悉的代码，让调查和实现分步进行时 Codewhale 表现最好。对于很小且充分理解的改动，一个单独的实现请求就够了。

下一步：[MODES.md](MODES.md) 讲解何时使用 Plan 和 Work。

## 4. 了解界面

交互式 TUI 有几个稳定的区域：

- 头部（Header）：当前会话、活动模型、模式和总体状态。
- 对话记录（Transcript）：对话、工具调用、命令输出摘要和模型回复。
- 输入框（Composer）：你在这里输入提示、斜杠命令和文件提及。
- 任务面板（Tasks panel）：输入框下方的一条，或可选的侧栏，承载活动目标、待办列表和子智能体。行会保持整个会话——已完成的工作显示为"已完成"而不是消失——点击某一行（或对它按 `Enter`）会打开它的详情。
- 状态与底部区域：实时活动、排队的后续动作和简短命令提示。

当模型通过 `request_user_input` 提问时，问题面板会从对话记录底部展开，上方的对话仍然可见。面板打开时，可用 `PageUp` / `PageDown`、`Home` / `End`，或带 `Ctrl`、`Alt`、`Shift` 修饰键的 `↑` / `↓` 浏览对话记录。鼠标位于面板上方时，滚轮滚动对话记录；位于面板内时，滚动问题内容。滚轮浏览后，移动选项或开始输入会让当前内容重新进入视野。用 `↑` / `↓` 选择、`Enter` 确认、`←` / `h` 返回上一题，`Esc` 取消整组问题。每题都有可填写自定义回答的“其他”选项，输入文字时内容保持可见。相关按键见 [KEYBINDINGS.md](KEYBINDINGS.md)。

如果请求尚未回答，问题面板却从屏幕上消失了（被其他界面盖住，或提交失败），可以从主页（Home）返回。请求待处理期间，卡片会在所有行的上方显示 **Action required** 行；点击它，或用方向键移到该行并按 `Enter`，问题面板就会回到前台。如果面板只是被其他界面盖住，返回后已回答的问题保持不变；如果面板已完全关闭，则会根据请求重新生成，并从第一个问题开始。

你的回答会作为你自己的消息记录在对话记录中，紧跟在提问的调用之后，因此面板关闭后仍能看到你的选择。它与普通提示的行为相同：滚动到视口上方后，固定标题会显示它，点击该标题即可返回。如果请求包含多个问题，每个回答前会标明对应问题的标题；跳过的问题不会列出。

恢复会话时，这条消息会根据请求和随调用保存的回答重新生成，因此在 `/resume` 和切换分支之后，你的选择及其跳转位置仍然保留。它是重新生成的文字，而不是回放的录像：如果保存的回答已无法读取，屏幕上只保留该调用及其结果，不显示这条消息。

底部区域可配置。运行 `/statusline` 选择哪些内容可见，或在 `config.toml` 里设置 `[tui].status_items`。每个键只对应屏幕上的一样东西：`mode` 对应姿态栏（posture bar）的 plan/work 状态标签，而 `model`、`context_percent`、`cost`、`balance`（仅限预付费提供商：DeepSeek、DeepSeekCN、OpenRouter、SiliconFlow）、`cache`、`tokens`、`ttft`、`output_rate`、`workspace` 和 `git_branch` 对应下方指标行的状态标签。
省略 `status_items` 以保持内置默认；把它设为 `[]` 只保留帮助提示。

`workspace` 默认开启，`git_branch` 默认关闭。工作区标签显示文件夹名称，点击即可打开文件夹选择器；链接工作树会包含父目录以区分同名文件夹。分支标签显示当前分支或游离 HEAD 的短 SHA，并用 `(wt)` 标记链接工作树。名称过长时，保留末尾并限制为 24 个显示列。Git 信息沿用每 15 秒的后台刷新机制，也可按需刷新；无法取得 Git 信息时省略分支标签。这些信息对应当前会话的工作区，完整路径仍可在 `/status` 查看。

`context_percent` 默认开启，并在任何占用率下都显示 `ctx NN%`——0.9.12 在 50% 以下保持沉默，使会话的大部分时间都没有上下文信号。该读数从 80% 起仍使用警示配色。

`status`、`agents`、`reasoning_replay`、`prefix_stability`、`last_tool_elapsed` 和 `rate_limit` 这些键在 0.9.13 中已退役：它们不驱动任何东西。旧的配置文件仍可加载——已退役的键会被忽略并在日志中给出警告。

`status_items` 负责组合这两行；另有两个尺寸预设决定每行绘制多少。`[tui].posture_bar` 和 `[tui].metrics_line` 各接受 `full`、`compact` 或 `hidden`。姿态栏默认使用 `full`，让活动控件始终可见；指标行默认使用 `compact`，保留选定的性能读数，同时去掉次要计数和帮助提示。它们也可以在运行时用 `/config posture_bar compact` 设置。TOML 中的值必须使用小写；`/config` 命令不区分大小写。`compact` 指这一行逐级精简到前几档时的样子：姿态栏保留权限与模式标签——以及属于建议而非装饰的容量警示——并舍弃时钟、计数和提示；指标行保留路由、上下文读数、成本和余额，并在空间足够时保留已选的 TTFT 和输出速率，舍弃次要计数与帮助提示。`hidden` 把该行交还给对话记录。狭小的 tmux 窗格可以隐藏两行而不动 `/statusline` 的组合。

默认底栏保留模式、模型、上下文和费用。运行 `/status` 查看会话诊断信息。使用 `/statusline` 添加 `ttft`、`output_rate`、`cache` 或 `tokens`。前两项在 full 和 compact 行里都能用。要显示缓存和 token 计数，请使用 `/config metrics_line full`。`/statusline` 可以分别切换它们；Space 预览，Enter 保存，Esc 恢复你之前的设置。旧的 `session_metrics` 仍会同时启用这两项读数。这一对读数显示：`ttft 1.5s`（到首个流式 token 的平均时间）和 `120 avg tok/s`（本次会话中提供商报告的输出 token 总数，除以同一批调用的实测请求总秒数）。该速率包含连接建立、首 token 等待以及响应过程中的停顿，不包含工具执行和调用之间的空闲时间；它衡量的是请求的实际吞吐量，而非解码器速度。流式和非流式调用遵循相同规则；没有独立请求计时的回执，其 token 和时间都不计入。请求进行期间，保留上一次实测的平均值。两项读数与 `/status` 使用同一组累加器，`/status` 会打印完整数据。缺少证据时省略，而不是估算。在窄行上，这一对会先于成本和上下文读数被舍弃。

每一次文件读取、命令和编辑，都会在发生时出现在对话记录中。`/receipts` 会逐条列出本次会话做过的每个动作，详见 [Codewhale 记录了什么](#codewhale-记录了什么)。如果某条命令失败，把可见的失败输出作为你下一条指令的一部分，而不是从头再来。

输入框接受普通提示和斜杠命令。输入 `/` 可以发现可用命令。想让模型专注于某个特定文件或目录而不是广泛搜索时，使用文件提及。

当一个回合跨越多个步骤时，任务面板很有用。它让目标、待办列表和智能体状态保持可见，同时对话记录继续增长——包括在工作落定之后，这样你仍然可以打开看看发生了什么。

键盘快捷键因上下文、终端和平台而异。本指南不重复完整的快捷键目录，以免与 TUI 脱节。

下一步：[KEYBINDINGS.md](KEYBINDINGS.md) 是完整的快捷键参考。

## 5. 模式

Codewhale 有两种可见的 TUI 模式：

| 模式 | 用于 | 默认权限姿态 |
| --- | --- | --- |
| Plan | 改动前的探索、设计与审查 | 只读调查 |
| Work | 常规的多步编码工作 | Accept Edits：仓库内编辑直接应用，命令需审批 |

`Shift+Tab` 拨盘按 Ask → Accept Edits → Plan → Auto-Review → Full Access 逐档切换；Plan 档就是 Plan 模式，其余每一档都是 Work。

从 TUI 里用模式选择器切换模式：

```text
/mode
```

或直接切换：

```text
/mode plan
/mode work
```

Plan 模式是在陌生仓库里开始的最安全位置。它用于检查和决策，不做文件编辑。当 Plan 回合成功完成非空回复时，Codewhale 会询问如何继续，即使计划只是普通文本。
**Work（询问）**、**Work（接受编辑）** 和 **Work（自动审核）** 会以对应权限切换到 Work，并将获批回复的原文作为下一条消息发送。该回合已有的待办事项会保留；纯文本计划会添加一个待处理事项，不会替换其他工作。如果 Codewhale 无法准备工作状态，它会留在 Plan，不会开始执行任务。
**继续规划** 或 `Esc` 留在 Plan。你也可以在那里输入反馈来修订计划。只有在输入框为空且没有打开其他视图时才会出现这个提问；`/mode work` 始终可用。

Work 模式是大多数贡献工作的默认模式。它允许 Codewhale 读文件、跑检查、编辑文件，同时把有风险的动作留在审批门禁之后。

`operate` 仍会按 Work 解析，因此旧的设置或脚本可以继续使用。Work 保留这套直接工具面，以及审批、沙箱、shell、ask 规则和仓库保护。小型或紧密耦合的工作直接处理。多步骤委派使用简洁的工作流计划，明确依赖关系、工作范围，并在步骤间传递完成证据。Fleet 配置和管理的就是这些子智能体及其角色。一个范围明确、可独立完成的任务可以直接交给一个智能体；后续工作通过 `followup` 继续使用同一个智能体。`codewhale dispatch "<task>"` 在账号拥有相应访问权限时使用 Codewhale 云端计算机运行工作；可用性和准入由账号服务决定。

本地工作无需 Codewhale 账号。在 0.10.6 中，`codewhale account status` 显示此配置方案的[账号](ACCOUNT.md)。`/login` 在 TUI 内开始账号登录，显示浏览器链接和验证码，并提供复制和取消操作。`/connect` 连接模型提供商或本地模型。登录会保留已选择的模型和未发送的消息；账号已登录与模型可用是不同的状态。

`/logout`、`codewhale logout` 和 `codewhale account logout` 仅退出 Codewhale 账号，保留本地模型连接和对话。如需同时移除所有已保存的提供商凭据，请使用 `codewhale logout --all` 并确认；非交互使用可通过 `--all --yes` 确认。

对于你信任的工作区，如果你确实希望动作不经审批提示就继续，可以用 `Shift+Tab` 选择 Full Access（完全访问）权限姿态。不要在你不信任的仓库里使用 Full Access。

模式与模型路由是分开的。`Shift+Tab` 权限拨盘按 Ask → Accept Edits → Plan → Auto-Review → Full Access 切换，而 `/model auto` 控制回合的模型与思考选择。

你也可以在 `/config` 里通过编辑审批模式来改变审批行为。只有当你理解它会如何改变工具执行时才使用它。

下一步：[MODES.md](MODES.md) 有完整的模式、审批和信任模式参考。

## 6. 斜杠命令

斜杠命令在输入框里输入。当你想要直接改变 Codewhale 状态，而不是用自然语言让模型去做时，它们很有用。

对首次用户常用的命令：

| 命令 | 用途 |
| --- | --- |
| `/mode` | 打开模式选择器，或用 `/mode agent` 切换 |
| `/model` | 选择模型，或用 `/model auto` |
| `/provider` | 选择活动的 API 提供商 |
| `/fleet [任务]` | 让当前智能体在本次对话中协调工作。用 `/fleet off` 退出 |
| `/agents` | 管理已保存的单个智能体 |
| `/fleet members` | 查看 Fleet 成员名册 |
| `/fleet saved` | 选择或切换已命名保存的 fleet |
| `/fleet context` | 列出共享项目笔记，用 `/fleet context read <name>` 阅读指定笔记 |
| `/fleet board` | 查看任务看板（mission）。用 `/fleet board list` 列出共享任务，用 `add`、`claim` 或 `done` 更新任务 |
| `/view-plan` | 打开会话计划，用 `save`、`edit` 或 `build` 保存、编辑或执行该计划 |
| `/worktree` | 打开 Git 工作树管理器。`/workspace worktrees` 也会打开同一视图 |
| `/context limit <tokens>` | 设置模型的上下文窗口，用 `/context limit reset` 恢复自动设置 |
| `/goal` | 设置一个智能体跨回合持续追求的持久目标；裸 `/goal` 显示进度 |
| `/workflow` | 把当前工作编排为工作流；`status`、`cancel`、`settings` 无需模型回合即可回答 |
| `/workflows` | 打开实时工作流运行仪表盘：该工作区日志记录的每一次运行，含阶段、子项、进度和主机侧取消 |
| `/config` | 编辑运行时与提供商设置 |
| `/settings` | 打开类型化设置编辑器，`/settings text` 可打印解析后的配置值 |
| `/statusline` | 选择哪些底部状态标签可见 |
| `/anchor` | 固定一条事实，使其在 Codewhale 压缩上下文时仍被保留，可用 `/anchor list` 和 `/anchor remove <n>` 管理固定项 |
| `/structcopy` | 将单个会话对象（`turn <n>`、`tool <call-id>`、`plan`、`workflow <run-id>`）复制为脱敏后的 JSON |
| `/remote-env` | 查看托管 Work 选项，`/remote-env open` 可基于 GitHub 或 CNB 分支最新提交打开新的托管 Work |
| `/color` | 为当前对话的输入框设置单独的颜色：直接输入 `/color` 依次切换 red、orange、amber、green、cyan、blue、purple、pink，`/color blue` 直接选择，`/color off` 恢复主题颜色 |
| `/receipts` | 列出本次会话做过的事：改动的文件、运行的命令、网页和 MCP 调用、智能体、审批及审批人、失败 |
| `/compact` | 压缩长上下文以回收 token 预算 |
| `/copy` | 把最近一条已完成的助手回复复制到剪贴板 |
| `/export` | 复制对话，或将其保存为 Markdown、HTML 或 JSON；见[导出对话](#导出对话) |
| `/review` | 请求结构化的审查工作流 |
| `/memory` | 启用时检查或管理记忆 |
| `/mcp` | 配置或检查 MCP 服务器集成 |
| `/plugin` | 审查和管理默认禁用的本地插件包 |
| `/rc` | 把此确切会话交给已登录的 Codewhale 网页应用 |

工具箱命令直接输入即可搜索：`/models` 拉取实时端点 ID，`/modeldb` 打开内置模型参考，`/rlm` 把文件或一段文本加载进工作上下文，在会话剩余时间里保持可用。

想切离默认的 DeepSeek 路由时用 `/provider`。提供商 ID、环境变量、模型默认值和能力说明都保留在提供商注册表文档里。

软自动多智能体工作：[AUTOMATIC_WORKFLOWS.md](AUTOMATIC_WORKFLOWS.md)。

以 bot 身份发布 Codewhale 的 PR 审查：[GITHUB_APP.md](../GITHUB_APP.md)。

面向持久多智能体工作的下一步：[FLEET_WORKFLOW_TUTORIAL.md](./FLEET_WORKFLOW_TUTORIAL.md) 带你走一遍 fleet 任务规范、监控和工作流编写。

Fleet 是持久名册对外的名称。`codewhale fleet …` 是命令，`/fleet` 是斜杠命令。Fleet 这个名字也用在那些必须跨版本保持稳定的地方：持久账本 `.codewhale/fleet.jsonl`、已保存的名册 `fleets/<name>.toml`、`[fleet]` 配置表，以及 `codewhale workflow run --fleet` 标志。

想让 Codewhale 每回合自己选模型和思考级别时，用 `/model auto`。当 DeepSeek 路由模型可用时，Auto 可以在脱敏清单中选取任何可运行的提供商/模型组合。该分类会把最新请求（上限 4,000 字符）加上最多六条最近上下文行的有界摘要（每条 900 字符）发送到 `DeepSeek / deepseek-flash`。凭据、端点和提供商错误文本不会包含在清单里。没有该路由器时，Auto 使用本地的、感知提供商的启发式方法，不发送任何路由请求。如果分类尝试未通过验证或出错，Auto 回退到该启发式方法，同时把尝试过的分类器数据路径保留在回合回执中。

`/model` 选择器会说明哪条数据路径可用，并显示最后解析的路由。`Ctrl+O` 打开所选或当前回合的推理详情；`Ctrl+Alt+O`（或 `/turn inspect`）打开整回合的回合检查器（Turn Inspector），其模型路由区记录具体的提供商/模型、strong/fast 配对、所选档位、选择范围、路由原因，以及分类器是否收到了路由上下文。当你需要可重复的比较、严格的提供商边界或完全不要分类请求时，使用固定模型。

会话变长、模型开始承载太多历史记录时，用 `/compact`。压缩会用简洁的工作摘要换取原始对话记录的细节。

### 回看当前对话

输入 `/transcript` 打开当前对话的记录视图，默认跟随最新输出。用 `PageUp` 和 `PageDown` 翻页。
向上翻页会暂停跟随。按 `End` 跳回最新输出并恢复跟随，按 `Esc` 返回输入框。

### 导出对话

`/export` 把脱敏后的对话记录复制到剪贴板。`/export file` 改为保存到文件，文件格式由扩展名决定：

```text
/export file                     自动命名的 Markdown，保存在 Codewhale 导出文件夹中
/export file notes.html          独立的 HTML 页面（支持浅色和深色，不含脚本）
/export file notes.json          带类型化消息块的结构化 JSON
/export file notes.md --no-tools 不含工具调用及结果的 Markdown
/export file notes.md --force    替换已有文件
/export turn                     把最近一个回合导出为交接说明
```

`--format md|html|json` 优先于扩展名；单独使用 `--format html` 或 `--format json` 会写入自动命名的文件。HTML 和 JSON 只能保存为文件，因为经剪贴板粘贴会丢失结构。自动命名的文件为 `<codewhale home>/exports` 下的 `codewhale-<title>-<timestamp>.<ext>`。`~` 会被展开，带空格的路径可以用引号括起来，没有 `--force` 时绝不会替换已有文件。

所有格式都不包含系统提示词和内部推理，会对疑似机密的值和带有凭据的 URL 脱敏，并把工具输出放入代码围栏，使其无法伪造标题或消息。`/share` 会在确认后把同样的 HTML 页面以 secret gist 形式发布。

本指南有意不列出每条命令。命令面比引导流程变化更频繁，你在会话里时，TUI 命令面板才是事实来源。

### 实时终端面板

输入 `/workbar terminal` 查看模型在当前工作区使用的终端会话。点击面板或按 `Alt+W` 让面板接收键盘输入。此时输入的文字、`Enter`、`Tab` 和 `Ctrl+C` 都会发送给选中的 shell。按 `Esc` 回到输入框，终端输出仍然可见。

点击会话或按 `Alt+Down` / `Alt+Up` 切换会话。按 `Ctrl+N` 新开一个自己的 shell，模型原来的会话会继续保留。用鼠标滚轮或 `PageUp` / `PageDown` 回看输出。新 shell 受当前权限和文件系统范围约束。范围收窄后，原来未受沙箱限制的 shell 无法继续使用。

在 macOS 和 Linux 上，交互式标签页按终端单元格渲染。进度更新会覆盖所在行，使用备用屏幕的程序退出后会恢复 shell 界面。面板会让 PTY 适应窗格大小，最大 512 列、256 行，保留 256 行回滚内容，并缓存最近查看的四个屏幕。它用自己的游标以 64 KiB 为单位读取引擎保留的输出。如果中间有缺失，会从新屏幕开始，并显示错过的字节数。后台命令的标签页显示其 stdout 和 stderr 日志。会话重置或丢失后，需要明确选择，输入才会送到替代它的会话。进程重启会结束 PTY。

粘贴会直接发送给终端，带换行的文本可能立即执行其中的命令。面板会拒绝含其他控制字符或超过 64 KiB 的粘贴。在终端按行读取输入时，达到 1 KiB 的粘贴会在发送前整段拒绝，以免终端截断。较长的内容请通过文件传递。

下一步：[CONFIGURATION.md](CONFIGURATION.md) 涵盖运行时设置，[MCP.md](MCP.md) 涵盖模型上下文协议（MCP，Model Context Protocol）集成。[PLUGIN_BUNDLES.md](PLUGIN_BUNDLES.md) 涵盖默认禁用的包清单、能力审查和带命名空间的 Skill/MCP 激活边界。

## 7. 使用工具

Codewhale 的工具是结构化操作。模型不只是产出文字，还能调用工具来检查和改变工作区。

工具支撑的工作示例包括：

- 解释文件之前先读它。
- 提出重构之前先搜索调用点。
- 运行一条有重点的测试命令。
- 应用一个小补丁。
- 为并行调查打开一个子智能体。

工具使用由模式、审批和沙箱策略约束。确切行为取决于当前模式和配置，但基本规则很简单：只读探索用 Plan 开始，常规改动用 Work，Full Access 留给受信任的自动化。

工作区边界很重要。Codewhale 应该在你启动它的目录或你配置的工作区里工作。当任务应该留在仓库内时要说清楚：

```text
只检查和编辑此仓库下的文件，不要改动上级目录或全局配置。
```

当命令需要网络、在工作区外写入或有风险的 shell 操作时，除非你配置了更宽松的行为，否则会出现审批提示。

好的工具指令是具体的：

```text
运行覆盖此解析器更改的最窄测试。
如果失败，报告失败并在扩大测试范围之前停止。
```

避免在专注修复期间要求广泛的清理。较小的工具范围使对话记录更易于审查，最终的 diff 更易于合并。

下一步：[TOOL_SURFACE.md](TOOL_SURFACE.md) 列出工具面，[SANDBOX.md](SANDBOX.md) 讲解沙箱行为。

### Codewhale 记录了什么

Codewhale 把这些记录保存在你的机器上，位于 `~/.codewhale/` 下：

- **会话。** `sessions/<id>.json` 保存完整的对话，包括每一次工具调用及其结果文本。应用和 `codewhale serve` 的线程，则把每次调用作为一个回合条目（turn item）保存在 `tasks/runtime/` 下，含其输入、状态、开始和结束时间以及结构化结果。
- **审批。** `sessions/<id>/approval_receipts.jsonl` 记录 Codewhale 请求过的每一次审批、决定，以及决定人：你、某条会话规则，或当前生效的权限姿态。应用线程也会在其事件日志里记录每个决定。没有询问就运行的调用（Full Access、允许规则、已记住的授权）没有审批记录；每个回合所处的权限姿态会随该回合一起保存。
- **撤销点。** `/undo` 撤销上一次请求及其能够证明归属的文件改动。`/undo select` 可选择从哪次请求开始，连同之后的请求一起撤销，并显示检查、恢复和保存进度。这两个命令都不会改变权限姿态。恢复文件需要该请求自己的工具执行记录、完整恢复点，以及仍与执行结束时一致的文件。记录缺失或不完整时，包括旧会话或关闭快照后运行的请求，命令会拒绝操作并保留文件和对话；`/undo force` 也不能绕过这些检查。没有写文件的请求可以仅回退对话。按两次 Esc 也只回退对话。`/restore` 明确选择工作区快照，可能覆盖之后的编辑，因此需要 `/trust on` 或 Full Access。
- **安全事件。** `audit.log` 记录凭据变更、hook 环境变量的键名、压缩（compaction）过程、终端的审批路由，以及 Auto-Review 的裁决。它不是一份会话做过什么的清单。

要查看一次会话做了什么，运行 `/receipts`，或在 shell 里运行：

```bash
codewhale receipts --last
codewhale receipts <session-id> --format json
```

回执会说明它自己看不到什么。终端会话的回执，根据每个回合的工作区快照列出命令改动过的文件；运行时线程的回执只列出文件工具。终端会话不会保存一次成功命令的退出码，也不会保存每次调用花了多长时间。Codewhale 在开始之前就拦下的调用（Auto-Review、某条策略、无效输入）会被列为已拦截并附上原因，不计入已运行。完整契约见 [RECEIPTS.md](RECEIPTS.md)。

## 8. 子智能体与并行工作

子智能体是在后台运行的下级智能体（child agent）。父会话给子智能体一个专注的任务，收到一个智能体 ID，然后可以在子智能体运行时继续工作。

主要的编排工具是：

- `agent`：带任务和角色启动一个专注的子智能体。子智能体在后台运行，返回一份紧凑回执加对话记录句柄。

你通常不需要直接调用这些工具。用自然语言请求并行工作：

```text
为 config 包打开一个只读探索器，为 TUI 提供商选择器打开另一个。让两者在规划修复之前返回文件引用和风险。
```

有用的角色包括：

| 角色 | 适合 |
| --- | --- |
| `general` | 多步任务；未指定角色时的默认值 |
| `explore` | 只读代码梳理 |
| `plan` | 设计与迁移规划 |
| `review` | 对已有改动的 bug 聚焦审查 |
| `implementer` | 规格明确的编辑 |
| `verifier` | 运行检查并报告通过/失败证据 |

子智能体在可以干净切分工作的时候最有用。不要为微小编辑使用它们，也不要让多个智能体同时写入相同文件。

### 长时间工作如何保持连贯

跨越多个回合的工作不依赖无限增长的对话记录。这是普通智能体行为——不需要打开任何东西，也没有单独的工作流要学：

- 工作上下文在整个会话中保持加载。大段源材料和持久对话记录作为数据保存，智能体可以搜索和切片，有用的变量与导入跨回合存活。
- 工作流组合独立的 `task(...)` 调用和并行扇出。
- `agent` 消息与后续动作直接协调活动的子智能体。
- 目标（Goals）在工作期间保留持久目标。

`/rlm <file-or-text>` 把工作上下文指向一个特定文件或一段文本。历史上一度存在的动作形态 `rlm` 工具仍然注册着，只为了让旧会话能回放，并且刻意不教给新的模型回合。

下一步：[SUBAGENTS.md](SUBAGENTS.md) 涵盖角色、生命周期、并发和输出契约。

## 9. 技能（Skills）

技能是可复用的指令包。一个技能通常是 `SKILL.md` 文件，教 Codewhale 如何执行某个重复工作流、使用某类工具，或遵循某项项目约定。

当任务有可重复的流程时使用技能：

- 审查某一类 PR。
- 处理某种文档或电子表格格式。
- 遵循团队发布检查清单。
- 使用项目特定的记忆或 wiki 工作流。

在 TUI 里，`/skill <name>` 在可用时激活技能，裸 `/skills` 打开 Plugins → Skills（仅限自有清单，无网络）。`/skills manage` 打开技能管理器。用 `/skills <prefix>`、`/skills inspect`、`/skills --remote`、`/skills suggest <task>` 或 `/skills sync` 走文本/注册表路径。建议会对远程目录排序，但绝不安装或激活任何东西。命令面板也能把技能条目和普通斜杠命令一起展示。

好的技能要窄。它们应该告诉模型遵循什么工作流、收集什么证据、避免什么。它们不应该隐藏凭据或取代正常的仓库文档。

如果仓库有自己的指令，请把它们当作活动工作的一部分。编辑前先读本地指南，并让你的贡献保持在仓库约定之内。

下一步：见 [SKILLS.md](SKILLS.md) 了解管理器、所有权和来源规则；[CLAUDE_PLUGIN_COMPAT.md](CLAUDE_PLUGIN_COMPAT.md) 了解 Claude Code 技能/插件兼容性；[CONFIGURATION.md](CONFIGURATION.md) 了解配置路径与项目权威。

## 10. 获取帮助

从 doctor 输出开始：

```bash
codewhale doctor
```

加上 `--full` 可查看每一项检查。提交详细 issue 时用 JSON：

```bash
codewhale doctor --json
```

对于认证问题，用 `codewhale doctor --full` 中结构化的来源状态确认声明了什么。Doctor 刻意不检查环境、secret-store、钥匙串或 OAuth 令牌的值。当实时检查合适时，用 `codewhale doctor --probe-api` 主动启用（本地端点用 `--probe-local`）。

对于提供商问题，确认活动的提供商和模型：

```text
/provider
/model
```

会话又长又乱时，用 `/compact` 减轻上下文压力，或在同一工作区开一个新会话并总结你需要的东西。

报告 issue 时，请包含：

- Codewhale 版本。
- 安装方式。
- 操作系统和终端。
- 提供商和模型。
- 确切的命令或提示。
- 相关的 doctor 输出。
- 问题是否在新工作区里也出现。

不要把 API 密钥、私有源码或其他机密信息粘贴进公开 issue。

下一步：[OPERATIONS_RUNBOOK.md](OPERATIONS_RUNBOOK.md) 有运维分诊与恢复步骤。

## 常见问题（FAQ）

### Codewhale 只支持 DeepSeek 吗？

不是。Codewhale 支持 DeepSeek，以及其他托管和本地的 OpenAI 兼容提供商。用 `/connect` 或 `codewhale --provider <id>` 选择提供商。配置提供商时，请打开提供商注册表参考。

### 我应该先用哪个模式？

陌生代码用 Plan，常规实现用 Work，只有在你信任、可以接受自动执行的仓库里才用 Full Access。

### 为什么 Codewhale 运行命令前要问我？

审批是安全模型的一部分。Shell 命令、付费工具、写入以及预期工作区之外的动作都可能产生副作用。审批提示让你在让模型做有用工作的同时保持控制。

### 我如何在 macOS 上运行一个 Python 文件？

在包含该文件的文件夹里打开终端并运行：

```bash
python3 your_file.py
```

如果 macOS 提示 `python3` 缺失，从 [python.org](https://www.python.org/downloads/macos/) 或 Homebrew 安装 Python：

```bash
brew install python
```

在 Codewhale 里，让智能体检查文件并用 `python3 your_file.py` 运行它。如果脚本需要包，先在虚拟环境里安装：

```bash
python3 -m venv .venv
source .venv/bin/activate
python3 -m pip install -r requirements.txt
python3 your_file.py
```

### 我的配置存放在哪里？

新的 Codewhale 配置使用 `~/.codewhale/config.toml`。启动迁移会把旧版 `~/.deepseek/` 树一次性移动到那里；此后的读取只使用规范路径。当工作区配置存在时，项目覆盖也可能影响行为。

### 如何让成本可预测？

用 `/model auto` 做路由，需要严格配置时选择固定模型，并压缩长会话。对更大的任务，让 Codewhale 先规划再实现，这样你就不会把 token 花在错误的路线上。

### 如何继续之前的工作？

Codewhale 会保存会话。用 README 和模式指南里讲到的会话选择器或 resume/continue CLI 路径。对于有风险的实验，在改变方向前先分叉（fork）会话。

`/sessions` 选择器以当前工作区为范围启动，这样恢复的会话始终属于你打开的项目。在选择器里按 `a` 显示所有工作区的会话，或在恢复某个特定 id 之前运行 `codewhale sessions` 列出所有已保存会话及其最后更新时间。

用 `/rename <名称>` 修改会话名，新名称会显示在会话选择器里。用 `/title <名称>` 设置当前会话的终端标签名。直接输入 `/title` 可查看当前生效的标签名，`/title off` 清除会话的自定义标签名。如果设置过默认标签名，清除后会恢复默认值。

如果你移动或重命名了项目文件夹，请在恢复会话之前一并更新已保存的会话、恢复检查点和运行时线程绑定：

```sh
codewhale sessions migrate --old-path /path/to/old-project --new-path /path/to/new-project
```

加上 `--dry-run` 可预览受影响的记录，加上 `--session <id>` 只迁移一个会话。

#### 备份、迁移和恢复会话

要归档持久记录及其产物（artifact），运行：

```sh
codewhale sessions export <id-or-unique-prefix> --output session.tar.xz
```

要在本机或另一台计算机上恢复，运行：

```sh
codewhale sessions import session.tar.xz
```

导入会先检查整个归档，再写入任何内容：清单、格式版本，以及每个文件的大小和 SHA-256 校验和。随后一次性加入会话，因此导入失败不会留下不完整的会话。导入绝不会覆盖已保存的会话：

| 结果 | 含义 |
| --- | --- |
| `restored` | 会话已按原 ID 加入。 |
| `already_exists` | 相同的会话已保存。未做任何更改。 |
| `copied` | 你使用了 `--copy`，会话以新 ID 作为新会话加入。 |
| `failed` | 未做任何更改。例如归档已损坏，或同一 ID 的会话内容不同。使用 `--copy` 可同时保留两者。 |

恢复后的会话保留消息、思考内容、工具调用及其结果、内嵌图像、已保存的产物、MCP 媒体、历史分支、审批回执、目标、标题、费用记录和父会话 ID。父会话与其分叉需要分别导出和导入；两者都存在后，关联即可恢复。已删除的会话也可以重新导入。

以下内容留在原计算机上：

- 工作区文件和撤销快照。如果会话的文件夹不在这台计算机上，导入会给出 `codewhale sessions migrate` 命令，用于把会话指向其他文件夹。
- 排队的消息、未保存的恢复检查点、文件工具的临时笔记和 Fleet 看板。
- 应用和 `codewhale serve` 的线程记录，以及将已保存的 `exec` 会话绑定到其提供商端点的校验。
- 原始图像文件。模型看到的图像已包含在消息中。

使用 `--copy` 时，工具结果中以完整路径提到的已保存文件仍指向原会话。

校验和只能说明归档完整，不能说明它由谁创建。请只导入你信任的归档。0.10.6 及更早版本的归档没有校验和，导入时改为检查文件大小和 xz 自带的完整性校验。导入会拒绝链接、不安全的路径、重复的文件，以及展开后数据量远超会话所需的归档。

在脚本中，`codewhale sessions import <archive> --json` 输出一个对象，包含 `status`、`session_id`、`source_session_id`、`messages`、`files`、`checksums_verified`、`workspace_exists` 和 `parent_exists`。失败时退出码为 `1`，并输出 `status: "failed"`、`error`、`error_category` 和 `error_code`：`invalid_archive`、`session_exists`、`session_busy` 或 `io_error`。

归档包含 `session.json`、可移植的 `container.json`、一份清单（manifest）、会话有目标时的 `goal.json`，以及 `artifacts/` 和 `mcp-media/` 下的普通文件。导出摘要只统计数据文件，清单另算一个文件。`--skip-artifacts` 只导出记录本身，`--compression 0` 到 `9` 选择 xz 预设（默认 `6`），`--force` 替换已存在的输出。请把归档存放在会话存储之外。符号链接会被跳过；本身是链接的产物根目录、硬链接、不可移植的文件名，以及超过 64 层目录或 100,000 个条目的目录树，都会导致导出失败，且不会替换目标文件。

与经过脱敏的 `/export` 不同，这些归档保留未脱敏的会话内容，包括系统提示词、思考内容、工具调用及其结果、日志分支和审批回执。你仍可手动打开解压后的记录：如果 `session.json` 不超过 256 MiB，请先关闭正在使用该会话的其他窗口，再在 TUI 中运行 `/load <path-to-session.json>`。此大小限制按解压后的文件计算。`/resume` 只导入对话。解压出的产物仍是独立文件，`/load` 不会把它们装入产物存储。如果必须让所有产物反映同一时刻的状态，请在归档前暂停写入；增长中的文件会被限制在其记录的大小内，缩小的文件会使导出中止。

如果较长的线性会话超过 8 MiB 的完整历史传输上限，无法直接恢复，可以预览或执行有归档保护的裁剪。它把最早的日志条目移到 `.journal-archive/<id>.jsonl`，保留最近的工作内容：

```sh
codewhale sessions trim <id-or-unique-prefix>                  # 试运行
codewhale sessions trim <id-or-unique-prefix> --apply          # 裁剪到 7.0 MiB
codewhale sessions trim <id-or-unique-prefix> --keep-mib 6 --apply
```

运行 `--apply` 之前，请关闭所有打开的会话。如果还需要独立的 `.tar.xz` 备份，请先用 `codewhale sessions export <id>` 导出。

### 如何从其他设备使用远程控制？

请使用 Codewhale 服务端接受的正式发布版本，并在两台设备上登录同一个账号。

要从网页应用继续当前正在运行的会话，输入 `/rc` 或用 `codewhale rc` 启动。在系统浏览器里批准一次性验证码。连接前，终端会说明哪些内容将保存到你的 Codewhale 账号：此对话中的近期消息、新回复、工具名称和审批请求，以及文件夹和仓库名称。关闭远程控制不会删除这些内容。每个对话只询问一次。终端较小时，请先滚动到说明末尾再开启；按 Esc 取消。如果你新建、清空或恢复另一个对话，远程控制会关闭，那个对话的内容不会发送；要在那里开启，请使用 `/rc`。连接期间，终端和浏览器都可以发送提示和回应审批。同一时间只运行一个回合，审批以最先作出的决定为准。从浏览器发送的提示与在终端中输入的提示拥有相同的权限，包括完全访问权限。连接后，横幅和对话记录中的一条提示会显示实时会话链接；`/rc open` 在浏览器里打开它，`/rc link` 打印它。在另一台设备上打开这个指向 `app.codewhale.net` 的链接。`/rc status` 显示连接状态，`/rc stop` 结束连接，interrupt 仍然可用。连接断开后终端仍可使用，但 `/rc` 可能要等先前的租约结束后才能重新连接。从一个终端登记的每个文件夹共享同一个稳定的设备 id，因此网页应用每台机器列出一台电脑，而不是每个会话一台。

共享对话时，Codewhale 会在这台电脑和登录同一账号的设备之间转发消息和审批请求。请求中可能包含任务描述。另一台设备上会显示工具类别，批准前请在这台电脑上核对详情。

其他设备发来的消息沿用当前对话的权限，包括完全访问权限。工具请求审批时，你可以在已关联的设备上允许一次或拒绝。每个共享对话默认开启远程审批。若只想在本机批准请求，请在桌面应用的「远程控制」中关闭「允许远程批准」。主机上的客户端可将 `remoteApprovals` 设为 `false`，这样其他设备仍可发送消息和拒绝请求，但不能批准请求。关闭远程审批不会让完全访问模式下已获授权的操作变成需要审批的操作。组织策略仍然有效。

远程控制失败时，错误提示消失后，原因仍可在当前终端的对话记录和 TUI 日志中查看。底栏随后会显示 `/rc status`；运行它可查询失败原因，以及重试是否需要等待先前的租约结束。

如需在本机浏览器中使用 Codewhale，请运行 `codewhale web`，无需账号。

### 模型糊涂了，我该怎么办？

停下来，重新陈述目标、约束和当前证据。如果对话记录很长，用 `/compact`，或带简短交接开一个新会话。如果是运维问题，运行 `codewhale doctor` 并检查报告的配置与提供商状态。

### 项目规则应该放在提示里还是文件里？

持久性的项目规则用仓库文件，回合特定的意图用提示。如果某个工作流跨项目重复出现，考虑把它做成技能。

### Codewhale 能编辑当前仓库之外的文件吗？

这取决于工作区边界、沙箱设置、信任模式和审批策略。做贡献工作时，让指令保持在当前仓库范围内，除非你确实需要别的。

### 学完本指南后我该去哪？

读与你正在改动的东西相关的重点参考。对大多数用户，接下来的页面是安装、配置、提供商、模式、快捷键、工具和子智能体。

下一步：[INSTALL.md](INSTALL.md)、[CONFIGURATION.md](CONFIGURATION.md)、[PROVIDERS.md](PROVIDERS.md)、[MODES.md](MODES.md) 和 [TOOL_SURFACE.md](TOOL_SURFACE.md)。
