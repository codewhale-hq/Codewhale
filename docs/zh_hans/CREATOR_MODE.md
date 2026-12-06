# 创作者模式

> 英文原文：[CREATOR_MODE.md](../CREATOR_MODE.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-06。

创作者模式（Creator mode）是一种用于构建和测试插件的对话模式。创作者模式对话在启动时即已加载插件工具和插件编写技能，因此你可以直接描述想要的插件，让 Codewhale 编写它、安装到当前项目中并立即试用。

日常模式称为标准模式（Standard）。每段对话只能二选一，且发送第一条消息后该选择即固定。

如需手动编写插件，请先阅读[编写你的第一个插件](./PLUGIN_AUTHORING.md)。关于插件可以包含哪些内容，请参阅[插件](./PLUGINS.md)。

## 开始之前

- 创作者模式需要插件运行时：Node.js 或 Bun。若缺少运行时，该模式会显示为不可用并说明原因。
- `plugin_creator` 功能处于 beta 阶段且默认开启。在 `[features]` 下设置 `plugin_creator = false` 可关闭该模式；详见[配置](./CONFIGURATION.md)。
- 如果会话使用另一个智能体作为执行器，该会话会沿用那个智能体自己的工具和指令，因此对话模式在那里不可用。

## 开启创作者模式对话

| 场景 | 方式 |
| --- | --- |
| 新对话 | `/new creator`（仍可配合 `--force` 使用） |
| 空白对话 | `/mode creator`，或在 `/mode` 选择器的第一组中选择创作者模式 |
| 命令行（shell） | `codewhale --conversation-mode creator`，同样适用于 `codewhale exec` |

发送第一条消息后，模式即锁定：选择器会将该组显示为已锁定，`/mode creator` 会被拒绝并提示开启新对话。单独执行 `/new` 会开启标准模式对话。

恢复会话、`/load`、`/fork` 和 `/clear` 都会保留对话已保存的模式。当模式不是标准模式时，页脚会显示当前模式名称。与 `--resume`、`--session-id` 或 `--continue` 一起使用时，`--conversation-mode` 必须与会话已保存的模式一致，否则进程会在任何模型调用之前以退出码 2 退出。

## 会加载哪些内容

创作者模式对话始终会加载三个工具——`plugin_manager`、`cordis_inspect_list` 和 `cordis_inspect_query`——以及创作者技能。标准模式对话不会加载这些内容。

## 权限

对话模式绝不会改变权限。处于 Plan 中的创作者模式仍然是 Plan，且每一次插件变更都会经过与其他操作相同的门控检查。

只读的 `plugin_manager` 查询在任意权限设置下都无需提示即可执行。

变更插件状态的调用（`install_bundle`、`remove_bundle`、`set_bundle`、`set_plugin`）会先以只读方式完成准备，并在运行前由引擎门控：

| 变更类型 | 决定方式 |
| --- | --- |
| 工作区内的本地变更 | 由会话的权限设置决定：在 Ask 和 Accept Edits 中弹出审批卡片；在 [Auto-Review](./AUTO_REVIEW.md) 中由审查器和允许规则决定；在 Full Access 下直接运行。插件状态会记录该变更是由智能体发起的。 |
| 项目之外的路径 | 由你在审批卡片上决定，即使在 Auto-Review 和 Full Access 下也是如此。 |
| 远端插件规格（remote spec），或带有未解析 npm 依赖的本地插件包 | 由你决定。审批前不会拉取任何内容，且安装后的插件包默认保持禁用和未受信任状态。 |
| 在禁用 shell 执行的情况下声明了 stdio MCP 连接器或钩子的插件包 | 由你决定。 |
| 由你亲自批准过的插件，或内置开关 | 由你决定。 |

变更类插件调用在 Plan、`sandbox_mode = "read-only"`、`never` 权限、后台运行、子智能体以及 `execute_tools` 内部都会被拒绝。

## 相关页面

- [模式与权限](./MODES.md)
- [插件包](./PLUGIN_BUNDLES.md)——审查、信任与启用
- [编写插件工具](./EXTENSIONS.md)——插件运行时说明
