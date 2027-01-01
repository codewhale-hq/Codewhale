# 模式与权限姿态

> 英文原文：[MODES.md](../MODES.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

Codewhale 有三个相关概念：

- **TUI 模式**：你当前处于哪种可见交互（Plan/Work）。
- **权限姿态（permission posture）**：UI 在执行工具前有多倾向于先问你。
- **工作流（Workflow）**：通过命名步骤、依赖和结果协调子智能体，可在任何 TUI 模式中使用。

模型选择是独立的。`--model auto` 和 `/model auto` 把每个回合路由到具体的模型与思考强度；它们不是 TUI 模式，也不在权限拨盘上。

Workflow 通过同一个子智能体运行时执行命名步骤；Fleet 管理这些子智能体的角色和模型配置。Workflow 额外提供执行顺序、结果交接、验证门禁和进度视图。当前模式和权限姿态仍然决定每一步可以执行什么。

分配步骤前，先通过 `agent(action="roster")` 查看已保存的 Fleet 模型和角色。计划中的子智能体可以用 `model` 选择列表中的模型，也可以使用已保存的 `role`/`profile` 配置。Exact Fleet 会固定每个成员的路由。

Plan 会把命令执行类工具从交互式请求定义、可用的工具搜索结果和 `execute_tools` 发现结果中移除。历史上带着的调用仍要经过执行权限检查。

## TUI 模式

一个拨盘决定 Codewhale 可以不经询问做多少事。按 `Shift+Tab` 逐档切换：**Ask → Accept Edits → Plan → Auto-Review → Full Access → Ask**。Plan 档就是 Plan 模式，其余每一档都是带该权限姿态的 Work。

页脚显示当前档位和 `Shift+Tab to change`。按过两次之后，提示缩成 `Shift+Tab`；Auto-Review 与 Full Access 两档例外，始终显示完整提示。只要页脚有空间，两种形式都会显示。未保存权限姿态时，新安装从 Accept Edits 开始。显式保存的选择（包括旧版本中的 Ask）在升级和重启后保持不变。

`Tab` 只补全输入框（composer）菜单、命令、文件提及和建议；它不会切换模式，也从不发送或排队输入框中的文本，提交请用 `Enter`。按 `Ctrl+T` 循环切换思考强度。

每次有效权限变化都会在对话记录中写入一行 `Permissions changed to …`。运行 `/mode` 打开模式选择器，或直接用 `/mode work`、`/mode plan` 切换。`operate` 及其写法仍按 Work 解析，并说明 Operate 已退役，所以旧的设置或脚本不会报错。

### 对话模式

`/mode` 选择器分两组。**权限**组放 Work 与 Plan，对应按键 `1`、`2`。**对话模式**组列出引擎提供的模式：标准模式与创作者模式，各带一行说明；暂不可用的模式会列出并置灰，并给出原因。对话模式没有数字快捷键。

对话的模式在第一条消息之前选定，之后固定。模式永不改变权限：在 Plan 档下的创作者模式仍然是 Plan。如何开启创作者模式对话、它加载什么内容、它的插件变更如何审批，都写在[创作者模式](../CREATOR_MODE.md)里。

在创作者模式下，`plugin_manager` 的只读查询在各权限姿态下都无需提示即可执行。变更类插件调用（`install_bundle`、`remove_bundle`、`set_bundle`、`set_plugin`）先在 `ToolExecutionPlan` 上做无副作用的只读准备，再由引擎在执行前完成门控。

工作区作用域内的本地变更，走 Auto-Review 的守护者或 `allow` 规则，或在 Full Access 下执行，并在插件状态中记录智能体姿态。作用域外的变更会跳过守护者，即使处于 Auto-Review 或 Full Access，也直接向你弹出审批卡片。这类变更包括：项目外路径；远端源；含未解析 npm 依赖的本地包，审批前绝不拉取，安装后默认保持禁用和未受信任；禁用 shell 执行时声明了 stdio MCP 连接器或钩子的插件包；由人批准过的插件；以及内置开关。

`Plan`、`sandbox_mode = "read-only"`、`Never`、`Background`、子智能体和嵌套的 `execute_tools` 都会拒绝变更类插件调用。

### Plan 与 Work

- **Plan**：设计优先的提示方式。原语（primitive）的名称保持不变，仍是大家熟悉的那些，但运行时会集中拒绝文件修改和 shell 执行。只读检查与策略允许的研究仍然可用，包括延迟加载的 Web 搜索与抓取。Plan 回合成功结束时，只要回复非空，TUI 就会询问如何继续；纯文字的计划也算非空回复。四条可选路径是 Work（Ask）、Work（Accept Edits）、Work（Auto-Review）和继续规划。选择 Work 会把已批准的原文作为普通后续消息发送，并保留该回合已有的 To-dos；没有待办时追加一个待办的计划项，而不替换无关的工作。
- **Work**（内部为 `agent`）：普通的多步执行。第一回合的工具箱包含 `read`、`write`、`edit`、`list_dir`、`file_search`、`grep_files`、`bash`、`agent`、`todo_write`、`present` 和 `load_skill`，以及 `create_goal`。后续目标管理和后台 shell 工具会按需启用。`permissions.toml` 里的权限规则必须使用规范名称 `read_file`、`write_file` 和 `edit_file`；用 `write` 或 `edit` 写的规则目前匹配不到任何东西。智能体可以调用 `create_goal` 提议跨回合目标，经你确认后才会启动。审批、沙箱、仓库保护规则（repository law）和托管策略决定什么可以执行。
- **Operate 已退役。** 它曾是带编排约定的 Work，而这份约定现在存在于每个会话的宪章中：把持久请求变成目标，保持计划可见，把独立工作扇出给并行子智能体，并让独立审查者尝试反驳非平凡的改动。保存的 `default_mode = "operate"` 会按 Work 加载并提示一次；Runtime API 中 `mode: "operate"` 的请求会以 `agent` 加默认姿态（Accept Edits）运行，每个进程记录一次提示，绝不报错。从旧 Operate 对话分叉出的智能体不会继承其约定。多智能体工作在所有模式下都通过 `agent`、`workflow` 和 `/fleet`进行。

`Act` 和 `/mode act` 仍然是 Work 的兼容别名。保存的设置仍然规范化为内部值 `agent`。

### 按模式划分的工具可用性

| 工具族 | Plan | Work |
|:---|:---:|:---:|
| `read` 与策略允许的延迟研究工具 | 是 | 是 |
| `write` 和 `edit` | 可见名称；执行被拒绝 | 受审批与策略门控 |
| `bash` | 不出现在工具定义、工具搜索和 `execute_tools` 发现结果中；执行被拒绝 | 受审批与策略门控；并行或隔离有帮助时优先委托 |
| `agent` | 可以，受子智能体深度权限约束 | 可以，受子智能体深度权限约束 |
| 延迟的原生、MCP 与插件工具 | 策略允许时通过 `tool_search` 加载后直接调用（`code_mode = true` 时可在 `execute_tools` 内发现） | 相同 |
| 付费或外部服务工具 | 遵循权限姿态 | 遵循权限姿态 |
| 工作区根目录之外的访问 | 文件工具：仅显式可信路径（Plan 下 shell 被拒绝） | 文件工具：仅通过可信路径或信任模式（Fleet 配置从不扩大它）；被允许的 shell 命令可以读取工作区之外，因为 shell 沙箱以只读方式挂载文件系统 |

模式改变的是调度重点，而不是权限。没有哪个模式会新增某一类工具拒绝，也没有哪个模式能绕过当前生效的审批、沙箱、shell、询问规则、仓库保护规则或托管策略边界。在 shell 与写入类工具上，Plan 仍是唯一由模式划定的执行边界。这点权限差异不需要另造一套原语词汇。

### 编排循环（一屏）

```text
用户消息
  → 小任务 / 对话 / 单文件？ → 父会话直接处理（与 Work 等价的工具）
  → 多步骤工作？ → 目标 → 命名步骤 + 依赖 + 完成检查
       → Workflow 阶段 → 独立子智能体并行执行
       → 收集结果 → 检查证据 → 交给下一阶段
       → 缺少必要结果？ → 停止依赖工作并修复该步骤
       → 单个独立任务？ → 直接委派一个子智能体
  → 父会话整合结果，汇报已完成、受阻和下一步
```

生命周期声明保持精确：已派发 ≠ 已定案 ≠ 已验证。

`allow_shell` 控制 `bash` 是否可以执行；它不重命名工具，也不让模式成为审批权威。持久任务与自动化在字段省略时保持保守的默认值，只有其设置显式授予时才获得 shell 权限。有状态的终端/后台控制是专门的延迟加载工具，而不是精简的前台 `bash` schema 上的字段。Full Access 改变的是权限姿态：确定性的 Auto-Review 底线只在会审核的姿态中生效，在 Full Access 下会被跳过，而仓库策略拦截仍然具有最终效力。

具备行动能力的模式可以直接调用延迟的 `rlm` 工具族，或通过 `execute_tools` 中的 `tools.load`（仅在未预加载 `execute_tools` 的表面上通过 `tool_search`）加载它；它的 `open`、`eval`、`configure` 和 `close` 动作拥有持久的 RLM 会话。旧的拆分式 `rlm_*` 名称仍是仅用于回放的别名。在 RLM Python REPL 内部，`sub_query_batch` 会扇出 1-16 个固定使用 `deepseek-v4-flash` 的低成本并行子调用。

快速的 `deepseek-v4-flash` / 关闭思考路径，在产品语言中叫 Fin。Fin 是用于路由、摘要、低成本子调用和协调工作的切入点；它不改变审批行为。

编排类控制不会占据起始界面，但仍然可用：`/auto` 打开 Auto-Review，让智能体直接开工；`/goal` 跨回合保持同一个目标；`/workflow` 准备一个可重复的有序或扇出工作流。它们都可以直接调用，也可以在完整命令面板中搜索到，但不会固定在起始斜杠菜单、空闲欢迎页、页脚或默认 Hotbar 上。单独输入 `/` 时，列表以 `/fleet`、`/mode`、`/undo`、`/model` 和 `/help` 开头；输入 `team`、`parallel` 等日常英文词也能找到对应的命令。`/help` 先介绍 Codewhale 能做什么，然后依次列出示例、快捷键和全部命令。

新会话在你开始输入之前，会在输入框下方用一行文字说明当前权限设置的作用。按 `Shift+Tab` 切换权限时，这行文字会随之变化。如果你从未保存过权限设置，而且还没有保存过任何会话，第一次请求时还会说明一次 Codewhale 可以不经询问做什么。这行说明在请求开始时显示在你的消息下方，并留在对话中；即使关闭提示也会显示。如果第一次请求在 Plan 模式下运行、使用只对单个会话生效的权限，或受已配置的审批策略控制，这行说明会留到之后使用默认权限的请求再显示。

`/goal <objective>` 设置一个带可选 token 预算的会话目标，并让处于活动状态的目标作为 Work 上下文保持可见。对于需要多个回合的任务，智能体可以提议目标。即使在 Full Access 下，也要等你确认目标和预算后才能启动。无人确认时，提议不会生效。你可以用 `/goal pause` 暂停，也可以用 `/goal clear` 清除目标。单独输入 `/goal` 显示进度（状态、已用时间、延续次数，以及没有回合运行时如何继续）；没有目标且还没有对话时，打印用法。`/goal pause` 停止目标延续而不改变目标，`/goal resume` 恢复并把目标送回回合中，`/goal complete` 标记完成，`/goal blocked` 标记受阻，`/goal clear` 移除它。目标状态不改变活动的 TUI 模式、权限姿态或模型路由。这与只控制模型和思考强度选择的 `--model auto` 仍然是两回事。

工作流建立在同样的分离之上：目标可以让智能体持续工作，而 Workflow 为大规模扇出提供可重复的工作流和进度界面。在 UI 中，Workflow 运行应该作为主屏幕上的覆盖层显示，而不是作为 Plan 和 Work 旁边的另一个模式。

应用服务器（App-server）客户端可以用 `thread/goal/get` 读取现有的线程范围目标，用 `thread/goal/clear` 清除。客户端不应调用 `thread/goal/set`：在 `goal_execution` 为 `false` 时，它不会出现在能力发现列表中，且会在修改目标前以类型化的 `interactive_execution_unsupported` 错误拒绝；启动目标请使用完整 Runtime HTTP API（`docs/zh_hans/RUNTIME_API.md`）。该持久化记录携带 `active`、`paused`、`blocked`、`usage_limited`、`budget_limited` 或 `complete` 状态，外加供需要线程恢复语义的客户端使用的 token/时间计量字段。

## 模式持久化

交互式选择模式也会设置新会话启动时的模式。`Shift+Tab` 拨盘、`Alt+A` / `Alt+P` 快捷键、Hotbar 的 Plan/Work 动作和 `/mode` 都会把 `default_mode` 写入 `~/.codewhale/settings.toml`，所以切换到 Plan 会在重启后保留。写入发生在事件循环之外；如果失败，TUI 会用警告提示（toast）说明，而不是在下次启动时静默回退。

模式、思考强度和模型选择器共享一个串行化的写入器，所以你最后选的那个才会写进磁盘。连续猛按 Shift+Tab 时，最终持久化的不会是「恰好最后完成的那次写入」。此外，写模式永远不会回滚 `default_model` 等无关的键。

恢复已保存的会话故意**不**重写启动默认值：它会重新安装该会话所在的模式。遗留的 `yolo` 入口点安装 Work 加 Full Access，它持久化的是 `agent`——`yolo` 是权限别名，绝不是启动模式。

重新选择你当前所处的模式并不是空操作。恢复会话后，活动模式和 `default_mode` 经常不一致，所以再次选择活动模式就是让它持久化的方式；Codewhale 会给出"已保存为启动默认值"的回执，而不是报告"已经在该模式"。

回合运行时，模式和权限可以从任何入口更改（Shift+Tab、`/mode`、Hotbar、`/config mode …`），包括把拨盘切入或切出 Plan。更改不会重启正在流式输出的回复。引擎会在同一回合的下一步应用它，时机有三处：下一批工具调用之前、每个审批门禁，以及下一次模型请求之前；该请求会带有新的模式提示。

仍在等待审批的调用、或没有任何审批覆盖的调用，会把这次调用退回给模型，让它在新的姿态下重试。你已经批准的调用，只有在新姿态等于或更宽时才继续运行。状态行会说明更改要等到那一步才生效，引擎则在应用之后报告一次 `Permissions: … · <mode>`。

模型、思考强度和提供商在回合运行时仍会被拒绝，无论从哪个入口（`/model`、`/provider`、`/config <key> <value>`、`/config preset`）：它们会改变正在运行的请求所在的路由。请先按 Esc 中断。

Codewhale 在跨进程的锁下写入 `settings.toml`，并以原子方式替换文件，所以同一主目录上的第二个 Codewhale 实例不会丢失你的选择，也不会读到写了一半的文件。退出时，排队写入在终端恢复前被刷新；任何失败的写入都会在退出时打印出来，而不是随备用屏幕一起消失。

## 兼容性说明

- 带有 `default_mode = "normal"` 的旧设置文件仍会按 `agent` 加载；保存时会改写为规范化后的值。

## Esc 键行为

`Esc` 是一个取消栈，不是模式开关。

- 先关闭斜杠菜单或瞬态 UI。
- 如果回合正在运行，取消活动的请求。
- 如果输入框为空，丢弃排队的草稿。
- 如果存在文本，清除当前输入。
- 否则不执行任何操作。

## 权限姿态

权限姿态控制工具审批，以及回合是否可以为缺失的用户决定而暂停。它是完整[授权顺序](./AUTHORIZATION_ORDER.md)中的一层，不是绕过工具准入、仓库保护规则或沙箱强制执行的手段。用 `Shift+Tab` 拨盘切换它，或在运行时编辑它：

```text
/config
# 把 permission_posture 行编辑为: ask | accept-edits | auto-review | full-access
```

遗留说明：`/set approval_mode ...` 已被 `/config` 取代。

- `ask`（**Ask**；内部为 `suggest`）：工具审批可能打断你；当一个尚未解决的用户选择会实质性改变权限、成本、范围或结果时，Codewhale 会询问你。每次文件编辑和每条命令都会询问，包括工作区内的编辑。
- `accept-edits`（**Accept Edits**，默认；线上值 `accept_edits`）：与 Ask 相同，但所有目标都在工作区 git 工作树内的文件编辑无需卡片即可运行。对 `.git` 内部、`.codewhale`、`.env*`、凭据和密钥文件的编辑始终询问；在没有 git 的文件夹里，每次编辑也都询问（卡片会说明该文件夹没有仓库）。命令、网络、MCP 操作和文件夹外的任何操作都与 Ask 一样询问；ask 规则、hook、仓库保护规则和安全底线仍会强制弹出卡片。这对应 Claude Code 的 `acceptEdits`。ACP 会话按 Ask 运行它，因为 ACP 回合从不应用文件夹内编辑规则。
- `auto`（**Auto-Review**）：引擎逐次审核工具调用，而不是来问你。完整说明见 [AUTO_REVIEW.md](AUTO_REVIEW.md)。

  在交互式会话中，模型仍可通过 `request_user_input` 有意向你提问。问题会挂起回合，直到你回答、取消，或配置的超时到期。无头 `exec` 没有应答方，因此不提供这个工具。工具安全拦截与向你提问是分开的两件事。

  每个回合都带两项由引擎铸造的标记，宿主或请求字段永远不能指定它们：运行来源，以及所有者在场标志 `owner_present`。运行来源有三种。
  - `Interactive`：由已附着所有者界面的 TUI 输入框，或由已登录的所有者运行时界面直接发起或引导。
  - `Headless`：`exec` 与 ACP 回合，包括 `approval_policy = "auto"` 的那些。
  - `Background`：分离启动、分离式子智能体、定时任务、自动化，以及延迟的 `send_later` 回合。

  审批由两层决定：**确定性底线**与**模型守护者**。先看底线。**确定性底线**由你配置的阻断规则加内置安全底线组成。它从不由模型审核，也不会在无人值守操作上等待审批卡片。它做四件事。
  - 放行已证明安全的调用。这包括明确列入例行范围的工作区测试与构建命令，也含末尾带 `2>&1`、`>/dev/null` 或单个 `head`、`tail`、字面 `grep` 过滤的同类命令。不包括 `cargo run`、非例行的 `make` 目标、`git add`、`git commit`、丢弃改动的标志，以及你自己的阻断规则点名的任何东西。
  - 直接硬阻断三类调用：包与发行版发布，如 `npm publish`、`cargo publish`、`gh release` 及发布工具；非交互或无人值守的破坏性操作，即 `Background`、`Headless` 或 `owner_present` 为假的回合；任何无人值守的仓库推送与标签变更。
  - 拦下需要人看的动作。在有所有者在场的交互式回合里，它把仓库远端推送连同 Auto-Review 命名软规则优先于 `auto_review.allow` 拦下，交给守护者审核。命名软规则是 `force-push`、`git-tag`、`deploy-branch`、`git-discard`、`infra-destroy`、`ci-or-pr-bypass`、`print-credentials`、`secret-commit`、`deploy-wrapper`。它也拦截关键路径删除，范围是文件系统根目录、主文件夹、项目根目录或其任意上层目录，以及 `.git` 目录；这类删除在有所有者在场时询问你，在无人值守或无头会话中直接拒绝。
  - 只在 Auto-Review 下额外收紧两处。其一，即使命中 `auto_review.allow` 规则，针对 `AGENTS.md`、`CLAUDE.md` 或已加载指令文件的文件工具或 shell 写入、编辑、删除与移动，也会被拦下交给守护者审核，符号链接和子目录都算在内。其二，针对受保护路径的文件或 shell 写入与修改，会在窄精确放行、允许规则与例行命令之前交给守护者审核，且不改变 Ask、Accept Edits、Plan 与 Full Access 的行为。受保护路径是 `.git`、`.codewhale/`、凭据与环境密钥文件、`.vscode/`、`.claude/`、`.mcp.json`、`.claude.json`、`.github/workflows/`、`.gitconfig`、`.config/gh/hosts.yml`、shell 启动与配置脚本，以及 `Library/LaunchAgents/`、`.config/autostart/`、`.cargo/config.toml`、`.config/fish/`、`.config/systemd/user/` 与 Windows 启动项；符号链接和别名同样算在内。

  在无 git 的文件夹里，只有同时满足两个条件才允许常规有界写入：启用了本地快照（`snapshots_enabled`），且工作区根目录安全。根目录安全指它不是 `/`、`$HOME`、它们的上层目录，也不是桌面、文档这类顶层用户目录。删除或清空整个文件，以及关闭快照或根目录不安全时的写入，仍交给守护者审核。Accept Edits 依然要求工作区存在 git 工作树。

  读取 `.claude.json` 或 `.config/gh/hosts.yml` 会触发 `print-credentials` 软规则。首次解析到工作区之外的 shell 读取会请求一次性确认，`/dev/null` 等标准伪设备不计；有可提示的所有者时弹窗，离开 Auto-Review、切换模式或重置与回退会话时撤销。无交互所有者或不可弹窗的运行，直接交给守护者审核。Ask、Accept Edits、Plan 和 Full Access 的上述行为保持不变。

  回退拦截会升级给一次性的**模型守护者**。回退拦截指确定性引擎无法证明安全的调用、交互式仓库推送、出站网络请求、命名软规则拦截，以及 Auto-Review 下受保护指令文件的修改。守护者返回风险级别、允许或拒绝，以及理由。命名软规则会在拦截与阻断回执中写出规则名称，并要求你针对该操作提出具体请求。

  守护者在 64 KiB 预算内看到一组独立 JSON 字段，每个都标注为不受信任的证据。
  - `person_messages`：Rust 记录的所有者输入框原文，最新在前。
  - `approved_plan`：已批准的计划文本。
  - `environment`：只来自用户或受管配置的范围条目；项目级 `.codewhale/config.toml` 无法设置或修改 `auto_review.environment`。
  - `recent_actions`：当前回合此前经脱敏的非只读动作，不含工具输出。
  - 会话启动时固定的用户级与仓库级指令：分开标注，各附 SHA-256 哈希，回合途中不重读磁盘。
  - 确定性观察：含 `person_approved_retry` 与触发的 `soft_rule`。
  - 被拦截的确切调用：保留 `description`。

  以下内容排除在 `person_messages` 之外：工具输出、助手文本、展开的 `@` 文件内容、技能正文、暂停注释、导入的对话记录，以及非所有者或系统生成的提示。最后一类包括定时任务、自动化、`send_later`、目标延续、子智能体简报、审核任务、聊天中继与非所有者运行时客户端。

  高风险或严重风险不能自动运行，除非你针对该精确调用授予一次性重试授权；即使已授权重试，守护者的显式拒绝仍会阻断。守护者没有工具，也不记规则。当前请求或确切调用超出预算时，它直接返回不可用并失败关闭，不做截断。预算压力下按仓库指令、用户指令、中间较旧用户消息的顺序裁剪，同时保留最早的限制（例如“不要 push”）与最新请求。

  守护者请求通过 `auto_review.reviewer_model` 或 `/config auto_review.reviewer_model` 指定。未设置时，在同一提供商路由内挑一个能力足够的模型，或回退到当前会话模型，从不跨提供商或跨账号切换。输出不完整或格式错误、超时、取消、提供商失败，都会失败关闭。

  每次 Auto-Review 阻断都会点名规则与原因，并提示改走其他路径。所有者在场的交互式可重试阻断还可授予一次性重试授权，入口有三个：空输入框下的回执快捷键 `r`、`/permissions blocked`，以及 Runtime API 的 `POST /v1/threads/{id}/auto-review/approve`。每次重试授权只绑定到精确的规范 `(tool_name, call_digest)`，重试时消费一次。它仍会经过所有非 Auto-Review 门禁：钩子、带类型权限、仓库保护规则、确定性底线与沙箱。它永不向子智能体或插件调用继承，并在离开 Auto-Review 或重置对话时撤销。

  计数规则如下。当 `owner_present` 为真且不是子智能体时，连续 3 次阻断、会话累计 20 次阻断、或连续 3 次审核不可用，会把权限切换为 Ask（`AutoReviewPaused`），并在 Ask 下继续当前批次；切回 Auto-Review 会重置计数。无人值守运行（`owner_present` 为假）绝不回退到 Ask，而是越过阻断继续尝试其他路径，并在累计 20 次阻断或连续 10 次审核不可用时以“已中断”结束，同时列出被阻断动作摘要。一次放行会重置连续阻断与连续不可用计数，明确的守护者拒绝会重置连续不可用计数。

  无头 `exec` 回合在把无人值守破坏性操作交给确定性规则的同时，仍会对回退的非破坏性拦截咨询模型守护者。ACP 回合只使用确定性层，并拒绝守护者审核。

  强制提示走另一条路。当 `owner_present` 为真且未命中硬阻断（`hidden_unicode` 或配置的 `auto_review.block` 规则）时，非插件自身的强制提示会弹出正常的审批卡片，而不再被跳过或失败关闭。这类提示包括带类型 `permissions.toml` 的 `ask` 规则、`tool_call_before` 钩子的 `ask`、Computer Use 同意与脚本卡片等仅限提示的工具，以及明确要求人工参与的仓库保护规则拦截。在运行时线程上，只有所有者界面 `desktop`、`tui` 或 `web` 可以回答这类卡片。

  在 Auto-Review 下，需要审批的插件调用会带着宿主铸造的插件身份交给守护者，由它结合上下文审核。这类调用含嵌套 `core/call`、宿主服务操作及插件宿主工具，绝不会通过例行放行、`allow` 规则或一次性重试授权跳过；独立的带类型规则、钩子拦截与安全底线阻断依然生效。

  当 `owner_present` 为假（`Background`、`Headless` 或未附着回合）时，无人值守与无头回合绝不弹出审批卡片。强制提示会点名该规则拒绝，且不登记待决审批；明确要求由人决定的仓库保护规则拦截也会直接阻断。

- `bypass`（**Full Access**）：普通工具调用不显示审批提示，而用户有意发起的提问仍然可用。把页面地址交给 DeepSeek 做 Markdown 提取仍会询问。确定性的 Auto-Review 底线会被跳过——发布类命令、破坏性的后台/无头工作，以及 Windows npm 启动器平台拦截，都不会再拦下用户已经授予的调用。不可绕过的已注册拦截会自动批准，而不是弹出自相矛盾的弹窗。仓库保护规则拦截和托管策略拦截则作为硬阻断失败关闭，而不是用审批弹窗与 Full Access 自相矛盾。
- `never`：阻止不被视为安全/只读的工具，除非 `permissions.toml` 中匹配的带类型 `allow` 规则（含通过“Always allow this exact rule”保存的规则）清除了常规审批；`deny` 规则与钩子 `ask` 仍会阻断。用户有意发起的提问仍然可用。在 `permissions.toml` 中编写文件规则时，请使用规范名称 `read_file`、`write_file` 和 `edit_file`（模型侧名称 `read`/`write`/`edit` 不会匹配）。

LLM 审核者最接近 OpenAI Codex 的实验性 Auto-Review，对应提交 [`6fc6b9d6d2580d62622fc9884b5f5707f6505a5e`](https://github.com/openai/codex/tree/6fc6b9d6d2580d62622fc9884b5f5707f6505a5e)。Codex 的 [guardian 入口点](https://github.com/openai/codex/blob/6fc6b9d6d2580d62622fc9884b5f5707f6505a5e/codex-rs/core/src/guardian/mod.rs)重建对话上下文并运行专门的审核会话。Codewhale 有意只采用其中四点：针对确切动作的结构化决策、90 秒截止时间、失败关闭的结果，以及按回合计数的拒绝熔断。它不复制 Codex 的完整助手/工具对话记录重建、用户授权分数、审核者工具、重试、持久审核会话或拒绝台账，而是只传入经 Rust 核验的所有者输入、已批准计划、固定指令和同回合此前动作摘要。

Kimi Code 在提交 [`1414d4602898f406e540b23342cb18db23ff9efc`](https://github.com/MoonshotAI/kimi-code/tree/1414d4602898f406e540b23342cb18db23ff9efc) 也没有 LLM 审核者。它的有序[权限策略](https://github.com/MoonshotAI/kimi-code/blob/1414d4602898f406e540b23342cb18db23ff9efc/packages/agent-core-v2/src/agent/permissionPolicy/permissionPolicyService.ts)先应用显式拒绝规则，然后它的 [Auto 策略](https://github.com/MoonshotAI/kimi-code/blob/1414d4602898f406e540b23342cb18db23ff9efc/packages/agent-core-v2/src/agent/permissionPolicy/policies/auto-mode-approve.ts)直接返回 `approve`。Codewhale 使用上述确定性安全底线与模型守护者，同时保留模型有意向用户提问的能力。

沙箱与升级基线参照 DeepSeek Harness `0.1.0-rc.5`，对应提交 [`47f943859bef60e4160492346772ded9b24f765a`](https://github.com/deepseek-ai/deepseek-harness/tree/47f943859bef60e4160492346772ded9b24f765a)：它的[sandbox 契约](https://github.com/deepseek-ai/deepseek-harness/blob/47f943859bef60e4160492346772ded9b24f765a/docs/subsystems/sandbox.md)为每次调用定义 `read-only`、`workspace-write` 和 `danger-full-access` 边界，并禁止静默回退到无约束模式；它的[approval 契约](https://github.com/deepseek-ai/deepseek-harness/blob/47f943859bef60e4160492346772ded9b24f765a/docs/subsystems/approval.md)只授予 `allowed-once`，并在被拒绝、被取消或没有可用的应答者时失败关闭；它的[sandbox 结果契约](https://github.com/deepseek-ai/deepseek-harness/blob/47f943859bef60e4160492346772ded9b24f765a/packages/shell/bash-sandbox/README.md)告诉模型：被拒绝的命令只重试一次，改用刚好够用的更宽模式，并附上理由。DeepSeek Harness 没有在这条路径上加入 LLM 审核者。Codewhale 的自主姿态只额外增加了上文所述的单次无状态守护者请求；确定性硬阻断仍然无法绕过。

当前生效的姿态及其提问纪律，由门控工具的同一个运行时权威投射到每个回合，因此模式/姿态的更改在下一回合即可见。不可信的运行时生成输入会在构建元数据之前被收窄，无法凭空捏造审批权限。显式的 Full Access 子智能体交接会保留父会话的既定姿态，所以普通的子智能体工作不会重新开始弹出提示。

### 回答审批

当某次调用需要你确认时，终端会显示一行审批栏：先是将要执行的内容，然后是 `Details [d]`、`Allow [Enter]`、`[▾ m]` 和 `Deny [n]`。

- `Enter` 提交高亮的控件，也就是带 `[Enter]` 标记的那个。新出现的审批栏高亮 **Allow**，因此 `Enter` 仅允许所显示的这一个操作，且只允许这一次。无论高亮在哪里，`y` 都表示仅允许本次。
- `n` 拒绝该操作，回合继续。`Esc` 同样拒绝该操作并停止回合；在子智能体的卡片上，`Esc` 只隐藏卡片，请求仍处于待决状态。
- 方向键在 Allow 与 Deny 之间移动高亮。
- `d` 或 `Tab` 打开详情。`m` 打开范围菜单，各行保留编号：`[1] Allow once`、`[2] Allow in this conversation`，以及在提供时的 `[3] Always allow in this repo`。
- 在审批栏成为当前提示后的前四分之三秒内（每次被其他提示遮住后重新回到最前时都会重新计时），以及紧跟在另一次 `Enter` 或输入字符之后，会允许操作的 `Enter` 都会被忽略。因此，已在途中的、按住不放的或粘贴进来的 `Enter` 都不会批准操作，并且会有一条提示说明该按键已被忽略及其原因；再按一次 `Enter` 即可允许。拒绝从不延迟，字母键（`y`、`a`、`1`）立即生效。
- 如果希望 `Enter` 表示拒绝，请设置 `[approval] default_selection = "deny"`（见 [配置](CONFIGURATION.md)）。

沙箱升级提示是另一张卡片。它仍然从跳过该次调用的选项开始，并且不接受字母快捷键。

### 子智能体（sub-agents 与 Fleet worker）

子智能体会如实继承会话的姿态，而不是只继承一个简单的自动批准标志位：

- **Auto-Review**：worker 被拦截的调用走同一套确定性策略：已证明安全的调用运行，发布类和破坏性的后台工作被硬阻断。无法证明安全的拦截，则使用该子智能体自己的会话客户端，交给同一个一次性的模型守护者。绝不会为子智能体弹出提示；守护者不可用时拒绝，即失败关闭。

  当运行过至少一次工具调用的子智能体返回到处于 Auto-Review 的父智能体时，守护者还会做一次返回审核。它对照根会话所有者消息（`person_messages`）、已批准计划与固定项目指令，检查子智能体的已执行动作列表。看到的内容只包含工具的名称与经裁剪、脱敏的调用入参，绝不包含工具结果或子智能体报告正文。

  若审核发现风险或无法运行（不可用、超时、取消或超出守护者上下文预算），引擎会在返回给父智能体的报告顶部前置一条经过清洗的 `[Auto-Review warning: ...]` 警告横幅。子智能体执行期及返回审核产生的 Auto-Review 阻断，都会以 `[sub-agent <id>]` 条目记入父会话的已阻断动作列表，可用 `/permissions blocked` 与 `GET /v1/threads/{id}/auto-review/blocks` 查看；这类条目不可授予一次性重试授权（`approvable: false`）。
- **Ask** 和 **Accept Edits**：该角色可以委托的调用直接运行。被拦截的调用，在宿主是交互式 TUI 时，会作为审批提示在父会话的界面中提出（`agent:<id>:approval:<n>`）；worker 会明显地处于等待状态（`waiting for user`），用户的回答会被路由回它——无论父回合当时是空闲还是自己也在等待审批。无法弹出提示的宿主会拒绝，并说明原因。
- **Full Access**：调用会运行，包括破坏性的分离式工作——Auto-Review 底线与父回合一样被跳过。执行信封仍然生效，且永远不会放宽。

角色姿态和执行边界在这道门禁之前和之后都会被检查，且绝不会被放宽。凡是人没有在提示处亲自做出的决定，都会写入审计日志和子智能体的对话记录，作为一行说明（`Auto-Review allowed 'bash' (low risk, model guardian) [reviewer: …]: …`），在聚焦该 worker 时可见。

## 小屏幕状态行为

终端高度受限时，状态区会先被压缩，让标题栏/对话区/输入框/页脚保持可见：

- 加载和排队的状态行按可用高度分配显示预算。
- 完整预览放不下时，排队预览折叠成紧凑摘要。
- `/queue` 工作流仍然可用；紧凑状态只影响渲染密度。

## 工作区边界与信任模式

默认情况下，Codewhale 的文件工具（`read_file`、`write_file`、`edit_file`、`apply_patch` 以及文件搜索工具）被限制在 `--workspace` 目录。这条边界不约束 shell 读取，也不约束 MCP 服务器：操作系统层的 shell 沙箱把文件系统以只读方式挂载（减去读取拒绝名单），所以一条被允许运行的 shell 命令可以读取工作区之外的文件。在 Auto-Review 下，命令里点名了路径、且该路径解析到工作区之外的首次 shell 读取，每个会话询问一次（见 `AUTO_REVIEW.md`）；脚本自己打开的读取检测不到。shell 写入改由沙箱策略决定：`read-only` 阻断它们，`workspace-write` 允许工作区、额外根与 `/tmp`，而 Full Access 在没有更窄的 `sandbox_mode`、`external-sandbox` 或缺少包装器时不设限。启用信任模式即可让文件工具访问工作区之外的路径：

```text
/trust on
```

不带参数的 `/trust`（同 `/trust status`）只*报告*——不会启用任何东西。它会用两行分别显示此文件夹已保存的信任，以及本会话的文件访问。用 `/trust off` 再次限制访问。

`/trust on --save` 会同时做两件事：在本会话中允许访问文件夹之外的文件，并保存对此文件夹的 `.env` 密钥、Fleet、项目技能、命令和上下文的信任。项目钩子和 MCP 服务器仍需要 `/hooks approve` 和 `/mcp approve`。

切换到「询问」会把文件工具的访问范围恢复为项目内。切回 Full Access 不会自动恢复整台电脑的访问权限。Full Access 只决定哪些调用需要审批，不会改变文件工具可以访问的范围。即使以已保存的 Full Access 启动，文件工具仍限制在项目内，直到你运行 `/trust on` 并确认。

## MCP 行为

MCP 工具以 `mcp_<server>_<tool>` 暴露，走审批流程（Full Access 下跳过，但 Computer Use 同意、注册与脚本卡片例外）、`permissions.toml` 里的精确名称规则（不带 `path`），以及服务器上的 `enabled_tools`／`disabled_tools`。策略允许时，只读 MCP 辅助工具可以在 Ask 和 Auto-Review 中自动运行；可能有副作用的 MCP 工具需要审批。本地 stdio MCP 服务器以普通子进程运行，环境经过清理，外面没有操作系统沙箱包装器，Codewhale 也不拿 MCP 工具的参数去对照工作区边界、读取拒绝列表或仓库保护规则。在 Full Access 下，显式的 `deny` 规则与 `disabled_tools` 仍会阻断 MCP 工具，而仓库保护规则不适用于 MCP 工具。

工具自带的 MCP 注解，只在其来源可信时才被采信。来自已审查且已启用插件的工具，如果声明了 `readOnlyHint: true`，在 Ask 中就像内置的只读辅助工具一样运行，不弹提示；在 Auto-Review 中仍会交给审核者。桌面应用自带的侧边浏览器中声明了同样内容的工具在这两种模式下都可以直接运行，但前提是 Engine 已验证该应用的签名注册；仅仅使用 `codewhale-browser` 这个名称的服务器不会获得这种信任。即使未经验证的 MCP 服务器将工具标为只读，Ask 和 Accept Edits 仍会提示你审批，Auto-Review 仍会把调用交给审核者。显式的 `deny` 和 `ask` 规则仍然优先。声明了 `destructiveHint: true` 的工具永远得不到这种放宽，即使来自已审查的插件也一样，其审批卡片会写明该服务器把它标记为破坏性。Full Access 仍会不经提示直接运行它，与其他本来会询问的工具一样。

参见 [MCP.md](MCP.md)。

## 相关 CLI 标志

运行 `codewhale --help` 获取完整的规范列表。常见标志：

- `-p, --prompt <TEXT>`：打开交互式会话，并把该提示词作为第一条消息提交；非交互式运行请使用 `codewhale exec`
- `codewhale exec --auto --output-format stream-json <PROMPT>`：运行带工具的非交互式智能体，并为 harness 和后端封装层每行输出一个 JSON 对象。传入 `--json-schema <JSON|@file>`（不可与 `--agent` 同用）可对最终回复执行失败关闭校验：文本模式仅输出校验通过的 JSON，`--json` 和 `stream-json` 的 `metadata` 携带 `structured_output`，非法 JSON 或模式校验失败会以 `termination_reason: "unresolved"` 返回退出码 `1`。`--auto` 默认启用 Full Access（完全访问；没有 Codewhale shell 沙箱，开启信任模式）；加上 `--sandbox workspace-write` 可保留 shell 沙箱和文件工具的工作区限制，并关闭信任模式。除 `danger-full-access` 外的任何 `--sandbox`（或配置中对应的 `sandbox_mode`）都会保持信任模式关闭；`external-sandbox` 依赖你自行提供的隔离。`codewhale exec` 遵循[受管审批策略](CONFIGURATION.md#受管配置与需求managed-configuration-and-requirements)的方式与终端相同。向模型提供工具的 exec 运行会在所有输出格式下保存。退出码：`0` 表示成功，`1` 表示失败。使用 `--json` 时，每次运行都会输出一个汇总对象，包括在调用模型之前就失败的运行：`success`、`status`、`termination_reason`、`stop_reason`（引擎的停止原因，未观察到时为 `null`）、`usage`（提供商未报告时为 `null`）、`usage_status`（`complete`、`partial` 或 `unreported`；当某个请求、某次被丢弃的结算或某个子智能体没有用量回执时为 `partial`）以及 `agents`（每个子智能体的 `id`、`model` 和 `usage`）。流式输出末尾的 `metadata` 事件携带 `usage_status`，观察到停止原因时携带 `stop_reason`，并省略提供商未报告的 token 计数；在回合开始之前就失败的运行改为输出一个带有 `error_category` 和 `termination_reason` 的 `error` 事件。`termination_reason: "input_error"` 且 `error_category: "invalid_input"` 表示命令本身需要更正：提示词文件缺失、不可读、为空或不是 UTF-8，提示词为空，选项无效，或会话 ID 未知。此时没有调用模型，原样重试仍会失败，请先更正再运行。`infrastructure_error` 只用于计算机本身的故障，例如磁盘错误，或会话已在另一个窗口中打开。无效选项的退出码为 `2`，其他输入错误为 `1`。网络和超时错误不能授权监督进程重复执行命令：原请求可能已经执行，或用户消息可能已经保存。流式输出末尾的 `metadata` 事件保留 `error_category` 供诊断使用，但它不是幂等性回执。
- 请把 exec 标志放在提示词前。以 `-` 开头的提示词需要先加上 `--`，例如 `codewhale exec -- "- explain this option"`。单独的 `-` 是字面文本。提示词之后出现的已知 exec 长标志（包括 `--flag=value`）会被拒绝，除非它们位于显式的 `--` 之后，此时才按字面提示词文本处理。
- `codewhale exec --prompt-file <PATH>` / `cat prompt.txt | codewhale exec --prompt-file -`：从文件或 stdin 读取提示词而不是命令行参数，用于超过操作系统单个参数长度上限（Linux 约 128 KiB）的提示词。不能与位置参数形式的提示词同时使用，位置参数 `-` 按字面文本处理；`--parent-death-watch` 占用 stdin，因此 `--prompt-file -` 与它一起使用会被拒绝
- `codewhale exec --atif-trajectory <PATH>`：写入一份原子性的 ATIF-v1.7 JSON 轨迹，内容包括未经截断的完整推理、从溢出产物中恢复的工具输出、每步 token 指标、压实标记，以及关联的子智能体轨迹。写入时机是每一步完成时，以及运行退出、报错、取消或 EOF 时。不能与 `--agent` 同用。
- `codewhale exec --atif-trajectory <PATH> --atif-version 2`：退出时写入一份原子性的 ATIF-v2.0 NDJSON 文档（`trajectories`）。根会话与已记录的子智能体共用一个会话 ID，各自有独立的轨迹 ID 与步骤记录。
- `codewhale exec --atif-trajectory <PATH> --atif-version 2-events`：运行期间把 ATIF-v2.0 NDJSON（`events`）流式写入一个**新**文件。工具结果与压实结果一旦落定就同步；子智能体对话记录从其已记录的产物导出。崩溃之后最后一行可能不完整，运行也可能缺少终止记录。两种 v2 模式都要求输出路径的各级父目录不是符号链接。要导出原有的 v1.7 格式，省略 `--atif-version`，或把它设为 `1`。
- `codewhale exec --resume <ID|PREFIX> <PROMPT>` / `--session-id <ID|PREFIX>`：非交互式继续一个已保存的会话
- `codewhale exec --continue <PROMPT>`：非交互式继续此工作区最近的已保存会话
- `codewhale fork <ID|PREFIX>` / `codewhale fork --last`：把已保存的会话复制为一个新的同级会话；分叉出的会话会额外保留父会话元数据，并在会话列表中显示这条谱系
- `--model <MODEL>`：通过 `codewhale` 统一入口使用时，向 TUI 转发 DeepSeek 模型覆盖
- `--workspace <DIR>`：文件工具的工作区根目录
- `-r, --resume <ID|PREFIX|latest>`：恢复一个已保存的会话
- `-c, --continue`：恢复此工作区最近的会话
- `--max-subagents <N>`：子智能体并发上限，取值范围 `1..=128`；超出范围会被拒绝
- `--permission-mode <ask|accept-edits|plan|auto-review|full-access>`：以指定的权限姿态启动（同时适用于 `codewhale` 和 `codewhale exec`）。`codewhale exec --auto` 仍表示 Full Access。当受管配置设置了 `auto_review.disabled = true` 时，`Shift+Tab` 会跳过 Auto-Review，且 `--permission-mode auto-review`、`/auto` 和 `approval_policy = "auto"` 都会被拒绝。
- `--full-access`：以 Full Access 启动，不弹审批提示，也没有 Codewhale 沙箱；等同于 `yolo = true`。`serve --acp --full-access` 与 `--full-access serve --acp` 等价。
- `--mouse-capture` / `--no-mouse-capture`：启用或关闭内部的鼠标滚动、对话记录选择、右键上下文操作和对话记录滚动条拖动。在非 Windows 终端以及 Windows Terminal/ConEmu/Cmder 上，鼠标捕获默认启用，因此拖动选择只会复制对话记录中的文本，去掉段落中因视觉换行产生的断行，并且只作用于对话记录窗格；拖动时按住 Shift，或使用 `--no-mouse-capture`，即可进行终端原生的选择。在旧版 Windows 控制台（没有 `WT_SESSION` / `ConEmuPID` 的 CMD）和 JetBrains JediTerm（PyCharm/IDEA/CLion 等）中默认关闭，因为这些终端声称支持鼠标，却把 SGR 鼠标事件当作原始文本转发（#878、#898）。在默认关闭的环境中，可用 `--mouse-capture` 主动启用。终端原生选择可能越过右侧任务面板并包含视觉换行，因为此时选择由终端而不是 TUI 掌控。
- `--profile <NAME>`：选择配置 profile
- `--config <PATH>`：配置文件路径
- `-v, --verbose`：详细日志

## 分支与回滚

Codewhale 有三条相关、但有意彼此独立的恢复路径：

- `codewhale fork <ID>` 从现有已保存对话创建新的已保存会话，并记录源会话 id。这是在不覆盖原始会话的前提下探索另一条回答路径的安全方式。
- Esc-Esc 回溯会把实时对话记录倒回到之前的某条用户提示，并把该提示恢复到输入框中供编辑。它不会改动文件；`/restore` 可以把文件夹回滚到所选的恢复点，需要 `/trust on` 或 Full Access。
- `/restore` 和 `revert_turn` 工具从 side-git 快照恢复工作区文件。`/restore list [N]` 在选择回滚点前列出更多快照选项。它们不会改写对话历史。

Pi 风格的文件内树状浏览器是一个更大的 UI/数据模型项目。v0.8.40 交付的是范围有限的 fork/backtrack 原语和显式的谱系元数据。
