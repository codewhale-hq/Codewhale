# 创作者模式

> 英文原文：[CREATOR_MODE.md](../CREATOR_MODE.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

创作者模式（Creator mode）是一种用来构建和测试插件的对话模式。创作者模式对话一启动就加载插件工具和插件编写技能，
因此你可以直接描述想要的插件，让 Codewhale 编写、安装到当前项目并马上试用。

日常模式称为标准模式（Standard）。每段对话只能是其中一种，发送第一条消息后就不能再改。

如果要手写插件，请先读[编写你的第一个插件](./PLUGIN_AUTHORING.md)。插件里可以包含哪些内容，见[插件](./PLUGINS.md)。

## 开始之前

- 创作者模式需要插件运行时：Node.js 或 Bun。缺少运行时，该模式会显示为不可用，并说明原因。
- `plugin_creator` 功能处于 beta 阶段，默认开启。在 `[features]` 下设置 `plugin_creator = false` 可关闭该模式；详见[配置](./CONFIGURATION.md)。
- 如果会话把另一个智能体当作执行器，就会沿用那个智能体自己的工具和指令，因此对话模式在那里不可用。

## 开启创作者模式对话

| 场景 | 方式 |
| --- | --- |
| 新对话 | `/new creator`（仍可与 `--force` 组合使用） |
| 空白对话 | `/mode creator`，或在 `/mode` 选择器的第一组里选择创作者模式 |
| 命令行（shell） | `codewhale --conversation-mode creator`，`codewhale exec` 同样适用 |

发送第一条消息后，模式就锁定了：选择器会把该组显示为已锁定，`/mode creator` 会被拒绝，并提示你开启新对话。
只执行 `/new` 会开启标准模式对话。

恢复会话、`/load`、`/fork` 和 `/clear` 都会保留对话已保存的模式。模式不是标准模式时，页脚会显示当前模式名称。
与 `--resume`、`--session-id` 或 `--continue` 一起使用时，`--conversation-mode` 必须与会话已保存的模式一致；
不一致时，进程会在任何模型调用之前以退出码 2 退出。

## 会加载哪些内容

创作者模式对话始终加载三个工具：`plugin_manager`、`cordis_inspect_list` 和 `cordis_inspect_query`，
外加创作者技能。标准模式对话不加载这些内容。

## 权限

对话模式绝不改变权限。创作者模式处在 Plan 里仍然是 Plan，每一次插件变更都要通过与其他操作相同的门禁。

在任何权限姿态下，只读的 `plugin_manager` 查询都不需要提示即可执行。

改动插件状态的调用（`install_bundle`、`remove_bundle`、`set_bundle`、`set_plugin`）先以只读方式准备，
运行前再由引擎设置门禁：

| 变更类型 | 决定方式 |
| --- | --- |
| 工作区内的本地变更 | 由会话的权限姿态决定：在 Ask 和 Accept Edits 中弹出审批卡片；在 [Auto-Review](./AUTO_REVIEW.md) 中由审核者和允许规则决定；在 Full Access 下直接运行。插件状态会记录这次变更是由智能体发起的。 |
| 项目之外的路径 | 由你在审批卡片上决定，Auto-Review 和 Full Access 下也一样。 |
| 远端插件规格（remote spec），或带有未解析 npm 依赖的本地插件包 | 由你决定。审批前不会拉取任何内容，安装后的插件包默认保持禁用和未受信任状态。 |
| 在禁用 shell 执行的情况下声明了 stdio MCP 连接器或钩子的插件包 | 由你决定。 |
| 由你亲自批准过的插件，或内置开关 | 由你决定。 |

以下情况一律拒绝改动插件状态的调用：Plan 下、`sandbox_mode = "read-only"` 时、用 `never` 权限时，
以及在后台运行、子智能体或 `execute_tools` 内部。

## 相关页面

- [模式与权限](./MODES.md)
- [插件包](./PLUGIN_BUNDLES.md)——审核、信任与启用
- [编写插件工具](./EXTENSIONS.md)——插件运行时说明
