# 编写插件工具或命令

> 英文原文：[EXTENSIONS.md](../EXTENSIONS.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

实验性的 TypeScript 插件宿主在共享的 Node 进程中运行已审查的插件代码，也可显式选择 Bun。
Rust 仍掌管会话、工具准入、审批和执行。插件目前贡献工具和斜杠命令；不能提供审批服务，
不能运行第二套 agent loop，也不能替换内置工具或命令。

## 快速开始

先看 [hello-extension](../examples/plugins/hello-extension/hello.mts) 及其
[plugin.json](../examples/plugins/hello-extension/plugin.json)。宿主测试原样执行这个示例。
它返回一句问候，不读文件，也不使用网络。

1. 在配置中显式设置 `[features] extension_host = true`，或用
   `codewhale --enable extension_host` 启动（开关放在任何子命令之前）。
2. 用 `/plugin install <本地目录>` 安装示例目录。
3. 运行 `/plugin validate hello-extension`，再运行 `/plugin show hello-extension`。
4. 运行 `/plugin enable hello-extension` 打开它的内容与能力审查。读完审查后，由你本人执行它给出的
   精确命令 `/plugin trust <token>`，然后启用插件。只信任不会执行代码。
5. 让 Codewhale 使用 `hello_greet`。该工具走普通的审批门禁。
6. 输入 `/hello-greet Codewhale`。命令在你输入时运行，答案带着来源 `extension:hello-extension`
   出现在对话记录里。
7. 在共享浏览器客户端打开 **Customize → Plugins → Hello Extension**。详情面板显示问候命令。
   它的[包清单](../examples/plugins/hello-extension/package.json)导出
   [client.js](../examples/plugins/hello-extension/client.js)；该文件用宿主提供的 React 注册
   `customize.plugins.detail`，不需要额外授权。

[mod-extension](../examples/plugins/mod-extension/README.md) 演示作用域 hook、提示词片段、保存计数、
结构化结果和清理。它是普通 ESM，不需要编译器，也不需要安装依赖。

编写插件的智能体应在安装和验证后就停下，把审查交给你本人。它有例外：只有当它运行在 Full Access 下、
插件是它自己写的、并且是从它项目内的文件夹安装的，它才可以用 `codewhale plugins trust` 和
`enable` 为该项目信任并启用插件。这些 shell 命令和其他命令一样经过会话审批：Ask 询问你本人，
Auto-Review 由审核者判断，Full Access 直接运行。

## 位置、安装与信任

用户插件包位于 `~/.codewhale/plugins/`，工作区插件包位于 `<workspace>/.codewhale/plugins/`。
新插件包使用 Agent Plugins v1.0.0 的 `plugin.json`。在 `extensions["net.codewhale"].native.path`
声明插件包内的一个普通 `.mjs`、`.js` 或 `.mts` 文件。宿主启用时，目录和其他后缀都通不过校验。
开关关闭时，Native 入口只列入清单，不执行。

插件可以用 `native.paths` 把代码拆成多个入口（最多 64 个，可单独使用，也可与 `path` 并列）。
入口按声明顺序激活，视为同一插件的多个 fiber：它们共用一个所有者，因此一次停用、一次审查变更
或一次崩溃会把它们一起撤下。每个入口都是独立模块，各有自己的 `apply`，工具和命令的名称必须在
所有入口之间唯一。某个入口激活失败（抛错、需要宿主未提供的服务，或注册被拒绝）时，只撤销该入口：
已激活的入口保持注册，后续入口仍会激活；只有没有任何入口激活成功时，整个插件才算失败。
同一个文件列出两次只算一个入口。

## 运行时

`[extension_host] runtime` 决定用什么运行宿主。默认是 Node。Bun 需要显式选择：它只在 macOS
完成了资格验证，并且只有在明确记录的一次切换之后才会成为默认。

```toml
[extension_host]
runtime = "node"   # 默认：只用 Node
# runtime = "bun"  # 只用 Bun；失败时不会回退到 Node
# runtime = "auto" # 找到并成功启动 Bun >= 1.4.0 就用它，否则用 Node
# bun = "~/.bun/bin/bun"          # 设置后只尝试这一个 Bun
# node = "/opt/homebrew/bin/node" # 设置后只尝试这一个 Node
# mcp_backend = "rust" # 临时退出选项；默认是 "host"
```

默认的 `mcp_backend = "host"` 使用固定版本的 MCP SDK，与 `[features] extension_host` 无关，
后者只控制可选的 Native 插件。已有 stdio 和 HTTP 服务器在支持时使用现代发现协议；
显式配置的旧版 SSE 服务器使用旧版握手。进程与网络权限、凭据解析、目录接纳、工具批准和取消
仍归 Rust。SDK 只收到不透明的会话标识和精确的操作授权。现代请求携带 Rust 批准的协议元数据和
请求头，不带会话 id。

带类型的发现拒绝可以接纳旧版握手。只有该握手期间出现明确的 HTTP 传输拒绝时，才能凭一份新的
精确 Rust 授权接纳旧版 SSE。旧版 HTTP 保留 GET 预检和有界 OAuth 刷新；现代 HTTP 不继承这些
会话或重发行为。结果流程不完整时会报告，不会自动重试该操作。凭据、配置中的 URL、OAuth 浏览器
登录和 Computer Use 决策密钥始终留在 Rust 中。

两个后端共用已记录的 MCP 语义基准，并各自保留传输基准，其中包含发现、认证和会话证据。
Host 成为默认需要这些固定样例、实际的 broker 验收检查，以及 Ops CURRENT_DECISIONS §26 的平台隔离与实测门禁。
资格验证后的默认切换之后，仍可在一个发行版内显式设置 `mcp_backend = "rust"`，此后原生协议
适配器退役。缺少 Node 或 Node 不受支持时，沿用现有的 doctor 运行时诊断。Host 失败绝不会自动
改用 Rust。

数据与语音的现成适配器有各自独立的实验开关：`[features] data_host = true` 和
`speech_host = true`。两者默认使用 Rust。语音准备逻辑由 CLI `speech`/`tts` 和模型工具共用；
克隆样本、提供商请求和输出文件写入仍留在 Rust。选中任一项后，使用固定版本的 Builtin harness
及其现有操作 broker，即使 Native 插件已关闭。网络与文件访问、解析诊断和权限仍归 Rust。
选中的 Host 失败时会报告，绝不会悄悄切回 Rust 适配器。

Node 必须满足 `^22.19 || >=24`；Bun 必须为 1.4.0 或更新版本。不设置 `runtime` 时等于 `node`；
但如果表里只设置了 `bun`，则等于 `bun`。配置了 `node` 或 `bun` 路径时，该路径就是该运行时唯一的
候选：它跑不起来或低于版本下限时，宿主带着这个原因失败，不会去搜 `PATH`。没有配置路径时，
按顺序尝试 `PATH` 上的每个 `node`（或 `bun`，然后是 `$BUN_INSTALL/bin`、默认 `~/.bun/bin`）；
位于 `node_modules` 目录内或工作目录内的那个会被跳过且不运行，要用它请显式设置路径。
当 Codewhale 在包含你主目录的目录中启动时（例如 `~` 或 `/`），工作目录检查不适用。

在 `auto` 下，如果找到的 Bun 启动宿主失败，`/plugin` 会报告一次原因，本会话余下时间由 Node
运行宿主。宿主完成握手后运行时即固定，重启继续使用它。会话中途原地替换该路径上的运行时二进制
会被拒绝；要使用它需重启 Codewhale。`codewhale doctor --full` 和 `/plugin` 会显示哪个运行时在跑
宿主、它的版本与路径、内存上限如何执行，以及 `auto` 用了 Node 而没用 Bun 的原因。

宿主接不住调用时，`/plugin` 和失败的那个插件工具调用给出同一个原因：未启动、正在启动、无响应、
崩溃后正在重启（并给出退出方式）、启动失败或超出崩溃预算（并给出原因；改动或重新加载插件可重试），
或者被配置停用。每次进入宿主的调用都有截止时间，工具调用为 120 秒；超时后 Codewhale 取消该调用、
报告超时，宿主继续服务其他调用。忽略取消的插件仍会在宿主体内继续运行，直到宿主被拆除。

插件要同时支持两个运行时。请使用 Node 的 API（Bun 已实现它们），并只在 `.mts` 中使用可擦除的
TypeScript。enum、decorator 以及需要转换的语法，必须由作者单独构建成 JavaScript。Bun 接受更多
语法，但 Node 不接受。Node 从不为宿主读取 `tsconfig.json`。Bun 会读：插件文件旁或上层的
`tsconfig.json` 会把它的 `paths`、`baseUrl` 和 JSX 设置套用到该插件的导入上，于是在 Bun 下能解析
的导入，在 Node 下可能失败。不要依赖它。已知限制：上层目录里的 `tsconfig.json` 也算在内，而那并
不在你审查的范围内。参见
[Node 的 TypeScript 规则](https://nodejs.org/docs/latest-v22.x/api/typescript.html)。
在 Bun 下宿主以 `--no-install` 运行：缺少的包会让导入失败，绝不会被下载。

已审查的 DSH 组合在导入前，按记录的路径和 SHA-256 逐个接纳本地模块。Node 检查运行时解析；
Bun 先准备已审查的 JavaScript 语法，再在执行计算式导入前核对。未审查的文件和环境中的包导入
会被拒绝。Bun 目前无法保留由 query/fragment 区分的模块身份，计算式 CommonJS 解析也需要 Node。
这些情况会带诊断停下：请为该组合选择 `[extension_host] runtime = "node"`。普通 UTF-8 源码和
已审查的计算式文件/JSON 导入在两种运行时上都能用。

插件不能在宿主体内运行原生代码。两种运行时上 `process.dlopen`、`process.execve` 和 Worker 线程
都不可用（Worker 是一个新的 JavaScript realm，会在没有这些限制的情况下启动）。Bun 下 `bun:ffi`、
`Bun.FFI`、`bun:sqlite`、`node:sqlite` 和 `ShadowRealm` 也不可用；Node 下 `node:sqlite` 和
`node:ffi` 被关闭（SQLite 扩展和 FFI 会加载原生库）。已安装的运行时上只要有一条限制不成立，
宿主就拒绝启动。已知限制：以上是目前找到的原生代码入口（Bun 1.4、Node 22 和 26）；更新版本新增的
入口在补入清单前不受覆盖。插件自己启动的进程不在此策略之内；在 macOS 和 Linux 上，它运行在与宿主
相同的沙箱中。把本地导入放进插件包；信任会暂存已审查的内容，入口在导入前会重新计算哈希。
已审查的字节或能力变更需要重新审查。见[插件包规则](./PLUGIN_BUNDLES.md)。

## 导入与服务

导出一个 Cordis 插件函数，或一个带 `apply` 的对象。宿主只提供一份共享的 Cordis 以及受支持的
DSH 兼容服务。示例的 `inject = ['tools', 'commands']` 请求工具与命令注册表。提供的服务名为
`tools`、`commands`、`prompt`、`storage`、`skills`、`shellHooks`、`avatars`、`mcp`、`logger`、
`events`、`reflect` 和 `registry`。`ctx.avatars.registerPack({path})` 注册插件包内已审查的头像包，
参见 [whale-avatar 示例](../examples/plugins/whale-avatar/README.md)。自 0.10.5 起，终端的鲸鱼视图
不再绘制已注册的头像包；注册方式和列出头像包的 Runtime API 保持不变。工具可以通过 `exec.core`
请核心运行核心工具（见[请求核心执行工具](#请求核心执行工具)）；已审查的 Native 入口可以按下文
通过 `ctx.mcp` 提出 MCP 定义。可编程的执行前监听器按下文使用 `ctx.on`。必需的服务不可用时，
激活失败并给出诊断。

把运行时依赖和本地导入打包进已审查的插件包。激活时不要安装包，也不要获取代码。通过 `ctx.effect`
登记清理工作；异步 disposer 会被等待，但有截止时间。

`ctx.prompt.registerSection({ id, text })` 贡献一个带来源的纯文本片段，并返回它的 disposer。
Rust 把完整的当前快照作为 user-role 运行时消息交付；变更会替换先前快照，空快照会明确撤回先前片段。
Rust 只为调用方仍然有效且已审查的所有者接纳片段，按所有者/id 排序，并在注销、停用、撤销信任或
宿主退出时撤回。每个片段最多 4 KiB UTF-8 文本，每个所有者最多 32 KiB 和 128 个片段，
宿主最多 128 KiB 和 1,024 个片段。带来源的最终提示词同样受 128 KiB 限制。id 使用小写字母、数字、
`_` 和 `-`，以字母开头，最多 64 个字符。同一所有者内重复使用 id 时，必须先释放先前的片段。
作者不能替换核心系统提示词，也不能选择其他会话的片段。

要插入核心已接纳的回合事实，注册 `{id, text, interpolate: 'model-cwd'}`。只支持 `{{model}}` 和
`{{cwd}}`；Rust 在捕获该回合提示词时展开一次。普通片段的花括号保持原样。源文本和展开后的文本
都必须满足片段与快照上限。作用域内的贡献在捕获和撤回时保持精确选定的入口身份。固定的 DSH persona
桥接走这条路径，只做追加式的前缀/后缀文本；替换完整提示词和屏蔽运行时上下文会被拒绝。

已审查的 DSH 组合可以通过 `shellHooks` 注册 Claude Code 与 Codex 命令钩子。启用宿主特性后，
Codewhale 的十六个触发点使用同一个固定 Builtin 运行器和 Rust 掌管的进程驱动器。Rust 保留钩子审批、
进程环境和最终判定；`ShellEnv` 值留在 Rust 中。强制延续、observer 引导、非命令钩子和异步方言命令
不受支持，并且会明确报告。Native 钩子的 `allow` 不能批准工具。

`ctx.storage` 暴露 `get`、`set` 和 `delete` 三个方法，在 Rust 分配的 `dataDir` 下持久保存
所有者本地的 JSON。所有者开始清理后该 API 拒绝访问，也拒绝链接的存储、损坏的数据以及超出
key/value/所有者上限的写入。它不暴露会话历史或凭据。当 Rust 为某次调用提供了这些值时，工具调用和
命令调用还会暴露冻结的 `sessionId`、`agentId` 和 `originTurnId` 字符串。工具调用如果带有权威的
会话和工作区，还会暴露冻结的 `exec.agent.id` 和 `exec.agent.session.header.cwd`；根身份使用会话 id，
子智能体使用传入的 agent id。这个投影没有方法，保留它也不会在调用结束后授予任何操作。

注入 `sessions` 的入口，可以在其直接调用的根工具持有 Engine checkpoint 票据时调用
`ctx.sessions.flush(exec.agent.session)`。参数必须是该次调用的原始会话对象。Engine 捕获它已提交的
前缀，并等待所属的 Runtime、终端或 exec 存储确认持久化。Runtime 保留现有的回执秘密脱敏规则；
成功确认的是已持久化的那份投影。它不含正在运行的工具未来的结果，也不含插件自己的日志。
Runtime 恢复时会保留后续工具结果，不重放该工具。含 checkpoint 的 Runtime 回合要求 schema 版本 5；
旧读取器会拒绝，而不是静默重建不完整的历史。

`false` 只为刻意不持久化、没有持久化后端的宿主保留。以下情形一律拒绝：缺少权威、句柄外来或已过期、子智能体
checkpoint、写入已被后续写入取代、存储失败、取消，以及消费者不可用。取消可能与磁盘
写入竞争，所以被拒绝的调用不能证明什么都没写。其他 `sessions` 方法仍不受支持。

注入 `subagents` 的入口，可以从它直接调用的根工具启动一个独立子智能体。
`ctx.subagents.getProvider('spawn')` 描述唯一的提供商：一个不继承对话的全新子智能体。
`ctx.subagents.startActivation({ provider: 'spawn', childId, request: { parent: exec.agent, prompt, agentOptions: { model } }, signal, delivery })`
先运行该入口自己的 `agent/created` 监听器。在那里，子智能体的
`ctx.systemPrompt.section({ name: PERSONA_PREFIX_SECTION, ... })` 设置最多 32 KiB 的角色设定，
追加到该子智能体自己的系统提示词，并记入它的启动清单。`ctx.tools.restrict({ deny })` 增加该子智能体
不得使用的工具。随后 Engine 通过本回合的审批门禁，按普通 `agent` 启动方式启动该子智能体。
插件的这次调用需要单独的审批，绝不复用模型获得的授权。子智能体运行在 Codewhale 现有的子智能体
管理器中，处于父级的权限和预算限制之内。子智能体接受首条消息后，返回的 activation 才完成。
`result` 等待子智能体结束，返回它的文本输出和停止原因。`dispose()` 停止那个子智能体及其后代。
`delivery: 'caller'` 只把结果交给插件，不交给父模型。插件从未释放的子智能体在调用结束时被停止。
`ctx.tools.get(name, exec.agent)` 报告调用方是否拥有某个工具。提示词只支持文本，agent 选项只接受
`model`。该服务在子智能体自己的工具调用中不可用。非文本输出和其他 DSH agent API 不受支持，
`agents` 和根级 `systemPrompt` 不提供方法。

## MCP 定义

`ctx.mcp.registerServer({ serverName, server })` 返回可重复调用的 disposer，并向现有的 Rust 目录
提议一份字面量 MCP 定义。入口的 `inject` 列表需包含 `mcp`。Rust 掌管传输连接、工具准入、权限和
认证；该服务不暴露凭据，也不授予插件直接的进程或网络访问。

定义保留精确的已审查、已选定 Native 入口凭据。上限是每个所有者 64 个服务器、宿主 256 个、
每份定义 64 KiB。桥接支持字面量 stdio、streamable HTTP 和 SSE 定义；凭据值、端点查询数据以及
不受支持的启动/重连控制会被拒绝。释放入口、改变调用方选择、停用其插件或改变已审查字节，都会撤回
其定义并取消受影响的调用。不确定的写入绝不重放。

原始 DSH skill-filesystem 桥接复用下文的已审查技能根目录服务。它的配置必须显式设置
`includeDefaultRoots: false` 和 `watch: false`，并列出插件包相对的 `customSkillDirs`。
环境中的文件系统根目录和独立 watcher 仍不受支持。

## 技能根目录

`ctx.skills.registerRoot({ path: 'profiles/review-skills' })` 返回可重复调用的 disposer，并把已审查的
指令贡献给 Rust 现有的技能目录。入口的 `inject` 列表需包含 `skills`。例如：

```js
export const inject = ['skills']
export function apply(ctx) {
  ctx.skills.registerRoot({ path: 'profiles/review-skills' })
}
```

每个技能放在一个子包目录中，例如 `profiles/review-skills/quick-check/SKILL.md`。路径相对插件包，
最多 512 UTF-8 字节，使用以斜杠分隔的普通路径段。绝对路径、链接、空路径段、`.` 和 `..` 都会被拒绝。
Rust 只解析已审查插件包清单覆盖的文件，并复用现有的
[frontmatter 与调用契约](./SKILLS.md#调用与别名元数据)。现有的嵌套规则同样适用：隐藏子目录会被跳过，
含 `SKILL.md` 的包会占用它的嵌套示例。无效技能或空根目录会导致接纳被拒绝。Native 审查已覆盖这次
注册；入口不需要另外声明 Skills 组件。

等待中的和已接纳的根目录都占用宿主适配层的配额：每个所有者 8 个根目录，宿主 64 个。
Rust 对每次根目录提议最多处理 128 个候选 `SKILL.md` 或 4 MiB 原始输入。保留的指令字段也有上限：
每个所有者 128 个技能 / 4 MiB，宿主 1,024 个技能 / 32 MiB。这些是目录的逻辑上限。
同一所有者内重复的根目录路径，必须先释放先前的根目录。

释放、停用、撤销信任和宿主退出都会把该根目录从后续发现中移除。加载选中的技能时会重新核对已审查
的 Native 凭据和当前注册。排队的选中项也会重新核对；进程或宿主重启之前保存的选中项需要重新选择
技能。已完成的会话历史仍是已用指令的记录。根目录没有 watcher、不提供配套文件访问，也不授予工具
权限；核心审批和沙箱策略继续生效。

## 工具规则

用 `ctx.tools.register` 注册：唯一的名字、一段描述、一个 JSON 对象输入 schema，以及
`execute(input, exec)` 函数。名字以字母开头，只含字母、数字、`_` 和 `-`，最多 64 个字符。
请使用插件专属前缀，例如 `hello_greet`。核心名称、核心审批名称族以及 `mcp_`/`ext_` 前缀都保留。
拒绝时会说明违反了哪条规则。

每个插件工具都是 `Required`，绝不会因为插件自称只读就被当作只读。Full Access、Bypass，或针对
该已审查插件凭据的精确会话授权，可以满足这项要求而不再弹卡片。工具默认延迟加载；
`[tools].always_load` 可以通过普通工具配置固定加载某个工具。注册本身不授予执行权限。

核心在请求审批之前、以及向宿主发送任何内容之前，都会按该 schema 校验每次调用的输入
（JSON Schema，未指明版本时用 draft 2020-12），因此即使 `execute` 自己不检查，
`additionalProperties: false`、`required`、类型和边界照样成立。校验失败的调用会作为无效输入错误
返回给模型，并说明需要改什么，宿主根本看不到它。无法编译的 schema（关键字取值无效，或 `$ref`
指向 schema 自身之外的任何东西；不会去获取）在注册时被拒绝，导致激活失败并给出原因。
请声明尽可能窄的 schema：模型看到的就是它，实际执行的也是它。

返回一个 JSON 值或文本；宿主会把它渲染成普通工具输出。不要在描述、日志和结果里放秘密。
审批卡片的措辞和身份来自 Rust，绝不来插件提供的标签。

对于带 `output` 的 DSH 定义，必须同时声明 `output.schema` 和 `output.render`。宿主在渲染前校验
规范化的 JSON 结果。这个适配器目前只接受纯文本块；不受支持的富内容或额外的块字段会产生明确错误，
而不是悄悄消失。布尔值 `deferLoading` 作为展示提示被接受；Engine 保持现有的工具加载策略。
非布尔值会被拒绝。非空的注册选项、`when`、`projectContent`、`finalizeContent` 和 `timeoutMs`
仍不受支持，会被拒绝。共享的
[`compatibility.json`](../../crates/engine/extension-host/src/dsh/compatibility.json) 把定义 API
固定在 DSH 0.2.2-rc.1，并记录服务、行桥接和模块映射。它的字节参与 Native 内容与能力审查，
所以改变兼容契约会让先前的信任失效。

成功和软失败的工具结果都带有 Rust 铸入的 `extension` 元数据，标明插件、已审查内容、入口、代际、
调用方选择、句柄和进程启动。插件提供的输出无法选择这个身份。

## 命令规则

用 `ctx.commands.register` 注册斜杠命令，它返回可重复调用的 disposer（插件卸载时注册也会被移除）：

```ts
ctx.commands.register({
  name: 'hello-greet',            // /hello-greet
  description: 'Greet someone.',  // 一行，显示在面板和 /help 中
  argumentHint: '[name]',         // 可选；带提示的命令会在输入区
                                  // 等待参数
  handler({ args, signal }) {
    return { kind: 'success', text: `Hello, ${args || 'world'}!` }
  },
})
```

名字为小写，以字母开头，只使用 `a-z`、`0-9`、`_` 和 `-`（最多 64 个字符）。命令绝不能占用内置命令
（或其别名）的名字，也不能占用其他插件命令的名字：注册会被拒绝，激活失败，原因见 `/plugin`。
同名的一行 Markdown 命令（用户、工作区或插件清单）会赢得这个写法，插件命令则不进入注册表。
描述（1 KiB）和提示（256 字节）都是单行文本。

handler 只在**你本人**输入命令时运行；调用它是你自己的动作，不需要审批。它只能返回一个答案：

- 一个字符串，或 `{ kind: 'success', text? }`：显示在对话记录中；
- `{ kind: 'error', text }` 或抛出的错误：显示为失败；
- `{ kind: 'submit', prompt, text? }`：`prompt` 带着 Runtime 来源和可见的插件归属进入普通回合。
  之后每次模型工具调用照常受门禁约束。`text` 显示在 prompt 旁边。

handler 不能调用模型、工具或审批。输出会去掉终端转义序列，并在 64 KiB 处截断；超过 128 KiB 的
prompt 会被拒绝，而不是截断。命令有 30 秒：超过后 Codewhale 取消该调用（`signal` 中止）并报告超时。
宿主已停时，命令立刻失败并给出原因。

`args` 是命令名之后的内容，已去掉首尾空白。调用还会带上 `signal`、`commandId` 和一个空的 `attachments`。
使用 `ctx.commands.register({ name, description, input: { hint }, handler })` 并返回
`{ kind: 'success' | 'error', text }` 的 DSH 插件原样运行，包括
`import { CommandDefinitionId } from '@deepseek-ai/dsh-commands/brand'`（宿主唯一能解析的
`dsh-commands` 导入；`definitionId` 被接受并忽略）。DSH 的 `rawInput` 会提供（它保留前导分隔符，
即 `' name'`）。当 Rust 提供了调用者会话时，`invocation.agent` 暴露它只读的 id 和
`followup(message)`。handler 可以恰好捕获一条 JSON user 消息：带边界 id、只含 `kind` 的 source，
以及一个纯文本内容块。成功完成会把它转成相同的 Submit 结果；错误结果、取消或异常绝不会提交它。
显式 Submit 加 followup、多条消息、附件、空文本和超过 128 KiB 的文本都会被拒绝。句柄在调用结束时
关闭。Core 掌管结果回合的身份和来源；这不是通用 agent 服务，也不持久化传入的 DSH 消息身份。
缺少调用者上下文时拒绝访问。

不提供：附件（`input.attachments: true` 会让激活失败）、`list`/`find`/`execute` 接口，以及 DSH
命令生命周期事件。Runtime API 会把 Codewhale 命令的准入、完成和取消记录在现有事件存储中。

线程快照还包含有边界的 `command_receipts`，覆盖最近 100 条未提交回合的终态命令。每份回执都有稳定
身份、完成时间、状态、文本和插件归属。这是现有事件日志的投影；重开原生 App 会话时可以显示结果，
而不重跑命令，也不把它加入模型历史。

### Runtime API 与原生 App

读 `GET /v1/commands?thread_id=<id>` 可以发现该线程工作区和插件选择下的命令。插件条目的 `kind`
和 `binding` 设为 `extension`，并带有 `origin` 和不透明的 `registration_id`。不带线程的列表没有
可调用的注册身份。

把 `name`、`args`、`registration_id`、`operation_key` 和 `expected_workspace` 提交到
`POST /v1/threads/<id>/commands`。只有完全相同的请求才能复用同一个操作键。已完成的请求重试返回
存储的结果；未决或结果不明的调用绝不会再执行一次。
`GET /v1/threads/<id>/commands/<operation_key>` 读取结果。如果已记录的调用失去了 worker，
查询会给出明确的不确定结果，并找回任何已接纳的回合，而不重跑回调。`DELETE` 请求取消，
包括准入前的取消和对关联活动回合的中断。注册过期或工作区变化时，需要重新发现并选择。

Engine 按普通回合生命周期接纳返回的 prompt，并带上 Runtime 来源。TUI 和 App 把它作为带归属的
插件输入展示，并把它排除在普通的人工回忆、编辑和重试之外。客户端绝不能重新提交该 prompt。
结果包含已接纳的回合（如有）以及精确的插件回执。原生 App 用这些路由支撑命令面板和斜杠输入，
保留已编辑的草稿，并在插件变更和重连后刷新目录。

## 执行上下文

工具的 `execute(input, exec)` 在 `exec` 中得到：

- `signal`，本次调用的取消信号；请检查它，并把它传给自己的异步操作；
- `callId`，标识本次调用，以及 `args`，即它的输入（也是第一个参数）；
- `workspace`，发起该调用的会话的工作区根路径，不带其他内容（只有该路径不是合法 UTF-8 时才缺失）；
- `dataDir`，插件自己的目录；
- `core`，仅当调用在回合的权限门禁下运行：[`exec.core.call`](#请求核心执行工具)。

命令的 handler 在 `invocation` 中得到 `workspace`（用户运行它的位置）和 `dataDir`，以及 `args`、
`signal` 和 `commandId`。这些都是只读字符串（`exec` 和 `invocation` 都是冻结的）。机器的其他信息
一概不传：没有主目录，没有其他工作区，没有凭据路径。调用 id 或插件信任不授予任何新权限。

工作区是**调用**来自的地方，所以要按调用读取：一个宿主进程为 Codewhale 进程里的所有会话服务，
从另一个工作区调用的工具看到的就是那个工作区。宿主进程的工作目录是它的数据目录，不是调用方的
工作区；不要在这个共享进程里使用 `process.chdir`，相对路径请自己基于 `exec.workspace` 解析。
读工作区文件是你自己代码的文件系统访问，受宿主沙箱约束，核心不会逐文件检查。

你审查的插件，`dataDir` 是 `~/.codewhale/extension-host/data/plugins/<name>-<id>`；智能体批准的插件
则是 `~/.codewhale/extension-host/data-agent/<digest>/plugins/<name>-<id>`（`<digest>` 是归一化项目
路径的 128 位十六进制摘要）。该目录在插件激活前由 Codewhale 创建（Unix 上模式 0700），同一插件的
每一代和每个入口都用这个目录，因此它的文件可以跨重启和更新保留。它位于宿主唯一的可写根目录内，
沙箱允许写入的正是那里。它不是同一宿主内插件之间的边界：它们共享一个进程，一个插件可以写进
另一个插件的目录。Codewhale 从不删除它，包括卸载时。

## 配置

用户在各自的 `config.toml` 中配置插件，以插件的清单名为键：

```toml
[plugins."hello-extension".config]
greeting = "Howdy"
```

这张表作为 `apply(ctx, config)` 的第二个参数交付（没有时是 `{}`）。如果入口模块导出了 `Config`
schema（`import Schema from '@deepseek-ai/schemastery'`；`export const Config = Schema.object({ ... })`），
宿主会在运行 `apply` 之前按它校验这张表并套用默认值；不匹配时激活失败并给出原因，因此插件只能
看到自己 schema 接受的配置。多入口插件的每个入口都拿到同一张表，并各按自己的 `Config` 校验。
[hello.mts](../examples/plugins/hello-extension/hello.mts) 读取了这样一个设置。

- 这是用户的数据，不属于已审查的内容：用户改它不需要重新审查，因此只有用户自己的配置能设置它
  （项目的 `.codewhale/config.toml` 不能）。
- 只接受普通 TOML 值（日期时间会被拒绝），序列化后最多 16 KiB，最多 16 层。超出限制的表会让该插件
  激活失败，原因见 `/plugin show`；绝不会截短后交付。
- `/plugin show <name>` 列出已配置的键（不含值），并在配置被拒绝时说明。不要往里放秘密：
  插件的代码会读取每个值，共享进程里的其他插件也会。
- Codewhale 在启动时读取 `[plugins]`，在 `/plugin reload`（或任何改动插件的插件命令）时再读一次。
  表发生变化的插件会被撤销，并作为新一代带着新值重新激活；表没变的保持原状。读不了的文件会保留
  先前的设置。

## 可编程工具准入

已审查的原生 mod 可以注册 `ctx.on('tools/pre-execute', async (exec, next) => ...)`。冻结的调用视图
带有 `name`、`callId`、`arguments`、`signal`、`workspace`、`mode` 和 `model`。它没有会话、智能体、
工具或审批句柄。`next()` 表示弃权；Rust 会继续评估其余监听器和门禁。

可以返回 `{kind:'deny', reason}`、`{kind:'ask', reason?}`、`{kind:'revise', input}`（一个 JSON 对象）、
`{kind:'annotate', text}` 或 `{kind:'abstain'}`。`undefined` 同样表示弃权。DSH 形状的 `allow` 也是
弃权，每个所有者只记一次警告。格式错误的回答、抛出的错误、超时或所有者被撤回，都会让调用按拒绝
处理。监听器批次有五秒截止时间，并通过 `exec.signal` 感知取消。

Native 钩子先运行，随后按核心注册顺序运行 mod 监听器。拒绝总是优先；最后一个被接受的输入修订生效。
Rust 会重新准备修订后的参数，并重跑现有的权限、策略和审批检查。输入修订使用现有的 32 KiB 钩子上限；
上下文和原因使用现有的清理规则。卸载一个 fiber 会移除它的监听器；停用或撤销所有者时，会在宿主拆除
之前让其已接纳的句柄退役。其他工作区不会收到该调用。

这个桥接作用于 Engine 会话，包括模型工具、受门禁管理的 code-mode 调用和 `exec.core` 调用。
编辑器通过 ACP（`codewhale serve --acp`）驱动的会话得到同一个插件宿主，并受相同的 `[features]`
开关（`extension_host`、`mcp`）约束：已审查的插件工具（TypeScript 与 DSH）和 Codewhale 中配置的
MCP 服务器会作为 ACP 工具调用出现，并通过会话的权限姿态询问；Plan 保持只读。当插件工具请核心
运行一个需要审批的工具（`exec.core`）时，编辑器的权限请求显示在该插件工具的调用上，并写明嵌套的
工具及其输入。ACP 服务器的能力声明会说明这一点（`agentCapabilities._meta.codewhale`）。
ACP 客户端通过 `mcpServers` 传入的服务器和已配置的 shell 钩子不会被挂载。prepend/global 监听器
排序、DSH 运行时/智能体句柄、执行包裹层和结果后改写都不提供。Native `tool_call_after` 仍是只观察
的契约。

## 请求核心执行工具

工具可以请核心替它运行某个核心工具：

```ts
async execute({ path }, exec) {
  if (!exec.core) return { error: 'not run under the turn gate' }
  try {
    const { content, isError, structured } = await exec.core.call('read', { path })
    return { content, isError }
  } catch (error) {
    // error.name === 'CoreCallError'; error.code 为 'refused' | 'denied' |
    // 'cancelled' | 'unavailable' | 'failed'
    return { error: error.code, message: error.message }
  }
}
```

这次调用和模型发起的调用一样被规划和审批：允许与拒绝列表、钩子、Auto-Review、仓库规则、worker 权限
信封和审批卡片全都适用。**这些判断永远不由插件做。** 没有任何途径可以批准、提供卡片文本、argv、
URL 或票据。Rust 组装卡片（“Requested by `extension:<plugin>` from inside its tool `<tool>`”），
并决定是否显示。

**`exec.core` 何时存在。** 只有当模型直接调用了你的工具，并且回合循环正在为那次调用提供权限门禁时
才存在。命令、定时器、激活代码，以及从 `execute_tools` 内部运行的工具都没有它（code mode 不给嵌套
工具门禁）；核心会拒绝来自这些途径的 `core/call`。它也随着调用结束而结束：你的 `execute` 返回、
失败、超时或被取消，或者插件被停用、宿主退出时，未决的核心调用被取消，等待中的审批卡片被撤回
（记为已取消；之后给出的回答不改变任何结果）。取消 `exec.signal` 也会取消它们，
`call(name, input, {signal})` 可以单独取消一个。

**直接拒绝**（`error.code === 'refused'`，什么都不运行，不弹卡片）：code mode 拒绝的每个工具
（`execute_tools`、解释器、`agent`、`workflow`、`rlm`、`request_user_input`、交互式 shell、
沙箱提权、Computer Use 授权与脚本、MCP 登录）；任何插件工具，包括你自己的（不允许递归）；
工具搜索与工具结果读取；记忆写入器（`remember`）以及改变会话权限或安排工作的工具
（`request_plugin_install`、目标、自动化、`send_later`、启动 MCP 服务器）；以及**每个 MCP 工具，
包括 Computer Use**（v1 不支持）。名称匹配不区分大小写，并在核心解析别名之后、以及任何钩子改写
调用之后进行。

**哪些会询问。** 每次调用都需要审批，除非它是短名单上的只读、工作区本地工具
（`read`、`read_file`、`list_dir`、`file_search`、`grep_files`）并且没有其他原因需要询问。
插件自己的审批是分开的：用户批准了你的工具，不等于批准了它请核心去做的事。审批键按你的插件
构建隔离：用户给模型的某个工具授权，绝不覆盖你对该工具的调用；给你的调用的授权，也绝不覆盖
模型的。**shell 与网络调用强制询问**：不查询会话授权。Ask 和 Full Access 每次都问用户；
明确的会话拒绝仍然拒绝该调用。在 Auto-Review 下，被挂起的插件调用（无论来自 `core/call`、
broker 操作，还是插件宿主工具）会带着宿主铸入的插件身份交给 Auto-Review 审核者，并且无法通过
例行分级、`auto_review.allow` 规则或带类型的 `allow` 规则绕过审核；独立的带类型 `deny`/`ask`
规则、钩子拦截和安全底线阻断依然生效。Never 直接拒绝，不打开卡片。在 Full Access 下，插件发起的
其他每次调用都自动批准，和模型一样。`error.code === 'denied'` 是用户的“不”：不要重试。

**限制**，按每次调用计：总共 50 次核心调用，同时 4 次，一次只有一张审批卡片；每个宿主最多 256 个
在途请求。在瞬间提交大量无效票据的宿主会作为协议违规被结束。核心调用在等待审批卡片期间，
你的 `tool/call` 截止时间（120 秒）暂停。结果是该工具的文本（`content`），如果结果是 JSON，
还有解析后的值（`structured`）；过长会被截断并附注，图片会被丢弃。你的工具请核心做了什么，
会（有边界地）记录在工具结果的 `core_calls` 元数据中，包括每次调用的判定和结果。

## 宿主服务

宿主服务是核心为插件做的、超出运行核心工具范围的事：工作区文件与命令、模型提供商、网络请求、
设置、插件目录、终端会话和远程配对。每项都由核心提供，绝不由宿主进程提供，而且在审查授予之前
都是关闭的。本版 Codewhale 提供除附件之外的每项服务。核心只在已获授予的插件的活动工具调用期间
提供某项服务，所以在插件激活期间没有任何服务可用。

**申请。** 在清单中列出服务名。名字不在这个列表内会导致校验失败。

```toml
[capabilities]
host_services = ["network"]
```

（在 `plugin.json` 插件包中：`extensions["net.codewhale"].capabilities.host_services`。）
对于导入的 DeepSeek Harness 包，导入器会根据包自己的 `inject` 声明写出这个列表。插件包申请什么
属于它的能力哈希，所以改动列表需要重新审查。

**授予。** 只有审查能授予服务，而且只有审查展示了它才行：审查用平实的语言列出每项服务、
已持有该服务的已审查插件，以及任何在没有该服务的情况下被启用的插件。批准精确绑定到那份列表。
如果列表在展示和批准之间发生变化，批准会被拒绝，且不记录任何东西。没有展示服务的审查
（今天的 `/plugin trust`）只记录信任，不授予任何服务。在此功能之前记录的审查不持有任何授予。

**谁批准的。** 每次审查都记录它的批准者，每个展示插件信任的地方都会展示它：

| 批准者 | 如何发生 | 生效范围 |
| --- | --- | --- |
| 你 | Plugins 页面、`/plugin trust`、审批卡片，或你在终端里对 `codewhale plugins trust` 提示作答 | 每个项目 |
| 智能体，在 Full Access 或 Auto-Review 下 | 智能体的插件工具，绑定该次调用所组装的审查令牌，以及发起它的线程、回合和工具调用 | 仅记录中写明的项目 |
| 智能体，通过 shell 命令 | 由携带智能体标记的进程运行 `codewhale plugins trust … --yes` | 仅记录中写明的项目 |
| 命令行 | 不带标记运行 `codewhale plugins trust … --yes`：那里没有展示审查，因此不授予任何服务 | 每个项目 |

智能体标记是 `CODEWHALE_AGENT_PROJECT`。无论沙箱和权限姿态如何，Codewhale 都会把它设为会话所在的
项目，加在智能体运行的每条命令上（shell、持久终端、验证器与测试运行、Python 内核、它启动的
MCP 服务器）。在 Auto-Review 下，shell 与验证器运行还会设置 `CODEWHALE_AGENT_POSTURE=auto_review`
以及 `CODEWHALE_AGENT_THREAD_ID`、`CODEWHALE_AGENT_TURN_ID` 和 `CODEWHALE_AGENT_TOOL_CALL_ID`，
使 `plugins trust` 和 `plugins enable` 在 Auto-Review 下记为智能体，而不是 `CommandLine`。
钩子、来自你配置的 MCP 服务器，以及终端应用里的 `/plugin trust` 都不带标记。带标记时，命令记录
的是智能体，即使提示是通过终端回答的也一样，而且只信任从该项目内的文件夹安装的插件（插件包的
`.installed-from` 记录）。它是标签，不是锁：在 Full Access 下智能体可以把它去掉，记录随后会显示
“命令行”。命令接受的 `--review-token` 是**插件包**审查令牌（`<content-hash>.<capability-hash>`），
不是宿主服务审查令牌：不带标记的信任不传宿主服务令牌，带标记的传该次为智能体组装的审查令牌。
智能体批准的插件只在其记录写明的项目内活跃，并在该项目独立的智能体宿主进程中运行，与你审查的插件
分开。当你审查它时，它会迁入已审查的宿主进程，它的数据文件夹随之迁移；如果那里已存在它的数据
文件夹，迁移会被拒绝，插件保持关闭，直到你处理。你自己的审查会取代智能体的记录。谁启用了插件
也以同样方式记录，并与谁批准了它分开。智能体绝不批准内置插件，绝不取代适用于每个项目的审查
（你的、命令行的，或早期版本的），绝不取代另一个项目的智能体所做的审查，也绝不批准文件夹解析到
项目之外的项目插件。它只启用自己为该项目做了记录的插件。其他一切都交给你。

**一个进程，一条规则。** 同一宿主进程内的插件在进程内无法相互隔离。你审查的插件共享一个宿主进程；
智能体批准的插件按项目各自共享一个独立的宿主进程。因此，只有当该批次进程内已加载的每个插件都持有
同一份授予时，某次工具调用才会得到某项服务。这条规则、以及审查所说明的“服务与哪些插件共享”，
只覆盖同一批次内的插件：你审查的插件算在一起，智能体批次的插件只在其项目的宿主内计算。只要有一个
插件没有该授予，这项服务对所有插件都关闭，宿主诊断会指出缺少它的插件。已加载的代码无法卸载，
所以插件被停用、变更或失败之后，所有服务都保持关闭，直到宿主进程重启；Codewhale 会在宿主空闲后
自行完成这次重启。

**使用服务。** 授予表示插件可以提出请求；每次实际操作由会话的权限姿态决定，和智能体的其他动作一样。
会改动内容或触及会话之外的动作，在 Ask 和 Accept Edits 下通过普通审批卡片询问，在 Auto-Review 下由
审核模型判断，在 Full Access 下直接运行，在 Never 下拒绝，在 Plan 下拒绝。在子智能体中，这类动作
绝不随子智能体的文件写入一并委派：它需要同样的决定，还需要子智能体的 shell 权限，改动内容另需写入
权限，触及外部另需网络权限。读取不弹卡片。服务通过核心工具完成的动作（读文件、终端命令）走该工具
自己的门禁。工具调用结束时，每个动作无论是否获准，都记录在结果的 `core_calls` 元数据的
`broker_acts` 中（前 50 条及总数）。发起过动作之后失败的工具调用，返回的失败结果带有错误文本和
这份记录。动作计入每次工具调用的那一个 50 次嵌套调用上限，与其 `core/call` 共用；同时最多四个在
门禁上等待，更多的动作排队等空位。`plugins` 服务从不经审查授予：只有 Codewhale 自带的内置 creator
模块持有它，而且仅限会话自身的智能体，不含子智能体。

**被拒绝的调用收到什么。** `REFUSED` 加 `data.dsh_refusal`：`not_granted`（你自己的审查缺少该服务，
或别人的审查缺少它，回答都一样）、`limit`（这次工具调用已用尽对该服务的调用次数）、`ticket_refused`、
`cancelled`，或该服务自己的带类型拒绝。停用插件、撤销它或重新审查它，会立即撤回其授予：
已在运行的调用被丢弃，其回答被扣下。

已知限制：授予是“审查展示的全部”或“一项都没有”，一次审查内没有逐项选择。审查记录靠其私有目录
保护，而不是签名：沙箱之外、以你的身份运行的另一个程序可以写它，就像它可以写信任本身一样。
另一个 Codewhale 进程所做的改动会在大约 50 ms 内到达运行中的调用；服务在这个窗口内完成的副作用
不会被撤销。

## 生命周期、诊断与重启

用 `/plugin show <name>` 查看该插件的所有者状态、正在使用的工具，以及最多 20 条最近保留的诊断消息。
宿主保留一个有界的 64 条共享诊断环；这个视图不是持久的逐插件日志。警告、错误、激活/拒绝/故障消息
以及拆除结果，在已知时都归属到插件。显示文本会做转义。`/plugin list` 包含整体宿主健康状况和
有边界的诊断。

不要阻塞事件循环。心跳把 3 秒内没有回应的宿主标为无响应，并在 10 秒后杀掉它。意外退出会以短暂
退避重启；5 分钟内第三次崩溃会停止自动恢复。打开另一个 engine 不会重置这个预算。显式的插件变更或
重载会有意重试。启动失败在 60 秒冷却后也允许新接入的 engine 重试。

恢复时会重新核对当前附件和已持久化的信任，然后创建新的所有者令牌和工具句柄。未完成的调用失败，
绝不重放；失败/故障的回执保持屏蔽，直到显式重试或权限变更。10 分钟内两次脏拆除会在活动调用结束后
请求维护。这次重启会保留意外崩溃预算。请在 2 秒内完成释放，并避免留下后台工作。

## 沙箱

信任不是完整的安全边界。由人审查的 Native 插件共享一个进程和数据访问批次，而智能体批准的插件按
项目在自己的宿主进程中运行，数据隔离在 `data-agent/<digest>` 下。同一宿主进程内的插件可以相互干扰；
所有者标签和 JavaScript 方法锁不能隔离同一进程内互不信任的插件。

Native 宿主在 macOS Seatbelt 和 Linux bubblewrap（`/usr/bin/bwrap`）上使用文件读取允许列表。
授权覆盖选中的运行时和必需的系统文件、宿主包、Core 管理的已审查快照存储，以及 Native 数据和私有
临时目录。普通工作区文件（包括项目的 `.env` 文件）不在授权之内。子进程继承同样的边界。直接网络
访问被拒绝；写入只留在 Native 数据和私有临时目录中。通用 shell 配置里的 Cargo、npm 和 Darwin 缓存
写授权不适用于这个 Native 配置。

快照存储的授权包括共享 Native 批次中其他已审查的快照，而不只是当前选中的入口。它们不授予仓库访问
权限。因此，直接对用户的项目运行 `git` 的插件，在此配置下需要另行建立作用域内的操作桥接才能工作。

Native 插件每次启动都需要经过验证的操作系统包装器。在 Linux 上，缺少 bwrap 或命名空间探测失败会
拒绝 Native 激活并报告具体错误。Windows 使用现有的 LPAC 文件系统/网络包装器，无法建立该包装器时
拒绝 Native 激活。源码支持不等于平台或打包产物的资格验证。固定版本的 Builtin 档位保留了明确诊断的
未沙箱例外；每个效果仍然需要 Rust 操作票据。该例外不能证明 Native 插件已合格，也不能证明
强制宿主/默认运行时切换已完成。规划阶段会先创建同级的 Builtin 数据目录，然后在 Native 启动时将其
屏蔽。启用第三方代码前，请阅读[当前设计限制](../design/TS_EXTENSION_HOST.md)。

## 限制

宿主进程有 1 GiB 内存上限。在 Linux 上它是 `RLIMIT_DATA`（或 Codewhale 本身继承到的更低硬限制），
在 Windows 上是 Job Object 的每进程限制，因此超出的分配会失败；两者也适用于插件启动的每个进程。
这两项只用 Node 宿主测过。在 macOS 上，Bun 宿主会在任何插件加载前给自己设 jetsam 限制，
内核会在超限时杀掉它；它启动的进程不在覆盖范围内。macOS 上的 Node 宿主没有内核限制：
Codewhale 在每次 3 秒心跳时检查其常驻大小，超限就杀掉它。Node 下 JavaScript 堆另外限制为 256 MiB。
宿主有 32 MiB 帧限制、256 个在途请求上限（另有一个保留的心跳）、每个所有者 128 个工具和宿主 1,024
个、每个所有者 64 个命令和宿主 256 个。一次工具调用总共可以发起 50 次核心工具调用（含宿主服务为它
发起的调用），以及对每项宿主服务 50 次调用。一分钟内八个无效票据会结束宿主进程，影响其中所有插件；
工具调用已在最近 10 秒内结束的票据会被直接拒绝且不计入。工具描述最多 4 KiB，schema 最多 64 KiB。
工具调用有 120 秒截止时间，命令有 30 秒。该特性仍是实验性的，默认关闭；本地固定样例测试不能证明
沙箱等价性、提供商行为或发布就绪。

## 兼容入口

原生 mod 入口、静态导入器以及其他客户端的插件格式是不同入口。
兼容的 Claude 插件包仍通过[原生组件适配器](./PLUGINS.md)读取声明的组件；这不加载 Claude 的执行循环。
Pi 扩展 API 没有自动适配，需按当前契约手工移植。
DSH 导入器在不执行插件的审查阶段读取 `dsh.bundle.patch`，封存入口、模块及资源的路径与哈希。
已审查的 Native 入口通过同一个 Loader 加载选定的组合；`!!js` 表达式仅在已审查 Native 激活时求值。
Bun 不保留带 query/fragment 的模块身份，这类组合会明确提示选择 Node。
缺少 default 的预设目录保持未选中，不会自动选择第一个条目；损坏或不支持的预设仍显示原因。
这不会加载 DSH 的智能体执行循环或浏览器 UI。

目前还没有作者可用的自定义 Ratatui/GPUI 控件和 UI slots。插件不能替换核心的 tools、commands、systemPrompt、审批、会话或凭据服务。
当前功能边界和安装流程见[插件编写指南](./PLUGIN_AUTHORING.md)及[插件包契约](./PLUGIN_BUNDLES.md)。
