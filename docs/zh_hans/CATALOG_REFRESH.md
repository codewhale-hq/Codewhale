# 模型目录刷新

> 英文原文：[CATALOG_REFRESH.md](../CATALOG_REFRESH.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-27。
> 2026-10-06 曾补齐 reviewed 元数据的唯一 owner 与退役缓存边界。
> 2026-11-06 曾补齐运行期间刷新、Runtime API 和模型选择器更新路径。
> 2026-12-22 补充 codewhale.net 模型列表以及 Models.dev 后备路径。
> 2026-12-27 补充二进制内置公共模型目录快照及其刷新脚本。

Codewhale 如何让模型元数据保持最新：哪些部分已经自动更新，哪些要人工维护，
以及定时目录任务该做什么、不该做什么。

相关文档：[`MODELS_AND_PROVIDERS.md`](../MODELS_AND_PROVIDERS.md)（模型 ID 解析、各提供商 `models` 命名规则与签名 `registry.json` 更新的唯一 owner 文档）、[`PROVIDERS.md`](./PROVIDERS.md)、
RFC [`rfcs/UNIFIED_PROVIDER_LOGIN.md`](../rfcs/UNIFIED_PROVIDER_LOGIN.md)。

---

## 简短回答

| 问题 | 回答 |
|---|---|
| 用户想刷新模型，需要一个专门的模型吗？ | **不需要。** |
| Codewhale 会自动更新公开的模型目录吗？ | **会，在运行时更新。** 大约每小时检查一次我们自己的列表 `https://codewhale.net/api/models/catalog.json`；它无法应答时，直接询问 [Models.dev](https://models.dev/catalog.json)。 |
| 还没有出现在任何列表里的模型能用吗？ | **能。** 对已经设置好的提供商，用 `/model` 输入模型的准确 ID 即可。在列表给出事实之前，Codewhale 采用保守的上限，且不显示价格。 |
| 二进制里带完整的公共模型列表吗？ | **带，作为带日期的快照。** 压缩后的公共目录与 ETag、抓取时间一起编译进二进制。更新的已保存或下载列表优先；没有有效已保存列表（或已保存列表更旧）时，内置副本无需等待网络就会填充选择器，并标记为 `bundled`，绝不标记为 `live`。 |
| 离线内置种子会自动刷新吗？ | **会，通过 PR。** `.github/workflows/catalog-refresh.yml` 每天运行，重新生成种子并打开一个 PR，由维护者审阅合并，不会直接推送到 `main`。手工改动仍会被 CI 拒绝（`seed render --check`）。 |
| 应该让 LLM 重写目录 JSON 吗？ | **不要。** 数据摄取是确定性的公开 JSON。LLM 能*审阅* PR，不能当事实来源。 |

---

## 分层（优先级由低到高）

共享的目录编译器按从低到高的顺序应用这些层：

```
0 bundled Models.dev
10 live Models.dev
12 Codewhale corrections (applied to layers 0 and 10 as they load)
15 verified cloud facts (optional, off by default)
20 exact provider-owned live roster
25 Codewhale account roster
30 config.toml
40 user overrides
policy DENY (final)
```

Codewhale 修正（corrections）存放在 `crates/config/assets/catalog_corrections.json`。
它们是云事实 `ModelFact` 形状的字段补丁，由同一套补丁代码应用到每一行
Models.dev 数据上——离线种子和实时刷新都一样——所以修正在每个安装上都成立。
当某条上游事实本身正确、但对某条 Codewhale 路由有误导性时，就用修正：
`pricing_withheld`（填写原因）会清除价格，让该路由把价格报告为未知，用于
目录无法区分的分级费率、套餐配额和计费表面；`max_output` 等其他字段用于修补
上限。每一条都带有原因。修正只修补已存在的行，从不新增或隐藏行，已签名的
云事实仍然可以覆盖它们。被修正的行保留自己的来源；由修正决定的价格，其价格
来源报告为 `CatalogSource::CodewhaleBundled`。不要为了压住某个值而手改离线
种子：实时刷新会替换种子里的那一行，这样的压制只在离线时有效。

云事实沿用现有的编译器和 provider lake，详见
[`CLOUD_FACTS.md`](../CLOUD_FACTS.md)。能力来源与价格来源相互独立：能力补丁
不能重新标注继承来的价格。云价格补丁会替换整个价格块；未指定的 token 类别
保持未知。

路由解析还会绑定提供商（provider）类型、已配置的身份和端点。提供商自己给出的新名单，
在其确切范围内就是权威。显式选定的模型依旧保持显式。Codex 的账号观测/原生
缓存和 Ollama 端点标签各自保留专属的可用性规则；公开目录里的某一行，
不能证明某个账号可以调用该模型。已安装的 Codex `account/read` 与 `model/list`
路径记录在 [`PROVIDERS.md`](./PROVIDERS.md) 中。

没有可用目录时，旧版补全列表仍是最后的兜底。内置种子和静态的
传输/计费规则仍由发布流程负责；刷新目录元数据既不会引入新的线协议方言，
也不会改变凭据/计费的归属。

关键代码：

| 组成部分 | 路径 | 作用 |
|---|---|---|
| 实时抓取 + 缓存 | `crates/engine/src/models_dev_live.rs` | 来源顺序、后台检查、每个来源各自的缓存、新鲜度状态 |
| Schema / 解析 | `crates/config/src/models_dev.rs` | 不联网的 Models.dev JSON 结构 |
| 编译 + 来源 | `crates/config/src/catalog.rs` | 有序来源、独立的价格来源、policy deny、id 归一化 |
| provider lake 合并 | `crates/engine/src/provider_lake.rs` | 共享目录投影，提供商权威严格限定在路由范围内 |
| 离线种子资产 | `crates/config/assets/models_dev.bundled.json` | 仅作紧凑的离线兜底（`_meta.role` 已注明） |
| Codewhale 修正 | `crates/config/assets/catalog_corrections.json` | 应用到每一行 Models.dev 数据的字段补丁（`crates/config/src/catalog/corrections.rs`） |
| 校验脚本 | `scripts/catalog/catalog_models_dev.py` | 不含密钥的抓取/校验试运行（#4117） |
| 脚本测试 | `scripts/catalog/catalog_models_dev_test.py` | 离线结构/脱敏检查 |

---

## 已经自动更新的部分（运行时）

TUI/运行时启动时（且未被禁用）：

1. 若**已保存的列表**存在，先用它预填模型选择器（哪怕已过期）。启动过程
   不会等待网络。
2. 如果这台电脑上次检查已超过 **1 小时**，就在后台检查有没有更新的列表；
   Codewhale 保持打开期间大约每小时检查一次。打开模型选择器时，如果上次检查
   已超过 **15 分钟**，也会检查。检查失败后，下一次要等 15 分钟；选择器只等 1 分钟。
3. 先询问 `codewhale.net`（15 秒超时、通用的 Codewhale user-agent，**不带账号、
   密钥、模型使用情况或安装标识**），并附上已保存副本的 ETag，所以列表没有变化时
   只需一次很短的 304 应答。如果我们的地址无法访问、返回错误或返回的不是模型列表，
   或者已超过 24 小时没有刷新，就直接询问 Models.dev。
4. 成功时：写入该来源自己的缓存文件，并把结果行以 `CatalogSource::ModelsDevLive`
   发布到 ProviderLake——第 10 层，不带端点指纹。两份列表都只描述模型，所以刷新
   出来的行，和它取代的第 0 层种子一视同仁，仍然可以被第 12 层和第 15 层修正。
   `CatalogSource::Live` 保留给提供商自己、按凭据范围返回的 `/models` 应答，
   位于第 20 层。
5. 失败时：保留已保存的列表，或退回**内置**种子。列表宕机绝不会让模型选择直接
   失败，任何列表也不会更改已选、已保存或默认的模型。

只要我们的列表上次刷新（`x-codewhale-models-updated`）不超过 6 小时，就显示我们的
列表，即使之后又直接抓取过 Models.dev。因此维护者提前加入的模型会在下次检查时出现，
短暂故障也不会丢掉它们。超过 6 小时则显示较新的那份列表，Models.dev 以抓取时间为准。
我们自己列表的旧副本永远不会替换较新的副本。

同一台电脑上的多个 Codewhale 窗口共享上次检查的时间（`models-list-check`，
一个带锁的小文件），所以只有一个窗口发出请求，其他窗口读取它保存的结果。
每个进程都会给每小时的检查加上最多 10 分钟的随机延迟，避免所有安装同时请求。

App server 还会刷新直接从中转服务和自定义端点读取的模型列表，以及 ChatGPT 的列表。
这些列表只属于某个账号或地址，因此有自己的刷新时间，也不会取代上面的公共列表。
它们在启动时以及每 6 小时刷新一次。App server 每 30 分钟重试已过期或因网络错误、
速率限制而失败的列表，并在 ChatGPT 列表超过 24 小时或上次刷新失败时重新获取；
如果 ChatGPT 拒绝了登录或访问，或列表中没有任何上下文大小，则等到每 6 小时的刷新再试。

只有当本地服务器是当前使用的提供商时，Codewhale 才会在后台（包括启动时）连接它。
这适用于 Ollama、vLLM、SGLang 以及这台电脑上的任何自定义端点。打开模型选择器或主动
刷新时，也会连接您已设置的其他本地服务器。

后台刷新遇到网络错误或速率限制时，仍在有效期内的列表会继续使用。Ollama 是例外：
它的列表会标记为失败，以便 Codewhale 提示 Ollama 没有运行。在新的 ChatGPT 列表到来
之前，仍由上一次的列表提供图片支持、上下文大小和思考等级。关闭公共列表自动检查的
开关，也会停止这些重复检查；启动时的刷新仍会进行。

### 手动强制刷新

在 TUI 中：

```text
/model refresh
```

无论上次检查结果如何，该命令都会立即检查，然后说明列表已更新、已是最新、无法更新，
还是检查已关闭。它派发 `AppAction::RefreshModelsDevCatalog`，在后台执行，不会阻塞
输入框。
默认还会检查已签名的提供商列表。省略 `[cloud_facts]` 中的 `enabled` 时，只检查提供商注册表。
设为 `false` 可关闭两个通道，设为 `true` 可同时启用注册表和模型元数据覆盖层。
签名检查和网络限制仍然生效。

Runtime 客户端沿用现有的精确路由端点：

```text
POST /v1/providers/{id}/models/refresh?force_catalog=true
```

命名路由还需携带 `model_provider_id`。该请求独立刷新公开的模型列表
以及该提供商的确切模型名单。省略 `force_catalog` 时，只有上次检查已超过 15 分钟
且后台检查已开启，才会检查公开列表；设为 `true` 时立即检查。并发公开刷新共用一个抓取所有者。
`GET /v1/providers` 通过 `catalog_revision` 暴露现有的目录代次，并与刷新回执
一起通过 `public_catalog` 暴露 `freshness`、
`fetched_at`、`outcome` 和受限的错误类别。提供商名单刷新失败与公开元数据
刷新失败是独立结果；两者都不会清空上一次有效的公开快照或更改已选模型。

桌面与共享浏览器模型选择器提供“刷新模型”。打开选择器或回到窗口时会检查
过期名单；选择器打开且可见时，每 30 秒检查 Engine 目录代次，仅在变化时
重新读取模型行，以接收后台刷新结果，避免反复加载整个目录。读取失败时，
保留该确切路由的旧行并显示重试提示。工作区、账号
或 Engine 所有者变化后，丢弃原目录数据。终端里打开的选择器也会自动出现新行，
高亮仍停留在同一个模型上。

已支持路由上的新模型可以无需更新二进制就出现。提供商或账号的新名单仍决定
该路由公开哪些 ID；公开元数据不能授予访问权，也不能凭空增加新的提供商协议。

### 内置公共模型目录

`crates/engine/src/models_dev_live/builtin_catalog.json.xz` 是
`https://codewhale.net/api/models/catalog.json` 的压缩副本，与
`builtin_catalog.meta.json`（来源 URL、ETag、抓取时间、网站刷新时间、压缩/解压大小与
SHA-256）一起编译进 Engine。首次离线启动无需等待网络即可得到完整公共模型列表。
精简的离线种子仍是第 0 层后备，提供商名单、账号事实与覆盖项保持原有权威。

发布构建前刷新：

```bash
python3 scripts/refresh-public-catalog.py
# 只校验并打印，不写文件
python3 scripts/refresh-public-catalog.py --dry-run
# 离线 / 确定性夹具运行
python3 scripts/refresh-public-catalog.py --input catalog.json --dry-run \
  --etag '"fixture"' --fetched-at 2026-12-27T20:00:00Z \
  --updated-at 2026-12-27T17:45:40Z
```

脚本使用与 `models_dev_live.rs` 中 `check_public_catalog` 相同的最低数量校验
（至少 200 个有可用文本目录项的提供商、5,000 个文本目录项与 400 个基础模型，
且键必须等于对应的 `id`），拒绝不完整列表；随后原子写入 xz 资产（preset 9、
CRC64）与排序后的元数据。构建过程只读取已提交资产，不访问网络。

启动时（`maybe_load_persisted_cache`），不早于内置副本的有效已保存列表优先；
缺失、损坏或更旧的已保存列表回退到内置副本。后台检查仍会用更新的下载列表替换它，
并按原方式写入对应来源的缓存。

### 环境变量开关（测试 / dogfood / 离线）

| 变量 | 作用 |
|---|---|
| `CODEWHALE_MODELS_DEV_URL` | 用这个基础 URL 或完整的 `*.json` 目录 URL 代替两个默认地址 |
| `CODEWHALE_MODELS_DEV_PATH` | 从本地文件加载目录；跳过网络 |
| `CODEWHALE_DISABLE_MODELS_DEV_FETCH` | 真值 → 两份列表都永不访问网络（`1` / `true` / `yes` / `on`） |

设置 `[catalog] auto_refresh = false` 或 `DO_NOT_TRACK=1` 会关闭模型列表和提供商注册表的自动网络检查。
仍可手动运行 `/model refresh`。CI 环境会关闭自动检查和提供商列表下载。

默认值：

- 地址（按顺序）：`https://codewhale.net/api/models/catalog.json`，然后是
  `https://models.dev/catalog.json`
- 超过 `24 * 60 * 60` 秒（`DEFAULT_MODELS_DEV_TTL_SECS`）的列表报告为过期，
  但仍可使用
- Codewhale `catalog` 状态目录下的文件：`codewhale-models.json`、
  `models-dev-catalog.json` 和 `models-list-check`

暴露给界面 / 状态标签的新鲜度取值：`bundled` | `live` | `stale` | `failed`。

---

## 不会自动更新的部分（仓库 / 发布）

以下内容**始终**需人工维护，或属于发布流程的工作；下文那个定时 PR 只重生成种子并增加新模型，别的都不碰：

| 表面 | 为什么会漂移 |
|---|---|
| `models_dev.bundled.json` | 离线种子，由经过审阅的 spec 和固定的 lock 生成（见下文）；通过 PR 刷新，而不是在运行时刷新 |
| `provider_descriptors.json` 默认模型 ID | 产品选择，不是纯目录导出；常量投影由生成器维护 |
| `catalog_corrections.json` 的 `reviewed` | 带精确来源回执的固有/选择器/传输兼容事实；唯一的 reviewed 事实表，与种子一同读取 |
| Rust 价格策略 | 厂商计费窗口、人民币换算及扣留/分级行为；纯参考观察保存在 reviewed 补充资料 |
| 新的 `ProviderKind` / 线协议方言 | 需要代码，光有 JSON 不够 |

运行时的实时刷新**不会**改写这些文件。最近安装、网络正常的用户仍能看到
Models.dev 的新行；离线的新克隆、CI 的封闭运行，以及没有缓存的首次启动，
仍然依赖种子。

### 这个守卫防的是什么：悄悄停止存在的默认值

账号名册可能在到手写的默认值脚下轮换。2026-10-23 观察到：ChatGPT 套餐名册
只提供七个 id（`gpt-6.1-sol`、`gpt-6-astra`、`gpt-6-sol`、`gpt-6-luna`、
`gpt-5.6-sol`、`gpt-5.6-terra`、`gpt-5.6-luna`），没有裸的 `gpt-5.6`，而
`openai-codex` 描述符的默认值正是它。新名册会把默认值重定向
（`CodexModelRoster::preferred_model_id`），所以活跃账号避开了这个问题；
而陈旧、过期或缺失的名册则回落到 `gpt-5.6`，请求失败。

默认值才是陈旧风险里危险的一半，因为陈旧的*价格*只会静默报出错误金额，陈旧的*默认值*
却会让请求直接失败。现在有两项机制承担这项职责：

- **密封漂移守卫。** `seed lock` 和 `seed render` 将每个描述符的
  `default_model` 与种子默认值比较，不一致时拒绝写入（`--descriptors`
  指向另一个资产）。有意且已说明的不一致写进
  `scripts/catalog/catalog_models_dev.py` 的 `SEED_DEFAULT_EXCEPTIONS`；
  未说明的不一致会让本次运行失败。
- **审核时的新鲜度报告。** `seed lock --dry-run` 会打印哪些提供商的
  上游 id 比种子默认值更新，以及 lock 中已不再被 spec 引用的行。
  离线环境无从得知某个模型已发布，所以这份报告是审核步骤，不是门禁。
- **发布时的默认值审计。** `defaults audit` 重读一份 models.dev 负载
  （抓取到的快照，或 `--snapshot PATH`），列出每个被自己命名空间里
  更新的稳定行超越的默认值。未记录的一项会让本次运行失败；有意保留的
  会在 `DEFAULT_AUDIT_REASONS` 中连同理由一并记录；精挑细选或市场路由
  只作建议。

诚实的限制：密封守卫捕捉的是描述符与种子之间的不一致，`seed age` 捕捉的是
无人重新固定的 pin：一旦 `source.fetched_at` 早于 CI 强制的期限（30 天）就会
失败。两者都无法得知厂商在某天发布了某个模型，所以上面那份报告仍是捕捉
全新发布的那一步。

---

## codewhale.net 模型列表

网站部署后，定时任务每四小时从 Models.dev 刷新一次
`/api/models/catalog.json`，每 15 分钟检查一次主分支的
`web/data/early-models.json`。仅检查 Models.dev 的旧客户端需要更新引擎才能使用网站列表。

网站模型页可按模型名称、模型 ID 和提供商搜索。展开结果即可比较各提供商列出的
上下文和最大输出限制。页面显示已知提供商及兼容提供商模板中的文本对话模型。
下载的 JSON 还包含其他模型元数据。实际访问权限取决于你的账户。
上游检查延迟超过五小时时，页面会显示提示。没有可用索引时，页面显示已发布版本的目录。

维护者可在 `web/` 中运行
`npm run early-model -- add <provider>/<model> --like <model> --source <https-url>`
准备提前收录的模型。模型 ID 区分大小写。请对照提供商资料逐项核实能力和限制，
删除未经证实的字段。上游收录同一提供商的相同 ID 后，手动条目会自动停用。
用 `npm run early-model -- check` 对比线上列表，用 `remove <provider>/<model>`
撤回提前收录的条目，或用 `refresh-now` 请求刷新。文件改动须经审核和发布后才生效。

上游数据异常、过大或数量骤减时，网站保留上次通过检查的目录。未签名的模型列表
不能新增提供商、修改连接设置或指定默认模型。提供商注册表另行签名并验证。
详细步骤见[英文维护说明](../CATALOG_REFRESH.md#the-codewhalenet-model-list)。

## 维护者工具（不涉及 LLM）

### 校验 / 试运行抓取

```bash
# Fetch Models.dev + print counts (never writes disk)
python3 scripts/catalog/catalog_models_dev.py refresh

# Validate the committed offline seed still parses as Models.dev-shaped JSON
python3 scripts/catalog/catalog_models_dev.py snapshot --check \
  crates/config/assets/models_dev.bundled.json

# OpenRouter public /models listing (no API key), dry-run only
python3 scripts/catalog/catalog_models_dev.py refresh --provider openrouter \
  --sort newest --limit 100
```

脚本的设计约束（有意为之）：

- 只用公开端点——不带 `Authorization` 头，不用 API 密钥。
- 远程 JSON 里出现形似凭据的键，一律清除。
- `refresh` 和 `snapshot` 从不写入（`--write` / `--write-cache` 失败关闭）。
  唯一的写入路径是 `seed lock`，它只固定 spec 引用到的行，并投影到允许列表内的字段。

### 重新生成离线种子（#6396）

`crates/config/assets/models_dev.bundled.json` 是生成出来的。绝不要手改：
CI 会运行 `seed render --check`，出现任何差异都会失败。

| 文件 | 内容 | 由谁编辑 |
|---|---|---|
| `scripts/catalog/models_dev_seed.toml` | 要携带哪些上游行，以及它们的 Codewhale 提供商 id、线协议 id、默认值、规范关联，还有少数上游没有列出的人工整理行 | 人工，经审阅 |
| `scripts/catalog/models_dev_seed.lock.json` | 被引用的上游行（已按允许列表过滤），以及来源 URL、抓取时间和 sha256 | 只由 `seed lock` 写入 |
| `crates/config/assets/catalog_corrections.json` | 有意的压制：扣留的价格、收紧的上限、推理控制 | 人工，经审阅；在线时同样生效 |
| `crates/config/assets/catalog_corrections.json` 的 `reviewed` | 保留来源的固有事实、限定范围别名、补全引用、公开标签/源码支持日期、纯路由事实与参考价格 | 人工审查；保留来源回执 |
| `crates/config/assets/models_dev.bundled.json` | 渲染种子（不含 reviewed 事实，它们只在 `catalog_corrections.json` 中） | 只由 `seed render` 写入 |

spec 只负责选择和映射；它不能写出与上游不一致的值（未知的键会被拒绝）。
如果某个上游值对某条 Codewhale 路由不对，就加一条修正。修正对种子和实时行都生效；
仅靠手改种子实现的压制，会在第一次实时刷新时消失。

1. `python3 scripts/catalog/catalog_models_dev.py seed lock --dry-run` 打印审阅报告：
   每一行的字段变化、上游现已认同的修正（删掉它们），以及未携带的上游模型。
   当某个被引用的行从上游消失，或某个人工整理的行已出现在上游（改成派生行）时，
   它会失败。
2. 按报告要求编辑 spec 或修正。
3. `python3 scripts/catalog/catalog_models_dev.py seed lock` 写入 lock。
4. `python3 scripts/catalog/catalog_models_dev.py seed render` 写入种子。
5. 检查默认线协议 ID 仍与 `DEFAULT_*_MODEL` 一致，运行目录测试，
   然后提 PR，并把报告放进 PR 正文。

可选：用一个便宜模型在 **PR 正文中**总结“新增 / 移除 / 默认风险”——
但绝不让它当 JSON 的作者。

---

## 定时任务

`.github/workflows/catalog-refresh.yml` 每天 05:17 UTC 运行，也可手动触发
（`workflow_dispatch`）。它是确定性的 Python 和 shell，没有任何模型来写行，
也从不推送到 `main`。

```text
cron 或手动触发
  → 抓取一次 https://models.dev/catalog.json（公开，无密钥）
  → seed discover --write   从厂商白名单发现新的文本模型
  → seed lock、seed render  重新锁定引用行，重新生成种子
  → node web/scripts/derive-facts.mjs   重新生成 web/lib/facts.generated.ts
  → 仅当有实质变化，或 main 上的锁定已超过 7 天，才打开 PR
  → 检查：seed render --check、seed age、脚本单元测试、check-facts
  → 推送 `catalog-refresh` 分支，并打开或更新唯一的 PR
```

PR 用 GitHub App 安装令牌创建，凭据来自 `vars.CODEWHALE_APP_ID` 和
`secrets.CODEWHALE_APP_PRIVATE_KEY`（与 `codewhale-review.yml` 相同）。
PR 上不会运行测试套件：请在 `catalog-refresh` 分支的最新提交上手动触发 `ci.yml`，
再把该提交快进到 `main`。令牌只有 contents 和 pull-request 写权限。工作流只由 `schedule` 和
`workflow_dispatch` 触发，不使用 `pull_request_target`，也不在 fork 上运行。
若生成行之后检查失败，PR 会以草稿形式打开，失败信息在任务日志中；若 `seed lock`
本身拒绝（引用行在上游消失、描述符默认值与模型列表不一致），任务失败，不会打开 PR。

### `seed discover`

```bash
python3 scripts/catalog/catalog_models_dev.py seed discover            # 只报告
python3 scripts/catalog/catalog_models_dev.py seed discover --write    # 写入这些行
```

它列出在时间窗口内发布（种子规范里的 `[discover].since_days`，默认 45，或
`--since YYYY-MM-DD`）、而公开列表尚未收录的模型。厂商白名单是脚本里的
`DISCOVER_VENDORS`：anthropic、openai、google、deepseek、xai、moonshotai、zai、
minimax、alibaba（仅 Qwen 系 id）、mistral（仅 Mistral 系 id）、meta、xiaomi、
stepfun。符合条件的行需要有 `release_date`、上下文上限、工具调用和纯文本输出，
未被弃用，且不是带日期的快照、`-latest` 别名或嵌入、语音、图像、实时之类的 id。
已在 `reviewed.public_models`、其别名或 `reviewed.intrinsic` 中的 id 不会再次提出，
`[discover].skip` 中的 id 也不会，维护者靠它永久拒绝某个模型。

加 `--write` 时，对每个新模型追加一条 `reviewed.intrinsic`（上下文、输出上限、
推理、系列，均来自 models.dev，来源标注 `unreviewed`）、一行
`reviewed.public_models`（`added_at` 为 models.dev 的 `release_date`），以及在厂商有种子
提供商且该 id 尚未收录时，把 id 加入该提供商的 `models` 列表。没有种子提供商的厂商
（Mistral、Qwen）只得到公开列表的行。

### 已知限制

- 网站不会自行部署。PR 合入 `main` 后，Worker 每 6 小时的 facts-drift 任务会读到新数据
  （生产环境需要 `GITHUB_TOKEN`），部署仍是手动触发 `web.yml`。
- 需要在本仓库安装 GitHub App（`CODEWHALE_APP_ID`、`CODEWHALE_APP_PRIVATE_KEY`），并授予
  contents 与 pull-request 写权限；否则第一步就会失败，不会有任何提议。
- 发现只依据 id 和 models.dev 元数据，无法判断厂商是否已向 API 用户开放；上游错误的
  日期或上限会变成我们的行，需要人对照厂商文档审阅。`/model` 选择别名、参考价格、
  Rust 定价决策、快速模式的计费策略等需要人判断的事实不会生成。
- 新上架的模型可能按同系列规则超过某个提供商的默认值，现有的描述符/种子默认值检查
  会把它标出来，使触发的 `ci.yml` 运行失败，由人决定。
- 它只会添加。models.dev 删除或弃用的模型会一直保留，直到有人手工修改规范和修正文件。
- 公开列表反映的是 `main` 上的目录，而不是用户本机的实时选择器。

### 自动化的范围内

- 以确定性方式从 Models.dev 摄取目录
- 不含密钥的 PR diff
- 漂移报告（新增模型 id、缺失的默认值、价格是否存在）

### 自动化的范围外

- Claude Pro/Max / 订阅制 OAuth 的“模型发现”（不是受支持的第三方路径；
  Anthropic 期望第三方工具使用 API 密钥）
- 未经审阅就让 LLM 改写 `models.rs` / `provider.rs`
- 强推 `main`，或在默认分支上悄悄改写资产
- 把 Models.dev 当作 OAuth 范围路由的唯一事实来源（Codex 名单仍特殊处理）

如今的 nightly（`/.github/workflows/nightly.yml`）只构建发布产物，
**不**刷新目录。

---

## 需要一个“专门用来更新模型的模型”吗？

**核心流程不需要。**

| 任务 | 合适的工具 |
|---|---|
| 让用户看到的已知模型、窗口和价格跟着 Models.dev 保持新鲜 | 运行时实时抓取（已发布） |
| 让离线种子和发布资产在 git 中保持最新 | 定时 CI → PR（`catalog-refresh.yml`） |
| 决定是否上调产品默认模型 | 人，或智能体（agent）在 PR 上*审阅* |
| 接入全新的提供商类型 / 方言 | 人工 PR + 测试 |

LLM 至多是目录 PR 的可选**审查者**，不适合当目录 JSON 的**事实来源**。

---

## 认证说明（Claude / Anthropic）

刷新 Anthropic 的模型**目录**不需要 Claude Pro/Max OAuth。Models.dev 是公开的。
Codewhale 的 Anthropic 路由在推理时仍**基于 API 密钥**（`ANTHROPIC_API_KEY`）。
不要把目录自动化和订阅制 OAuth 或 Claude Code 的身份请求头绑在一起。

---

## 运维速查清单

- [ ] 正在运行的安装：确认网络未被阻断；厂商大发布后可选执行
      `/model refresh`。
- [ ] 离线 / CI 封闭环境：设置 `CODEWHALE_DISABLE_MODELS_DEV_FETCH=1`，
      或把 `CODEWHALE_MODELS_DEV_PATH` 指向测试夹具。
- [ ] 发布前：运行 `seed lock --dry-run`，看离线种子与 Models.dev 漂移了多少；
      如有必要，通过 PR 重新 lock。扫一眼 `PROVIDERS.md` 里已知的漂移。
- [ ] Models.dev 新增了某个你默认发布的主要系列之后：把种子 PR 和
      默认模型决策分开考虑。
- [ ] 刷新 Models.dev 时，绝不把 API 密钥粘进目录资产或自动化脚本的环境变量里。

---

## 议题 / 设计锚点

- 实时 Models.dev 层：#4187
- 内置种子降级（不再与实时数据争夺权威）：#4188
- 目录自动化脚本（校验 / 试运行）：#4117
- 生成的离线种子与运行时修正：#6396
- 更细的元数据清单与漂移列表：`codewhale-ops` 仓库

### 已退役的无范围元数据读取器

旧 models crate 缓存读取器及其独立内置资产、TUI 专用模型注册表已经退役。
已有旧缓存文件保留，但不作为提供商或公开标签权威导入。`config::catalog` 拥有
不可变的编译固有事实投影；现有 Engine provider lake 与限定范围目录缓存继续拥有
实时、账号及配置事实。不同端点上相同的线协议名称不构成规范关联、公开标签或
无范围价格。内置新鲜度使用真实种子 lock 的抓取时间，每次查询重新读取当前时钟。

兼容补全列表引用提供商描述符默认值与目录组，不再复制它们。Kimi 生成默认值与
直连/会员路由限制保持不同。未知能力及名称后缀推断的预算明确未验证。
网站模型日期表示源码支持日期，旧已证实日期保留在同一 reviewed owner 中；
它们不声明厂商发布日期或当前 API 可用性。

## PR 7368 固定种子恢复

这次发布恢复只使用提交 `f252419bd33b8fb2bb6e1c0f00519082d61fee6a`、Git blob
`7ccbc152c4f080da9cb6541a1df06948fcecc274` 里的 lock 字节，配合当前种子 spec
与修正。现有的 `seed render` 推导会重新生成内置资产；PR 里较旧的修正和生成
的网页事实不会拷贝过来。Neon 的厂商审核、来源回执、参考价格与提供商列表保持
不变，其他所有路由也一样。

lock 记录的是 `https://models.dev/catalog.json`，抓取于
`2026-11-20T05:19:54Z`，上游 SHA-256 为
`d178146b38f5687ea10d945730a7b714c890ba85a09b45fed7a6e74c9ecea9a0`。
相对于携带的 11 月 18 日 lock，仅有的行变更是下列 OpenRouter 参考成本
（美元/百万 token）：

| 模型 | 输入 | 输出 | 缓存读取 |
|---|---:|---:|---:|
| `deepseek/deepseek-v4-pro` | 0.9（不变） | 1.5（不变） | 0.25 → 0.2 |
| `z-ai/glm-5.2` | 0.007 → 0.62 | 6.8 → 2.42 | 0.006 → 0.14 |

证据限制：这些值由确切的固定 Git blob 支撑，而不是靠它更晚的时间戳。该提交
没有内嵌签名。完整的上游响应字节已无法重新哈希，因此记录的上游 SHA-256 是
保留的来源信息，不是新验证过的负载摘要。这两行变动价格在这里都没有得到
签名目录或提供商原始响应的独立支撑。这次本地恢复不对当前端点/账号计费作出
任何声明，也不执行推理或付费调用。
