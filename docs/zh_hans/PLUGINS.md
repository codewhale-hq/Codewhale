# 安装插件

> 英文原文：[PLUGINS.md](../PLUGINS.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

你添加到 Codewhale 的一切都叫插件。skill、MCP connector（连接器）和 hook 各自是一个插件，
或是插件的一部分，并各有一个种类：Skill、Connector、Hook、Command。你手动设置的 skill 是 Skill 类插件，
你配置的服务器是 Connector 类插件，你配置的 hook 是 Hook 类插件。它们仍在原处管理：终端的
Plugins → Skills、Connectors、Hooks，桌面端的 Customize › Skills、Connectors、Hooks；文件、
信任规则和命令（`/skills`、`/mcp`、`/hooks`）都不变。把所有种类合并到单个插件列表属于后续规划，当前尚未提供；目前种类标签只出现在插件包详情里的各个部分上。“Connection”（连接）一词专指模型提供商或
另一个 agent，不是插件的一种。

想做一个插件包，先从[编写你的第一个 Codewhale 插件](./PLUGIN_AUTHORING.md)
和里面可运行的 Skills 示例入手。

本文是 `/plugin install` 这条入口链路的分步说明（v0.9.4，#5182）。
插件包的格式、发现、校验，以及信任/启用生命周期，仍以
[PLUGIN_BUNDLES.md](./PLUGIN_BUNDLES.md) 为准；插件包格式即 `plugin.json`、
兼容的 `kimi.plugin.json`、`.claude-plugin/plugin.json`，或旧版 `plugin.toml`。
本文讲的是文件最初怎么落盘。

版本范围：较旧的 CLI 版本把 Computer Use 作为内置功能一起发布；当前 Engine 源码候选版
已改为单独安装的普通插件。刷新目录或安装新版 Mac 助手，不会替换旧 CLI 的内置包。
完整的版本差异、目录时效和更换固定版本的步骤，见
[英文市场指南](../PLUGIN_MARKETPLACE.md#catalog-freshness-and-pinned-installs)。

## 选择要添加什么

| 你需要什么 | 用什么 | 起点 |
| --- | --- | --- |
| 通过现有工具生效、可以反复使用的指令 | 添加 skill 的插件 | `/skills`，然后 `/skill <name>`；[Skills](./SKILLS.md) |
| 经过审查的插件包，内含工作流、工具、命令或智能体配置 | 插件包 | `/plugin marketplace list`；[第一方目录](https://github.com/codewhale-hq/codewhale-plugin-marketplace) |
| 来自某个本地进程或远程服务的工具或上下文 | 添加 MCP 连接器的插件 | `/mcp`；[MCP 设置](./MCP.md) |

一个插件可以组合 skill、Markdown 命令、Fleet 智能体配置、hook、MCP 服务器和 AI 提供商的声明。
工具来自 MCP 服务器或实验性的原生插件；插件包清单里没有通用的应用界面组件。
Computer Use 的 Mac 助手和 Chromewhale 的浏览器扩展，在插件审查之后各有自己的设置流程。

MCP 连接器分两种：走 stdio 的本地进程，或走 Streamable HTTP 的远程 URL。
服务器仍支持旧版 SSE 时，也能用 SSE。
用户自己配置的远程服务器，可以使用由环境变量支撑的凭据，或使用宿主的 OAuth 登录。
插件提供的远程服务器在需要身份验证时，必须显式使用由环境变量支撑的凭据；它们不支持交互式 OAuth 路径。
安装插件既不会连接账号，也不代表某个服务可用。

本地 stdio 服务器以你的操作系统用户的权限运行。
插件清单里申请的文件系统根目录，并不会给那个进程建立沙箱。

以 [Cloudflare 的公开文档服务器](https://developers.cloudflare.com/changelog/post/2026-10-22-cloudflare-mcp-servers-retire-sse/)为例，
你可以直接配置它，也可以在还需要它的 skill 时安装 `cloudflare-docs` 插件：

```sh
codewhale mcp add cloudflare-docs --url https://docs.mcp.cloudflare.com/mcp
codewhale mcp connect cloudflare-docs
codewhale mcp tools cloudflare-docs
```

同一个服务器只选一种设置方式。`connect` 是诊断性连接，不会把工具挂到已经在运行的会话上。
在已有的终端会话里，改完配置后要执行 `/mcp reload`。

## 插件包兼容性

| 格式 | 支持的边界 |
| --- | --- |
| 原生 `plugin.json` 或旧版 `plugin.toml` | 上述经过审查的声明式适配器；[清单契约](./PLUGIN_BUNDLES.md) |
| Claude 的 `.claude-plugin/plugin.json` | skill、命令、智能体配置和 MCP 子集；hook、LSP、自定义 MCP 路径和插件根目录展开会被拒绝；[兼容性细节](./CLAUDE_PLUGIN_COMPAT.md) |
| `kimi.plugin.json` | 兼容的 skill、命令、智能体和 MCP 声明；不支持的运行时字段会失败关闭 |
| 本地 DSH 包 | 通过 `/plugin import dsh` 显式预览并按精确哈希导入；实验性的原生运行时，不等于全面兼容 DSH，也不代表已通过发布资格；[当前证据与限制](../DSH_PLUGIN_COMPAT.md) |

原生 TypeScript 插件要求 `[features]` 下的 `extension_host = true`，并需要重新做能力审查。
LSP、申请的文件系统根目录和生命周期变更，目前只做清单展示。
第三方 DSH 插件能否导入成功，并不说明它的完整工作流已经确立。
导入的 DSH 插件界面，只在 Engine 允许的席位上提供（[详情](../DSH_PLUGIN_COMPAT.md#plugin-ui-dshclient)）。
其他应用的插件目录和凭据不会被借用。

`/plugin suggest <task>` 是一个本地、只读的配套命令。
它会按名称、关键词、描述、所含 skill 名和声明的主机，给已安装的插件包与可用的市场目录排序，
包括内置目录快照，以及你用 `/plugin marketplace add` 添加的目录。
它还会说明匹配的原因，并给出下一步：审查、启用，或从目录安装。
但它自己从不安装、信任或启用插件包。

## 已保存的市场列表大小

`marketplaces.json` 里所有目录合并后最多可用 1 MiB。
Codewhale 按保存后的样子计数，包含 JSON 格式化。
如果某个目录会超出上限，Codewhale 保留原来的列表。
可以换一个更小的目录，或先删掉不再需要的目录再重试。
这项检查不会动那些已经超出上限的文件。

## Codewhale 如何推荐插件

Codewhale 在插件上只帮忙，不推销。规则如下：

- **Plugins 界面先显示你已有的插件。** 筛选项依次是已安装、插件市场、技能、连接器、
  钩子和命令。在你自己的插件下面，“已安装”最多列出三项可以添加的内容：
  Computer Use、Playwright 和 Chrome DevTools。已经添加的，或你选择不再推荐的，
  不会出现；这里还有打开完整插件市场的入口。选中一项会先显示它做什么、能访问什么，
  在你确认之前不会下载或添加任何东西。插件市场里的每一行都写明作者，
  不能安装时会说明原因。
- **只有一处会主动提示。** 当你发送的任务匹配到某个已安装但闲置的插件，
  或某个你还没有的目录候选项时，可以弹出一条安静的 toast，
  例如 `/plugin trust supabase` 或
  `/plugin marketplace install <catalog> supabase`。你打字时什么都不会出现，
  插件推广内容也不会被塞进你的消息里。
- **只有一个开关。** 关掉 `contextual_tips` 之后，任何地方都不会再出现插件引导。
  必须出现的通知和你自己执行的 `/plugin` 命令照常可用。
- **只有一份配额。** 插件推荐与其他提示共用每会话的引导配额。
  在交互式 TUI 里，模型每个会话可以调用一次 `request_plugin_install`，
  请你审查任务需要的某个插件；第二次调用会失败。
  Exec、ACP 和 runtime-API 会话拿不到这个工具。
- **内置插件从不作为推荐出现。** 先在 `/plugin list` 和 Plugins 检查已有插件。
  较旧的 CLI 版本把 Computer Use 作为内置功能一起发布；当前版本从目录安装它。
  见[跨版本的 Computer Use](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)。
- **桌面端会在对话里询问。** 桌面端智能体可以提一个问题，让你连接连接器列表里的
  某个服务，或审查 Codewhale 目录里的某个插件，桌面端会把它显示为 setup card。
  **Not now** 会在该会话内为这个服务或插件结案：重复的推荐会被直接答以
  **Not now**，不会展示出来。你仍然可以在 Connectors 或 Plugins 里设置它。
  Codewhale 重启后会忘掉这个答复。Computer Use 不走这条路：卡片会把你送到设置里开启它。
- **只认具体词。** 泛化词（accessibility、browser、chrome、docs、screenshot、
  web、wiki 等）和 Codewhale 自己的词汇（agent、code、data、MCP、model、
  session、tool）永远不触发推荐，所以问 MCP 服务器为什么卡住，不会冒出某个
  厂商的插件。有辨识度的名称、短语和域名照常匹配。匹配器和市场的
  `check-marketplace.mjs` 共用同一份停用词表。
- **只推荐本机跑得起来的。** 插件的 `when.os` 若排除了当前操作系统，就不会被推荐。
- **审查后再操作。** 模型请求的那一行提供 Review，打开 Plugins 中的插件或市场目录。
  点击本身不会安装、信任或启用；仍需选择目录中的显式操作并审查已安装的内容。
- **关闭可以撤销。** 按 Esc 时，如果草稿非空，先清空草稿，然后才隐藏这一行，
  而这一隐藏只对当前会话生效。“Don't suggest again”是你显式做出的选择，
  会被持久保存。`/plugin dismissals` 会列出这两种；
  `/plugin dismissals reset [<name>]` 可以让被关闭的插件重新出现在推荐里。
- **新插件要靠自己找。** 想找新插件，就看这些文档、`/plugin marketplace list`、
  Plugins，以及下面的浏览器指南。

Codewhale 不会凭空编造远程插件 URL；缺失的插件只会从可用目录里推荐。
磁盘上的插件包有变化时，发送消息时和回合之间仍会弹出 `/plugin reload` 的 toast。

## 浏览器：选一个

操控浏览器有好几种方式。区别在于用谁的浏览器，以及它能看见什么。

| 选项 | 用的是谁的浏览器 | 适合 |
| --- | --- | --- |
| `chrome-devtools` MCP（`/mcp recommendations`） | 它自己驱动的一个 Chrome，可以包含已登录的页面 | DevTools 级别的检查和性能分析 |
| Playwright MCP（`/mcp recommendations`） | 带 `--isolated` 的全新隔离 profile | 不带你身份的脚本化流程和测试 |
| Computer Use 的浏览器工具（审查前关闭） | 它自己启动的浏览器，用独立的 profile | 更宽泛的桌面任务里的浏览器步骤 |
| Chromewhale（开发者预览版，`codewhale-hq/codewhale-plugin-marketplace`） | 你自己的、已经打开的 Chrome profile；以 unpacked 方式加载 | 读取或操作你当前正看的标签页，每次授权一个站点 |

这些都不会主动推荐给你。按任务需要自己添加。

## 来源

`/plugin install <spec>`、`codewhale install <spec>` 和 `codewhale plugins install <spec>` 用的是同一个安装器。
shell 入口不启动模型，也不需要模型凭据。三条路径都会让插件包保持停用且未受信任，
直到你显式审查并启用它们。

```sh
codewhale install git:github.com/example/plugin@v1.0.0
codewhale install npm:@example/plugin@1.0.0
codewhale install ./local-plugin
```

Git 简写只支持 GitHub 归档，ref 必须是单独的、安全的路径段。嵌套插件包请改用现成的
HTTPS 归档 URL 加 `#path=...`。npm 要求确切版本，且 tarball 里要有原生插件清单。
**不运行** git hook、npm 生命周期脚本、依赖安装，也不运行 Pi 可执行扩展。
ref 只是所请求的修订版，不是完整性签名；审查仍然绑定下载得到的确切字节。
标签会移动：需要不可变的 GitHub 选择时请固定到某个提交。固定版本的来源在更新时
仍保留那个版本。网络审批和归档安全检查不变。

```text
/plugin install ./path/to/bundle            # local directory (copied)
/plugin install github:owner/repo           # GitHub archive of the default branch
/plugin install https://example.com/x.tar.gz  # direct tarball URL
```

v1 没有注册表索引，也不做 `git clone`，只拉 tarball。
安装器的大小上限和“不允许符号链接”这两条保证，正靠这一点守住。
下载由逐域名的网络策略把关：未知主机会返回一条“需要审批”的错误，并点出主机名
（先 `/network allow <host>`，再重试）；被拒绝的主机直接中止，不碰磁盘。即使允许了某个主机，下载也不会触及本地或私有地址：每次请求和重定向都会拒绝 loopback、私有、链路本地和云元数据地址，包括解析到这些地址的主机名。

拉下来的目录树里必须**有且只有一个**插件包根目录。所谓根目录，
就是放着 `plugin.json`、兼容的 `kimi.plugin.json`、`.claude-plugin/plugin.json`
或旧版 `plugin.toml` 清单的那个目录。Kimi 插件包使用 Codewhale 兼容的 skills、commands、agents 和 MCP 声明时
会被接受；不支持的 Kimi 运行时字段会失败关闭，而不是被静默忽略。
插件包落到用户插件根目录 `~/.codewhale/plugins/<name>/`，
其中的 `<name>` 来自清单里的插件名。

Claude 插件包的元数据放在 `.claude-plugin/plugin.json`，组件放在插件包根目录。
导入器支持 skills、commands、agents，以及内联声明或写在根目录 `.mcp.json` 里的
MCP 服务器（服务器映射可以是平铺的，也可以包在 `mcpServers` 下）。
Claude 的 `http` 传输映射为 Streamable HTTP。
`.claude-plugin/marketplace.json` 目录里的相对来源，会从市场仓库的根目录解析。
整个插件包仍要接受与原生插件相同的审查哈希和路径检查。

远程 MCP 请求头可以只写出凭据的名字，不把凭据本身写进去：authorization 值只要与
`Bearer ${ENV_NAME}` 完全一致，就会转成 `bearer_token_env_var`；请求头值只要与
`${ENV_NAME}` 完全一致，就会转成 `env_headers`。导入过程不读取任何凭据值。
字面量凭据和复合模板会被拒绝。

这是一个兼容子集：hooks、LSP 声明、自定义 MCP 文件路径和
`${CLAUDE_PLUGIN_ROOT}` 展开都会被拒绝，并给出原因；不会装出半个插件。
安装远程 MCP 声明不等于完成它的身份验证。
插件贡献的远程服务器仍保留现有的显式凭据要求；这个导入器不启用插件 OAuth。

## 插件页面显示什么

打开插件，或在信任之前审查它时，会看到两页，用左右方向键切换。
标题会显示当前是第几页，底部的按键提示会写出另一页的名称。

- **第一页**用平实的话说明：插件做什么、添加什么、能访问什么，以及当前状态。
  它会列出插件启动的每个程序及其完整参数、连接的每个地址，
  以及读取或发送的环境变量名称。变量的值从不显示。
  如果连接器限制了可用的工具，这一页会列出工具名称。
  插件请求了但目前不使用的权限，会注明不使用。
  如果 Codewhale 发现了问题，或插件宿主无法运行该插件，这一页会写明问题数量。
- **第二页**是技术详情，包含哈希、ID、来源和路径、所有问题的完整文本、
  插件宿主最近的消息、你配置的设置名称，以及超时时间、是否必需等连接器设置。

`/plugin show <name>` 打印第一页，`/plugin show <name> details` 打印完整的技术文本。
两页上的确认命令相同，仍需按两次 `y` 才会确认。`codewhale plugins show`
及其 `--json` 输出保持原来的技术形式。shell 里的措辞只有 Agent Teams 变了：
在你亲自审查它之前，`codewhale plugins list`、`codewhale plugins show`
以及 `show --json` 中的 `review` 文本会说明它随 Codewhale 提供
（英文为 "comes with Codewhale"），而不是写成未记录审查人。`list --json` 的字段不变。

对已信任的插件运行 `/plugin marketplace preview` 只会显示它的页面，不会要求确认，
所以查看正在运行的插件不会把它关掉。

Agent Teams 随 Codewhale 提供，默认开启，所以它的页面会直接这样说明，
而不会写出审查人。它需要插件宿主；宿主关闭时 Agent Teams 不会运行，
对应的那一行也会写明。

## 引导流程

安装从不激活任何东西。命令把文件放好，然后直接把你带进标准的能力审查：

```text
/plugin install github:someone/neat-plugin
→ Installed plugin 'neat-plugin' to ~/.codewhale/plugins/neat-plugin.
  It is disabled and untrusted. Review its requested authority below…
  <full inventory, permissions, MCP authority render>
  /plugin trust neat-plugin <content-hash>.<capability-hash>

/plugin trust neat-plugin <paste the token>   # records the hash-bound receipt
/plugin enable neat-plugin                    # activates for this workspace
```

这里渲染的审查内容和确认 token 与 `/plugin trust <name>` 完全相同。
信任走的是严格的、绑定哈希的回执流程，不是一个仅供参考的标记。
不带 token 的 `/plugin trust <name>` 只显示审查内容，不会授予信任。
必须执行审查打印出的原样确认命令，保留内容哈希和能力哈希这两个完整值；
确认信任后，仍需单独执行 `/plugin enable <name>`。
插件包的内容或声明的能力一旦变化，回执就不再匹配，插件随之失效，直到你重新审查。

## 更新与卸载

```text
/plugin update <name>      # re-download, byte-compare, atomic swap if changed
/plugin disable <name>     # required before uninstall
/plugin uninstall <name>   # deletes the bundle and prunes its state entry
```

- `update` 会重新下载记录在案的来源。字节完全相同就什么都不做；
  有变化的插件包会被原子替换，其信任回执自动失效（哈希不再匹配），
  所以想让插件再次激活，必须重新审查。本地安装则从记录的原来源目录重新暂存副本，
  因此应保留该目录；直接修改已安装副本不会修改原来源。参见
  [本地编写循环](./PLUGIN_AUTHORING.md#4-修改并重新审查)。
- `update` 保留记录中的仓库修订、npm 版本、归档 URL 和包选择路径。
  刷新市场目录不会改变已安装包的来源。要换到更新的固定版本，见
  [英文更换步骤](../PLUGIN_MARKETPLACE.md#changing-an-installed-pin)；
  该步骤仅适用于安装器管理的用户级插件，卸载前应保留原来源与本地修改。
- `uninstall` 拒绝卸载已启用的插件（先停用），删除插件包目录，
  并移除它持久化的信任/启用记录。

## 命令行（Shell CLI）

无需启动会话，也可在命令行完成插件的完整生命周期管理：

```sh
codewhale plugins install <spec> [--json]
codewhale plugins show <name> [--json]
codewhale plugins status [name] [--json]
codewhale plugins trust <name> [--review-token TOKEN --yes] [--json]
codewhale plugins enable <name> [--json]
codewhale plugins disable <name> [--json]
codewhale plugins update <name> [--json]
codewhale plugins uninstall <name> [--yes] [--json]
codewhale plugins revoke <name> [--json]
codewhale plugins restage <name> [--json]
```

- `install` 与 `codewhale install <spec>` 使用同一安装器，安装后保持停用且未受信任。
- `show` 打印与 `trust` 相同的能力审查内容，从不询问确认，也不会授予信任。
- `update` 会重读记录的来源，并报告 `updated to <version>` 或 `already current`（若主机需要审批，则按 `install` 同样的方式提示网络审批错误）。
- `uninstall` 会先停用已启用的插件，再卸载它。在终端中未传 `--yes` 时会询问 `Remove <name> <version>? [y/N]`；非终端或使用 `--json` 时必须传入 `--yes`。

## 安全规则

- 每次安装都会带一个 `.installed-from` 来源标记。缺少这个标记的插件包，
  安装器**拒绝覆盖或删除**——手工放到 `~/.codewhale/plugins/` 下的插件包，
  永远不会被覆盖。
- tarball 有大小上限，而且会先解压到一个私有暂存目录。路径穿越（`..`、绝对路径）
  和插件包里的符号链接/硬链接都会被拒绝；等所有检查都通过，
  目标目录才会出现，这一步走的是原子重命名。
- 安装前会拿名称与内置插件包、工作区插件包比对，
  防止优先级更高的插件包被这次安装悄悄遮蔽，也防止它反过来遮蔽这次安装。
- 新装的文件一律**停用且未受信任**；启用只能走上面那套显式的信任审查。
- 内置的第一方插件（例如 `agent-teams`）会用其校验过的 `CONVERSION.json` 闭包生成只读的暂存快照，
  并在 `plugins/state.json` 还不存在时，就为全新的配置授权 `GET /v1/apps/plugins/{selector}/ui`；
  同时遵守托管策略的阻断、`CODEWHALE_DISABLE_BUNDLED_AGENT_TEAMS`，停用时立即以 `412` 撤销。
