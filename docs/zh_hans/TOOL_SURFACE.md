# 工具表面（tool surface）

> 英文原文：[TOOL_SURFACE.md](../TOOL_SURFACE.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-27。
> 2026-10-06 补齐本地解释器权限与后端限制；现有 MCP 有界发现段落已核对。

本文描述当前面向模型的工具（tool）契约。产生它的 v0.9.1 切换记录在
`docs/RUNTIME_SIMPLIFICATION_DESIGN.md` 中；工作区版本请从 `Cargo.toml` 读取，
不要从本文这一处读。注册表（registry）仍比首回合（turn）目录更大，
这样已保存的对话记录可以重放，不常见的能力也能按需加载。
模型对每种常见操作应当只学一个规范名称。

`[features]` 中的 `web_search` 开关默认开启。策略允许时，你可以使用 `Web` 和 `web.run`，
并在同一会话中用 `web.run` 打开搜索结果中的引用。

默认由 Rust 准备搜索查询并解析结果。要为受支持的提供商试用实验性的内置宿主，
请在 `[features]` 中保留 `web_search = true`，并设置 `web_search_host = true`。
引擎仍负责管理凭据、发送网络请求和处理审批。

宿主需要受支持的运行时，默认使用 Node.js（`^22.19 || >=24`）。
要使用 Bun 1.4.0 或更高版本，请在 `[extension_host]` 中设置 `runtime = "bun"`。
`extension_host` 和 `web_extract_host` 两个开关均可保持关闭。

实现来源：

- `crates/engine/src/core/engine/tool_catalog.rs` 掌管预加载（eager）与延迟（deferred）目录。
- `crates/engine/src/tools/registry.rs` 注册规范工具与隐藏别名。
- `crates/engine/src/tools/{file,file_tool,shell}.rs` 掌管小型前台原语的行为与 schema；
  其余原生工具仍可被搜索。
- `docs/RUNTIME_SIMPLIFICATION_DESIGN.md` 记录了 v0.9.1 切换及其回执（receipt）。

`speech` 工具可在标准 MiniMax 路由上合成音频。设置 `[features].speech_host = true`
可在内置宿主（bundled host）中完成其选项与格式准备；引擎负责发送请求并写入音频文件。

## 默认激活契约

新回合预加载十四个原生工具和一个发现工具。默认情况下，`tool_search` 按需加载
MCP、插件和原生工具的参数定义，加载后即可直接调用。在 `[features]` 中设置
`code_mode = true`，可让引擎从首次请求起就提供 `execute_tools`。
Plan 模式下的每次嵌套调用仍须通过只读检查。只读取证子智能体、工具清单未包含
`execute_tools` 的子智能体，以及权限范围受限的 worker 不会预加载该工具。
引擎根据本回合最终允许的工具清单决定预加载哪些工具。

1. `read`
2. `write`
3. `edit`
4. `list_dir`
5. `file_search`
6. `grep_files`
7. `bash`
8. `agent`
9. `todo_write`
10. `task_shell_wait`
11. `retrieve_tool_result`
12. `create_goal`
13. `present`
14. `load_skill`
15. `tool_search`（默认）或 `execute_tools`（代码模式）

这十四个原生名称就是 `crates/engine/src/core/engine/tool_catalog.rs` 里的
`DEFAULT_ACTIVE_NATIVE_TOOLS`，由
`default_active_contract_keeps_discovery_and_core_tools_eager` 固定住。
权限边界（authority boundary）可以在子智能体达到最大深度时移除 `agent`，
Plan 不向模型提供 shell 工具。`get_goal` 和 `update_goal`
在已有目标时按需激活。`task_shell_wait` 与 `retrieve_tool_result`
在 Standard 和 Full 表面上（该模式注册它们时）从一开始就预加载，因此首次命令转入后台或结果首次被截短时，
都不会在会话中途新增工具、挪动已缓存的工具前缀。Compact 表面默认延迟加载这两者。
首次请求以本回合指定的工具名单为准，`[tools].always_load` 和先前回合激活的工具都不能覆盖它。
若工具结果提供了已保存的证据，仍可按需激活 `retrieve_tool_result`，除非本回合明确禁止使用它。
仅凭路由大小不得改变这套核心词汇。
`workflow` 和 `context_archive_search` 在策略允许时仍可获得
（由程序调用、用 `tools.load` 加入 `workflow` 的 schema，或在提供 `tool_search` 的
表面上搜索）；它们不再是预加载名称。

直接 schema 刻意保持精简：

| 工具 | 输入 | 用途 |
|---|---|---|
| `read` | `path`、可选的 `offset`、`limit`、`max_bytes`、`pages` | 读取一个有界的文件窗口，并给出明确的续读或截断提示。 |
| `write` | `path`、`content` | 创建或替换文件。 |
| `edit` | `path`、`edits` | 针对同一份原始快照应用一处或多处无歧义的文本替换。 |
| `file_search` | `query`，以及可选的 `path`、`limit`、`extensions`、`exclude` | 按文件名、路径片段或 glob 查找文件，返回有界的排序结果。遵循忽略文件；`exclude` 会替换默认排除规则。 |
| `bash` | `command`，可选的 `timeout`、`description` 或 `skill_script` | 运行一条可取消的前台 shell 命令，并返回有界的尾部输出。 |
| `agent` | 被委派的任务以及可选的作用域/上下文控制项 | 启动或查看专注的子智能体任务。 |
| `grep_files` | `pattern`、可选的搜索控制项 | 在工作区文件中查找匹配内容。 |
| `todo_write` | `{content, status}` 条目的完整替换列表 | 为真正的多步工作保留可选的、由智能体自己维护的进度笔记。 |
| `create_goal` | 目标文本以及可选预算 | 提议一个持久目标（goal）和可选预算，用户确认后才会开始。 |
| `get_goal` | 无 | 读取当前生效的目标及其进度。 |
| `update_goal` | 终态状态 | 把目标标记为完成或受阻。 |
| `task_shell_wait` | `task_id`，以及可选的 `wait`、`timeout_ms`、`cancel`、`gate` | 轮询或停止一个后台 shell 任务。完成结果仍会作为运行时事件到达，因此只在需要提前输出、真正的依赖屏障或门禁证据时使用。 |
| `retrieve_tool_result` | `ref`、`context_lines?`、`end_line?`、`expected_sha256?`、`generation?`、`jsonpath?`、`length?`、`line_count?`、`lines?`、`max_bytes?`、`max_matches?`、`mode?`、`offset?`、`query?`、`start_line?` | 在严格的会话归属与有界范围内检查保留的工具证据。接受 artifact id、经过校验的会话相对路径，或具备归属证明的旧版 call/SHA 引用；无归属的旧全局证据会 fail closed。模式：metadata、summary、head、tail、lines、query、json、bytes。超过 2 KiB 的行会拆分为带编号的分段。json 会解析证据（包括 MCP 文本块内的 JSON 文本），并把 `jsonpath` 选择结果裁剪成不超过 max_bytes 的合法 JSON。bytes 返回有界 base64 切片，用于精确恢复文本或二进制内容。 |
| `present` | `files`、可选的 `note` | 把 1–32 个已有的工作区文件声明为最终交付物，并附只读的 SHA-256 交接回执；不复制也不移动任何内容。 |
| `load_skill` | 可选的 `name`、`query` | 加载命名技能的 `SKILL.md` 正文及配套文件列表；省略 `name` 或使用 `name="list"` 列出可调用技能，也可用 `query` 搜索名称与描述。 |
| `execute_tools` | `code` | 运行一个通过同一道门禁发现、加载并调用工具的 Python 程序（代码模式）。 |
| `tool_search` | `query`、可选的匹配控制项 | 发现策略允许的延迟工具，并把选中的 schema 加入本次对话的工具箱。仅在 `execute_tools` 未预加载时提供。 |

对于小写的 `read`，`max_bytes` 接受 64 到 2,097,152 之间的整数，可以缩小现有窗口。省略它或传入 `null` 时，
使用现有的 51,200 字节上限或操作者设置的 `[workshop] read_result_max_bytes`。该上限涵盖带行号的文本、换行符和截断标记，
不包含标题和续读提示。它适用于纯文本和从 PDF 提取的文本。内联图像使用现有的媒体限制。

续读时，使用提示中从 1 开始计数的 `offset`，它指向第一个被省略的行。如果窗口的第一行放不下，`read` 会显示该行带标记的
UTF-8 前缀，并从下一行继续。要查看同一行的更多内容，请在操作者的上限内增大 `max_bytes`。每行 2,000 个字符的现有限制仍然适用。

如果 `apply_patch` 找不到某个 hunk 或找到多处匹配，请用 `read` 检查报告的行，并用唯一的上下文重新生成补丁。
遇到 shell 工作目录错误时，请检查消息中的路径。对于明确指定的目录，直接更正即可。如果已保存会话的工作区不存在了，
请恢复它，或用 `/workspace <path>` 切换。

工具的名字在各模式中保持一致。Plan 的模型请求、工具搜索和 `execute_tools` 的发现接口隐藏 `bash` 等 shell
工具，执行时拒绝 shell 调用和文件修改。Work 仍会让这些调用通过审批（approval）、
沙箱（sandbox）、受信任路径、仓库保护规则（repository law）和托管策略等门禁。
Full Access（完全访问）会改变常规审批行为，但不会绕过硬性安全限制或仓库保护规则。

`tasks`、`Git`、`Run`、`Web`、`remember` 以及其他专门能力都是可搜索的，
而不是首回合的必备仪式。

### 查询此安装（`codewhale_info`）

`codewhale_info` 是延迟加载的只读工具，用于回答关于 Codewhale 本身的问题。它在每种模式下都可用，包括 Plan 和只读子智能体，其调用与其他工具调用一样会被记录。请用它替代读取 `config.toml` 或引擎源。

| `action` | 回答 |
|---|---|
| `overview` | 版本与构建、会话提供商、模型、模式与权限、选中的 Fleet、模型列表的来源与时间，以及计数。 |
| `providers` | 此构建知道的每个提供商、是否已配置、是否存在凭据以及在哪里找到。 |
| `models` | 合并模型列表中匹配 `query`、`provider` 或两者的行：确切的 `provider/model` id、名称、价格、上下文、输出上限、工具支持和本次会话是否可以路由到它。`served_by` 列出每个有匹配的提供商。使用 `limit`（默认 25，最多 100）和 `offset` 分页。 |
| `agent_routes` | `agent` 接受的会话路由、选中的 Fleet 路由、可用提供商、角色固定选择和已保存的 profile。 |
| `docs` | 某个主题的稳定文档链接，使用 `https://codewhale.net/` 链接；完整索引是 `https://codewhale.net/llms.txt`。 |

它绝不返回凭据值、base URL 或文件内容。`codewhale auth list` 和 `codewhale_info` 使用同一套凭据检查。“可路由”表示提供商已配置、存在凭据且路由可以解析。不会发送请求来证明密钥有效。未出现在模型列表中的自定义提供商会连同其已配置模型一起显示。

没有选中 Fleet 时，`agent` 接受会话模型，或此安装凭据存在且可路由的任何确切 `provider/model`；裸模型使用会话提供商，选择另一个有凭据的提供商可能在该提供商上启动付费工作。选中的 Fleet 保留其路由选择，已保存的 profile 和手动角色固定选择保持确切。

文档链接是整理好的稳定 URL；该工具不内置文档摘录或索引。完整已发布索引见 `https://codewhale.net/llms.txt`。

当尚未保存下载的模型列表时，首次查询会按与启动时相同的公开列表检查运行，受同样的[退出选项](CATALOG_REFRESH.md)控制，否则使用内置列表。

在 TUI 默认的（calm）shell 卡片上，Bash 描述是标题，按原文显示（仅去除终端转义序列、合并空白并限制长度），
命令则在其正下方单独占一行 `$`，在每种状态、每种宽度下都是如此，自动运行也不例外；
没有描述的卡片改以 `$` 命令作标题。带标签的卡片（`show_tool_details = true` 且
`calm_mode = false`）把命令保留在卡片头部，描述作为弱化的 `note:` 行。描述从不取代命令，
也不参与执行、精确审批键和 Auto-Review 输入。原始描述保留在记录的工具输入和导出中。
审批提示、`/jobs`、活动检查器、ACP 和其他运行时客户端仍然显示命令；这项改动不会在
这些界面上增加描述行。

## 本地代码执行

`code_execution`（Python）使用工作区任务门禁/测试
共用的权限感知启动器。常规调用保留会话策略。对被拒绝的精确调用申请更宽权限时，
提供 `sandbox_permissions`（`workspace-write` 或 `danger-full-access`）与非空
`justification`；Ask 模式需用户明确批准一次。获准策略只作用于该调用。

它从 stdin 读代码，返回 stdout / stderr / return_code，保留超时及进程树
清理。它不是持久 REPL；异常堆栈指向 stdin。`rlm` 背后的持久 Python 内核经由同一
启动器启动，因此受同样的生效策略约束。共享启动器的平台限制仍适用：没有可用的本地包装器时，workspace-write
无法强制执行，read-only 则被拒绝。外部 sandbox 会话必须使用自己的 shell 路径，
不能借此运行本地解释器。参见[沙箱限制](SANDBOX.md)。

## 延迟与动态工具

`Web` 是有条件的、延迟的。只有当生效的策略与运行时（runtime）后端允许时，
它才能被发现（在 `execute_tools` 程序中用 `tools.search`、按名称直接调用，或在未预加载 `execute_tools` 时用 `tool_search`）。只读子智能体仍保留其只读的搜索/抓取证据路径；
只读权限并不意味着“无法做研究”。

需要发送到第三方搜索服务的搜索遵循 `[search] third_party`（见[第三方搜索授权](CONFIGURATION.md#网页搜索提供商)）：为 `"ask"` 时，交互回合会先显示**第三方网页搜索**卡片；为 `"off"` 时，搜索直接返回一条简短的“网页搜索已关闭”结果，不联系该服务。抓取 URL 不属于搜索，不受这项设置限制。

可持久使用的 `github`、`automation` 和 `rlm` 动作族默认也是延迟的。
`rlm` 掌管一个持久本地 Python 会话（经由与 `code_execution` 相同的启动器运行，沙箱策略与包装器同样适用）的
`open`、`eval`、`configure` 和 `close` 动作。普通回复中的 ```` ```repl ```` 围栏只是文本，永远不会执行；
只有递归 `rlm` 回合才会执行其围栏代码，且仅当 `code_execution` 出现在该回合的工具表面上（Plan 模式下永远不会），
并且在会话审批姿态下通过了 `code_execution` 的审批之后。
受功能开关控制的原生工具，只有在实现与宿主依赖都可用时，
才可以加入激活或延迟目录。

MCP 工具是动态的。连接成功的服务器会从 `~/.codewhale/mcp.json` 注册
诸如 `mcp_<server>_<tool>` 这样的名称；失败或已禁用的服务器不得被呈现为可用。
除非用户在 `[tools].always_load` 中明确点名，MCP 与插件工具都是延迟的。

对于尚未启动的已配置服务器，面向 MCP 的搜索（`execute_tools` 程序中的 `tools.search` 或 `tools.list`，
或在未预加载 `execute_tools` 时使用 `tool_search`）先在当前回合的服务器与
工具权限范围内执行有界发现。连接后搜索服务器实际提供的模式，不会虚构
`mcp_*` 定义。在 `execute_tools` 内搜索只描述模式而不激活；直接搜索沿用现有的
激活缓存。每次对话软目标为 16 个名称与 32 KiB 新增工具 schema；当前回合或上一回合使用过的工具保持可用，固定工具的准入上限为软目标的两倍。无关的普通搜索不会启动可选服务器。CLI 的独立 MCP 检查命令
使用单独的连接池。

### 代码模式（`execute_tools`）

按 Python 函数体的写法编写程序，可以直接使用 `await` 和 `return`。
如果不确定工具或参数，先搜索工具，再查看它的参数说明。

```python
matches = await tools.search("prune_context")
return await tools.describe(["prune_context"]) if matches else []
```

报错行号从提交的程序第一行开始计算。多行字符串会保留原有的缩进，
传给文件工具的空格也会保留。写入前请先检查字符串的内容。

如果工具本身支持批量操作，优先使用该功能。当下一次调用依赖中间结果时，可以选用
`execute_tools` 运行一段 Python 程序，在其中组合调用原生、MCP 和插件工具。
程序可以用 `tools.list`、`tools.search` 和 `tools.describe` 查找工具，用
`tools.load` 加载参数定义，再用 `await tools.call(name, args)` 或
`await tools.<namespace>.<op>(args)` 调用工具。遇到意外状态、拒绝、无法确认调用
是否送达，或必须直接操作的步骤时，请停止这组调用。

- **一道门禁。** 在会话（session）回合中，每个嵌套调用都会被送回回合循环，
  并像直接调用一样被规划：拒绝/允许清单、准备工作
  （MCP 的 `readOnlyHint`/`destructiveHint`）、`tool_call_before` 钩子（hook）、
  ask 规则、Auto-Review、仓库保护规则，以及 Computer Use 的同意拒绝。
  MCP 调用走会话 MCP 池。批准程序本身不会授予任何权限，所以
  `execute_tools` 自身是自动批准的。如果程序运行期间权限姿态（posture）发生变化，
  它余下的嵌套调用会被拒绝（已批准的调用只有在姿态相同或更宽时才能存活，
  与直接调用一样），模型会在新姿态下重试它们。
- **审批会挂起程序。** 需要审批的嵌套调用会弹出常规审批卡片
  （名称为 `execute_tools program call: ...`），程序随即等待；允许则恢复它，
  拒绝只会让那个嵌套调用失败，成为程序可以捕获的异常。
  等待决定所花的时间不计入程序的运行截止时间，后者是本回合剩余的墙钟时间。
- **回执。** 结果会列出每个嵌套调用及其决定（`auto`、`approved`、`denied`、
  `refused`）和状态（`ok`、`failed`、`refused`、`in_flight`）。
  达到截止时间的程序仍会返回回执；`in_flight` 的调用已被取消，可能已部分运行。
  每个嵌套结果是 `{content, metadata, truncated}`；过大的结果保持这一形状，
  `truncated` 会标出原始大小以及存放完整输出的溢写文件。
- **发现而不重新固定。** 程序内的发现从不激活工具，因此请求的工具数组和会话固定的
  前缀都不会改变。`await tools.list()` 接受可选的关键字参数 `namespace` 和 `limit`，
  返回工具的名字、命名空间和摘要。默认 200 条，最多 500 条。被截断的列表还带有 `total` 和 `truncated: true`。
  `await tools.search(query)` 返回带签名的排序匹配，也接受这两个可选的关键字参数。
  `tools.describe(names)` 为每个名称补上完整描述；不存在的名称会作为 `missing` 条目返回，
  并附带 `suggestions`。标有 `direct_only` 的条目存在，但不能在程序内调用。
- **显式加载。** `tools.load(names)`（1 到 8 个名称）是唯一会改变请求的嵌套调用：
  它通过对话工具箱缓存把延迟 schema（通常是 `direct_only` 工具的）加入下一步，
  并声明一次 `tool_surface` 变更。它会说明哪些名称已加载、哪些本已可用、哪些不可用
  （未知、被拒绝或不在允许清单中）以及原因。发现调用和被拒绝的调用从不加载任何东西。
- **命名空间调用。** `tools.<namespace>.<op>(args)` 由宿主一次性解析为当前目录中的
  唯一一个工具，随后经过与 `tools.call` 相同的门禁。没有对应工具或对应多个工具的写法
  会报错，且不会运行任何调用。
- **保持直接：** `agent`、`workflow`、`rlm`、`request_user_input`、`show_data`、
  `present`、`request_plugin_install`、解释器、嵌套的
  `execute_tools`、交互式 shell、沙箱（sandbox）升级、Computer Use
  同意与脚本，以及 MCP 登录（`mcp_<server>_authenticate`）。对延迟的这类工具，
  拒绝信息会指向 `tools.load`。

默认设置为 `[features]` 下的 `code_mode = false`。此时 `tool_search` 可以按需加载
`execute_tools`。直接调用 MCP 工具会保留文本、图像、结构化内容、交互式审批和会话状态。
如需图片，建议直接调用。使用 `execute_tools` 时，请返回一次调用的完整结果，
例如 `return await tools.call(name, args)`，或在筛选文本时保留该次调用的 `image_ref`。
程序内仅保留最近四次带图片的结果。引用已过期或同时返回多张不同图片时，系统会提示省略图片。
纯文本模型可以使用浏览器快照或辅助功能信息。切换提供商、模型或登录账号后，请重新截图。
文本和 JSON 仍遵循相同的大小限制和回执规则。开启代码模式后，首个请求会提供
`execute_tools` 并省略 `tool_search`。会话内的设置保持不变，提示词前缀也保持稳定。

在根会话中，直接调用和 Python 程序都可以用 `prune_context` 检查较早的消息。Plan 模式只允许检查。在允许更改的模式中，
每个工具批次请把所有编辑合并到一次 `apply` 调用。编辑后消息编号可能改变，因此下一批编辑之前请重新检查。当前回合始终受到保护，
包括运行期间发送的后续指令。

子智能体按相同条件获得
`execute_tools`，除非其角色仅限只读证据工具，或显式工具列表未包含它。
在没有引擎回合时（直接的单元调用），程序保持保守配置：只读、仅自动批准的原生调用，不使用 MCP。

### 对话工具箱缓存

一次成功的搜索激活会按名称记入当前对话。软目标是十六个延迟名称和 32 KiB 的新增
实际传输 schema；字节数通过生产路由的转换之后，相对于预加载工具基线计算。
适配器无法测量时，字节数保持未知，不使用内部 `Tool` 序列化替代。
需要腾出空间时，先淘汰 MCP 工具再淘汰第一方工具，在各自组内先淘汰从未被调用过的工具（最早激活的先淘汰），
再淘汰最久未被调用的工具；在当前回合或上一回合被调用过、或被搜索激活的工具永远不会被淘汰，因此后一次搜索不会淘汰前一次搜索的结果。
如果这类工具已经占满缓存，搜索仍会越过软目标激活其新匹配，直到软目标两倍的硬上限；
超过硬上限后只激活最佳匹配，其余匹配暂不加载。
等这些工具不再被使用后，之后的某次激活会把缓存恢复到软目标以内。
一次搜索自身的匹配永远不会超过软目标；即使缓存为空，超出部分也会暂不加载。每个条目在再次对外告知之前，
都会对照当前目录与策略重新校验。会话同步会清空它。
缓存无法让已移除、已被拒绝或刚刚变为预加载的工具复活。

如果某次搜索的激活把之前激活的工具挤出了缓存，这次搜索的结果会在
`evicted_tool_references` 中列出它，告诉模型该工具已不可调用，而不是让它在下一次请求里
悄悄消失。暂不加载的匹配列在 `unavailable_tool_references` 中。两者都带有
`tool_search_input`：一条只匹配该名称的精确正则查询，用它调用 `tool_search` 即可重新加载；
`tools.load` 的结果则改为指向 `tools.load`。
只列出真正离开激活集合的工具；刚刚变为预加载的工具仍可调用，不会列出。
每次搜索还在 `toolbox` 中返回当前 `active_deferred_tools` 快照和传输字节数。
新激活明确取代同一名称更早的移除或不可用通知。
其他已声明的工具箱改变，包括重新校验和直接首次激活，会在下一次模型请求前
追加当前延迟工具箱快照。它取代旧的可用性通知，不改写先前历史。

每个子智能体都有自己的、经策略过滤的延迟目录，一个发现表面（授权允许时是
`execute_tools`，否则是 `tool_search`，除非其工具范围为空），以及有界的激活缓存。分叉出来的消息和指令仍留在上下文（context）中，
但子智能体的缓存从空开始，并在本地发现工具；分叉的上下文和缓存都不能变成发现白名单。
子智能体仍能搜索其自身权限所允许的每一个工具，包括只读研究角色使用的 Web 搜索/抓取。

## 检查模型客户端请求里的工具载荷

在模型回合之后运行 `/tools`，检查最近一次准备好的模型客户端请求中那个确切的
工具字段的有界投影。`/tools json` 以有界的机器可读 JSON 输出同样的证据。
两种格式都在分页器中打开；它们不会被复制进对话记录。`/tool-studio`
仍是人类命令的兼容别名；它不是模型工具。

快照把“工具字段缺失”与“存在但为空数组”区分开来。只有当测量值落在
1 MiB 的检查上限之内时，它才会报告模型客户端工具 JSON 的确切字节数和
SHA-256 摘要；更大的载荷保持不可用。提供商（provider）适配器在构建
提供商专属的实际传输请求体时，可能会转换、净化或省略这些字段，因此 `/tools`
会把提供商投递和实际传输的载荷标记为不可用。[CACHE.md](CACHE.md) 中的独立请求回执
会测量生产传输 schema，并关联提供商报告的用量。捕获与渲染都是有界的：保留的 schema、
描述、调用方列表、目录行、回合 ID 和载荷测量，都带有明确的截断、省略或不可用回执。
快照只在当前会话期间留在内存里，并在每次准备好请求时被替换。

提供商、模型、审批、注册表来源和运行时能力元数据都不是请求工具 schema 里的字段。
因此 `/tools` 会把它们报告为不可用，而不是去关联可变状态或推断取值。
这些事实请使用单独的路由与权限回执。

## 模式与权限姿态

模式与权限姿态是彼此独立的控制项：

- **Plan** 隐藏 shell 工具，并拒绝 shell 执行和文件改动。
- **Work** 是常规的交互式执行。
- **Ask**、**Auto-Review** 和 **Full Access** 控制在具备行动能力的模式内的审批行为。
  它们绝不会把 Plan 放宽为写入或 shell 访问。

完整的模式与姿态契约见 `docs/MODES.md`。

## 兼容名称

面向模型的契约是上面的小写核心。已退役的 `File` 和 `Bash` 隐藏动作处理程序
不再注册：历史渲染、保留名称保护以及已保存的策略/拒绝规则仍然识别它们，但实时
调用 `File` 会作为未知工具失败，实时调用 `Bash` 会按大小写不敏感解析为 `bash`
（并拒绝旧版 `action`、`persist`、`tty` 或 `interact` 参数）。

协议客户端（MCP 服务器、插件工作区代理和插件 `core/call`）仍可直接调用隐藏的
单操作文件名称 `read_file`、`write_file` 和 `edit_file`。这些名称绝不会进入新的
模型目录或发现结果。未知或已退役的名称仍会失败关闭（fail closed），
而不是去猜一个目的地。

`tts`、`terminal/*`、`agents/*`，以及 `todo_write` 的 `work_update`、`TodoWrite`、`todo`、
`checklist_write`、`checklist_update` 拼写都未注册。没有任何路径会重新执行已保存的工具调用，
所以这些名称只保留其显示映射、策略别名行（已保存的 `terminal/*` 拒绝规则仍匹配 `terminal_run`）
以及在 `RESERVED_TOOL_NAMES` 中的位置。实时调用其中任何一个都会得到未知工具错误。

`Git`、`Run`、`Web` 这类专门的原生族不是小写核心的别名。它们仍是真实的、
经策略过滤的延迟工具，可在 `execute_tools` 程序中调用，或按需加载（`tools.load`、按名称直接调用，或在未预加载 `execute_tools` 的表面上使用 `tool_search`）。

## 长时间运行的工作

`shell_tool` 功能提供 `bash` 工具。经批准的本地前台命令可以通过 `skill_script` 记录技能配套脚本的启动。支持的解释器和路径要求见[技能指南](SKILLS.md)。

`bash` 只运行一条可取消的前台命令。它不携带 background、TTY、wait、interact
或 cancel 动作字段。有状态的进程与终端控制保持在 shell schema 之外：
`task_shell_wait` 对 `bash` 启动的后台任务预加载，交互式终端控制在需要之前保持延迟；
这些控制不会扩大首回合的 shell schema。

当工作本身需要可持久化的生命周期、结构化门禁、产物、可重放时间线或稳定的
任务 id 时，请使用 `tasks`。大型工具结果应当留在有界的句柄或产物之后，
而不是整份复制进父级对话记录。

## 并行扇出

智能体（子智能体）容量的唯一事实来源是 `crates/runtime/src/config/subagent_limits.rs`：

- 默认配置并发数：**64**；
- 最大配置并发数：**128**；
- 允许的运行中加排队工作上限：**1024**。

这些是容量上限，而不是“把每个可用名额都派出去”的建议。管理者应当使用
最小可用的扇出规模，为扇入保留单一所有者，并在报告合并完成之前核实
worker 的回执。

RLM 的子查询批处理属于另一种更便宜的成本类别。它的 `sub_query_batch`
辅助函数在活跃的 `rlm` 会话内接受 1–16 个一次性子级；它不能替代携带工具的
`agent` worker。

## 人类检查：`/tools`（`/tool-studio`）

`/tools` 渲染针对某个 `(turn, step)` 准备好的请求中工具字段的
**只读、有界的人类投影**。它不是第二个注册表，也不是执行表面。

**接缝。** 快照在 `MessageRequest` 构造完成后立即于
`crates/engine/src/core/engine/turn_loop.rs` 中、基于 `request.tools` 构建——
也就是交给模型客户端的同一个值。引擎在 `engine.rs` 中一次性解析周边的每回合数据
（`ToolSurfaceContext`：扁平化的注册表事实、MCP 池自己的服务器归属、
引擎注入的目录名称，以及已解析模型客户端的回执），并以纯数据传入，
因此每步的接缝绝不会重新锁定 MCP 池或持有工具对象。

**回合与步骤身份。** 一个回合的不同步骤之间工具集可能不同，所以每个快照都带上
回合 id 和步骤的标记，每个接缝各自输出自己的快照。TUI 只保留最新的那个
（`SessionState.last_tool_request_snapshot`）。在第一个接缝之前没有快照，
`/tools` 会直说这一点，而不是在 UI 里重建一个注册表。

两类事实被分开保留：

- **传输事实**来自准备好的请求：名称、描述、schema、`defer_loading` / `strict` /
  `allowed_callers` / `cache_control`、字节统计，以及目录摘要。
- **表面事实**来自 `ToolSurfaceContext`：来源（`builtin` / `plugin` / `mcp` /
  `synthetic` / `unknown`）、MCP 服务器身份、声明的能力、声明的审批要求，
  以及模型可见性。

契约：

- **一个摘要。** `active_tool_catalog_sha256`
  （`crates/engine/src/core/engine/preview.rs`）是激活工具目录哈希的唯一定义。
  请求清单把它发布为 `ToolSurfaceFacts::active_tool_catalog_sha256`，
  而 `/tools` 对同一个准备好的请求报告相同的值；两个表面都不自己留一份哈希。
- **什么都不猜。** 只有当真实的池把那个确切的模型工具归属出来时，
  才显示 MCP 服务器身份。`McpPool::mcp_model_tool_name` 是模型目录与人类归属
  共享的唯一定义，而一个有歧义的名称（两个服务器在一个模型名称上撞车）
  会解析为没有服务器。合成来源来自 `default_synthetic_catalog_tool_names`，
  它会对照引擎自己的 `is_synthetic_catalog_tool` 谓词做断言。
  没有注册表条目的已传输工具会报告 `capabilities: unknown`，绝不用“none”。
- **提供商可用性跟随已解析的客户端。** 它来自
  `Engine::tool_surface_provider_receipt`，绝不来自“存在一个工具注册表”。
  没有客户端时，即使注册表是满的，回执也是 `unavailable`。
- **“未知”会收缩，但不会消失。** `unavailable_for_this_request` 始终包含
  `provider_wire_payload`：这条路径上没有任何东西观察到提供商适配器最终传输了什么。
  在没有已解析客户端时，它还会包含 `provider` 和 `model`；在没有捕获到表面上下文时，
  还会包含 `provenance` / `capabilities` / `approval`。
- **缺失与空保持区分。** 没有工具字段的请求，不等于工具数组为空的请求；
  未解析的字段是带原因的 `unknown`，而不是某个默认值。
- **有界。** 渲染受工具数量（32）、名称、描述、schema 字节数、允许调用方数量
  以及载荷测量上限的约束，每一项都有明确的截断或省略回执。这个请求*不*携带的
  已注册工具，会以有界名称列表加确切数量的形式报告，而不是把投影展开。
- **惰性。** 快照放在对话记录旁边，绝不放进 `session.messages`，因此它无法进入
  模型请求，也不会扰动提供商的提示前缀缓存。它从不执行工具，从不读取凭据，
  从不重排目录，也从不被注册为模型可调用的工具。
- **绝不声称已投递。** 捕获发生在连接建立之前，所以 `delivery_status`
  保持为 `unknown`。

## 发布验证

不要从处理函数名称推断公开表面。请在确切的候选 SHA 上核实模型目录与别名可见性：

```bash
python3 scripts/measure-runtime-contract.py
cargo test -p codewhale-tui --lib --locked core::engine::tests::default_active_contract_keeps_discovery_and_core_tools_eager -- --exact
cargo test -p codewhale-tui --lib --locked tools::file_tool::tests::primitive_schemas_are_separate_and_small_contract_shaped -- --exact
cargo test -p codewhale-tui --lib --locked tools::shell::tests::lowercase_bash_schema_is_small_contract -- --exact
cargo test --locked -p codewhale-tui --lib core::engine::tests::print_mode_tool_catalog_metrics -- --ignored --exact --nocapture
```

在相信一次绿色运行之前，先把测试名称与源代码核对：当一个过滤器没有匹配到
任何东西时，`cargo test` 会以“0 passed; N filtered out”退出并返回 0，
所以拼错的过滤器与通过是难以区分的。上面每条 `--exact` 命令都必须报告
`1 passed`（被忽略的指标测试报告 `1 passed` 只是因为 `--ignored` 选中了它）；
`0 passed` 意味着过滤器没匹配到任何东西，检查根本没跑。

不依赖提供商的回执必须报告上面列出的十三个默认激活名称。另一份仓库范围的
工具计数可能包含延迟、动态、受功能开关控制以及仅为兼容而存在的注册；
它不是放进首回合模型目录的工具数量。
