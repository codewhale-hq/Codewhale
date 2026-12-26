# 第一方插件市场

> 英文原文：[PLUGIN_MARKETPLACE.md](../PLUGIN_MARKETPLACE.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-06。
> 2026-12-23 定点更正：起步技能定名；未做全文重译。

Codewhale 在终端界面、插件推荐与 Runtime API 共用的同一市场存储中内置了一份 `codewhale` 目录的离线快照。访问[公开的第一方插件市场](https://github.com/codewhale-hq/codewhale-plugin-marketplace)可查看最新条目及其前置条件；其中的内容可能比你当前安装的 CLI 内置快照更新。浏览目录不会拉取或执行任何插件。

```text
/plugin marketplace list
/plugin marketplace show codewhale
/plugin marketplace install codewhale whalewiki
/plugin show whalewiki
/plugin trust whalewiki
```

最后一条命令会输出一份审查摘要。请运行其中包含两个完整哈希值的精确确认命令，再执行 `/plugin enable whalewiki`。在信任并启用前，请先审查清单（manifest）和所需能力。安装过程使用现有的大小受限、防路径穿越安装器，且安装后默认处于禁用和未信任状态。如果更新后文件内容字节发生变化，需要重新审查。官方目录来源不授予任何执行权限或网络权限。移除目录会持久保存该选择，不会影响已安装的插件；本地添加的名为 `codewhale` 的目录优先级高于内置快照。

插件包来源使用带 `#path=plugins/whalewiki`（或 `#path=skills`）片段的 gzip tarball URL。该片段用于从共享仓库归档中精确选定一个插件包，且只安装该子树。空路径、路径穿越、不明确的根目录、符号链接、超出大小限制的归档以及插件标识变更都会被拒绝。安装回执会保留原始来源及其选择器，因此 `/plugin update` 会沿用相同的插件包选择器和已审查修订版。

## 目录时效与固定来源安装

内置目录是构建时的快照，可能会落后于公开市场。请使用 `/plugin marketplace show codewhale` 查看当前会话实际拥有的目录内容。

Codewhale 不会轮询公开仓库。如果要使用单独审查过的目录修订版，请先获取公开市场的本地副本，检查其变更，再添加本地目录文件：

```text
/plugin marketplace add codewhale /absolute/path/codewhale-plugin-marketplace/marketplace.json
/plugin marketplace show codewhale
```

重新添加同一文件会刷新其已保存的内容。如果 `codewhale` 已经指向另一个本地来源，请先运行 `/plugin marketplace remove codewhale` 移除该目录，再添加目标文件。移除目录不会删除已安装的插件，也不会改变它们的信任状态。

内置快照中的仓库条目会固定到一个不可变的市场提交（commit）。远程条目会保留其声明的 URL 和所有归档校验和。当前公开的 Computer Use 条目固定了一个带版本号的 `computer-use.tar.gz` 资产及其 SHA-256，不会跟随 GitHub 的 latest-release 地址。`/plugin update` 会重新读取已安装插件包所记录的来源（包括其固定版本），不会从刷新后的目录中另选新来源。

### 更换已安装插件的固定版本

对于通过 Codewhale 安装的用户作用域插件包，在替换前请先记下其原始来源并保留所有本地修改：卸载会删除已安装的副本。在刷新并审查目录后，以下示例会改用目录中当前的 WhaleWiki 条目：

```text
/plugin show whalewiki
/plugin disable whalewiki
/plugin uninstall whalewiki
/plugin marketplace install codewhale whalewiki
/plugin trust whalewiki
```

运行新审查输出中绑定哈希的精确确认命令，再执行 `/plugin enable whalewiki`。请勿将上述步骤用于内置或工作区插件包：更新和卸载仅接受用户作用域的已安装插件包。本地目录中的 `path:` 来源会记录该本地目录路径，因此请保持该目录可用，以便后续调用 `/plugin update`。来源变更后仍需重新审查，不会静默继承此前的回执。

## 跨版本的 Computer Use

当前的 Codewhale 会从目录中将 `computer-use` 作为普通用户插件安装，随后再进行审查、信任和启用。它不再创建或发现嵌入式内置副本；任何旧的内置快照和回执都会原样保留，且内置回执不能用于授权下载的插件包。

较早的 CLI 版本（例如 `v0.10.2`）内置了较旧的 Computer Use 副本。在这些旧版本上，请按[直接 MCP 配置指南](https://github.com/codewhale-hq/codewhale-cu-plugin#codewhale-cli-setup)操作（先禁用已启用的内置插件），或升级 Codewhale 以从目录安装插件包。内置插件包不能通过用户插件命令进行更新或卸载。

Computer Use 拥有独立的[发布版本](https://github.com/codewhale-hq/codewhale-cu-plugin/releases)和[贡献指南](https://github.com/codewhale-hq/codewhale-cu-plugin/blob/main/CONTRIBUTING.md)。请按[安装配置指南](https://codewhale.net/computer-use)单独安装原生 Mac 助手，以配置系统权限及暂停／停止（Pause/Stop）控制。助手版本、插件包版本与引擎版本各自独立；它们同时存在并不代表该组合已通过适配验证。

## Chromewhale

Chromewhale（在目录中列为“Codewhale for Chrome”）自市场修订版 `ae3dd22` 起随 Core 内置目录一同提供，其检查在 macOS、Linux 和 Windows 上均已通过。它目前属于开发者预览版：安装该插件不会同时安装浏览器端，因此你需要自行以未打包（unpacked）方式加载其内置的 Chrome 扩展。加载后，它一次仅在一个已授权站点上读取并操作你当前查看的标签页。与所有目录条目一样，它安装后默认处于禁用和未信任状态，直至你完成审查。

## 保持各仓库同步

| 内容 | 权威来源 | 需要核对的副本 |
| --- | --- | --- |
| 目录、WhaleWiki、Whalesong、Cloudflare Docs | `codewhale-hq/codewhale-plugin-marketplace` | Core 目录快照 |
| 6 个起步技能 | 引擎 `crates/skills/assets/skills` | `skills/upstream.json` 中列出的共享市场副本 |
| 可选技能 | 市场 `skills/` 与插件技能目录 | 引擎市场目录快照 |
| Computer Use | `codewhale-hq/codewhale-cu-plugin` | 目录中的带版本发布归档与校验和；当前无运行时镜像 |

`Marketplace connection` 工作流会在目录变更时校验精确的目录修订版。它的每周定时运行和手动运行会比对当前的公开市场、内置快照与技能。若出现漂移，检查会失败并给出维护说明；它不会改写用户已安装的插件，也不会授予新权限，并且仅使用只读仓库访问权限。

每次有计划地更新时，请审查上游 diff，同步由权威来源维护的副本，并运行市场检查：

```sh
# From codewhale-plugin-marketplace, with sibling source checkouts:
# After committing canonical skill changes, when intentionally updating skills:
npm run sync:skills
npm run check -- --core ../codewhale
npm test && npm run check:web
```

提交审查通过的市场变更，然后从该已提交修订版更新 Core（生成器绝不会复制未提交的市场文件）：

```sh
# From codewhale:
python3 scripts/sync-marketplace.py --marketplace ../codewhale-plugin-marketplace
python3 scripts/sync-marketplace.py --marketplace ../codewhale-plugin-marketplace --check
npm test && npm run check:web
```

审查生成的快照并重新构建 Core。其来源信息（provenance）会记录精确的市场提交。本地插件包 URL 会固定到该不可变修订版；远程条目保留其声明的来源。远程归档必须提供版本号、SHA-256 以及显式的宿主操作系统过滤器。当 DSH npm 归档的规范 URL、版本和摘要与已准入的引擎 intake pin 一致，且其包清单未声明操作系统过滤器时，可以省略该过滤器。快照会保留 `cost-meter` 声明的 macOS、Linux 和 Windows 列表。宿主适用性只说明某个包在哪些平台上可被考虑安装；激活、原生依赖以及客户端面板另有独立的[适配验证结果](../DSH_COMPATIBILITY.md)。

更新内置目录需要生成新的 Core 快照；用户也可以在不重新构建 Core 的情况下显式添加经过审查的本地目录。这两种操作都不会更改现有固定安装的目标来源。在发布引用某个市场修订版的 Core 版本之前，请先推送经过审查的市场修订版。托管 CI 必须在真实发布的修订版上全部通过；本地检查并不能证明公开 URL 可用。

Computer Use 的源码和检查归属其规范仓库。在发布引用相应地址的目录之前，请先发布通过验证的 `computer-use.tar.gz` 发布资产。不要将其运行时或原生助手复制到 Core 中。

技能措辞的改动在宣称效果更好之前，同样需要进行行为评估。见[技能评估](../SKILL_EVALUATION.md)。
