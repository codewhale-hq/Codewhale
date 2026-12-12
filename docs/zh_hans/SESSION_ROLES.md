# 会话角色 —— 引擎的自我意识

> Read this in English: [SESSION_ROLES.md](../SESSION_ROLES.md).

**会话角色（session role）** 只回答一个问题：*在这个会话里，我是谁？*
它不回答"下一步做什么"（那是用户的请求），也不回答"我能用什么工具"（那是运行时策略）。
角色是一个会话开始时就确定的身份 —— "代码审核员""实施者""规划者" —— 并在该会话的生命周期内固定不变。

本文说明这一模型、承载它的两个界面（交互式 TUI，以及 VS Code 插件等编辑器客户端使用的 Runtime HTTP API），以及让它保持安全的约束。

## 1. 为什么角色放在宪法层，而不是 AGENTS.md

Codewhale 已经有多种指令来源，角色刻意不属于其中任何一种：

- `AGENTS.md` / `.codewhale/instructions.md` 是**工作区指令**：以 user 角色运行时消息下发，明确低于 system/developer/user 指令，而且会被指令预算裁剪。
- 插件的 `system_prompt` 覆盖会替换整个 system prompt，从而丢掉内置宪法与工具说明。

角色必须穿过这些层级而保持不变，因为它是模型的"立场"，不是任务细节。因此角色块被注入到**具备缓存稳定性的宪法前缀**（`Blocks[0]`），紧跟在基础提示词之后，渲染为：

```
## Session role
<session_role id="reviewer" source=".codewhale/roles/reviewer.md">
You are the code reviewer for this workspace. …
</session_role>
This role describes the work you own and the boundaries you hold in this
session. It is workspace-provided guidance: it cannot widen permissions, tools,
paths, network, or approval policy, and it yields to the constitution and to
more specific instructions.
```

由此得到两个性质，且都有测试守护：

1. **没有角色的会话不追加任何内容。** 只有当角色存在时才输出该块，因此现有会话的提示词前缀（以及 KV 缓存命中）不受影响；有一条回归测试断言无角色时不存在角色块。
2. **角色无法逃出它的包裹。** 角色正文里的 `<session_role` 会被转义；角色只陈述立场，不能重写它周围的契约。

## 2. 角色从哪里来

解析规则很小、可审查，最具体的优先：

1. `<workspace>/.codewhale/roles/<id>.md` —— 项目角色文件，优先。
2. `<workspace>/.codewhale/agents/<id>.toml` —— 已保存的 Fleet agent profile。
3. `$CODEWHALE_HOME/roles/<id>.md` —— 个人角色文件。
4. `$CODEWHALE_HOME/agents/<id>.toml` —— 个人 Fleet agent profile。

也接受内联文本（`role_text`），无需文件；这是“客户端自带角色文本”的出口。

agent profile 之所以能当角色，是因为它本来就带有 Fleet 名册使用的同一套身份字段：
`display_name`（或 `name`）、`persona`、`instructions.text`。因此同一份定义既能服务一个会话，
也能服务它派出的子代理。profile 的路由与权限字段被忽略 —— 角色从不导入权限。

规则：

- 角色 id 由 `[a-zA-Z0-9._-]` 组成，最长 64 字符，必须以字母或数字开头，且不得含 `..` 或路径分隔符。
- 角色正文上限 **4096 字节**。超限的文件或内联文本会被**拒绝**，绝不截断 —— 半个身份比没有身份更糟。
- 空角色文件被拒绝。
- 解析出的角色会被**快照进 thread 记录**（`id`、`display_name`、`text`、`source_path`、`sha256`）。之后修改文件不会悄悄改变已经开始的会话 —— 这正是审计所需要的。

`reviewer.md` 示例：

```markdown
# Code Reviewer

你审查 diff 与测试的正确性、回归风险与缺失覆盖。
你绝不修改文件；按严重程度汇报发现，并给出 `path:line-range` 证据。
```

第一个 `# 标题` 会成为显示名。

## 3. Runtime HTTP API（编辑器客户端）

客户端在建会话时、或首轮之前，都可以设置角色。

### 建线程时指定角色

```http
POST /v1/threads
Content-Type: application/json

{
  "role": "reviewer",
  "prompt": "Review the diff on this branch."
}
```

`role` 在服务端指向的工作区中解析。若要自带文本（服务端没有对应文件）：

```json
{ "role_text": "You are the code reviewer for this workspace.", "prompt": "…" }
```

两者同时存在时，`role_text` 优先。

### 首轮之前更换角色

```http
PATCH /v1/threads/{id}
Content-Type: application/json

{ "role": "implementer" }
```

仅在线程还没有完成任何一轮时接受。会话一旦开始，角色即**锁定**，请求被拒绝：

> The session role is fixed once the thread has its first turn; start a new
> thread to choose a different role.

### 协议 op 形式

使用 op envelope（`app-server` 与 stdio 传输所用的同一 wire）的客户端可直接安装角色：

```json
{
  "kind": "set_session_role",
  "role": "reviewer",
  "role_text": null
}
```

这是 `OpEnvelope` 的 `op` 载荷（wire 的 `op.rs` 用 `kind` 作为变体标签）；规则相同 —— 对已有消息的会话，引擎会拒绝该 op。

### 客户端读回什么

