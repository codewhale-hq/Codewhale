# Fleet 与子智能体

> 英文原文：[SUBAGENTS.md](../SUBAGENTS.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-27。

Fleet 管理这些子智能体所用的已保存模型和角色分配。单项委派使用 `agent`；带有阶段、依赖和完成检查的工作使用 `workflow`。使用 Fleet 模型候选列表的计划，参见 [工作流编写指南](WORKFLOW_AUTHORING.md)。

Fleet 角色是委派工作面向用户的词汇：父智能体通过 `agent` 启动一个专注的 `general`、`explore`、`planner`、`reviewer`、`implement`、`test` 或 `advisor`，`worker` 运行期间会拿回 `agent_id`、声明的交付文件和有效限制。默认回执是紧凑的；需要对话记录句柄或账本时，再按 ID 请求详情。内部运行时类型是 `FleetRole`（以前叫 `SubAgentType`）；旧的角色拼写（`worker`、`scout`、`plan`、`review`、`builder`、`verifier`、`consultant`、`oracle` 等）在 v0.9.x 期间仅作为持久化/反序列化的兼容适配层继续被接受。新的提示词和配置应使用 Fleet 的规范名称。

子任务与普通回合使用同一个 `Engine::run_turn` 规划器、执行器、Session 和审批收件箱。私有的已捕获 ChildGrant 在最终执行边界收窄工具动作、shell、工作区、网络和后代深度。原有 SubAgentManager 继续管理启动名额、协调、worker 检查点和终态交付，不再运行另一个模型/工具循环。工作回合与唯一的有界汇报回合共享这个已配置的子 Engine 和原始截止时间。

提供商瞬态失败使用 Core 的分发与重试边界。中断的 worker 可通过 `agent` 的跟进操作从可延续的检查点恢复。预算耗尽会结束 worker。回执会标明截断的助手文本及显示的字符数。要检查保留的记录，请通过 `agent` 按 ID 查询状态，设置 `detail: true`，再用 `handle_read` 读取返回的 `transcript_handle`。每次实际分发的请求都携带原始会话、路由和来源标识：提供商用量只计费一次，然后投影到 worker 账本。成功但没有用量的响应与结果未知的请求分别保留覆盖缺口，均不会被标为零成本。需要经受进程重启、休眠或远程执行的工作请使用 Fleet 或由工作流支撑的运行。

子智能体继承父智能体被允许使用的工具注册表，包括 `agent` 协调。生成遵守同一个绝对深度上限：根为深度 0，它的子智能体为深度 1，处于 `max_spawn_depth` 的子智能体不能再生成。默认最大委派深度为 3（`[subagents] max_depth`）。操作者、角色及已保存的配置可以调高或调低后代权限（设为 `0` 则禁止子级委派）；模型请求不能自行选择上限。恢复和对话记录分叉会保留来源的位置和限制，不会多换来一代。已移除的 `agent_open`/`agent_eval`/`agent_close` 生命周期工具不会出现在任何注册表中。

健康的子智能体在父智能体的一次普通响应结束后会继续运行。它们的完成通知经由现有的 Engine 收件箱返回，并可唤醒父智能体开始另一个正常回合。显式中断或取消仍然具有最终效力。`detached: true` 另外让一棵子树不受父回合取消的影响；它不会移除子智能体的预算，也不会移除无界面主机的截止时间。

本文档涵盖角色和单个 `worker` 的控制。多项委派请使用 `workflow`，通过同一套 `worker` 运行时来协调；每个角色的提示词见 `crates/engine/src/tools/subagent/mod.rs`（`*_AGENT_INTRO`）和工具的内联描述。

## 角色分类

`agent` 上的 `type` 字段为子智能体选择一种 Fleet 姿态（`agent_type` 作为兼容别名被接受）。每个角色都是对待工作的一种不同立场，而不只是标签不同。

## 维护者姿态

子智能体帮助 Codewhale 更快推进，但维护者的决策仍归父智能体所有。用子智能体收集证据、审查补丁、运行验证，同时保持 [`AGENT_ETHOS.md`](AGENT_ETHOS.md) 中的社区姿态：issue 是开放的接收入口，贡献者的工作需要明确的署名。

当子智能体审查社区贡献时，父智能体在合入、关闭或搁置该贡献之前，仍应亲自检查 diff、关联 issue、测试和 CI。子智能体的结果是一份工作集，不能替代管家式的把关责任。

| 角色 | 姿态 | 可写？ | 联网？ | Shell 姿态 | 典型用途 |
|---|---|---|---|---|---|
| `general` | 灵活；父智能体说什么就做什么 | 是 | 是 | 是 | 默认角色；多步任务 |
| `explore` | 只读；快速摸清相关代码 | 否 | 是 | 有界检查 | "找到 `Foo` 的每个调用点；用 gh 检查这个 PR" |
| `planner` | 分析并产出策略 | 否 | 是 | 只读探针 | "设计迁移方案；不要执行" |
| `reviewer` | 阅读并按严重度打分 | 否 | 是 | 有界检查 | "审计这个 PR 的 bug" |
| `implement` | 以最小改动落地某个具体变更 | 是 | 是 | 是 | "把 `bar.rs::Foo::bar` 重写为做 X" |
| `test` | 运行测试/验证并报告结果 | 否 | 是 | 有界验证（不写入） | "用有界的测试检查来验证这个 diff；报告 PASS/FAIL" |
| `advisor` | 短期、高思考强度的咨询 | 否 | 是 | 无 | "这个设计我们漏掉了什么？" |
| `custom` | 显式的窄工具 allowlist | 继承 | 继承 | 继承 | 在父智能体姿态上精选的工具 |

角色的默认值是该角色*意图*的姿态，而父智能体的有效姿态永远是天花板（子智能体绝不会比父智能体更宽）。只读角色按意图扣留**工作区写入**；默认不会拿走其他任何东西——每个角色都保留网络读取，`custom` 继承父智能体的写入/网络/shell 姿态，并且只会被它的显式工具列表或发起调用收窄。被聚焦的 `worker` 的头部会依据运行时自身的权限快照声明有效姿态（`scout · read-only · network · read-only shell`）。

**委派转移的是工作，绝不是权限。** 只读的父智能体可以委派给 `implement`，但子智能体的有效写入、网络、shell 和工具权限仍在父智能体的实时姿态范围之内。检查类角色可以使用分类过的只读 shell 界面；在具备原生强制隔离的平台上，还可以使用下文所述的显式只读分析模式。换一个角色名，或加一个 `read_only` 标志，都不能授予调用方本来没有的 shell 工具。`fleet/exact.rs` 中的 `ChildAuthority::clamp` 让每个字段都与较窄的一方取交集。拒绝列表取并集，因此 `inherit_disallowed_tools: false` 无法丢掉任何操作者或祖先的拒绝规则。恢复已保存的 `worker` 时，会再次把它保存的姿态与当前调用方的姿态取交集。这一约束由 `crates/engine/src/fleet/exact.rs` 测试中的 `a_read_only_parents_delegation_never_widens_authority` 钉住。

在进程内部，解析后的权限是一个对象——`crates/agent-contract/src/worker_profile.rs` 中的 `ChildGrant`：`files`（none/read/write）、`shell`（none/inspect/verify/full）、`network`、`desktop`（绝不授予子智能体）、已命名的工具 `surface`、调用方的显式 `scope`，以及剩余的 `spawn` 深度。角色是这个对象上的一组预设（`ChildGrant::for_role`）；`ChildGrant::resolve` 把它与由父智能体派生的 profile 取交集。子智能体的工具目录、分发时的拒绝和能力信封读取的是同一组字段——可见的工具就可以调用，被拒绝的工具永远不会出现。

子智能体使用启动它的会话的 [MCP 配置](./MCP.md#配置文件位置)。子智能体自身的工具权限仍然生效。

子智能体默认没有交互式工具：只有当 `tools` 列表点名时，`request_user_input` 与 `request_plugin_install` 才会到达子智能体、workflow worker 或 Fleet worker。有人直接给运行中或已结束的 worker 发消息时，它在自己的模型、提供商与思考强度上和这个人对话；随消息送出的工具列表只能收窄该 worker 的工具。

权限姿态在子智能体里与父回合一致。

在 Auto-Review 下，同一个确定性底线和一次性的模型守护者来裁决 `worker` 被扣留的调用：绝不为子智能体弹出提示；守护者不可用时拒绝，即失败关闭。运行过工具调用的子智能体返回时，它的纯调用动作列表会对照根所有者的请求审核一次。发现风险或审核不可用时，引擎会在返回给父智能体的报告顶部前置经过清洗的 `[Auto-Review warning: ...]` 提示，并把子智能体的阻断同步进父会话的已阻断动作列表，不授予重试许可。

在 Ask 下，角色无法代为决定的被扣留调用会作为审批提示出现在父会话的 UI 中，`worker` 显式地等待（`waiting for user`）最多 60 秒，超时后提示撤回、该调用被拒绝。无法弹提示的主机会带着原因拒绝。Full Access 与父回合完全一致地生效，你已授予的调用不会再被 Auto-Review 底线拦下。

每一次无人被提示的裁决，都是该 `worker` 对话记录里的一行备注（聚焦它时可见）和一条审计日志记录。参见 `docs/MODES.md`。

每个角色完整的系统提示词位于 `crates/engine/src/tools/subagent/mod.rs`（搜索 `*_AGENT_INTRO`）。提示词前缀在子智能体启动时自动加载；父智能体的委派提示词成为第一个回合的用户消息。

## 上下文分叉

`agent` 默认全新启动：子智能体拿到它的角色提示词，加上你传入的任务。当子智能体应从父智能体当前的对话历史继续时，请使用 `fork_context: true`。（`fork_context` 不在对外公布的 schema 中——它对兼容调用方仍可解析，只读角色的自动分叉也保持不变。）在分叉模式下，子智能体的消息历史从父智能体消息的副本开始；运行时随后追加一份结构化的状态快照，再在末尾加上子智能体的角色指令和任务。子智能体自己的系统提示与工具目录和父智能体不同，因此它的提供商请求会开启一个新的缓存前缀，不会复用父智能体的缓存。子智能体后续步骤会复用它自己不断增长的前缀，从而获得做延续、审查、总结或压缩工作所需的上下文。

独立的探索使用全新会话。当任务依赖父智能体对话记录中已有的决策、文件、todo 或 plan 状态时，使用分叉会话。

分叉状态显示的是父智能体的 To-do 快照——由 `todo_write` 写入的唯一的 Work 界面。子智能体的 `<codewhale:fork_state>` 块携带 `crates/engine/src/todo_snapshot.rs` 渲染的有界正文，因此分叉是从父智能体真实的进度位置继续，而不是从一段转述继续。这一 To-do 部分在生成发生时解析，所以同一个父回合中更早的 `todo_write` 也会被包含进来。

**该列表只在生成的那一刻显示一次，之后绝不会重新发送。** 没有哪个子智能体请求会重新陈述 To-do 列表，父智能体的请求也不会。每个智能体都保留自己的私有列表（#4810）；它对这个列表的了解，来自它自己的 `todo_write` 调用（每次调用都发送完整列表）以及这些调用返回的简短回执，而这些都是它自己对话记录中的普通消息。因此 `worker` 无法读取或写入父智能体或兄弟智能体的列表，被分叉出的子智能体也无法修改交给它的快照，或持续读取父智能体之后的变化。

子智能体对话记录内卡片显示的正是这份私有列表。一张委派卡片渲染的是**它自己**那个智能体 To-do 的有界投影——已完成/总数计数、始终包含进行中的条目、最多三行，以及当界限省略其余部分时显式的 `… +N more`——由 `card_todo_projection` 用与面向模型的正文相同的快照、优先级顺序和清洗器构建。卡片只会消费 `agent_id` 与自己匹配的信封，因此父智能体的列表绝不会出现在子智能体名下，也没有兄弟智能体的列表会出现在另一个名下。没有陈述任何工作的智能体完全不显示 To-do 行，而不是显示占位任务；终态卡片保留它的智能体实际发布的最后一份快照。扇出（fanout）卡片保持为圆点网格，不显示子智能体的 To-do：一张卡片背后有许多 `worker` 时，没有一个能如实挂载单一列表的位置。只有当运行时已经把该子智能体表示为它自己的委派卡片时，才会出现子智能体的 To-do。

持久化的运行时账本（通过 Fleet 任务状态投影）仍然拥有生命周期状态。`update_plan` 已不再注册。以前放在那里的策略，现在放进响应正文；生命周期状态则放进 `todo_write`。

## Worktree 隔离

对于并行的编辑通道，用 `worktree: true` 启动子智能体。Codewhale 会为该子智能体创建一个全新的 git worktree 和分支，从隔离的检出中运行它，并在返回的会话投影和 `worker` 记录里报告得到的 workspace/分支。默认分支是 `codex/agent-<name>-<id>`，检出位于父仓库旁边的 `.codewhale-worktrees/` 之下，因此父检出保持干净。

隔离不等于写入权限。没有指定角色/profile 或写入声明的纯提示词启动仍保持只读，而只读角色不需要写入作用域。显式选择的可写角色（如 `general` 和 `implement`）继承父智能体的写入上限，并在没有被收窄时默认作用于工作区（`write_roots: ["."]`）。并行工作应优先声明显式且互不相交的 `exact_files` 或 `write_roots`；`coordination_contracts` 可以预留已命名的共享契约。如果写入者的作用域只由 `deliverables` 提供，这些文件就成为精确文件作用域。

只读角色（`explore`、`planner`、`reviewer`、`test`、`advisor`）如果被授予 `deliverables`、`write_roots`、`exact_files` 或 `coordination_contracts`，会在启动时被拒绝，早于任何模型调用，并列出当前名册上可写入的角色与已保存的配置。绝不会先把子智能体启动起来，才发现它做不了这件事。

每个可写子智能体（`general`、`implement`、`custom`）都会被告知如何在检出里工作：使用自己的 worktree（分给它的那个隔离 worktree，或在别人也可能写同一份检出时向父智能体请求 `worktree: true`）；一个 worktree 只放一个智能体；新工作基于当前的 upstream main；绝不 switch、reset、stash 或 clean 共享检出；在自己的 worktree 里按连贯的切片提交，并报告分支与 SHA；把推送、合并与清理留给父智能体，除非简报把这件事交给它。

`write_authority` 是可选的类型化收窄：`read_only` 不接受任何写入作用域，`workspace_write` 使用共享检出，`worktree_write` 要求实际的 worktree 隔离。不兼容的角色/作用域声明会在准入之前失败。处于活跃状态、相互重叠的共享声明会在变更之前失败；真正隔离的 worktree 可以并行进行。`custom` 角色需要显式的、具备写入能力的权限才能申领写入；否则它以只读方式启动。

worktree 隔离沿委派链继承：worktree 子智能体在未指定自己的 `worktree` 时派发的下一级子智能体，运行在同一个 worktree 内，其写入声明也按同样的隔离方式登记（根路径相对于 worktree），而不是对照共享的协调根目录。显式 `cwd` 落在父 worktree 内时同样继承该口径；自行请求的 worktree 则以自身为键。

声明键落在所属的 worktree 上，绝不落在子智能体自己的子目录上（它可能已经过 `cwd` 收窄）。所属 worktree 指最近一个记录它的祖先声明；账本行被清扫或逐出后，则退回派生时记录的启动清单。

在同一个 worktree 内，账本仍然串行互不相关的写入者：声明可以与祖先链重叠（工作自上而下委派），但并行兄弟的范围重叠时照样争用，与共享根目录的规则一致；豁免只沿新声明方的祖先链生效。shell 工作沿同一前提多一道门：在同一 worktree 内有互不相关的活跃写入者持有声明时，无法证明有界的命令会被拒绝；祖先链仍然豁免，键在其他 worktree 的写入者不受影响。早于该字段出现的历史账本记录保持互不争用的旧口径。经 `cwd` 收窄的子智能体的作用域路径在账本帧（逐路径组件 NFC）中比较，因此即便操作系统以不同 Unicode 形式拼写 worktree 子目录，其在范围内的自然拼写也能通过校验。

只读不等于只能读文件。一个通常具备写入能力、被 `write_authority: "read_only"` 收窄的智能体，只要其父智能体允许，就仍保有现有的、由分类器界定的检查 shell：Git 历史/状态、搜索，以及被允许的 `gh` 日志读取，而不是任意命令或测试程序。工作流的只读步骤同样使用有效角色的工具，而不是再强加一份仅限文件的列表；`test` 角色保留其有界的验证接口。显式的工具 allowlist、`deny_all_tools`、父智能体的拒绝、网络限制和变更检查依然适用。没有 shell 访问权的父智能体无法委派它。

可选字段：

- `worktree_branch`：要创建的确切分支。
- `worktree_base`：要从中开出分支的 git ref；默认为 `HEAD`。
- `worktree_path`：确切的检出路径。相对路径和绝对路径都必须位于默认的同级 `.codewhale-worktrees/<repo>/` 根目录之下，并且通向该检出的路径上的任何符号链接（包括根目录本身）都会被拒绝。任何 worktree 请求都保留审批卡片，即使是只读角色，其中包括 `workspace_policy: "worktree"`。

`cwd` 可以与 `worktree` 组合：所请求的目录成为发现锚点，仓库根（以及新的检出）由此解析（`prepare_child_workspace`）。没有 `worktree` 时，`cwd` 仍是对父工作区内已创建目录的手动逃生舱。

### 文件交付物与编辑声明

把必需的文件放进 `deliverables`；把面向人的成果放在 `expected_artifact`。例如，这样调用 `agent`：

```json
{
  "action": "start",
  "type": "implement",
  "prompt": "Summarize the local routing evidence in reports/routing.md.",
  "exact_files": ["reports/routing.md"],
  "deliverables": ["reports/routing.md"],
  "expected_artifact": "A concise report with source references and open gaps"
}
```

最多接受 16 个仓库相对的文件路径。绝对路径、路径穿越、仓库元数据路径和符号链接穿越都会被拒绝。完成时会对照已准入的作用域检查每个文件，并在可用时报告它的路径、状态和字节数。终态状态有 `present`、`missing`、`empty`、`not_file`、`out_of_scope`、`invalid_path` 和 `unreadable`。`present` 表示存在一个非空的常规文件；它不能证明报告是正确的，也不能证明测试通过了。

缺失或无效的必需文件会把 `verification.status` 设为 `deliverable_missing`，并附上各文件的判定。成功的文件检查可以产生 `deliverables_present`；它们不会把子智能体的自我报告变成独立的质量门禁。完成通知包含实际的判定，包括 `worker` 失败或耗尽预算的情形。

编辑声明会针对生成时的 git HEAD 和脏文件内容单独检查。显式的改动文件声明，在被声明的文件实际没有改动，或一次成功的有界写入回执改动了子智能体没有声明的文件时，可以产生 `claim_mismatch`。同级智能体在某个 `worker` 宽泛作用域内的改动，不足以把那次写入归到该 `worker` 头上。`path:LINE` 和 `path:LINE-LINE` 形式的证据引用（包括带句末标点和 Markdown 链接的写法）永远不算编辑声明。

### 只读 shell 命令

Scout、reviewer 和 planner 智能体、被 `write_authority: "read_only"` 收窄的智能体，以及拥有只读 shell 授权的持久化 Fleet `worker`，都用同一套只读语法来裁决 `bash` 调用：

- 检查类程序：`ls`、`pwd`、`cat`、`head`、`tail`、`wc`、`which`、`stat`、`file`、`du`、`df`、`grep`、`rg`、`fd`、不带 `-exec` 或 `-delete` 的 `find`，以及 `sed -n <range>p`；
- `git status`、`log`、`diff`、`show`、`ls-files`、`blame` 和 `grep`，可以在其前面带 `-C <dir>` 或 `--no-pager`；
- 文本过滤器 `sort`、`uniq`、`cut`、`tr` 和 `comm`，以及字面量的 `echo`/`printf`；
- 有网络授权时，`gh` 的 issue/pr/release/repo/run/workflow 的 view 或 list 读取。

shell 拒绝某次探测时，如果智能体可以使用 `read` 或 `grep_files`，请改用它们。如果这次探测必不可少，请把被拦截的命令和目前的发现报告给父智能体。

即使有网络授权，`npm view` 也会被拒绝：npm 配置可以选择可执行的辅助程序，因此包元数据读取不在这套有界语法之内。

被准入的命令可以用 `|`、`&&`、`||` 和 `;` 连接，例如 `git diff HEAD && echo '=== FILES ===' && ls -la`。开头的 `cd <dir> &&` 用来设置工作目录，该目录必须在工作区之内。唯一允许的重定向是 `2>/dev/null`、`>/dev/null` 和 `2>&1`。引号内的文本是数据，所以 `rg 'a && b' src` 是一次搜索。其他重定向、`$` 或反引号展开、子 shell、后台运行、行内环境变量赋值，以及任何其他程序（如 `python`、`awk`、`jq` 或 `cargo`）都会被拒绝。选项和路径操作数仍会被检查，并且每一次 `gh` 或 `npm` 读取，无论出现在命令的哪个位置，都需要网络授权。

被拒绝的命令会以错误结果返回给智能体，并点明违反了哪条规则，例如 `[shell.readonly.command] program: `touch` is not a read-only inspection command`，后面跟着智能体可以改做什么。智能体继续工作，而没有进展的反复拒绝会让它以失败而不是完成告终。

### 在写入者旁边读取

当某个同级智能体持有共享写入声明时，只读工具和经分类器批准的 shell 读取仍然可以运行。对于任意的分析代码，请用显式的 `read_only: true` 调用 `bash`：

```json
{
  "action": "run",
  "read_only": true,
  "command": "python3 -c \"import sqlite3; db = sqlite3.connect('file:cache/index.db?mode=ro', uri=True); print(db.execute('SELECT name FROM sqlite_schema').fetchall())\""
}
```

这一模式要求原生的文件系统只读隔离。出站网络跟随调用方自己的 shell：只有当会话处于 Full Access（完全访问）、其沙箱允许网络、其 `[network]` 策略的默认值不是拒绝（deny），并且该智能体保有网络授权时才会开启；在 Ask（询问）或 Auto-Review（自动审核）下，联网命令需要一次本模式从不发起的审批，所以它保持离线。网络开启时，`curl` 和 HTTPS 客户端可以正常工作。`read_only` 只阻止本地文件写入，不阻止会改变远程服务的请求。此时在 macOS 上，该模式可以通过 IPv4 访问主机、系统 DNS 解析器，以及 `HTTP_PROXY`、`HTTPS_PROXY` 或 `ALL_PROXY` 指定的本地代理服务器，但不能使用 IPv6，也不能访问本机自己地址上的其他端口或本地套接字；在 Linux 上，它与联网的 workspace-write shell 一样共享主机网络命名空间，包括回环地址和抽象 unix 套接字。联网运行会在工具结果元数据中记录 `sandbox_network: true`。它只接受前台的 `run`，以及 `command`、可选的 `cwd` 和 `timeout_ms`。后台或交互模式、stdin、沙箱升级以及外部执行后端都与它不兼容。如果原生强制隔离不存在或无法准备，调用会在执行命令之前拒绝；这个标志绝不会退回去相信一句“代码只读不写”的承诺。现有的角色、工具和祖先策略限制依然适用。

对于自己作用域之外的写入拒绝，`agent(action="claim", ...)` 可以把被允许的路径加入你的声明，但它不能夺走仍然存活的同级智能体的声明。请等待该同级智能体，选择互不相交的有界写入，或对需要写入的代码使用单独的 worktree。`action="release"` 只会清除所有者已不再存活的声明；它不是用来解锁另一个正在运行的 `worker` 的文件的手段。

## 委派简报

父智能体应当传递一份紧凑的简报，而不是一段松散的文字。用结构化的 `dependencies` 和 `acceptance` 数组承载有界的前提事实和可观察的检查；把聚焦的目标放在 `prompt` 中。不要复制父智能体的原始推理，或一段无界的对话记录。

简报的默认形态——委派很简单时，一句朴素的话胜过这个模板：

```
QUESTION:
SCOPE:
ALREADY_KNOWN:
EFFORT: quick | medium | thorough
STOP_CONDITION:
OUTPUT: VERDICT, EVIDENCE, GAPS, NEXT
```

`scout` 简报要求只读调查，并收集足够的证据可靠地回答问题。调查深度由任务本身决定。除非证据与之矛盾，否则不要重复 `ALREADY_KNOWN` 中的工作。Builder 和修复类简报应在扩大范围前或反复失败后保存检查点，调整方法并继续完成其余已授权工作。

好的委派提示词示例：

```text
QUESTION: Does PR #N introduce release-risk behavior around provider routing?
SCOPE: PR #N diff, linked issue, provider routing tests, docs/PROVIDERS.md.
ALREADY_KNOWN: Branch is <release-branch>; workspace version is <live-version>.
EFFORT: medium
STOP_CONDITION: Return once you have either one BLOCKER/MAJOR issue or enough evidence for no MAJOR+ issues.
OUTPUT: VERDICT, EVIDENCE with file:line refs or PR refs, GAPS, NEXT.
```

```text
QUESTION: Where is the child-agent prompt assembled?
SCOPE: crates/engine/src/prompts*, crates/engine/src/tools/subagent/*.
ALREADY_KNOWN: The model-facing launcher is only `agent`; do not look for removed lifecycle tools.
EFFORT: quick
STOP_CONDITION: Stop after identifying the prompt source files and the function that wraps assignment text.
OUTPUT: VERDICT, EVIDENCE, GAPS, NEXT.
```

```text
QUESTION: Is the focused prompt/subagent test filter valid, and what fails if not?
SCOPE: cargo test -p codewhale-tui --lib --locked prompt; subagent filter if needed.
ALREADY_KNOWN: Do not fix failures; capture exact command, exit code, and first relevant assertion.
EFFORT: medium
STOP_CONDITION: Stop after one clean PASS or one reproducible failing assertion with command evidence.
OUTPUT: VERDICT, EVIDENCE, GAPS, NEXT.
```

（简报字段名和上面的示例是发给模型的协议文本，保持英文原样。）

### 何时选择哪个角色

- **`general`** —— 当任务是“把这整件事做完”，而不是“去看看”“去设计”或“去验证”。这是正确的默认；只有当姿态重要时，才改用更具体的角色。
- **`explore`** —— 当父智能体在决定下一步之前需要证据。Scout 便宜又快；对相互独立的区域可以并行开 2–3 个。它们应当先定位：确认项目根目录，在不熟悉的目录树中阅读相关的 `AGENTS.md`/`README.md` 指引，只搜索可能的范围，并返回 `path:line-range` 形式的证据，而不是一篇叙述式的导览。要使用的角色名是 `explore`。
- **`planner`** —— 当父智能体有目标但没有可执行的分解。Planner 写产物（`todo_write` 条目、响应正文里的策略），但不去执行它们。
- **`reviewer`** —— 当已经有一个变更，父智能体想让它被评分。Reviewer 在只读姿态下运行，所以运行时会拒绝补丁尝试——请在发现中描述修复方案，当结论是“修它”时由父智能体派出一个 builder。
- **`implement`** —— 当变更已经明确，只需要落地。Builder 保持严格的范围：最小改动，不顺手重构，交回之前先跑一次快速验证。
- **`test`** —— 当父智能体需要对测试套件或其他验证给出权威的通过/失败结论。Verifier 姿态永不写入——运行时会拒绝修复尝试——所以请记录失败的断言和栈，把修复候选放在 RISKS 之下，交由父智能体去派发。Shell 被收窄到有界的内置验证界面：Run tests/verifiers（检查位于子目录时传 `cwd`）、用于远端引用的 Git fetch、用于合并结果的 Git merge_tree。写入上限是只读，无界的 shell 形式会被拒绝（#5186）。被拒绝的探测会上报给父智能体，绝不绕行（#6298）。
- **`advisor`** —— 当操作者希望在更便宜的执行继续之前，得到一个高杠杆的第二意见。Consultant 会读足够的材料来支撑一条建议；它们的授权不包含写入，也不包含 shell，运行时会拒绝这两者。`oracle` 和 `consultant` 只在加载较旧的请求或持久化记录时仍被接受；新的提示词、回执和 UI 使用 `advisor`。
- **`custom`** —— 只有当父智能体需要显式约束工具集时才用。通过旧版/内部子智能体记录上的 `allowed_tools` 字段传入 allowlist；面向模型的 `agent` 工具刻意让公开 schema 保持很小。

### 别名

模型可以用多种写法拼出每个角色：

| 规范名 | 别名 |
|---|---|
| `general` | `worker`、`default`、`general-purpose`、`general_purpose` |
| `explore` | `scout`、`explorer`、`exploration` |
| `planner` | `plan`、`planning`、`awaiter` |
| `reviewer` | `review`、`code-review`、`code_review` |
| `implement` | `builder`、`implementer`、`implementation` |
| `test` | `verifier`、`verify`、`verification`、`validator`、`tester` |
| `advisor` | `consultant`、`oracle`（仅作兼容输入） |
| `custom` | （无；需要显式的 `allowed_tools` 数组） |

所有匹配都不区分大小写。未知值会产生一个类型化的错误，列出可接受的取值，这样模型可以在下一回合自我纠正。

## 并发上限

默认最多有 **64** 个子智能体并发运行（`DEFAULT_MAX_SUBAGENTS`），可通过 `~/.codewhale/config.toml` 中的 `[subagents].max_concurrent` 配置，最高不超过 **128** 的硬上限（`MAX_SUBAGENTS`）。会话默认准入一个有界队列，运行中加排队中的子智能体最多 **1024** 个（`MAX_SUBAGENT_ADMISSION`，`crates/runtime/src/config/subagent_limits.rs:21`），因此一个回合可以请求广泛的扇出，让管理器逐步消化，而不会造成无界的数量。

默认情况下，每个被准入的子智能体都可以立即启动——除了下面描述的限流调节器之外，没有任何人为的节流。请按工作实际需要的扇出来请求，让运行时排队并逐步消化；上面的上限是强制执行，不是预先拒绝合理工作的理由。如果想要更温和的扇出，请调低 `[subagents].launch_concurrency`（一次启动多少个直接子智能体）；超出该限制的子智能体会**排队**等待启动槽位，而不是一拥而上。`launch_concurrency` 默认为解析后的 `max_subagents` 上限。（v0.8.61 之前的 `interactive_max_launch` 键仍作为已弃用的别名被接受；两者同时设置时，新键生效。）

高扇出的工作流可以用 `[subagents] max_admitted`（别名：`max_total`、`admission_limit`）调节这个有界的数量。该总量上限同时计入**运行中**和**排队中**的智能体，而 `launch_concurrency` 让瞬时的执行数量保持有界。已完成/失败/已取消的记录会保留供检查，但不占用准入槽位。丢失了 `task_handle` 的智能体（例如跨进程重启之后）同样不计入该上限。

### 限流调节器

唯一的自动节流是限流调节器。它在 60 秒的窗口内观察提供商的限流（HTTP 429）。反复触发限制之后，它会减少启动槽位的数量；在持续的突发之下，它会完全暂停新的启动。持续的成功会一次一个地把槽位加回来。它绝不会打断已经在运行的智能体，配额耗尽也不被视为节流。

当调节器压住启动时，它会在两个地方说明：

- 排队中的智能体所在行会给出原因，例如 `launch slots throttled to 4/8 after 2 provider rate limit(s) in the last 60s` 或 `launches paused after 4 provider rate limit(s) in the last 60s`，以及它的墙钟预算结束的时间；
- `GET /v1/agent-runs` 会在 `runs` 旁边返回一个 `governor` 对象，包含 `launch_slots`、`max_launch_slots`、`paused`、`recent_rate_limits`，以及启动被压住期间的一行 `status`。它描述的是处理该请求的运行时所发起的启动（Fleet 运行）。

已知限制：`/subagents` 注册表头目前还不显示调节器那一行；TUI 从 Engine 收到的智能体列表不带调节器状态。

提供商 profile 可以让一份配置对直连 API 路由保持激进，同时对订阅式或聚合路由保持温和。`[subagents.providers.<provider>]` 下的每个键在省略时都继承 `[subagents]`。提供商键接受规范名称（如 `deepseek`、`zai`、`openrouter`）以及别名（如 Z.ai 的 `glm`）：

```toml
[subagents]
# Global fallback for providers without a profile.
max_concurrent = 20
launch_concurrency = 20
max_admitted = 200
# Operator-selected Runtime delegation depth. Defaults to 3 when omitted; 0 disables child delegation.
# This explicit value restricts descendants to six levels.
max_depth = 6
# 正数为每个子智能体设置步数上限。零表示不限步数。
default_max_steps = 0
default_wall_time_secs = 0

[subagents.providers.deepseek]
# Direct API key with room to fan out.
max_concurrent = 20
launch_concurrency = 20
max_admitted = 200

[subagents.providers.glm]
# Z.ai / GLM subscription-style route: keep pressure tight.
max_concurrent = 4
launch_concurrency = 3
max_admitted = 12
max_depth = 2
api_timeout_secs = 180
heartbeat_timeout_secs = 240

[subagents.providers.openrouter]
max_concurrent = 5
launch_concurrency = 3
max_admitted = 20

[subagents.providers.anthropic]
max_concurrent = 3
launch_concurrency = 2
max_admitted = 12
```

用 `/config subagents status` 可以同时看到全局值和当前提供商解析后的扇出、深度和超时 profile。

## 对外公布的 `agent` 工具字段

面向模型的 `agent` schema 公开以下控制项：

| 用途 | 字段 |
| --- | --- |
| 启动与路由 | `action`、`prompt`、`type`、`profile`、`name`、`model`、`model_strength`、`thinking` |
| 作用域与产出 | `worktree`、`cwd`、`write_authority`、`write_roots`、`exact_files`、`coordination_contracts`、`deliverables`、`expected_artifact` |
| 协调与恢复 | `agent_id`、`agent_ids`、`all_parked`、`message`、`until`、`detached`、`resume_from` |
| 检查 | `detail`、`offset`、`limit` |

`start` 需要 `prompt`。`message` 需要目标和消息；`followup` 需要一条消息，以及恰好一种目标形式：`agent_id`/`name`、`agent_ids` 或 `all_parked: true`。`peek`、`interrupt` 和 `cancel` 需要目标。`claim` 需要作用域条目。这些 action 的要求会在执行之前校验。

`agent(action="roster")` 报告每个内置角色解析后的提供商、模型、思考强度、已知的路由限制和能力来源。它与执行使用同一个解析器。显式保存的 profile 优先，其次是当前配置中手动的角色固定选择，再其次是唯一固定该语义角色的已保存成员。相互冲突的任务 `model` 或 `model_strength` 选择会在准入之前失败。对于未固定的角色，按任务的 `model` 优先于 `model_strength`，然后是继承的角色默认值和会话路由。选中 Pod 时，`models` 行按保存顺序列出它的确切路由。对未固定角色的任务，请使用列出的 `provider/model` 选择器；会话模型仍被允许。不在列表中的选择会失败并附上允许的路由；被多个提供商共用的裸模型名需要确切的选择器。没有选中模型时，未固定的角色接受会话模型，或此安装凭据存在且可路由的任何确切 `provider/model`；裸模型留在会话提供商上，选择另一个有凭据的提供商可能在该提供商上启动付费工作。没有凭据的提供商会被拒绝，且不会替换路由，`model_strength` 保持原有行为。这些选择不会改变子智能体的权限。

`profiles` 行展示来自已选定的 Fleet，或受信任的配置/个人/工作区/插件层里已保存的成员，带有有界的身份和同样的路由/成本证据。`profile="bug-hunter"` 会加载该成员的指令、角色、提供商/模型固定选择和深度限制。冲突的 type 或 model 请求会被拒绝；显式的 `thinking` 会覆盖保存的档位。缺失的提供商、被撤销的插件权限和被禁用的项目 profile，都会在子智能体准入之前失败。发现（discovery）绝不会创建 profile 或登记模型。这些身份选择使用现有的子智能体生命周期；仅有一个已保存的 profile，并不会创建持续的 Bot 对话或计算机租约。

成本类别描述的是当前未缓存的文本输入/输出费率，而不是未来某个任务的总价。缺失的或取决于路由的价格保持未知；订阅式/本地路由标注为不按金额计量。发现不会向提供商发出任何请求。与会话自身路由相同的路由，其 `reachability` 报告为 `configured`；其他路由一律报告为 `unverified`，并附带 `reachability_note`。

**可解析但不公布（兼容）。** 其他输入仍被接受，用于已保存的对话记录、ACP/MCP 客户端、Fleet 执行数据，以及内部/操作者的兼容。运行时会校验它们，并与实时策略取交集：

- 委派兼容：`max_depth`、`maxDepth` 或 `max_spawn_depth`；面向模型的调用会忽略这些值，从操作者和所选 profile 继承深度。确切的 Fleet 权限仍使用经过验证的深度上限。
- 工作区/隔离：`workspace_policy`、`fork_context`、`worktree_path`、`worktree_branch`、`worktree_base`
- 生成契约：`deliberate`、`dependencies`、`acceptance`、`allowed_tools`
- 生命周期附加项：`timeout_secs`（wait）、`reason`（interrupt）、`include_archived`（status）

兼容输入不是用来放宽继承来的权限，或去掉有限预算的途径。

## 子智能体限制与完成

子智能体默认没有模型回合或墙钟时间上限。它们持续工作，直到任务完成、需要用户
输入、被取消，或达到所有者明确设置的限制。耗时和步骤数量不能证明工作已经完成。
运行时不会根据预算百分比注入“停止探索”或“提前收尾”的指令。

面向模型的 `agent` 工具不再公布 `max_steps`、`wall_time_secs` 或
`max_output_tokens`。有效的旧参数仍可解析，但不会限制模型启动的子智能体。
启动回执中的 `ignored_limit_fields` 列出被忽略的参数，`effective_limits`
显示实际生效的限制。模型应说明任务、写入范围、交付物和验收标准，不应猜测完成
任务需要多少回合或分钟。

操作者可在 `[subagents]` 中明确设置 `default_max_steps` 或
`default_wall_time_secs`。省略或零表示无上限。所有者、角色、父智能体和已保存
运行的明确限制仍然生效，子智能体不能移除它们。不会额外套用 2,000 回合或 24
小时的子智能体上限。续跑保留已有运行的剩余步骤和绝对截止时间。

并发限制会让工作排队，而不会为完成任务猜测一个预算。没有所有者截止时间时，
子智能体等待可用槽位或取消。有明确时间预算时，排队最多等待该时长；未能启动会
以 `never started` 和零工作量报告。取得槽位后开始工作计时，但仍受继承的绝对
截止时间约束。截止时间会被保存，排队状态会显示等待原因和实际存在的截止时间。

示例：

```json
{
  "action": "start",
  "type": "reviewer",
  "prompt": "审查解析器差异，报告具体回归并提供文件和行号证据。"
}
```

### 用量与部分结果

Token 用量只用于记账，不会作为整次运行的终止预算。旧的 `token_budget` 参数
会被忽略。记账依据提供商报告；缺失的用量保持未知。上下文压缩让子智能体在对话
增长时继续工作。单次请求仍受提供商上下文和输出容量限制，未完整生成的工具参数
绝不会被执行。

所有者明确设置的步骤或时间限制结束运行时，现有交还路径会保存部分工作，并在
剩余额度内尝试一次禁用工具的报告。报告输入和输出的固定总额度最多为 8,192
个 token，输出最多为 1,024 个 token。至少两步的上限会预留一个报告回合；时间
上限最多预留 10 秒用于报告。这些预留不会给原本无界的运行添加上限。

即使报告有用，结果仍然是 `BudgetExhausted`，不会伪称成功完成。无法生成报告时，
回执保留已记录的工作并说明原因。工作期间和排队期间都可以取消。未知的提供商
用量不会被记为零。

## 各角色模型（#3018）

子智能体可以运行在与父智能体不同的模型上。结构化的角色固定选择、旧版模型映射和便捷键，共同汇入一份覆盖映射。结构化的 `[subagents.roles.<role>]` 条目优先于 `[subagents.models]`，后者又优先于便捷键。键不区分大小写；在结构化表内，规范角色键优先于它的旧别名：

```toml
[subagents]
default_model  = "deepseek-v4-flash"   # fallback for every role
worker_model   = "deepseek-v4-pro"     # worker
scout_model    = "deepseek-v4-flash"   # scout
planner_model  = "deepseek-v4-flash"   # planner
reviewer_model = "deepseek-v4-pro"     # reviewer
custom_model   = "deepseek-v4-pro"     # custom

[subagents.models]
# Free-form role → model map; any role alias accepted by agent works.
builder = "deepseek-v4-pro"

[subagents.roles.reviewer]
model = "deepseek/deepseek-v4-pro"
```

这些是针对直接启动和工作流 `agent` 启动的手动固定选择。任务可以重申同一个模型或确切的提供商/模型组合，但不能用 `model` 或 `model_strength` 改变这个固定选择。显式保存的 profile 优先于手动的角色固定选择。在没有手动覆盖时，只指定类型的启动也会选中唯一的已保存角色固定选择；有歧义的已保存角色会失败，而不是随便选一个。持久化的 Fleet 运行保留所选成员冻结下来的路由。

结构化的角色固定选择可以列出获准的替换路由：

```toml
[subagents.roles.reviewer]
model = "xai/grok-4.6"
replacements = ["deepseek/deepseek-v4-pro"]
```

当固定的路由拒绝了智能体的**第一次**请求（配额耗尽、凭据或授权被拒、或模型不可用）时，智能体会在下一条列出的路由上重试同一个请求，并保持它的角色、权限、工具、作用域和预算。列出一条路由，就等于授权把该智能体的任务发送给那个提供商，因此每个条目都必须写明 `provider/model`；最多允许三个，每个只尝试一次。路由回执会记录有效路由、`route_source = "role.replacement"`，以及一条包含原路由、原因和尝试次数的备注。在智能体已经运行过工具之后，绝不会发生替换；对内容策略、上下文长度或无效请求类错误，绝不会替换；对 Codewhale 自己的权限拒绝，绝不会替换；对确切的 Fleet 成员或任务级 `model` 选择，同样绝不会替换，它们始终保持确切。

结构化的角色固定选择接受 `provider/model`，保留所配置提供商的确切身份和完整的模型后缀。未知的提供商、空的组合，以及跨提供商的 `auto` 选择会在准入之前失败。裸的结构化模型继承会话的提供商。对于带命名空间的模型，请显式限定，例如 `openrouter/deepseek/deepseek-v4-pro`。旧版的标量值和 `[subagents.models]` 的值保留由提供商拥有的完整 id（包括斜杠）；它们不会更换提供商。

v0.9.x 的便捷键 `explorer_model`、`awaiter_model` 和 `review_model` 仍作为已弃用的别名被接受，这样现有的配置文件不会失效。

模型 id 可以是**当前提供商接受的任何模型**——校验是提供商感知的，发生在生成时，而不是加载时。在官方 DeepSeek API 上，只接受 DeepSeek 的 id；其他所有提供商都会把 id 原样交给提供商 API，由它来裁决。一个非 DeepSeek 的示例：

```toml
provider = "moonshot"
model = "kimi-k2.7-code"

[subagents]
worker_model = "kimi-k2.6"
```

模型 id 应用到子智能体路由时以同样方式校验；官方 DeepSeek API 上无效的 id 会让生成失败，并附上可接受 id 的列表，而不是一个晦涩的提供商 400 错误。

在 `/model auto` 下，子智能体路由同样是提供商感知的：有已知大/小（便宜）配对的提供商（DeepSeek，以及 NVIDIA NIM、OpenRouter、Novita、SiliconFlow、SGLang、vLLM 上托管的 DeepSeek 路由）在这一配对之间路由；没有已知便宜档的提供商（如 Ollama、Moonshot）则跳过网络路由器，让子智能体留在会话模型上。

## 各 profile 的提供商路由（#3965）

`[subagents.models]` 在当前提供商内部更换子智能体的模型。该旧版输入里的斜杠并不会授予另一个提供商。要把子智能体固定到不同的提供商，请像上文那样使用结构化的 `[subagents.roles.<role>]` 声明，或使用 Fleet/AgentProfile，并通过 `profile` 或它唯一的已保存角色来选择它。profile 显式的 `provider` + `model` 字段优先于父会话的路由；省略 `provider` 则保留现有的继承行为。

示例：让父会话留在 DeepSeek，但让一个格式化子智能体运行在本地 LM Studio 的 OpenAI 兼容端点上：

```toml
# ~/.codewhale/config.toml or workspace config
provider = "deepseek"

[providers.deepseek]
api_key = "YOUR_DEEPSEEK_KEY"

[providers.lm-studio]
kind = "openai-compatible"
base_url = "http://127.0.0.1:1234/v1"
api_key = "lm-studio"
model = "qwen-2.5-7b"
```

```toml
# .codewhale/agents/local-formatter.toml
id = "local-formatter"
role_hint = "formatter"
provider = "lm-studio"
model = "qwen-2.5-7b"
reasoning_effort = "off"

[instructions]
text = "Use small, local edits. Keep formatting changes mechanical."
```

只有在你信任该文件夹之后（`/trust on --save`），才会使用此文件。跳过某个文件夹的智能体配置时，终端会在启动时、`/agents` 和 `codewhale doctor` 中告诉你。信任只覆盖该文件夹本身：子文件夹或另一个工作树需要单独信任。

然后调用 `agent(profile: "local-formatter", prompt: "...")`。进程内的子智能体会为 `lm-studio` 构建一个客户端；Fleet `worker` 会把 `--provider lm-studio` 转发给 `codewhale exec`，由它解析同一个 `[providers.lm-studio]` 表。未知或未配置的提供商 id 会让生成失败，而不是悄悄回退到父智能体的提供商。

## 单步 API 超时（#1806、#1808）

每个子智能体步骤都把提供商流式调用包在一个单步超时里，避免单个卡住的请求无限期地占住父智能体的完成唤醒通道。默认值是 `600` 秒。可能发出请求后的超时会保留检查点并以结果未知中断；只有有证据证明请求尚未发出时的瞬时连接超时，才会使用指数退避，最多重试 5 次。普通限流仍使用有界重试，流中断不会自动重新发起推理。合理地需要超过这个时长的长思考子智能体，例如 `agent` 背后繁重的 plan 或 review 工作，可以在 `~/.codewhale/config.toml` 中延长超时：

```toml
[subagents]
api_timeout_secs = 900  # 15 minutes; clamped to 1..=3600
```

取值会被限制在 `1..=3600`。`0` 和 `unset` 都保持 `600` 秒的默认值。

## 陈旧智能体心跳（#2614）

运行中的智能体还会跟踪管理器可见的进度。如果某个子智能体在心跳窗口内停止发出进度，管理器会自动取消它，释放它的子智能体槽位，并通过返回的对话记录句柄和持久化的 `worker` 记录保留可检查的已取消记录。默认值是 5 分钟（解析为至少比 `api_timeout_secs` 高 30 秒，因此在 600 秒的默认 API 超时下是 630 秒）：

```toml
[subagents]
heartbeat_timeout_secs = 300  # clamped to 30..=3600
```

有效的心跳会保持至少比 `api_timeout_secs` 高 30 秒，这样一个配置得很长的模型请求，不会在它自己的请求超时触发之前就被取消。

## 生命周期

每个打开的会话都会产生一条记录，按如下顺序推进：

```
Pending → Running → (Completed | Failed(reason) | Cancelled | Interrupted(reason) | BudgetExhausted)
```

显式中断、提供商重试耗尽，或恢复一条孤立的运行中记录，都可能留下一个带检查点的 `Interrupted` `worker`。请查看 `needs_continuation` 和记录的原因；对可继续的工作使用 `followup`。`BudgetExhausted` 包含具体的 token、步数或墙钟时间原因；续跑无法补足已耗尽的额度。

`wait` 只观察 `worker`。超时返回当前的结果，绝不会停驻、取消或恢复它们。`until: "completion"` 在有一个子智能体结算时返回；`until: "all"` 汇合该调用开始时正在运行的那批 `worker`；`until: "activity"` 可以在有进展时返回。之后的生成不会被悄悄加进更早的汇合中。

父智能体的一次普通响应会让健康的子智能体继续运行。同一个 Engine 回合循环会消费它们的完成通知，并可以继续父智能体。无界面的 `codewhale exec` 会推迟成功的最终回执，直到它现有的 Engine 报告没有存活的子智能体、也没有排队的子智能体完成通知为止。它原本的墙钟截止时间仍然约束这一结算过程，包括自主的父回合。取消、截止时间耗尽、致命事件或丢失 Engine 通道，都会停止结算，并返回相应的 interrupted 或 failed 回执，附带已记录的部分用量。它不会仅仅因为父智能体的第一次响应结束了，就报告子智能体成功完成。

### 会话边界（#405）

每个 `SubAgentManager` 实例在构造时都会给自己分配一个全新的 `session_boot_id`。每个新会话都用该 id 给智能体盖章；工作区状态文件记录它，用于重启恢复。

任务面板（workbar）/状态投影默认聚焦当前会话的智能体。不再运行的先前会话的智能体被视为归档记录，这样模型就不会把陈旧的工作误认为活跃的工作。这只是一条*先前会话*规则：在当前会话中完成的智能体，会在会话剩余时间内保留它们在任务面板中的行（安静完成），它们的详情仍然可以从那些行打开。

从 #405 之前的持久化状态文件加载的记录（没有 `session_boot_id` 字段）会被归为先前会话，因为管理器无法把它们与当前这次启动对上号。

## 运行回执、后续消息与接管

每个兼容的子智能体在 `.codewhale/state/subagents.v1.json` 中都有一条持久化的 `worker` 记录。在这些通道直接由 Fleet 账本支撑之前，这条记录是子智能体通道当前的运行账本切片：它存储 `run_id`、目标、角色/模型、workspace/分支、生命周期事件、产物引用、后续目标、接管目标、用量来源和验证来源。

正常的父智能体流程是继续工作并消费完成事件。默认的启动和状态回执是紧凑的；完整快照和 `worker` 记录属于诊断细节，不会在每个响应里重复出现。

### 继续一个已有的 worker

`message` 只把一条备注排入队列，不唤醒子智能体。`followup` 会唤醒一个运行中的子智能体，或从一个可继续的检查点恢复：

```json
{"action":"followup","agent_id":"child-previous-id","message":"Continue the assignment using the recorded evidence."}
```

之后的等待和消息请使用返回的 `agent_id`。回执中的 `from` 和 `to` 标识原始目标及其当前的延续。原始回执会被保留。通过旧 ID 重试会沿着持久化的延续链走，不会创建重复的 `worker`。如果当前的后继者正在运行，后续消息就送达到那里；如果它已经结算且无法继续，响应会说明没有消息被送达。重复的 `worker` 会被避免，但对一个运行中 `worker` 的重复消息，仍然是重复的消息。

对于批量，请恰好选择一种目标形式：

```json
{"action":"followup","agent_ids":["child-a","child-b"],"message":"Continue the remaining checks."}
```

```json
{"action":"followup","all_parked":true,"message":"Continue the parked assignments."}
```

显式的批量最多接受 32 个互不相同的 ID。`all_parked` 选择你所控制的已停驻子智能体，并在超过 32 个时拒绝，以便你改选显式批量。批量响应会分别返回 `results` 和 `errors`；某个目标失败，不会回滚已成功的续跑。父/后代的控制检查同时适用于被寻址的记录和它当前的后继者。

只有在要从一个已结算子智能体的对话记录创建一个单独的 `worker` 时（例如分派一项新的审查），才使用带 `resume_from` 的 `start`。每一次这样的 `start` 都是一个新的 `worker`。缺失的、正在运行的或跨工作区的来源会被拒绝；来源的权限和预算界限仍然适用。这与用 `followup` 继续已停驻的工作是不同的。

### 紧凑状态与完整对话记录获取

未限定范围的 `agent(action="status")` 返回一页以会话为范围、上限为 8 KiB 的结果。`offset` 和 `limit` 对名册分页；默认值和最大值都是 20。请沿着 `next_offset` 继续，因为字节上限可能使返回的行数少于请求的数量。面向模型的名册传输格式使用一个稳定的 `columns` 表头，`agents` 中每个条目是一个值数组；请把每一行与表头配对，而不要把它当作对象来读。`null` 表示缺失或未报告，测得的零则保持为数值 `0`。即使是空页，表头也会出现。这些行包含 `worker` 和父智能体的 ID、当前深度、状态、耗时、自身的 token 总量、最近的活动、待处理的输入，以及续接谱系（`resumed_from` / `resumed_as`）。验证信息包含判定、非空交付物的计数，以及必要时的一条简短警告。名称、步数、路由、有效限制（包括最大深度）和 token 明细，在寻址某一个 `agent_id` 时，仍然通过未改变的对象投影提供。汇总用量把每个 `worker` 自己报告的 token 只计一次，并报告其覆盖范围：`unreported_usage_workers` 统计有响应缺失用量的 `worker`，`partially_reported_workers` 统计其中同时报告过部分用量的 `worker`；只有当每个被计入的 `worker` 都报告了用量、没有缺失的响应，且没有仍在运行或等待的 `worker` 时，`complete` 才为 true。完成回执还会报告测得的后代用量，对续接谱系去重，并把未知用量与零区分开。`worker` 的 `has_unreported_usage`，以及后代/子树的 `unreported_usage_workers` 和 `partially_reported_workers` 计数，即使后来的响应提供了已测得的小计，也能标识出缺失的响应。它们的 `complete` 还要求每个后代都已结束。

调查失败时，可以请求某一个 `worker` 的详情：

```json
{"action":"status","agent_id":"child-a","detail":true,"offset":0,"limit":20}
```

被寻址的 `peek` 同样接受 `detail: true`。详情仍以 32 KiB 为界；消息/事件归档和交付物判定是分页的，省略字段会标出被截断的详情。使用返回的类型化 `transcript_handle` 配合 `handle_read`，读取完整保留的对话记录。即使诊断性文字被省略，句柄的查找坐标也会被保留。未限定范围的 `detail: true` 不会把整个名册展开成对话记录。

产物是符号引用。请把 `result_summary` 视为子智能体的自我报告，并在依赖它之前，先检查具体的 `verification.status` 及其证据。`usage.status` 在提供商报告用量之前保持 `unknown`，之后对已耗尽的 token 作用域变为 `reported` 或 `budget_exhausted`。无论是文件的 `present` 判定，还是已完成的生命周期状态，都不能证明测试门禁已通过。

## 输出契约

非 scout 的子智能体以五个 Markdown 标题结尾，顺序如下：

```
### SUMMARY    one paragraph; what you did and what happened
### EVIDENCE   path:line-range citations and key findings; one bullet each
### CHANGES    files modified, with one-line descriptions; "None." if read-only
### RISKS      what could go wrong / what the parent should double-check
### BLOCKERS   what stopped you; "None." if you finished cleanly
```

（各标题后面的说明文字是发给模型的协议文本，保持英文原样；含义依次是：一段话，说明做了什么、发生了什么；`path:line-range` 形式的引用和关键发现，每条一个要点；修改过的文件及一行描述，只读则写 "None."；可能出什么问题 / 父智能体应该复核什么；什么阻止了你，干净完成则写 "None."。）

使用 `### HEADING` 形式的行，且 `EVIDENCE` 要在 `CHANGES` 之前。把编辑过的、相对仓库的文件路径列在 `### CHANGES` 之下；要点之前允许有空行。每个要点以文件路径开头，后面跟描述；含空格或字面末尾标点的路径需要加引号。验证器也接受较旧的显式声明 `CHANGES:`、`Changed files:` 和 `Files changed:`。`EVIDENCE` 中的证据引用以及 `RISKS` 之下的路径，都不算编辑声明。这份五标题的提示词契约是 `crates/engine/src/prompts/text.rs` 中的 `SUBAGENT_OUTPUT_FORMAT`。`crates/engine/src/prompts.rs` 中的 `prompt_documents_structured_subagent_briefs` 会对照它断言每一个标题。

Scout 是例外（#5189 F5）：它们只以 `### SUMMARY` 和 `### EVIDENCE` 结尾（`crates/engine/src/prompts/text.rs` 中的 `SUBAGENT_SCOUT_OUTPUT_FORMAT`）。`crates/engine/src/tools/subagent/mod.rs` 中的 `FleetRole::system_prompt` 为 `FleetRole::Scout` 注入 scout 契约，为其他每个角色注入五标题契约。一项子智能体测试钉住了：scout 包含 `## Output contract (scout)`，且不包含 `### BLOCKERS`。

父智能体把 `EVIDENCE` 当作下一回合的工作集来读，所以 scout 和 reviewer 在这里应当精确。

## 子智能体启动时知道什么

子智能体的系统提示词在角色契约和记忆之后，还带有两项内容：

- **继承的指令。** 与父会话固定的是同一批用户级和项目级指令（`AGENTS.md`/`CLAUDE.md` 链条、规则、宪章），每个作用域上限 64 KiB，截断时留下指回源文件的标记。它们本来就在父智能体的指令预算之内；这个上限保护的是上下文窗口更小的子智能体。分叉出的子智能体只在系统提示词里收到一次，分叉上下文块里不会再重复一遍。这些指令只能收窄行为，绝不会扩大子智能体的权限。
- **身份与能力。** 它的工作区路径、是否为隔离的 worktree 以及位于哪个分支、它的文件、shell、网络与委派授权（由工具注册表所执行的那份授权解析而来）、能否为它应答审批提示，以及一条规则：某一步需要它没有的能力时，必须带着确切的命令或编辑回到父智能体作为 BLOCKER，而不是绕路自己解决。

这两项都放在子智能体冻结的系统前缀里：在该子智能体的生命周期内固定不变，也不会在回合之间改变它的 KV 缓存前缀。

## 记忆与 `remember` 工具（#489）

启用记忆时（`[memory] enabled = true` 或 `DEEPSEEK_MEMORY=on`），子智能体共享父智能体的原生记忆存储。它们可以通过 `remember` 工具追加持久的笔记——这对一个发现了值得跨会话保留的项目约定的 scout，或一个得知“这个测试不稳定”的 verifier 很方便。

`remember` 接受 `global` 或 `workspace` 作为 `scope`（`crates/engine/src/tools/remember.rs`，schema 枚举加上 scope 处理），并通过 `NativeMemoryStore` 写入 `~/.codewhale/memory/global/MEMORY.md` 或 `~/.codewhale/memory/workspace/<id>/MEMORY.md`。写入不经过标准的写入审批流程。旧版的单文件 `memory.md` 路径已在 v0.9.4 中移除；完整布局参见 `docs/MEMORY.md`。

## 实现说明

- 源码：`crates/engine/src/tools/subagent/mod.rs`。
- 持久化状态：`<workspace>/.codewhale/state/subagents.v1.json`。schema 版本 `1`（向前兼容——新的可选字段使用 `#[serde(default)]`）。
- 已结算的记录通常在 `COMPLETED_AGENT_RETENTION`（默认 1 小时）之后过期，正常保留记录的目标数量为 256。运行中/启动中/等待中的 `worker`，以及存活工作所需的延续身份和预算谱系都会被保留。清理不能在一个旧 ID 的延续仍然活跃时丢弃它，也不能抹掉为强制执行某个活跃作用域所需的用量历史。
- `SubAgentRuntime::background_runtime()` 从 `child_runtime()` 出发，但用一个全新的取消令牌替换了回合范围的子令牌，因此父回合的取消不会停止 detached 的后台会话。
- `is_running` 检查会忽略 `task_handle` 为 `None` 的智能体；这样可以避免把已持久化但已脱离的记录计入并发上限（#509）。
- `SharedSubAgentManager` 是 `Arc<RwLock<...>>`——读路径使用读锁，因此 `/agents` 和任务面板（workbar）投影在多智能体扇出期间不会阻塞主循环（#510）。

个人和受信任的工作区智能体目录同时接受 TOML 与 Markdown 文件。Markdown 配置使用与导入的 Claude Code 智能体相同的 YAML frontmatter 和指令正文。同一目录下的文件必须在两种格式间声明唯一的名称。

```markdown
---
name: reviewer
description: Inspect changes for regressions
tools: Read, Grep
---
Review the changed behavior and cite the relevant source.
```

个人 profile 使用同样的格式，位于 `$CODEWHALE_HOME/agents/<id>.toml`（通常是 `~/.codewhale/agents/`）。例如：

```toml
# ~/.codewhale/agents/reasoner.toml
base_role = "explore"
provider = "openrouter"
model = "qwen/qwen3.7-plus"
reasoning_effort = "high"

[permissions]
allow_shell = false
trust = false
```

用 `agent(action: "start", profile: "reasoner", prompt: "...")` 选择它。该提供商还必须在 `config.toml` 中配置好。回执会写明解析后的 profile、它的个人/项目来源、提供商/模型和有效的思考强度。强度会被归一化到所选模型支持的档位；显式的 `thinking` 请求会覆盖保存的偏好。

`allow_shell` 和 `trust` 属于 `[permissions]`，而不是顶层。profile 不能授予 `allow_shell = true`、`trust = true`，也不能关闭审批。请为任务选择合适的 `base_role`；父会话的实时策略仍是权限的天花板。这些 profile 字段并不是授予额外访问权的途径。

格式错误、不可读或重复的 profile，现在会导致明确的选择错误，包括其名称与内置角色同名的情形。它绝不会悄悄地用更低一层的名册来替代。请修复该文件后重试；profile 在每次启动时都会重新加载。`agent(action: "roster")` 会在 `profile_load_issues` 中报告受影响的 profile 身份和路径，而不暴露解析器的摘录。其他有效的 profile 仍然可用，有效的项目覆盖仍然优先于损坏的个人定义。Fleet 运行创建在存储运行或启动 `worker` 之前，会执行同样的检查。
