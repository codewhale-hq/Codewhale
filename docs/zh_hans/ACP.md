# 在编辑器中使用 Codewhale

> 英文原文：[ACP.md](../ACP.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

`codewhale serve --acp` 将 Codewhale 作为智能体运行，供支持 [Agent Client Protocol](https://agentclientprotocol.com)（ACP）的编辑器（例如 Zed）调用。编辑器会启动该命令，并通过标准输入和输出与其通信，不会打开网络端口。你在编辑器中发起的对话就是普通的 Codewhale 对话：它们保存在同一个存储中，你也可以在终端中恢复这些对话。

如果使用 VS Code，请改用 [Codewhale 扩展](../../extensions/vscode/README.md)。它通过 HTTP 连接到本地运行时 API，而不是使用 ACP。

## 配置步骤

1. 先在终端中安装 Codewhale 并连接模型（参见[安装指南](./INSTALL.md)、[提供商](./PROVIDERS.md)）。编辑器会复用相同的配置和凭据。
2. 在编辑器中将 Codewhale 添加为自定义智能体。以 Zed 为例，在 `settings.json` 中添加：

   ```json
   {
     "agent_servers": {
       "Codewhale": {
         "type": "custom",
         "command": "codewhale",
         "args": ["serve", "--acp"]
       }
     }
   }
   ```

   这条配置的具体结构由编辑器决定，且可能随编辑器版本变化；如果配置项被拒绝，请查阅该编辑器的 ACP 文档。Codewhale 所需的只是命令 `codewhale` 及其参数 `serve --acp`。
3. 打开编辑器的智能体面板，开始与 Codewhale 对话。

如果编辑器找不到 `codewhale`，请填写 `command -v codewhale` 输出的完整路径。

## 支持的功能

- 发起对话、列出已保存的对话以及加载对话。加载时会重放已保存的用户文本、智能体文本，以及每次工具调用及其最终状态。
- 发送提示词并取消执行。
- 在编辑器的模型选择器中，选择已配置的提供商和模型。
- 在 `Work` 和 `Plan` 之间切换。`Plan` 为只读模式。
- 当 Codewhale 请求审批时，批准或拒绝工具调用。

智能体可以读取和搜索文件、使用 Git、应用补丁。当编辑器提供终端，且你在用户配置中设置 `allow_shell = true` 时，它也能运行前台 shell 命令。仅开启 Full Access 不会启用 shell。

智能体还可以使用已审核的插件工具，以及你在 Codewhale 中配置的 MCP 服务器。

## 选择模型

等当前对话空闲后，打开模型选择器。如果配置了多个提供商，模型旁边会显示提供商名称。例如，`llama-swap · org/model` 表示通过你的 `llama-swap` 端点使用该模型。切换提供商只影响当前对话。发送下一条提示词时，之前的消息和工具结果也可能发给新提供商。如果不想带上这些历史记录，请新建对话。

选择器会列出 Codewhale 已知的模型。如果自定义端点还没有缓存的模型列表，请在[提供商配置](./CONFIGURATION.md)中设置 `model`。对于接受原始模型 ID 的端点，Codewhale 也会读取该提供商的 `model_context_windows` 表中的模型 ID。即使模型已列出，仍可能需要登录或开通访问权限。

ACP 客户端应使用[会话配置](https://agentclientprotocol.com/protocol/v1/session-config-options)中 ID 为 `model` 的配置项。将所选项的 `value` 原样传给 `session/set_config_option`，并用返回的选项更新选择器。

## 权限

权限由你的 Codewhale 配置和启动命令决定。编辑器能看到当前权限，但无法放宽。

| 你的需求 | 操作方式 |
| --- | --- |
| 改动前询问（默认） | 无需额外设置。配置为 Accept Edits 时，在此处同样按 Ask 处理。 |
| Auto-Review | 在 Codewhale 配置中开启；参见 [Auto-Review](./AUTO_REVIEW.md)。 |
| Full Access | 使用 `codewhale serve --acp --full-access` 启动，或在配置中设置 `yolo = true`。 |
| 只读 | 设置 `sandbox_mode = "read-only"`；此时仅提供 `Plan` 模式。 |

每次批准仅对当次调用生效，编辑器无法授予记住的权限。即使在 Full Access 下，`Plan` 仍保持只读。你的类型化权限规则和仓库保护规则与在终端中一样生效。参见[模式与权限](./MODES.md)和[授权顺序](./AUTHORIZATION_ORDER.md)。

ACP 在执行工具之前，会运行工作区已启用的前台 [`tool_call_before` 钩子](./HOOKS.md)。即使处于 Full Access，钩子一拒绝就会终止该调用。项目钩子仍需信任与批准。在 ACP 回合中，后台钩子、shell 环境钩子和补全脚本都保持关闭。

启动时，Codewhale 会向标准错误输出一行日志，写明它将使用的权限和沙箱模式。当启动命令的行为与预期不符时，请在编辑器的智能体日志中查看该行信息。

此传输方式不支持 `approval_policy = "never"`；使用该配置时命令会拒绝启动。

## 限制

- 由编辑器提供的 MCP 服务器会被拒绝。请改为在 Codewhale 中配置 MCP 服务器（参见 [MCP](./MCP.md)）。
- 此传输方式没有工具搜索功能，因此每个已连接的 MCP 工具都会随每次请求一并发送，且标记为 `lazy = true` 的服务器永远不会启动。过大的 MCP 工具集合会在每个回合消耗大量 token，并可能超出提供商的工具数量上限。
- 后台 shell 任务、解释器和子智能体无法在编辑器中使用。
- 单条提示词最多运行 50 个模型步骤；如果你配置了更低的上限，则以你的配置为准。提示词结束后，目标不会自行继续执行。
- 加载已保存的对话时，不会重放推理过程和图片。编辑器中展示的文本可能会被缩短，但保存的历史记录是完整的。

## 当 Codewhale 已在运行时

如果桌面应用或 `codewhale serve --http` 已经持有对话存储，`serve --acp` 会附着到该实例上，编辑器也使用同一个存储。如果该持有者退出，编辑器的 Codewhale 进程会报错退出并指明原因；重新启动该实例后再开始新的对话即可。如果另一个 ACP 服务器已经持有该存储，第二个 `codewhale serve --acp` 会拒绝启动。

## 参考

关于协议层的行为（方法、帧大小限制、错误码、重放与取消），请参阅 [运行时 API：ACP stdio 适配器](./RUNTIME_API.md#acp-stdio-适配器codewhale-serve---acp)。
