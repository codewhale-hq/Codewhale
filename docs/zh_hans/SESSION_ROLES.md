# 会话角色

> 英文原文：[SESSION_ROLES.md](../SESSION_ROLES.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

**会话角色（session role）**只回答一个问题：*在这个对话里，我是谁？*它不是下一项任务，那是你的请求；也不是一组工具，那由运行时策略决定。你在对话开始时选择“代码审查者”或“实施者”等角色，它在该对话的整个生命周期内保持不变。

## 角色如何传给模型

角色与工作区指令的下发方式相同：在第一次请求之前，以一条写入记录的 user 角色消息下发。它从不被放入固定的系统提示词，因此选择角色不会改变提供商缓存的提示词前缀。

这条消息说明角色是谁、文本来自哪里，例如 `roles/reviewer.md`，不会给出你电脑上的完整路径。它还会说明自己不会覆盖 system、developer 或用户的直接指令。它属于对话历史，因此保存的会话能准确显示模型看到的内容。如果压缩移除了这条消息，下一次请求会重新记录它。

没有角色的对话不会记录任何内容。

## 角色从哪里来

Codewhale 使用第一个存在的来源：

1. `<workspace>/.codewhale/roles/<id>.md`：项目角色。
2. `<workspace>/.codewhale/agents/<id>.toml`：项目智能体配置。使用 `--no-project-config` 启动时会跳过此来源。子智能体和 Fleet 只有在你信任文件夹之后才会使用其中的智能体配置；角色则不同，可以从你尚未信任的文件夹中读取。
3. `$CODEWHALE_HOME/roles/<id>.md`：个人角色。
4. `$CODEWHALE_HOME/agents/<id>.toml`：个人智能体配置。

对于智能体配置，Codewhale 只读取 `display_name`（或 `name`）以及 `instructions.text`（或 `persona`）中的文本，忽略其中的模型、工具和权限字段。Runtime API 客户端也可以用 `role_text` 直接发送文本，无需文件。

规则：

- 角色 id 最长 64 个字符，只能使用 `A-Z a-z 0-9 . _ -`，必须以字母或数字开头，且不能包含 `..`。
- 角色文本上限为 4,096 字节，智能体配置文件上限为 64 KiB。超出上限会被拒绝，绝不截断。空文本同样会被拒绝。
- 项目角色必须是工作区内的普通文件。任何一级路径是链接都会被拒绝，因此仓库无法让角色指向其他位置的文件。个人角色文件可以是链接。
- 项目角色无论来自哪一种项目来源，都与 `AGENTS.md` 一样属于仓库内容。无论你是否信任该工作区，它都可以加载，但只有在你指定它时才会加载；id 相同时，它优先于个人角色。`/role` 会显示实际使用的文件。
- 文件存在但无法读取或解析时会被拒绝，Codewhale 不会改用下一个来源。
- 解析后的角色随对话一起保存。之后修改文件不会改变已经使用该角色的对话。

```markdown
# Code Reviewer

你审查 diff 与测试的正确性、回归风险和缺失的覆盖。
你绝不修改文件；按严重程度汇报发现，并给出 `path:line-range` 证据。
```

第一个 `# 标题` 会成为显示名称。

## 在终端中使用

```bash
codewhale --role reviewer -C /work/repo
```

Codewhale 在界面打开之前解析角色。角色不存在或无效时，启动会停止并说明原因。`codewhale exec --role reviewer "…"` 的行为相同。`--role` 只用于新对话：它不能与 `--resume`、`--continue` 或 `--agent` 同时使用，并会跳过自动恢复。

在对话中：

- `/role` 显示当前角色及其来源文件。
- `/role <id>` 在第一条消息之前设置角色。
- `/new --role <id>` 以该角色开始新对话。不带 `--role` 的 `/new` 开始的对话没有角色。

恢复、分叉对话，切换工作区或提供商，清空历史，或通过 Runtime API 打开时，保存的对话都会保留角色。导入的对话开始时没有角色，但历史中已有的角色文本会保留，模型仍能读到。`--role` 与 `--conversation-mode` 互不影响：模式选择工具和技能，角色描述工作职责。

## 在 Runtime API 中使用

创建线程时设置角色：

```http
POST /v1/threads
Content-Type: application/json

{ "role": "reviewer" }
```

或直接发送文本：

```json
{ "role_text": "You are the code reviewer for this workspace." }
```

两者同时存在时以 `role_text` 为准，此时 `role` 提供 id。若要在第一个回合之前更换角色，请把相同字段发送到 `PATCH /v1/threads/{id}`。空的 `role` 会清除角色。如果同一请求还修改了 `workspace`，则在新的工作区中解析角色。

`GET /v1/threads/{id}` 返回已保存的 `session_role`，包括 id、显示名称、文本、来源路径和 SHA-256。客户端可以用哈希与文件比对，判断文件之后是否改动过。

`GET /v1/roles` 列出工作区与 `$CODEWHALE_HOME` 能解析的全部角色，带有 `scope`（`workspace` 或 `personal`）与 `kind`（`role` 或 `agent_profile`）；`GET /v1/roles/{id}` 按 id 解析单个角色。无法使用的文件会记入列表的 `warnings`，不会让整个列表失败。`PUT /v1/roles/{id}`（`{ "text": "...", "scope": "workspace" | "personal" }`）创建或替换该 Markdown 角色文件，`DELETE /v1/roles/{id}?scope=…` 删除它；两者都沿用读取时的 id、大小与链接规则。

以下情况会拒绝请求，且不做任何更改：角色 id 未知、文本为空或过大、线程已有回合，或线程运行的是[其他智能体](./OTHER_AGENTS.md)（它使用自己的指令）。

## 角色是指引，不是权限

角色的处理过程不会读取或更改沙箱、审批策略、工具列表、工作区信任、网络策略或凭据。如果审查者不得修改文件，请在角色中写明，并同时强制执行：

```bash
codewhale --role reviewer --permission-mode plan -C /work/repo
```

## 一个仓库，多个角色

```text
/work/repo/
  AGENTS.md                        # 共享规则
  .codewhale/roles/reviewer.md     # 只读立场与汇报格式
  .codewhale/roles/implementer.md  # 修改代码、运行测试、汇报结果
```

编辑器可以为每个角色打开一个线程，同时有人在终端中运行 `codewhale --role implementer`。所有对话都遵循 `AGENTS.md`，并各自拥有自己的角色和历史。