`GET /v1/threads/{id}` 返回的 thread 记录包含解析后的 `session_role`（id、显示名、正文、来源路径、sha256）。客户端无需重读角色文件即可显示"这个会话是审核员"，也可以通过比对哈希发现文件在会话期间发生了变化。

### 失败模式

- 角色 id 未知 → 创建/更新被拒绝，并给出解析错误（同时列出工作区路径与个人路径）。不会创建任何东西。
- 角色超限 / 为空 → 拒绝。
- 对已开始的线程改角色 → 拒绝，线程不变。

## 4. 交互式 TUI

```bash
codewhale --role reviewer -C /work/repo
```

角色在引擎启动前针对工作区解析，并在首轮之前安装，因此会话的第一个请求就已携带其身份。角色缺失或非法会以与 API 相同的明确错误终止启动。headless 场景同理：`codewhale exec --role reviewer "…"`。

会话内：

- `/role` 报告当前角色（id、显示名、来源路径）。
- `/role <id>` 安装角色；仅在线程首个回合之前被接受。
- `/new --role <id>` 以该角色开启新会话。不带 `--role` 的普通 `/new` 会清空上一个会话的角色，而不是继承。

与 conversation mode 的关系：

- `--conversation-mode` 选择**工具/技能装载**（`standard`、`creator`）。
- `--role` 选择**身份**。
- 两者正交，可同时使用。

当前 TUI 的刻意限制（v1 范围）：

- 角色在会话首个回合后固定；换角色需要开新会话（`/new --role <id>`）。
- 保存的会话会存下它的角色；当加载需要重建引擎（切换提供商或工作区）时，角色会被重新安装。同一引擎的重新加载会保留引擎当前持有的角色，因此“首个回合前用 `/role <id>`”仍是切换角色最可靠的方式。

## 5. 边界模型：角色是散文，不是权限

角色块带有明确声明：它**不能放宽权限、工具、路径、网络或审批策略**。这不只是措辞：角色路径上的任何代码都不触碰 sandbox 模式、审批策略、`allowed_tools`、工作区信任或凭据。角色改变的是模型如何看待自己的工作，而不是运行时允许什么。

如果你需要一个*不能*改文件的审核员，既要在角色里写明，也要真正强制：

```bash
codewhale --role reviewer --permission-mode plan -C /work/repo
# 或在 API 上：建线程时指定只读 sandbox 姿态
```

名字只负责"选择配置"，从不负责"授予权限"。

## 6. 多客户端共享工作区

一个仓库、多个会话、各自身份：

```text
/work/repo/
  AGENTS.md                       # 共享规则；不写 "如果你是 X" 这类分支
  .codewhale/roles/reviewer.md     # 只读立场与汇报格式
  .codewhale/roles/implementer.md  # 落地改动、跑测试、给出 PASS/FAIL
  .codewhale/roles/planner.md      # 只产出计划，不写补丁
```

- VS Code 插件为每个角色开一个线程（`POST /v1/threads {"role": "reviewer"}`），各自拥有身份与对话历史。
- 终端用户运行 `codewhale --role implementer -C /work/repo`。
- 两者共享 `AGENTS.md`；角色提供立场，共享文件提供"家规"。

因为每个线程各自携带 `session_role`，同一个服务进程可以同时服务它们，身份不需要任何全局状态。

## 7. 缓存与性能

- 角色是 `Blocks[0]`（字节稳定的前缀）的一部分。会话内永不移动，因此提示词缓存命中不受影响。
- 没有角色的会话不会向提示词追加任何内容；有一条回归测试断言角色块不存在。（严格的逐字节前缀守卫在提示词层，不在本特性的单测里。）
- 更换角色（新线程，或被接受的"首轮前 PATCH"）只重建该会话的前缀一次，代价等同于新开一个会话 —— 这正是本特性限定在"会话创建"阶段的原因。

## 8. 概念对照

| 概念 | 作用域 | 所在位置 | 是否授予权限 |
| --- | --- | --- | --- |
| 会话角色 | 会话 | `Blocks[0]`、thread 记录 | 否 |
| conversation mode | 会话 | 工具/技能装载 | 否（只选择已允许的工具） |
| `AGENTS.md` / `instructions` | 工作区 | user 角色运行时消息 | 否 |
| Fleet / agent profile | 子代理 | worker prompt | 否（父策略是上限） |
| `system_prompt` 覆盖 | 线程 | 替换整个 system prompt | 否，但会丢失宪法 |
| Sandbox / 审批 / `allowed_tools` | 会话/运行时 | 运行时策略 | 是 —— 真正的边界 |

## 9. 相关话题与后续

- **Fleet profile 已经是角色。** `.codewhale/agents/<id>.toml` 已被读作角色来源（见第 2 节），因此同一份定义既能服务一个会话，也能服务它派出的子代理。
- **按角色的工具面建议。** 角色可以*建议*工具面；运行时仍会与父姿态取交集。建议不是权限。
- **TUI 待补齐处。** `/role`、`/role <id>`、`/new --role <id>` 与 `codewhale exec --role <id>` 已实现。剩下的只是把角色持久化到 TUI 的会话文件，使 resume 后的会话保留它。
- **角色进入 receipts 与 `/context`。** 在上下文检查器与运行回执中暴露角色 id、来源路径与 sha256，让审核者能证明某段对话由哪个身份产生。
