# MCP（外部工具服务器）

> 英文原文：[MCP.md](../MCP.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-27。

> 本页描述 main 候选版本的行为。最新公开发布的 CLI 见 [GitHub Releases](https://github.com/codewhale-hq/Codewhale/releases/latest)。基本 stdio、HTTP/SSE、直接配置的远程 OAuth 和插件 MCP 已在已发布版本中提供；与 main 候选版本的差异见下文[版本范围](#版本范围)。

在终端中，`/mcp`（也可用 `/mcps`）会打开 **Plugins → Connectors**。按 Enter 会对所选服务器执行恢复操作，或打开只读详情。清单为空时会提供服务器建议；浏览这些建议不会安装任何内容。`/mcp status`、`/mcp doctor`、`/mcp login`、`/mcp add` 等显式子命令的行为保持不变。

你添加到 Codewhale 的一切都叫插件。你配置的 MCP 服务器是 **Connector**（连接器）类插件；插件包也可以携带 connector。
connector 仍在终端的 Plugins → Connectors 和桌面端的 Customize › Connectors 管理；把所有种类合并到单个插件列表属于后续规划，当前尚未提供。配置文件、登录和 `/mcp` 命令都不变。
本页的“连接”（connection）指到服务器的实际链路；作为产品名词，Connection 专指模型提供商或另一个 agent。

Codewhale 可以通过 MCP（Model Context Protocol，模型上下文协议）加载额外工具。MCP 服务器可以是 Codewhale 启动的本地 stdio 进程，也可以是使用 Streamable HTTP（带传统 SSE 回退）的远程基于 URL 的服务器。

## 版本范围

本页描述当前的 MCP 运行时与传输面：本地 stdio、远程 HTTP/SSE、由环境提供的认证、直接远程 OAuth（包括绑定 issuer/resource 的凭据和托管客户端元数据）、有界目录刷新、经验证的技能资源读取，以及已审查的插件贡献 MCP。默认使用官方 MCP SDK 2.4.0 宿主（仍可显式选择 Rust 后端），包运行器命令的默认连接预算是 120 秒，可按服务器覆盖。

默认的 SDK 宿主需要受支持的 Node 运行时（`^22.19 || >=24`）；Bun 1.4.0 或更新版本需要显式选择。参见[插件运行时要求](./EXTENSIONS.md#运行时)。MCP 服务器自己的可执行文件、依赖、认证和操作系统要求，与 Codewhale 的传输支持是两回事。

浏览说明：
- `Web` 是规范的、延迟加载的内置浏览工具；在网络策略允许时，它提供 `search`、`fetch` 和 `wait` 操作。
- `web_search`、`fetch_url` 和 `wait_for_dev_server` 是隐藏的仅回放别名。新的提示和集成应使用 `Web`。

服务器模式说明：
- `codewhale serve --mcp` 运行 MCP stdio 服务器。
- `codewhale serve --http` 运行运行时 HTTP/SSE API（独立模式）。
- `codewhale mcp-server` 是同一个统一运行时上等价的 stdio 入口。

原生 stdio 服务器支持 **2026-07-28**：请求必须携带所需的逐请求元数据，
可使用 `server/discover`，不需要初始化握手。传统版本 **2024-11-05**、
**2025-03-26**、**2025-06-18** 和 **2025-11-25** 通过 `initialize` 协商。
初始化不会选择现代版本；不受支持的初始化版本回退为 2025-11-25。
传统客户端应发送 `notifications/initialized`，但收到有效初始化响应后即可调用。
这里描述的是 Codewhale 作为服务器的能力，不会改变它作为 MCP 客户端的版本支持。

`resources/list` 分页列出当前生效的原生 Skill 指令；`resources/read` 仅接受
清单中的 `codewhale://skills/...` URI，并返回已通过现有发现机制接受的指令正文。
发现遵循配置目录、优先级与工作区信任，排除禁用的 Skill。读取不会激活指令。
这些资源不是原始 SKILL.md 文件或完整 Skill 包，也不包含插件 Skill、任意文件路径
或会话记录。旧的工作区/会话条目因没有对应读取实现而移除。资源模板清单为空，
清单与读取使用私有缓存、零 TTL；目录变化使游标失效时需重新分页。

服务器只声明工具与资源能力，不声明订阅、清单变更通知、Skills 扩展、Apps、
任务或交互式审批。工具仍通过 Rust 注册表串行执行，请求取消会传入现有工具上下文。
收到响应前应保持 stdin 打开；关闭输入会取消尚未完成的工作。SDK 传输限制输入大小，
丢弃无法解析或超大的输入帧，对格式完整但不符合 JSON-RPC 的请求返回错误。


0.10.1 移除了旧的子服务器聚合代理。`mcp-server` 现在与 `serve --mcp`
使用同一个原生工具服务器，不再启动旧的 `mcp.server_definitions` 列表。
已保存的定义会保留。请在 `mcp.json` 中为现有 MCP 客户端配置外部服务器，
或让外部客户端直接连接这些服务器。原生服务器默认不暴露写入工具；只有
操作员在服务器配置中明确允许后，这些工具才会开放。

## 设置向导与手动 MCP 设置（#3407）

`/setup` 中心包含一个可选的 **Tools and MCP** 步骤。该步骤仅用于发现/就绪检查：

| 向导可以做的 | 仍然需要手动/显式操作 |
| --- | --- |
| 将已配置的服务器显示为 `healthy` / `needs_config` / `off` | 启动或连接 MCP 服务器 |
| 报告配置路径是否存在（全局 + 项目） | 写入或编辑 `mcp.json` 内容 |
| 安全的静态健康探测（缺少 command/url、损坏的绝对路径、缺少 bearer 环境变量） | `codewhale mcp validate`、实时连接、OAuth 登录 |
| 指向安全的起步路径（`/mcp`、`codewhale mcp init`、`codewhale doctor`） | 安装社区技能、信任技能、启用插件 |
| 共享来自同一 skill/MCP 适配器的 Hotbar 来源计数（#3399） | 绑定 Hotbar 槽位（Hotbar 步骤 / `H`） |
| 记录可选的/`needs_action` setup_state，不阻塞首次运行 | 任何会生成进程或安装包的操作 |

空清单**不是**错误：首次运行的用户会看到"尚未配置任何内容，这没关系。"失败或不完整的已配置服务器会以 `needs_config` 状态显示，并附带可操作的提示，绝不会阻塞设置完成。枚举过程除静态探测外，绝不执行 MCP/插件命令。摘要会隐去命令、参数、环境变量、请求头和令牌。

`codewhale doctor` 以相同的可选表面意图（路径、计数、静态检查）报告 MCP/技能/工具/插件的健康状态，使向导与 doctor 保持一致。

## 插件贡献的 MCP

通过审查的本地插件包可以贡献 MCP 服务器，而无需创建第二套传输或审批系统。这些服务器使用本文档记载的同一条 MCP 管理器、工具审批、资源、提示、超时和网络策略路径，并以避免身份冲突的 `plugin-<plugin-name-byte-length>-<plugin>-<server>` 命名。

认证范围与用户直接编写的 MCP 配置不同：插件远程服务器可使用 `env_headers` 或 `bearer_token_env_var`，但已发布版本和 main 候选版本均不支持插件提供的 MCP OAuth。插件 MCP 清单声明 OAuth、作用域或 OAuth 资源时会验证失败。需要 OAuth 时，请直接在你自己的 `mcp.json` 中配置该远程服务器。

插件包边界有意比用户编写的 `mcp.json` 更严格：未知字段和模糊的传输方式默认失败关闭；stdio 环境变量值必须是精确的环境来源引用；远程字面量请求头和含机密信息的 URL 会被拒绝；声明的网络主机必须与规范化后的端点主机集合完全匹配；重定向保持在已审查的源站内。已审查的插件远程端点还会完全绕过环境中的 HTTP 代理配置；代理凭据和代理可见流量不属于 v1 审查范围。插件审查会披露本地主机用户权限、结构化 argv、环境来源、端点、认证来源名称和工具过滤器，但不会读取或打印机密值。

信任（Trust）会暂存已审查的内容，但不会启用它。启用操作会把该暂存快照附加到当前工作区的 MCP 池。禁用、撤销以及其他跨进程的代际变更会移除目录条目、取消进行中的操作，并终止插件的 stdio 子进程。在每次分派/目录边界之前，源码或暂存树的漂移都会被完全重新验证，并让下一个边界失败关闭；v0.9.1 不会在已经运行的调用期间持续对可变树做哈希，因此不承诺由漂移触发的调用中途取消。MCP 订阅不会通过插件包暴露。完整的生命周期契约请参阅[插件包](./PLUGIN_BUNDLES.md)。

## MCP 配置引导

在解析出的 MCP 路径处创建一份起始 MCP 配置：

```bash
codewhale mcp init
```

`codewhale setup --mcp` 会在技能设置的同时执行相同的 MCP 引导。

常用管理命令：

```bash
codewhale mcp list
codewhale mcp tools [server]
codewhale mcp add <name> --command "<cmd>" --arg "<arg>"
codewhale mcp add <name> --url "http://localhost:3000/mcp"
codewhale mcp add <name> --url "https://example.com/mcp" --bearer-token-env-var MCP_TOKEN
codewhale mcp login <name>
codewhale mcp logout <name>
codewhale mcp enable <name>
codewhale mcp disable <name>
codewhale mcp remove <name>
codewhale mcp validate
```

终端中的 `codewhale mcp validate` 会在自己的进程中启动并连接已启用且获准的服务器，报告连接或发现失败；它不是静态检查，也不会把连接附加到正在运行的 TUI。TUI 中的 `/mcp validate` 只报告最近记录的快照，不会重新连接；`/mcp reload` 才会重建该会话的实时连接池。`codewhale doctor` 默认提供静态诊断，除非显式请求实际探测。

`codewhale mcp logout <name>`（以及 `/mcp logout`）只会清除本地存储的 OAuth 凭据——提供商可能仍保留其既有授权。下一次登录会强制显示授权确认页，因此可以更换所授权的账号/工作区；若要在远端彻底撤销授权，请在提供商的账号设置中撤销该应用。

## TUI 内管理器

在交互式 TUI 中，`/mcp` 会为解析出的 MCP 配置路径打开一个紧凑的管理器。它显示每个已配置的服务器、该服务器是启用还是禁用、其传输方式、命令或 URL、超时值、连接错误，以及运行发现后得到的工具/资源/提示。

TUI 内支持的操作：

```text
/mcp init
/mcp init --force
/mcp import
/mcp recommendations [id]
/mcp add recommended <id>
/mcp add stdio <name> <command> [args...]
/mcp add http <name> <url>
/mcp login <name> [--scope scope]
/mcp logout <name>
/mcp enable <name>
/mcp disable <name>
/mcp remove <name>
/mcp validate
/mcp reload
```

### 推荐插件与配套集成

`/mcp recommendations` 是 Codewhale 原生的精选建议界面。条目被描述为产品插件，带有其组件类型和来源，但 `/mcp add recommended <id>` 仍然只写入指定的 MCP 服务器组件。查看推荐绝不会获取、安装、信任或启用任何内容。添加一条推荐会写入配置；服务器只有在显式执行 `/mcp restart` 之后才会首次启动。

`/mcp recommendations playwright` 和 `/mcp recommendations chrome-devtools` 会显示该连接器做什么、启动的完整程序命令以及能访问什么，添加前会先询问你。Plugins 界面打开的是同一个页面。

v0.9.10 的产品建议使用这些经过审查的固定版本定义。Plugins 视图是产品/安装界面；MCP、Skills 和沙箱适配器是透明的组件类型，它们各自的标签页仍然是可操作和可诊断的界面：

| 插件 | 组件 | 固定版本定义 | 来源与成熟度 | 安装边界 |
| --- | --- | --- | --- | --- |
| Chrome DevTools | MCP 服务器（stdio） | `npx -y chrome-devtools-mcp@1.7.0`（Windows 上为 `npx.cmd`） | [ChromeDevTools 官方项目](https://github.com/ChromeDevTools/chrome-devtools-mcp) | 用户重启 MCP 时，npm 可能会下载固定版本的包。 |
| Playwright | MCP 服务器（stdio） | `npx -y @playwright/mcp@0.0.79 --isolated`（Windows 上为 `npx.cmd`） | [微软官方项目](https://github.com/microsoft/playwright-mcp) | `--isolated` 会启动全新的浏览器配置文件；npm 只会在显式重启后才下载固定版本的包。 |
| Computer Use | 第一方插件（MCP + skill） | 从第一方目录安装 `computer-use` 插件，可独立更新 | Codewhale；通过连接器或 `/plugin` 安装、审核并启用 | 这是 Codewhale 唯一推荐的计算机操作集成。此处不再列出第三方桌面控制 MCP。 |
| Browser Use | Skill 加单独安装的 Python 运行时 | Skill/运行时版本 `0.13.8` | [browser-use 官方项目](https://github.com/browser-use/browser-use) | 可选配套：不是 MCP 服务器。Codewhale 不会自动运行上游的 Skill 安装器，也不会安装其浏览器/运行时依赖。 |
| Anthropic Sandbox Runtime | 沙箱适配器配套 | `@anthropic-ai/sandbox-runtime@0.0.73` | [anthropic-experimental 官方项目](https://github.com/anthropic-experimental/sandbox-runtime)；测试版 | v0.9.10 中仅文档说明的适配器候选：不是 MCP 服务器，也不是活跃的 Codewhale 插件适配器。它不会取代 Codewhale 的沙箱策略。 |

[Container Use](https://github.com/dagger/container-use) 仍然是一个带有 MCP 服务器组件（`container-use stdio`）的额外实验性建议。该二进制必须单独安装；`/mcp add recommended container-use` 只写入配置，Codewhale 绝不会下载它。

这种呈现方式遵循了本地 Grokbuild 扩展视图中的同样有用的边界（一个产品插件可以暴露 MCP 或 Skill 组件，同时组件标签页仍可检查）、Kimi 市场的显式显示名称、等级与来源字段，以及 Codex 市场的显式来源和安装策略字段。Codewhale 保持其更严格的规则：来源和外部策略只是显示元数据，绝不会被继承为信任或自动安装。完整的插件包和市场语义请参阅[插件包](./PLUGIN_BUNDLES.md)。

`/mcp validate`（别名 `/mcp doctor`）不带名称时，会在 **Plugins → Connectors** 上方的分页器中报告 TUI 最近记录的 MCP 快照里每个服务器的状态。该快照通常是引擎连接池的最新报告，但某些操作（例如 `/mcp import`）会用一次单独的 UI 发现结果替换它，而那次发现也会连接引擎尚未启动的 `lazy` 服务器。validate 还会在不连接的情况下重新读取 MCP 配置文件：先报告配置加载错误，列出快照中尚未观察到的已配置服务器，并在需要 `/mcp reload` 时提示。它不会重新连接任何东西，也不会改变模型拿到的目录；`/mcp reload` 才是全新的探测。

`/mcp reload`（别名 `/mcp restart`）是热重载路径。它会重新读取 MCP 配置来源，并通过引擎持有的连接池重新连接，因此重建后的目录正是下一个模型回合所用的目录——无需重启 TUI。从 TUI 中做出的配置修改会立即写入，管理器会把快照标记为需要重载，直到你运行它；重载失败会保留之前活跃的连接池不变，并如实说明。

无头界面是例外：`ConfigReload` 应用服务器请求**不会**刷新 MCP 连接，因此无头运行时在 MCP 配置变更后仍然需要重启。

## 远程网络权限

直接发往公网主机名的 HTTP/SSE 请求会校验每一条 DNS 应答，并把连接固定到公网地址。这同样适用于已配置的服务器、重定向以及 OAuth HTTP 请求。已配置的网络允许/拒绝策略不仅作用于 MCP 工具请求，也作用于登录和令牌刷新。

配置为 `localhost` 名称或私网 IP 字面量，即显式允许该本地端点。对于私有 DNS 名称，需要在服务器配置中主动选择启用：

```json
{
  "mcpServers": {
    "internal": {
      "url": "https://mcp.internal.example/mcp",
      "allow_private_network": true
    }
  }
}
```

`allow_private_network` 默认为 false。该例外只适用于所配置的源站（协议、主机和端口）；它不会授权其他重定向源站或 OAuth 源站。模型在会话中自行添加的服务器不能使用该例外，即使其配置中包含该标志也一样。

由运维方配置的服务器继续遵循 `HTTP_PROXY`、`HTTPS_PROXY` 和 `NO_PROXY`。当为已配置的源站选用了代理服务器时，目标地址的 DNS 解析和私网过滤会交给这个由运维方选定的代理服务器处理；本地的 DNS 固定无法约束代理服务器自身的解析。命中 `NO_PROXY` 时，则改用受保护的直连。模型添加的服务器、已审查的插件远程端点，以及次级的重定向/OAuth 源站，都不会继承环境中的代理权限。

## 远程 HTTP 认证

直接配置的基于 URL 的 MCP 服务器可以使用静态请求头、环境变量派生的请求头、bearer-token 环境变量或 OAuth。插件远程服务器只支持基于环境变量的请求头或 bearer token，不支持 MCP OAuth；参阅[插件贡献的 MCP](#插件贡献的-mcp)。直接配置的服务器按以下优先级选择认证：

1. `headers` 和 `env_headers` 首先应用。
2. 若 `Authorization` 头尚未设置，`bearer_token_env_var` 会添加 `Authorization: Bearer <env value>`。
3. 仅当不存在 `Authorization` 头时，才使用存储的 OAuth 凭据。

对于 bearer-token 认证，推荐使用环境变量支持的配置：

```json
{
  "servers": {
    "remote": {
      "url": "https://example.com/mcp",
      "bearer_token_env_var": "EXAMPLE_MCP_TOKEN"
    }
  }
}
```

对于通用的远程 MCP OAuth，添加 URL 服务器并运行登录：

```bash
codewhale mcp add remote --url "https://example.com/mcp"
codewhale mcp login remote
```

Codewhale 会发现服务器的 OAuth 元数据，在你的浏览器中打开授权 URL，监听本地回调，交换授权码，并通过 Codewhale 的机密后端存储令牌响应。存储的 OAuth 令牌会按服务器名称加 URL 查找，并在可能的情况下于请求前刷新。登录期间，CLI 会打印授权 URL 和等待状态，同时本地回调监听器处于活动状态。如果基于 URL 的服务器在连接/发现期间返回 401 或 Unauthorized，`codewhale mcp connect <name>` 会报告需要 OAuth 认证，并指向 `codewhale mcp login <name>`。资源辅助工具的列表还会为认证类失败显示 `authentication_required` 条目，而不是静默地看起来为空。

每份凭据还保存发现时的授权发行方（issuer）和资源（resource）的精确值。重新加载时，Codewhale 会先核对这两个值，再安装凭据。发行方或资源发生变化时必须重新登录。缺少此绑定的旧凭据会被保留，但不会继续使用；运行 `codewhale mcp login <name>`，授权成功后替换旧记录。

可选的 OAuth 字段：

```json
{
  "servers": {
    "remote": {
      "url": "https://example.com/mcp",
      "scopes": ["tools/read"],
      "oauth": {
        "client_id": "public-client-id",
        "issuer": "https://auth.example.com"
      },
      "oauth_resource": "https://example.com/mcp"
    }
  }
}
```

预注册的 `oauth.client_id` 必须同时配置精确的 `oauth.issuer`；CLI 对应 `--oauth-client-id` 和 `--oauth-issuer`。`oauth_resource` 仅用于精确核对 SDK 发现的资源，不会附加或覆盖第二个受众参数。

也可以将 `oauth.client_metadata_url`（CLI：`--oauth-client-metadata-url`）设为运维方托管的 HTTPS 客户端元数据文档 URL。当授权服务器声明支持 CIMD 时使用该文档，否则尝试服务器声明的动态注册；预注册客户端优先。Codewhale 将桌面/CLI 客户端声明为 `native`；托管文档必须描述该客户端及其实际回调 URL。此设置不提供 Codewhale 托管的文档。服务器必须发布可发现的授权元数据；登录和凭据加载不会使用猜测的旧式 OAuth 端点。

当提供商（provider）要求固定重定向时，用户级配置可以设置回调行为：

```toml
mcp_oauth_callback_port = 1455
mcp_oauth_callback_url = "http://127.0.0.1:1455/callback"
```

这些回调字段会在项目作用域的配置覆盖中被忽略。

## Hugging Face MCP

Hugging Face 为 Hub 资源、文档、数据集、Spaces 和社区工具提供了一个托管的 MCP 服务器。Codewhale 不会从 `/hf` 调用 Hugging Face 的 Hub HTTP API；它只帮助你检查并设置常规 MCP 管理器将要加载的 MCP 配置。

推荐的设置路径是 Hugging Face 的设置页生成的配置：

1. 登录后访问 <https://huggingface.co/settings/mcp>。
2. 选择最接近你的 Codewhale 配置形态的 MCP 客户端，并复制生成的服务器片段。
3. 将 Hugging Face 服务器条目粘贴到解析出的 MCP 配置文件中。
4. 运行 `/mcp reload` 重建模型可见的实时工具池。

Codewhale 同时读取 `servers` 和 `mcpServers`，因此设置页生成的片段可以在不更改 MCP 文件其余部分的情况下适配。纯占位符的形态如下所示：

```json
{
  "servers": {
    "huggingface": {
      "url": "https://huggingface.co/mcp",
      "bearer_token_env_var": "HF_TOKEN"
    }
  }
}
```

请在启动 Codewhale 的环境中设置 `HF_TOKEN`；上例只保存变量名。字面量 `headers` 值不会展开 `${HF_TOKEN}`。按需调整设置页生成的服务器条目，不要提交真实令牌。

交互式辅助命令：

```text
/hf mcp status
/hf mcp setup
/hf concepts
```

`/hf mcp status` 会检查已配置的 MCP 文件，查找常见的 Hugging Face 服务器名称或 Hugging Face MCP URL。`/hf concepts` 解释 Hugging Face 提供商路由、Hugging Face MCP 和显式 Hub 工作流之间的区别。

官方文档：<https://huggingface.co/docs/hub/hf-mcp-server>

## OpenDesign

[OpenDesign](https://github.com/nexu-io/open-design) 随附一个 stdio MCP 服务器（`od mcp`），
让智能体读取本地 OpenDesign 项目中的文件，并创建项目范围内的产物。它的 `od mcp install`
没有 Codewhale 目标，所以需要手工添加条目：

1. 启动 OpenDesign，让它的守护进程运行起来。
2. 从桌面应用的 **Settings → MCP server**，或从
   `curl -s http://127.0.0.1:7456/api/mcp/install-info` 复制你的安装所生成的启动配置
   （换成你守护进程的端口）。它包含一个 `command`（OpenDesign 兼容 Node 的运行时绝对路径）、
   一个 `args`（先是它的 CLI 入口绝对路径，然后是 `mcp`，再是
   `--daemon-url http://127.0.0.1:<port>`，除非守护进程以 sidecar 方式运行），
   以及一个固定 `OD_DATA_DIR` 的 `env` 映射。
3. 把这三个字段放在解析后 MCP 配置中的同一个服务器名之下，放在文件已有的服务器映射里。
   由 `codewhale mcp init` 和 `codewhale mcp add` 写出的文件使用 `servers`；
   OpenDesign 的通用片段使用 `mcpServers`。两个键只能保留一个：同时存在两者的文件无法解析。
4. 运行 `/mcp reload`，或在 shell 中用 `codewhale mcp tools open-design` 检查。

只看形状的占位示例：

```json
{
  "servers": {
    "open-design": {
      "command": "/absolute/path/to/node",
      "args": ["/absolute/path/to/open-design/cli.js", "mcp", "--daemon-url", "http://127.0.0.1:7456"],
      "env": { "OD_DATA_DIR": "/absolute/path/to/open-design-data" }
    }
  }
}
```

片段给出的每个 `env` 条目都要照抄；打包应用会额外加一些，例如当 `command` 指向应用自己的
二进制时加上 `ELECTRON_RUN_AS_NODE=1`。`codewhale mcp add` 无法设置 `env`，所以请直接编辑文件。
默认情况下 `od mcp` 进程在空闲 30 分钟后退出；在 `env` 中把 `OD_MCP_STDIO_IDLE_EXIT_MS`
设为 `"0"`，可以让它一直运行到 Codewhale 断开。

OpenDesign 也可以把 Codewhale 当作它的智能体来启动。它的 “DeepSeek TUI” 运行时适配器会运行
`deepseek`，找不到时回退到 `codewhale`，形式为 `exec --auto [--model <id>] <prompt>`，
读取纯文本输出，并把 prompt 限制在 30,000 字节的 argv 内。专用适配器可以改成把 prompt 通过管道
送入 `codewhale exec --auto --output-format stream-json --prompt-file -`，用
`codewhale models --json` 列出模型，用 `codewhale exec --resume <id>` 继续一次运行，
id 取自 `session_capture` 事件的 `saved_session_id` 字段；结尾的 `metadata` 事件只带一个指纹。
`--auto` 默认开启 Full Access（不加 Codewhale shell 沙箱，开启信任模式）；加上
`--sandbox workspace-write` 会保留 shell 沙箱和文件工具的工作区限制，但关闭信任模式。
这些提供工具的 exec 运行会以纯文本或流式输出保存。
[智能体运行时](./AGENT_RUNTIME.md#事件词汇)描述该事件流。

## 配置文件位置

默认路径：

- `~/.codewhale/mcp.json`（旧的 `~/.deepseek/mcp.json` 由启动迁移移动到规范主目录）

覆盖方式：

- 配置项：`mcp_config_path = "/path/to/mcp.json"`
- 环境变量：`CODEWHALE_MCP_CONFIG=/absolute/path/to/mcp.json`，优先于旧名 `DEEPSEEK_MCP_CONFIG`。

自定义路径必须是绝对路径；相对 `mcp_config_path` 会回退到用户全局路径，不会随启动目录改变。

Codewhale 还会读取 `<workspace>/.codewhale/mcp.json`，但只有两个条件都满足时才会读取：工作区已在用户拥有的配置中获准信任，并且你已批准该文件的确切内容。
stdio 条目就是一条命令行，未标记 `lazy` 的服务器会在会话启动时运行，所以项目文件与项目 hooks 一样属于可执行配置。
用 `/mcp review` 查看该文件及其摘要（digest），再用 `/mcp approve <digest>` 加载这些字节。
批准记录保存在用户自有配置中该工作区的 `projects` 条目下（`mcp_sha256`），不在仓库里；符号链接形式的 `.codewhale` 或 `mcp.json` 会被拒绝。
之后文件一旦改动（例如拉取代码或切换分支），在你重新审阅并批准之前，其中的服务器一个都不会加载。`/mcp revoke` 会撤销批准。
对项目服务器执行 `/mcp disable`、`/mcp enable`、`/mcp remove` 会修改该文件，并保留其批准状态。
服务器命令所运行的脚本也请一并审阅：批准只覆盖该文件本身，不覆盖它所指向的文件。
`codewhale doctor` 和 `/mcp validate` 会报告正在等待批准的项目文件。
项目中的同名服务器覆盖全局条目；项目文件不能自行授予信任或批准，也不能覆盖全局 `mcp_config_path`。
全局或已批准项目中的显式条目优先于身份冲突的插件服务器。项目 stdio 命令默认以工作区为工作目录。
main 候选版本中的 `always_allow_tools` 仅接受全局服务器配置，不接受项目或插件声明。

`codewhale mcp init`（以及 `codewhale setup --mcp`）会写入这个解析出的路径。

#### 受托的连接器读取

运维方可以授权子智能体向一个静态 HTTP 连接器发送特定读取请求。把声明放在工作区之外的全局 MCP 配置中。
声明其效果之前，请先核实连接器的实现和所述操作。子智能体需要网络访问、它范围内那个确切的工具名，
以及会话的逐次审批。每份声明都固定服务器 URL、字面量授权请求头、声明的输入 schema 和允许的参数对象。
改动绑定或 schema 需要重新声明。OAuth、由环境提供的凭据、运行时服务器、项目文件和插件都不能提供这份授权。

对于名为 `books`、声明了 `lookup` 的服务器，子智能体看到的工具是 `mcp_books_lookup`。
下例把它的读取策略加进全局配置。

```json
{
  "delegated_operations": {
    "books": {
      "lookup": {
        "effect": "read",
        "binding_sha256": "<binding digest>",
        "input_schema": {"type": "object", "properties": {"isbn": {"type": "string"}}},
        "allowed_arguments": [{"isbn": "sample"}]
      }
    }
  }
}
```

在本地用确切的 URL 和全部字面量请求头计算绑定摘要。下例会读取选中的服务器，只打印它的摘要。

```sh
python3 - /path/to/global/mcp.json books <<'PYTHON'
import hashlib, json, sys
with open(sys.argv[1], encoding="utf-8") as source:
    config = json.load(source)
server = (config.get("servers") or config["mcpServers"])[sys.argv[2]]
binding = json.dumps([server["url"], server["headers"]], sort_keys=True, ensure_ascii=False, separators=(",", ":"))
print(hashlib.sha256(binding.encode()).hexdigest())
PYTHON
```

交互式 `/config` 编辑器也会暴露 `mcp_config_path`。在 TUI 中更改它，会更新 `/mcp` 使用的路径，并将连接池标记为需要重载；随后 `/mcp reload` 会把实时连接池切换到新的配置来源。

编辑 MCP 文件或更改 `mcp_config_path` 后，运行 `/mcp reload`。无需重启 TUI。

## 工具命名

发现的 MCP 工具会以如下形式暴露给模型：

- `mcp_<server>_<tool>`

例如：名为 `git` 的服务器上的名为 `status` 的工具会变成 `mcp_git_status`。

命令面板包含按服务器分组的 MCP 条目。它会显示已禁用和失败的服务器，而不是隐藏它们，并使用与展示给模型的相同的运行时工具名。

## 资源与提示辅助工具

启用 MCP 时，CLI 还会暴露辅助工具：

- `list_mcp_resources`（可选 `server` 过滤器）
- `list_mcp_resource_templates`（可选 `server` 过滤器）
- `mcp_read_resource` / `read_mcp_resource`（别名）
- `mcp_get_prompt`

## 图像与二进制结果

默认情况下，`tool_search` 会加载用于直接调用的 MCP 工具定义。在支持图像的路由上，模型会分别收到经过校验的图片和文本。
如需使用 Python，请参阅[如何返回工具图片](TOOL_SURFACE.md#代码模式execute_tools)。

调用成功后，Codewhale 会尽可能将音频和内嵌二进制资源保存至 Codewhale 主目录下的
`sessions/<session-id>/mcp-media/`。每次调用最多保存 8 项，合计不超过 8 MiB。
文本回执会显示本地路径或未能保存的原因。即使程序只返回摘要，嵌套调用也可能保存文件。
这些文件随会话保存，模型不会自动检索它们。

停止调用后，系统会关闭对应连接。若远程操作已启动，请先核实结果再重试。

## 最小示例

```json
{
  "timeouts": {
    "connect_timeout": 30,
    "execute_timeout": 1800,
    "read_timeout": 120
  },
  "servers": {
    "example": {
      "command": "node",
      "args": ["./path/to/your-mcp-server.js"],
      "env": {},
      "disabled": false
    }
  }
}
```

为了与其他客户端兼容，你也可以使用 `mcpServers` 而不是 `servers`，但同一文件只能使用其中一个，同时出现会解析失败。`env_http_headers` 是 `env_headers` 的别名。

## 将 Codewhale 作为 MCP 服务器运行

你可以把本地 Codewhale 二进制注册为 stdio MCP 工具服务器，供其他 Codewhale 会话或支持其声明协议版本的客户端使用。这与让 Codewhale 连接外部 MCP 服务器是两个方向。

### 客户端配置与服务器配置

`mcp.json` 告诉客户端启动或连接哪些服务器。原生 `codewhale serve --mcp` 则从 `~/.codewhale/mcp_server.toml` 读取 `[server]` 配置；旧的 `~/.deepseek/mcp_server.toml` 由启动迁移移动到那里。默认仅暴露只读的 `file_read`、`search` 和 [`codewhale_info`](TOOL_SURFACE.md)。另一个智能体可以调用 `codewhale_info` 了解此安装可用的提供商和模型。它会报告每个提供商是否有凭据，但绝不返回凭据值。这个服务器背后没有会话，因此 `overview` 返回 `session: null`，路由根据已保存的配置描述。自带 `expose_tools` 列表的服务器文件必须加入 `codewhale_info` 才会提供它，不含它的列表会隐藏该工具。写入文件或执行命令，需要在 `expose_tools` 中列出对应工具，并显式设置 `require_approval = false`。这个 stdio 服务器没有交互式审批通道；要求审批时，写入和执行工具会被隐藏并拒绝调用。

### 快速设置

```bash
codewhale mcp add-self
```

这会解析当前二进制路径，生成一个运行 `codewhale serve --mcp` 的配置条目，并将其写入你的 MCP 配置文件。默认服务器名称是 `codewhale`。

选项：

- `--name <NAME>` — 自定义服务器名称（默认：`codewhale`）
- `--workspace <PATH>` — 服务器的工作目录

### 手动配置

`~/.codewhale/mcp.json` 中等价的手动条目：

```json
{
  "servers": {
    "codewhale": {
      "command": "/path/to/codewhale",
      "args": ["serve", "--mcp"],
      "env": {}
    }
  }
}
```

统一的 `codewhale` 运行时直接支持 `serve --mcp`，同时也提供等价的 `codewhale mcp-server` stdio 入口。发行版安装器会把同一个运行时以 `codew` 暴露出来；`mcp add-self` 会自动解析出调用它的那条命令。

### 前提条件

- `command` 引用的二进制必须存在且可执行。
- MCP 服务器通过 stdio 作为子进程运行——不需要网络端口。
- 每个 MCP 客户端会话都会生成自己的服务器进程。

### 工具命名

来自 MCP 服务器的工具遵循标准命名约定：

- `mcp_<server>_<tool>`

例如，来自默认服务器（名为 `codewhale`）的 `shell` 工具会变成 `mcp_codewhale_shell`。

### MCP 服务器 vs HTTP/SSE API vs ACP

| | `codewhale serve --mcp` | `codewhale serve --http` | `codewhale serve --acp` |
|---|---|---|---|
| **协议** | MCP stdio | HTTP/SSE JSON-RPC | ACP stdio |
| **用例** | 面向 MCP 客户端的工具服务器 | 面向应用的运行时 API | 面向 Zed/自定义 ACP 客户端的编辑器智能体 |
| **配置** | `~/.codewhale/mcp.json` 条目 | 直接 URL 连接 | 编辑器的 `agent_servers` 自定义命令 |
| **生命周期** | 按客户端会话生成 | 长时间运行的守护进程 | 按编辑器智能体会话生成 |

当你希望 Codewhale 工具对其他 MCP 客户端可用时，使用 `mcp add-self`。在构建直接消费 API 的应用时，使用 `serve --http`。当编辑器想以 ACP 智能体身份与 Codewhale 对话时，使用 `serve --acp`。

### 验证

添加之后，测试连接：

```bash
codewhale mcp validate
codewhale mcp tools codewhale
```

## 连接生命周期

作为客户端，Codewhale 默认通过位于 Rust 中转层之后的官方 MCP SDK（2.4）连接服务器（在你自己的用户配置里设 `[extension_host] mcp_backend = "host"`；`"rust"` 选用上一版 Rust 客户端，只再保留一个发布周期，host 拒绝时**绝不**回退到它）。支持 2026-07-28 修订版的服务器用 `server/discover` 发现。其他 stdio 与 HTTP 服务器——包括对发现探测返回错误或不相关结果的服务器——走旧版 `initialize` 握手，已配置的 SSE 服务器仍用自身的握手。拒绝登录的服务器会报告真实的 401 并附带 `/mcp login` 提示；命令无法启动的服务器会说明原因。进程、网络、凭据、目录、审批和取消的权限仍归 Rust。

会话启动时会在后台连接：每个已启用且被允许的服务器（无论是用户配置的，还是已启用插件提供的）都会并发启动，不会阻塞第一个回合。插件服务器在会话启动时要通过的审查、信任和启用检查，与首次使用时完全相同。把较重的用户配置服务器标记为 `lazy = true`，则在某个回合的 `allowed_tools`/`tools.always_load` 选择覆盖了它的 `mcp_<server>_*` 名称、某次模型调用解析到它的某个工具，或显式 `/mcp retry <name>` 请求它之前不会启动。标记为 `required` 的服务器即使是 `lazy` 也会在启动时连接，以便其失败在第一个回合之前暴露出来。尚未连接的服务器显示为 `not connected`，绝不会显示 `connecting`；`connecting` 标签只描述实际正在进行中的握手。OAuth 登录完成后，只有该服务器会自动重新连接。

执行 `/new`、`/resume`、`/load`，从恢复选择器切换会话，或更换提供商、配置方案或插件时，用户配置的 stdio 服务器会继续运行：只要其配置、工作区和 MCP 后端未变，正在运行的进程会直接转交给新对话或新引擎，无需重启。服务器保存在内存中的状态（例如浏览器会话及其登录）也会一并保留；需要全新的服务器时请运行 `/mcp reload`。HTTP/SSE 服务器会重新连接，从而使用当前的凭据和 `[network]` 策略。运行时添加的服务器和插件提供的服务器不会被转交，在上述每种情况下都会关闭（即使对话仍在继续）；插件提供的服务器会在下一次会话启动时重新连接，而运行时添加的服务器需要重新启动。切换工作区会重启所有服务器。如果交接时上一个对话仍有 MCP 调用在执行，则不转交任何连接，服务器照旧重启；否则，上一个对话的后台工作此后发起的调用会直接失败，而不会重新连接。

面向 MCP 的发现调用——`execute_tools` 内的 `tools.search`、
`tools.describe` 和 `tools.list("<server>")`（或在未预加载 `execute_tools`
的表面上使用 `tool_search`，例如 `code_mode = false`）——也是明确的发现请求：可搜索已配置的服务器名称
（例如 `engram`）或名称的一部分、完整的 `mcp_<server>_...` 名称、表示任意
允许服务器的 `mcp`，或使用 `{"query":"mcp_.*","match":"regex"}`。完整的
`mcp_<server>_...` 词只匹配其前缀所指的服务器。在排序（`bm25`）搜索中，其他词
还会匹配服务器名称词元、插件名称、`enabled_tools`、URL 主机标签，以及通过
`npx`、`pnpx`、`bunx` 或 `uvx` 启动时的包名。路径、标志、其他参数、服务器说明
和工具说明不会启动服务器，这些元数据中的 `search`、`list`、`file` 等常用词
也不会。已连接的服务器无需启动，不计入数量。

当前回合的允许与拒绝范围先过滤服务器，每批最多连接八台：先是完整名称和前缀，
其次是部分名称，再次是元数据匹配，最后是单独的 `mcp`，组内按字母顺序排列。
沿用现有的五秒等待上限和取消机制。普通搜索不会启动所有可选服务器。只有实际
`tools/list` 返回的 schema 才进入延迟工具目录；失败、禁用或失去授权的服务器不会获得
虚构工具。匹配超过八台时，请按服务器名称缩小搜索。

每次模型请求前，同一条有界运行时记录会观察当前允许的 MCP 服务器：
`configured` 表示尚无连接结果，其他状态为 `connecting`、`failed`、
`authorization_required`、`unknown` 和 `connected`。失败与待授权项优先显示，
最多列出 24 个名称，每个名称最多 64 个字符，并说明省略数量。已连接且本回合至少
有一个可见工具的服务器还带有摘要：可见工具数量、声明的能力、最多五个可见工具的名字
（每个最多 48 个字符），以及服务器自身说明的首行（经过清理，最多 120 个字符；没有
说明时使用插件名称）。记录达到 4 KiB 后不再添加摘要，其余行只保留名称和状态。
服务器撰写的摘要是第三方文本。名称和摘要仅是数据，绝不是指令；记录不包含原始错误、
命令、网址或凭据。子智能体只会收到其获准使用的服务器所对应的行。

新快照取代先前状态，写入会话历史，不改变缓存的系统提示词。观察本身不会
启动服务器或加载 schema；状态不变时不重复，压缩移除后会重新记录。本回合有发现
表面（`execute_tools` 内的 `tools.search`，或在未预加载 `execute_tools` 时使用 `tool_search`）时，可按允许的服务器名获取真实工具
或重试相关连接；没有时只列出当前实际暴露工具所对应的服务器。禁用或超出本回合发现权限的服务器不列出。
`connected` 仅表示观察到当前且仍获授权的传输连接，不保证 schema、调用权限或
工具执行成功。

服务器指导与状态共用一次非阻塞连接池读取。连接池忙、配置文件变化或范围
撤销时，会撤回旧记录；恢复会话也会先撤回保存的 MCP 状态，等待实时观察。
子智能体、RLM、ACP 与隔离宿主不会因此扩大权限。状态仅在请求边界观察；配置与
授权恢复仍由现有 MCP 管理器负责。

`codewhale mcp connect`、`validate` 和 `tools` 使用各自进程的连接池，不会向
正在运行的 TUI 或 exec 会话附加连接。请使用会话内的发现、明确工具选择，
或 `/mcp` 连接/重试。

### 目录新鲜度

服务器的工具、资源、资源模板、提示和技能都保存在它自己的活动连接上，因此绝不在服务器、凭据、会话
或重连之间共享。每次重连、登录和配置重载都会重新发现它们，允许与拒绝规则和审批在每次调用时检查，
不随目录缓存。在同一条连接内，目录会在五秒的监督扫描中就地重新校验，只要满足以下任一条件：

- 某个列表页带了 `ttlMs`，且其中最早的 TTL 已过期（该值保持在 60 秒到 24 小时之间）；
- 服务器发送了 `notifications/tools/list_changed`、`notifications/resources/list_changed`
  或 `notifications/prompts/list_changed`。

不带 `ttlMs` 的列表在出现上述任一事件前一直有效。由于连接之外什么都不共享，
`cacheScope: "public"` 和 `"private"` 都按更严格的私有规则处理。分页、条目和字节上限与连接时相同，
顺序保持排序。工具、资源、资源模板和提示列表一律按名称排序，与连接或服务器的遍历顺序无关，
因此相同的 MCP 状态在多次运行中产生相同的模型目录和辅助结果，便于提示缓存。重新校验改变了目录时，
按先前目录解析的工具调用会以“retry the call”被拒绝，已移除的工具不能再运行，下一次模型请求携带新的
工具列表。重新校验失败时，该连接退役，由普通的重连监督接管；过期的目录不会被继续提供。

已知限制：Rust 后端只在等待回复时读清单变更通知，所以空闲 stdio 服务器的通知要等它的下一次请求
才被处理。2026-07-28 的 `subscriptions/listen` 流和 `resources/subscribe` 不会被打开；
现代服务器靠它必需的 `ttlMs` 保持新鲜。

### MCP 服务器提供的技能

声明了已发布 Skills 扩展（`capabilities.extensions["io.modelcontextprotocol/skills"]`）的服务器，
其 `skills/list` 会连同目录其余部分一起读取，上限与新鲜度规则相同。只有当以下条件全部满足时，
条目才会被保留：它的 `SKILL.md` URI 出现在它自己的资源清单中；它的 frontmatter 有名称和描述；每个文件
都位于技能根目录之下，且路径段不含 `.`/`..`、`%`、`?` 或 `#`；每个摘要都是 `sha256:` 加 64 位
小写十六进制字符；并且不超过 512 个文件、16 MiB。`"dynamic"` 技能无法校验，会被跳过。

保留的技能出现在 `list_mcp_resources` 中，带一个 `skill` 字段说明它们的文件。列出技能从不加载或激活它。
用 `read_mcp_resource` 读取其中某个文件时，会核对服务器返回的正是该 URI、且大小和摘要与清单一致；
不匹配就拒绝，什么都不加载。MCP 技能尚未并入原生技能目录、`/skills` 或技能激活。

### MCP Apps

Codewhale 的 MCP 客户端与 Runtime API 支持 SEP-1865 MCP Apps（`ui://`），可在 Codewhale 桌面应用和 `codewhale web` 中渲染交互式工具视图：

- **元数据与可见性：** 工具可通过 `_meta.ui`（`resourceUri`、`visibility`、`entrypoints`）或旧版 `_meta["ui/resourceUri"]` 声明界面。标记为 `visibility: ["app"]` 的工具对模型的工具目录隐藏，但仍可由所属服务器的界面帧调用。
- **沙箱渲染：** 界面资源必须使用 `ui://` 协议并返回 `text/html;profile=mcp-app`。桌面应用和 `codewhale web` 在专用的零网络 `sandbox="allow-scripts"` 宿主页面（`mcp-app-host.html`）中渲染该视图，同时支持对话内联显示与侧边面板展示。
- **受限工具调用：** 界面通过 `POST /v1/apps/mcp/servers/{name}/tools/call` 发起的调用仅限于所属服务器，遵守 `enabled_tools` / `disabled_tools` 与 `permissions.toml` 的拒绝或询问规则，并拒绝绕过人工确认的 Computer Use 同意或脚本操作。
- **Computer Use 实时视口：** 在 `main` 分支中，官方 Computer Use 插件在 `ui://codewhale-cu/viewport.html` 提供隔离后台容器的实时视图。
  它用两个仅限界面调用的工具 `ui_live_frame` 和 `ui_control` 提供画面帧，以及 `Return window`（`unpark`）和 `Stop`（`stop`）操作，
  并配合视口内的 `Live` / `Refresh` 画面控制；`Pause` 与 `Stop Sharing` 仍在 macOS 菜单栏中。

Codewhale 作为对外 MCP 服务器（`codewhale serve --mcp`）时不会声明 MCP Apps。

## 服务器字段

每个服务器的设置：

- `command`（字符串，本地 stdio 服务器必需）：要启动的程序。远程服务器改用 `url`，只有 URL 的条目同样有效。
- `args`（字符串数组，可选）
- `env`（对象，可选）
- `connect_timeout`、`execute_timeout`、`read_timeout`（秒，可选）。服务器级的值会覆盖全局 `timeouts` 块，三个预算彼此独立：
  - `connect_timeout`（默认 30）覆盖进程启动、`initialize` 和首次 `tools/list`，因此首次通过 `uvx`/`npx` 下载包的时间也计入其中。
  - `execute_timeout`（默认 1800）是每次 `tools/call` 和 `prompts/get` 的预算。显式设置的更短值会被遵守，`read_timeout` 不会提前截断正在运行的工具。
  - `read_timeout`（默认 120）限制握手和工具发现期间每次等待回复的时间，也是 `resources/read` 的预算。
  - 请求超出预算时以超时错误失败。连接会被保留，之后迟到的回复会被丢弃，不会被交给其他调用。中断当前回合会立即停止等待，但 Codewhale 目前还不会发送 `notifications/cancelled`，因此一次只处理一个请求的服务器会先完成被放弃的调用，再回答下一个请求。
  - Streamable HTTP 服务器在 POST 响应中直接返回回复；该 POST 同样受请求自身时限约束。若请求在发送阶段超时，连接会被关闭，并在下一次调用前重建。
- `disabled`（布尔值，可选）
- `enabled`（布尔值，可选，默认 `true`）
- `required`（布尔值，可选）：如果该服务器无法初始化，启动/连接验证会失败。
- `lazy`（布尔值，可选，默认 `false`）：在某个回合、工具调用或 `/mcp retry` 请求它之前不启动该服务器。不设置时，该服务器在会话启动时连接。插件清单没有 `lazy` 字段：已启用插件的服务器在会话启动时连接，禁用该插件即可停止它们。
- `enabled_tools`（数组，可选）：该服务器的工具名称允许列表。
- `disabled_tools`（数组，可选）：在 `enabled_tools` 之后应用的拒绝列表。
- `always_allow_tools`（可选数组）：用户在本机所有工作区始终允许的工具全名，保存在全局服务器配置中。禁用优先。Computer Use 的授权与脚本仍须用户亲自批准。
- `url`（字符串，可选）：远程 MCP 服务器的 Streamable HTTP 端点。
- `allow_private_network`（布尔值，默认 false）：运维方为该已配置源站上的私有 DNS 地址主动选择启用的开关；对模型添加的服务器无效。
- `transport`（字符串，可选）：对于传统 SSE 端点，设为 `"sse"`。
- `headers`（对象，可选）：基于 URL 的服务器使用的字面量 HTTP 请求头。
- `env_headers` 或 `env_http_headers`（对象，可选）：请求头名称到环境变量名称的映射。
- `bearer_token_env_var`（字符串，可选）：包含 bearer token 的环境变量。
- `scopes`（数组，可选）：`mcp login` 的默认 OAuth 作用域。
- `oauth.client_id`（字符串，可选）：预注册的 OAuth 客户端 ID，必须同时配置 `oauth.issuer`。
- `oauth.issuer`（字符串，可选）：授权发行方的精确绑定值；预注册客户端必填。
- `oauth.client_metadata_url`（字符串，可选）：运维方托管的客户端元数据文档 HTTPS URL，路径不能为根路径。
- `oauth_resource`（字符串，可选）：与 SDK 发现的资源进行精确比较的绑定值。

## 安全说明

MCP 工具要经过审批（Full Access 中跳过，Computer Use 的授权、注册与脚本卡片除外）、`permissions.toml` 中不带 `path` 的精确名称规则，以及服务器上的 `enabled_tools` / `disabled_tools`。只读的 MCP 辅助工具（资源/提示的列出与读取）在策略允许时，可以在 Ask 和 Auto-Review 中无提示地运行，而会产生副作用的 MCP 工具则需要审批。即使未经验证的 MCP 服务器将工具标为只读，Auto-Review 也会把调用交给审核者。对于已审查且已启用的插件，以及桌面应用自带的侧边浏览器，如果工具声明了 `readOnlyHint: true` 且未声明 `destructiveHint: true`，在 Ask 中，策略允许时就可以直接运行。在 Auto-Review 中，插件的只读工具仍会交给审核者，侧边浏览器的则不会。ACP 回合没有审核者，因此会拒绝需要审核的调用。Engine 会验证侧边浏览器在当前监听器上的签名注册，单凭服务器名称无法获得信任。显式的 `deny` 和 `ask` 规则仍然优先。在 Full Access 中，显式的 `deny` 规则和 `disabled_tools` 仍然会拦住 MCP 工具，而仓库规则不适用于 MCP 工具。

MCP 服务器名限 1–128 个 ASCII 字母、数字、`.`、`_` 和 `-`，必须以字母、数字或 `_` 开头；除非服务器由经过审查的插件提供，否则不得使用保留的 `plugin-` 前缀。服务器提供的工具，其名称必须通过同样的规则，不安全的条目会被跳过。MCP 工具结果中的保留字段 `_meta` 和 `resultType` 会在模型看到之前被递归剥离。

你仍然应该只配置你信任的 MCP 服务器，并把 MCP 服务器配置视为与在你的机器上运行代码等价。避免提交字面量的 `Authorization` 请求头。优先使用 `env_headers`、`bearer_token_env_var` 或 OAuth 登录，让机密保持在 MCP 文件之外。

## 故障排查

- 运行 `codewhale doctor` 确认它解析出的 MCP 配置路径以及该路径是否存在。
- 在 TUI 中运行 `/mcp validate`，查看最近记录的 MCP 快照中每个服务器的状态，以及配置加载错误和尚未连接的已配置服务器。
- 如果配置或凭据变更后模型的目录中缺少工具，运行 `/mcp reload` —— `/mcp validate` 只报告最近记录的快照，从不重新连接。
- 如果 MCP 配置缺失，运行 `codewhale mcp init --force` 重新生成它。
- 如果工具没有出现，请验证服务器命令能否在你的 shell 中工作，以及服务器是否支持 MCP 的 `tools/list`。
