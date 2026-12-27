# 模型与提供商

> 英文原文：[MODELS_AND_PROVIDERS.md](../MODELS_AND_PROVIDERS.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-27。

本文档是 Codewhale 识别提供商与模型的唯一权威说明：内置提供商与模型数据存放在哪里、模型 ID 如何解析、上下文/输出限制与能力及价格如何随解析后的路由生效、签名的 `registry.json` 更新如何验证与应用，以及如何在不编写 Rust 代码的情况下新增模型或 OpenAI 兼容提供商。

整套架构遵循两条不变量：

1. **单一数据模式。** 提供商元数据、模型 ID 命名规则（`ids` 策略、允许通配符、剥离前缀、别名、厂商 wire slug）以及模型的固有事实都存放在数据文件中，统一编译并校验一次。Rust 代码只保留给线协议（wire protocol）、认证流程和计费规则等真正的运行时行为。
2. **单一解析器。** `codewhale_config::route::resolve_model`（`crates/config/src/route/resolver.rs`）是将 `(provider, raw_model_id, base_url)` 转换为逻辑模型 ID、出站线协议 ID、规范 `ModelId` 以及匹配目录项（offering）的唯一函数。所有调用方——CLI（`codewhale model resolve`、`codewhale exec`）、TUI（`/model` 选择器与简写）、Runtime API（`crates/app-server`）、子智能体路由、语音与视觉模型选择、上下文/输出预算以及 token 计价——都消费这一结果。

相关文档各自负责其专门领域，不再重复说明模型解析规则：

- [提供商路由](./PROVIDERS.md)——各提供商的凭据、base URL、线协议方言与思考强度映射。
- [目录刷新](./CATALOG_REFRESH.md)——运行中的应用从哪里获得新模型（先是我们的列表，然后是 Models.dev）、缓存分层与离线种子重新生成命令。
- [签名云端事实（Signed cloud facts）](../CLOUD_FACTS.md)——Ed25519 信封格式、固定密钥角色、回滚下限与公共中继传输。
- [配置说明](./CONFIGURATION.md)——`config.toml` 配置键、环境变量优先级与按路由覆盖 `context_window`。

---

## 1. 当前内置数据的存放位置

在 Platform 数据库切换（[第 6 节](#6-已规划尚未发布)）完成之前，Engine 仓库中签入的资产文件是离线与构建时的权威来源：

| 资产 / 脚本 | 作用 | 编译 / 校验方式 |
| --- | --- | --- |
| `crates/config/assets/provider_descriptors.json` | 单一提供商元数据文件：包含 `providers[]`（内置 `ProviderKind` 路由）、`descriptors[]`（无 `ProviderKind` 枚举变体的纯数据兼容主机）与 `legacy_tui`（`deepseek-cn` 兼容行）。每一项都在 base URL、默认模型、认证环境变量、机密槽位、别名和线协议策略旁携带自己的 `models` 命名块。 | `crates/config/build.rs` → `crates/config/src/descriptors.rs`；`scripts/check-provider-registry.py` |
| `crates/config/assets/catalog_corrections.json` | 人工审核的字段补丁（`providers`、`models`），同时作用于离线与在线 Models.dev 数据行（如 `pricing_withheld`、`max_output`、能力保留项），外加 `reviewed` 补充数据（`intrinsic` 模型固有事实、`thought_signatures_required`、`thinking_can_disable`、`transports`、`public_models`、`selections`、`search_models`、`route_model_sets`、`reference_prices` 与 `source_receipts`）。 | `crates/config/src/catalog/corrections.rs`、`crates/config/src/catalog/reviewed.rs` |
| `crates/config/assets/models_dev.bundled.json` | 生成的离线 Models.dev 种子文件（`_meta.role`）；审核后的事实保留在 `catalog_corrections.json` 中。绝不手工编辑，由 `scripts/catalog/models_dev_seed.toml`、`scripts/catalog/models_dev_seed.lock.json` 和 `catalog_corrections.json` 确定性渲染生成。 | `python3 scripts/catalog/catalog_models_dev.py seed render --check` 与 `seed age --max-days 30` |
| `crates/config/assets/responses_dialects.json` | 声明式 OpenAI Responses API 方言配置（`standard`、`codex` 及网关配置）与路由绑定（`default_profile`、`custom_allowed_profiles`、`profiles`、`bindings`）。 | `crates/config/src/responses_dialect_data.rs`、`crates/config/build.rs` |
| `scripts/catalog/catalog_models_dev.py` | 无需密钥的维护者 CLI，用于上游试运行检查（`refresh`）、版本锁定（`seed lock`）、确定性渲染（`seed render`）、过期检查（`seed age`）与新模型发现（`seed discover`）。 | `python3 -m unittest scripts/catalog/catalog_models_dev_test.py` |

下游各界面直接从这些文件派生数据，而不维护平行的模型清单：

- **官网（`web/`）：** `web/scripts/derive-facts.mjs`（经由 `web/scripts/facts-lib.mjs` 和 `web/lib/provider-descriptors.mjs`）在预构建阶段生成 `web/lib/facts.generated.ts` 和 `web/data/agent-docs.generated.json`；`web/scripts/check-facts.mjs` 会在出现漂移时使 CI 失败。
- **桌面端与浏览器客户端：** 通过 Engine 的 Runtime API（`GET /v1/providers`、`GET /v1/providers/{id}/models`）读取提供商、模型、限制与就绪状态，不单独维护模型表。

---

### 搜索合并列表

`codewhale models --search "hy4.1 flash"` 按 id、名称或系列搜索每个提供商的模型。每个词都必须匹配。添加 `--provider <id>` 只保留一个提供商，添加 `--json` 为每行输出 `id`、`provider`、`model`、`name`、`price`、`context_window`、`max_output_tokens`、`tool_support`、`routable` 和 `route_status`。面向模型的 [`codewhale_info`](TOOL_SURFACE.md) 工具返回相同的行。`routable` 表示提供商已配置、存在凭据且路由可以解析。它不会测试密钥是否有效。`codewhale auth list` 和 `codewhale_info` 使用同一套凭据检查。

不带 `--search` 时，`codewhale models --json` 列出一个提供商，并为每行添加 `price`、`context_window`、`max_output_tokens` 和 `tool_support`。列表未说明的事实为 `null`。价格是标价，不是订阅收费。

## 2. 按提供商划分的模型命名规则（`models` 块）

`crates/config/assets/provider_descriptors.json` 中 `providers[]`、`descriptors[]` 和 `legacy_tui` 的每一行都携带一个 `models` 对象：

```json
"models": {
  "ids": "catalog",
  "accept": [],
  "strip_prefixes": ["models/"],
  "aliases": {
    "gemini-3.7-flash": "gemini-3.8-flash"
  },
  "wire_slugs": {
    "deepseek-v4-pro": "deepseek-ai/DeepSeek-V4-Pro"
  }
}
```

### 四种 `models.ids` 策略

`ModelIdsPolicy`（`crates/config/src/descriptors.rs`）控制提供商在前缀剥离和别名查找之后如何处理模型 ID：

| 策略 | 行为 | 示例 |
| --- | --- | --- |
| `catalog` | 解析已声明的 `aliases` 并匹配该提供商的目录项（精确 wire/规范 ID、无歧义的 ASCII 大小写不敏感匹配，以及除 `zai` 外针对带命名空间聚合商的无歧义 `/` 尾部匹配）。未知 ID 原样透传，目录事实为空，除非在线 `/models` 发现或 `config.toml` 提供补充。这是兼容主机描述符的默认策略。 | `google`、`anthropic`、`openrouter`、`orcarouter`、`together`、`deepinfra`、`fireworks`、`nvidia-nim`、`siliconflow`、`moonshot`、`zai`、`minimax`、`mistral`、`stepfun`、`opencode-zen`，以及所有 `descriptors[]` 条目 |
| `strict` | 仅接受已声明的 `aliases`、该提供商的已知目录项，或匹配任一 `accept` 通配符的 ID（在 `/` 分段内按大小写不敏感匹配）。其他任何 ID 都会被拒绝并返回 `RouteError::ForeignModelForDirectProvider`。 | `deepseek`、`deepseek-anthropic`（`accept: ["deepseek*", "*/deepseek*"]`） |
| `roster` | 仅接受已声明的 `aliases` 以及该提供商精选名册（curated roster）中的目录项。即使设置了自定义 `base_url`，也会拒绝未经验证的 ID 并返回 `RouteError::UnsupportedModelProtocol`。 | `opencode-go` |
| `verbatim` | 在裁剪空白并剥离 `strip_prefixes` 之后，绝不改写别名或折叠未知字符串的大小写。保留调用方原始的线协议拼写，同时在存在精确目录项时仍会附带目录元数据。 | `custom`、`codewhale`、`concentrate`、`openai`、`xai`、`meta`、`ollama`、`ollama-cloud`、`modelscope`、`qianfan`、`openmodel`、`atlascloud`、`telecomjs`、`edenai`、`zenmux`、`csdn`、`modelstudio-*` |

### `models` 中的辅助字段

- **`accept`**（`string[]`）：当 `ids` 为 `"strict"` 时，针对小写化候选 ID 按 `/` 分段求值的 `*` 通配符列表。其他所有 `ids` 策略下必须为空。
- **`strip_prefixes`**（`string[]`）：在查找前剥离一次的大小写不敏感前缀。例如：`google` 上的 `["models/"]`（使 Google 模型列表中的 `models/gemini-4-hydrogen` 与 `gemini-4-hydrogen` 解析一致）、`opencode-zen` 上的 `["opencode/", "opencode-zen/"]`、`opencode-go` 上的 `["opencode-go/"]` 以及 `concentrate` 上的 `["concentrate/"]`。
- **`aliases`**（`Record<string, string>`）：将规范化查找键（`normalize_model_lookup_key`：去除首尾空白、ASCII 小写化，并将 `_` 与空格折叠为 `-`）映射到该提供商的目标模型拼写。例如：`deepseek` 上的 `deepseek-chat` 和 `flash` → `deepseek-flash`；`moonshot` 上的 `kimi` → `kimi-k2.7-code`；`xiaomi-mimo` 上的 `mimo-v2.5-pro` → `mimo-v2.6-pro`；`mistral` 上的 `codestral-latest` → `mistral-code-latest`。
- **`wire_slugs`**（`Record<string, string>`）：将规范化候选 ID 映射到该主机 API 期望的厂商 wire slug，同时保留逻辑候选名。例如：`deepseek-v4-pro` 在 `siliconflow`、`together`、`deepinfra`、`huggingface`、`sglang` 和 `vllm` 上映射为 `deepseek-ai/DeepSeek-V4-Pro`；在 `fireworks` 上映射为 `accounts/fireworks/models/deepseek-v4-pro`；在 `openrouter`、`orcarouter` 和 `novita` 上映射为 `deepseek/deepseek-v4-pro`；`inkling` 在 `together` 上映射为 `thinkingmachines/inkling`。

### 编译期校验（`crates/config/build.rs`）

`crates/config/build.rs` 会在编译期校验 `provider_descriptors.json`，遇到以下任意情况时构建失败：

- 任意 JSON 对象包含重复键（`UniqueKeys`）；
- 缺少 `models`、包含未知字段或指定了未知的 `ids` 策略；
- `ids != "strict"` 时 `accept` 非空；
- 任意 `aliases` 或 `wire_slugs` 的键为空，或不符合规范化查找形式（`key.trim().to_ascii_lowercase().replace(['_', ' '], "-") == key`）；
- 任意 `aliases` 或 `wire_slugs` 的目标为空或包含首尾空白；
- `verbatim` 提供商声明了非空的 `aliases`；
- `strict` 提供商上的别名目标既不是已知目录项也不匹配 `accept`，或 `roster` 提供商上的别名目标不在其名册中。

---

## 3. 单一解析器、单一选择链与路由派生事实

### `resolve_model` 执行步骤顺序

`codewhale_config::route::resolve_model(provider, raw, base_url)`（`crates/config/src/route/resolver.rs`）返回 `Result<ResolvedModel, RouteError>`，其中 `ResolvedModel` 包含 `logical`（解析后的提供商作用域模型名）、`wire_id`（实际发送到线上的精确字符串）、`offering: Option<ProviderModelOffering>`、`model: Option<ModelId>`（跨提供商的规范目录关联 ID，例如 `google/gemini-4-hydrogen`）、`alias_matched` 与 `is_auto`。

该函数按以下顺序执行步骤：

1. **裁剪空白并检查 `auto`。** 去除首尾空白；空输入返回 `RouteError::EmptyModel`。ASCII 大小写不敏感的 `"auto"` 返回 `is_auto: true`（`logical = "auto"`、`wire_id = "auto"`）。
2. **已配置目录项与自定义 `base_url` 原样保留规则。** 公开的 `resolve_model` 不传入已配置目录项；`RouteResolver` 和配置路径 `resolve_model_for_configured_route` 会传入用户声明的自定义模型，对于除 `roster` 之外的所有策略，精确匹配自定义模型会立即胜出。否则，当 `base_url` 是该提供商的自定义端点（`provider_preserves_custom_base_url_model(provider, url)`）时，裁剪后的 ID 会原样返回（`logical` 和 `wire_id` 均等于裁剪后的字符串，并在存在精确匹配目录项时附带之）。自定义端点透传仅在此处决定，不在其他任何地方处理。
3. **剥离声明前缀。** 剥离 `models.strip_prefixes` 中第一个大小写不敏感匹配的前缀并对剩余部分裁剪空白；若剩余为空（例如裸 `"models/"`），返回 `RouteError::EmptyModel`。如果 `models.ids` 为 `verbatim`，解析到此结束并执行精确匹配的目录项查找。
4. **查找别名。** 使用 `normalize_model_lookup_key` 规范化剥离后的字符串，并在 `models.aliases` 中查找（启用时包含已生效的签名注册表覆盖别名）。
5. **匹配目录项与 `wire_slugs`。** 先在 `configured_offerings` 中检查候选 ID，再搜索该提供商的目录项（依次为精确线协议 ID 或规范 ID、无歧义的 ASCII 大小写不敏感匹配，以及非 `zai` 的 `catalog` 提供商上的无歧义 `/` 尾部匹配）。如果 `models.wire_slugs` 包含该候选 ID 的条目，`wire_id` 变为映射后的厂商 slug，`logical` 保持为候选名，并按该 slug 关联目录项元数据。命中 `wire_slugs` 会在此直接返回，不再进入第 6 步的 `ids` 策略检查。
6. **执行 `models.ids` 策略并输出权威拼写。** `roster` 未匹配到目录项时返回 `RouteError::UnsupportedModelProtocol`；`strict` 未命中别名、目录项或 `accept` 通配符时返回 `RouteError::ForeignModelForDirectProvider`。否则，匹配到的目录项提供权威的 `wire_model_id` 拼写（若别名目标与目录项仅大小写不同，则保留别名目标的大小写），而未匹配的 `catalog` ID 原样透传且 `offering: None`、`model: None`。

### 统一的已配置模型选择链（`CW-8250`）

`ConfigToml::resolve_runtime_options_with_secrets`（`crates/config/src/config_resolve.rs`）和 `Config::default_model`（`crates/runtime/src/config.rs`）共同调用 `crates/config` 中的同一条已配置模型选择链：

1. CLI `--model` 覆盖（`ModelSource::Cli`）。
2. 进程环境变量覆盖（`CODEWHALE_MODEL`、旧版 `DEEPSEEK_MODEL`，或在目标为当前激活提供商的端点时使用该提供商的 `<PROVIDER>_MODEL`；`ModelSource::Env`）。
3. 提供商配置表 `[providers.<name>].model`（`ModelSource::ProviderConfig`）。
4. 根级 `default_text_model`（当其指定了已声明的自定义模型时）；否则，仅当 `default_text_model` 未设置时，检查指定了已声明自定义模型的旧版根级 `model`。
5. 使用 Kimi Code 端点或导入的 Kimi token 认证时的 Moonshot Kimi Code 默认值 `k3`（`ModelSource::ProviderDefault`）。
6. 根级 `default_text_model`，带防串路由保护，避免切换提供商后遗留的旧 DeepSeek ID 被转发给其他直连提供商（`ModelSource::RootDefaultTextModel`）。
7. 旧版根级 `model`，仅在 `default_text_model` 未设置时读取，并应用同样的保护（`ModelSource::RootModel`）。
8. 路由默认值（`ModelSource::ProviderDefault`）：依次为已验证的 `cloud_facts` 路由默认值、ChatGPT/Codex OAuth 首选名册模型，最后是描述符的 `default_model`。

选出的原始字符串随后交给 `resolve_model_for_configured_route`，先检查用户声明的自定义模型，再调用 `resolve_model(provider, raw, Some(base_url))`。当 `resolve_model` 拒绝某个 ID（例如 `deepseek` 上的未知非 DeepSeek ID、`opencode-go` 上未列出的 ID，或剥离前缀后为空的字符串）时，配置加载、`codewhale model resolve`、TUI 与 Runtime API 都会显式报错并指明提供商和模型 ID，而不会悄悄把原始字符串发出去。

### 限制、能力与价格如何跟随解析后的路由（`CW-8251`、`CW-8252`）

下游子系统直接读取解析后的路由和目录模型事实，不再各自重新规范化字符串或维护独立的按提供商查表：

- **上下文窗口、最大输出、思考能力与请求负载模式**（`crates/engine/src/provider_lake.rs`）：由 `resolve_model` 匹配的目录项、规范目录模型事实以及提供商的 `wire_policy()` 派生（仅保留真正的路由协议规则：显式 `config.toml` 的 `model_context_windows` / `context_window` 覆盖、Kimi Code 安全下限、`openai-codex` 预览预算、Anthropic Messages 200K/64K 未知模型下限、本地 `ollama` 的 8,192 回退值以及 128,000 未知回退值）。
- **无公开输出上限的路由预算**（`crates/engine/src/route_budget.rs`）：读取描述符和目录元数据而非硬编码的提供商白名单；当某条路由未公布输出上限时，Codewhale 省略人为的 `max_tokens` 截断，而不是凭空捏造一个数字。
- **Google Gemini 思考签名与思考开关**（`crates/engine/src/client/chat.rs`）：通过 `resolve_model(ProviderKind::Google, model, None)` 解析模型（应用 `models/` 前缀剥离与别名），并从 `catalog_corrections.json` 中已审核的固有目录事实读取 `thought_signatures_required` 和 `thinking_can_disable`，不再对原始字符串做前缀匹配。
- **计价**（`crates/engine/src/pricing.rs`）：通过 `resolve_model` 解析逻辑模型 ID，确保别名和厂商 wire slug 按实际发送的同一模型计价。分时段与退市截止计价规则（例如 DeepSeek 时段优惠和按产品键区分的订阅路由）仍保留为显式 Rust 策略。
- **交互式与辅助选择器**（`CW-8252`）：TUI `/model` 简写、Runtime API 配置规范化（`crates/app-server/src/runtime_api.rs`）、子智能体模型选择、语音/视觉模型选择以及 `route_preferences` 全部直接委托给 `resolve_model`。

目录来源优先级（从第 0 层内置种子到第 20 层实时提供商 `/models` 名册、第 25 层账号名册以及第 30–40 层用户配置覆盖）详见[目录刷新](./CATALOG_REFRESH.md#分层优先级由低到高)。

---

## 4. 签名的 `registry.json`（`codewhale.registry.v1`）更新

当启用 `[cloud_facts]` 时（默认 `enabled = false`；可通过 `CODEWHALE_CLOUD_FACTS=1|0` 覆盖，并可通过 `CODEWHALE_DISABLE_CLOUD_FACTS=1` 强制禁用），Codewhale 无需等待二进制发布即可拉取签名的模型与提供商注册表更新（`crates/config/src/cloud_facts/registry.rs`、`crates/cloud-facts/src/registry.rs`）。

### 通道、端点与缓存

- **信封与通道：** `registry.json` 的 UTF-8 JSON 字节封装在标准 Ed25519 `facts/v1` 信封内签名（`channel: "registry"`、`envelope: 1`、`alg: "ed25519"`，最大负载 `8 MiB`）。字节级签名格式与固定信任表（`crates/config/src/cloud_facts/keys.rs` 与 `web/lib/cloud-facts/keys.ts`）见[签名云端事实（Signed cloud facts）](../CLOUD_FACTS.md)。
- **源 URL：** 默认为 `https://codewhale.net/api/facts/v1/registry`（或包含 `{channel}` 的 `CODEWHALE_CLOUD_FACTS_URL`），可通过 `CODEWHALE_REGISTRY_URL` 或本地签名信封路径 `CODEWHALE_REGISTRY_PATH` 覆盖。CI 环境中会自动抑制网络拉取。
- **磁盘缓存与回滚下限：** 验证通过的信封会原子写入 `$CODEWHALE_HOME/facts/registry-cache.json`；当源地址变更时缓存会重置。没有任何内置 `registry.json` 设定初始下限：下限就是本客户端曾经缓存过的最高修订号。启动时会加载已验证的本地缓存副本而不阻塞于网络；后台刷新和 `/model refresh` 负责更新。校验要求：`envelope.facts_version` 必须等于 `registry.revision`（`>= 1`），`envelope.published_at` 必须等于 `registry.generated_at`（以 `Z` 结尾的 RFC 3339 UTC 时间，且不得超出时钟容差指向未来），`sha256` 必须匹配，且 `revision` 必须大于或等于此前接受过的最高修订号。拉取失败或被拒绝时会保留当前生效副本；被拒绝的缓存文件会被清除，但仍保留其修订号下限。禁用 `[cloud_facts]`、设置 `CODEWHALE_DISABLE_CLOUD_FACTS=1`、超过 `not_after` 过期时间或配置了无效的 facts 源都会丢弃当前生效的注册表覆盖层。

### 负载结构（`codewhale.registry.v1`）

通过验证的 `registry.json` 文档包含以下字段：

- `schema`：`"codewhale.registry.v1"`
- `revision`：单调递增的正整数（`u64 >= 1`）
- `content_hash`：`"sha256:<64 lowercase hex>"`，对按键规范排序的 `{ dialects, engine_compat, models, offerings, providers }` 计算得到
- `generated_at`：RFC 3339 UTC 时间戳（`...Z`）
- `providers`：有序的内置与 `origin: "descriptor"` 提供商条目
- `models`：按 `id` 排序的规范模型事实条目
- `offerings`：按 `(provider, id)` 排序的提供商 × 线协议 ID 目录项
- `dialects`：与 `responses_dialects.json` 对应的 Responses 方言对象（不含 `schema_version`）
- `engine_compat`：无损的 Engine 往返投影数据

在 `crates/config/src/cloud_facts/overlay.rs` 中激活后，已验证拉取的模型、目录项、内置提供商的 `models.aliases` / `wire_slugs` 更新以及准入的拉取提供商在 `resolve_model`、`RouteResolver`、目录查找与提供商发现中优先于内置种子；当调用 `overlay::clear()` 时，config crate 的解析器会回退到内置种子。Engine 的进程级目录快照（`crates/engine/src/provider_lake.rs` 中的 `BUNDLED_SNAPSHOT`）目前仍是在首次使用时构建一次，因此 Engine 选择器和路由目录会保持当时激活的注册表状态。

### 密钥角色：`automation` 与 `founder`

固定密钥在日常模型更新与提供商准入之间执行严格隔离：

- **`automation` 密钥（`KeyRole::Automation`）：** 仅当签名负载在受限自动化窗口内（`MAX_AUTOMATION_WINDOW_SECS`，最多在 `generated_at` 之后 7 天）携带有效且未过期的 `not_after` 时，才会被 `registry` 通道接受。其权限边界在验证阶段强制执行（`crates/config/src/cloud_facts/registry.rs` 中的 `automation_provider_violation` 与 `automation_offering_violation`）：
  - **允许更改：** `models`（规范模型事实）、`offerings`，以及内置提供商条目的 `models.aliases` 和 `models.wire_slugs`。在 `strict` 提供商上，别名或 wire slug 无需匹配 `accept` 即可放行映射后的 ID；主机、密钥和协议保持发行版原状。
  - **禁止更改：** 每个 `providers[]` 条目都必须对应内置 `provider_descriptors.json` 中的提供商或描述符，且不得携带任何值的 `admission.founder_signature`。出现的其他任何提供商字段都必须与内置值完全一致：包括冻结的信任字段（`kind`、`base_url`、`wire_policy`、`wire`、`auth`、`api_key_env`、`env_vars`、`secret_store_slot`）、`default_model`（路由与描述符默认值）、`models.ids`、`models.accept`、`models.strip_prefixes`，以及 `label`、`catalog`（`api`/`npm` 请求头）或 `corrections` 等其他所有键。目录项不得设置 `pricing_withheld`、携带 `corrections` 或设置提供商默认值（顶层、`catalog` 或 `transport` 中的 `default` / `default_for_provider`）。
  任何越界改动都会导致整个信封被拒绝（`FactsRejection::OutOfScope`）。
- **`founder` 密钥（`KeyRole::Founder`）：** 可以签署上述全部内容，以及新准入的 OpenAI 兼容描述符提供商，还有 `automation` 密钥无权修改的命名规则、默认值、请求头、修正项和 `pricing_withheld` 变更。即使是 `founder` 签名的内置提供商条目，也无法修改其地址、认证方式或线协议：`compile_registry` 只会读取其 `models`、`catalog`、`corrections` 和 `default_model`。

### 拉取提供商的准入、SSRF 防护与凭据隔离

拉取数据**绝不能**删除内置或打包的提供商，也不能篡改现有提供商的 `kind`、`base_url`、`auth`、`env_vars`、`secret_store_slot`、`config_key` 或 `wire_policy`。`founder` 签名的 `registry.json` 中的新提供商条目只有在全部检查都通过时才会被准入（`crates/config/src/cloud_facts/registry.rs` 中的 `admit_registry`）：

1. **纯数据 OpenAI 兼容线协议：** 不含 `kind`，且 `wire_policy`（以及存在时的 `wire`）必须为 `"openai-compatible"`。拉取提供商仅使用 OpenAI 兼容的 Chat Completions；Responses `dialects` 仍属于 `crates/config` 中编译好的线协议行为。
2. **无冲突标识：** `id`（及 `aliases` 中的每一项）必须匹配 `^[a-z][a-z0-9-]{0,47}$` 且不以 `-` 结尾，在将 `[_.]` 规范化为 `-` 后，不得与任何内置或打包提供商 ID、配置键、机密槽位、目录 ID、`tui_wire_tag`、`legacy_tui`、选择器/子智能体别名或同一负载中更早出现的条目冲突。
3. **防 SSRF 的公共 HTTPS 端点：** `base_url` 最长 512 个字符，使用 `https://` 与多级公共域名，使用默认端口（`443` / 省略），且不含 userinfo、query 或 fragment。IP 字面量、单标签主机名、`localhost`、`*.localhost`、`*.local` 和 `*.internal` 在准入阶段即被拒绝。该检查是静态的：解析到私有地址的公共域名不会在准入时被拦截。在发起请求时，Engine 的模型客户端（`crates/engine/src/client.rs` 中的 `http_client_builder_with_auth_mode`）对于 `base_url` 主机名与当前生效验证注册表中某提供商主机名相同的 `custom` 提供商，会基于 `codewhale_net::guard::public_address_reqwest_client_builder` 构建客户端：关闭环境代理，每次连接都通过 `PublicAddressResolver` 解析主机，拒绝包含私有、回环、链路本地、云元数据或其他受限地址（`is_restricted_ip`）的解析结果，包括 DNS 重绑定后的情况。这覆盖了该路由的聊天、HTTP/1.1 回退与 `/models` 客户端；但不覆盖注册表条目已失效（过期、禁用或移除）的已保存自定义提供商（此时会像普通用户配置端点一样使用常规平台客户端），也不覆盖不经过 Engine 模型客户端的请求。
4. **严格凭据隔离：** `auth.secret_slot` 只能是 `<id>`，`auth.env_vars` 只能是 `["<UPPER_ID>_API_KEY"]`（`-` 替换为 `_`）。该环境变量不得以 `CODEWHALE_` 或 `DEEPSEEK_` 开头，不得与任何内置提供商的环境变量重合，也不得与产品或搜索凭据（`PRODUCT_RESERVED_ENV_VARS`，例如 `TAVILY_API_KEY`、`EXA_API_KEY`、`GEMINI_API_KEY`、`OLLAMA_API_KEY`、`ZHIPU_API_KEY`）重合。拉取提供商在用户向其专属机密槽位或派生的 `<UPPER_ID>_API_KEY` 提供密钥前处于休眠状态，绝不借用其他提供商的凭据。公共注册表条目绝不接受账号级可用性与计费覆盖数据。

被拒绝的条目会连同原因保留在准入结果中（`AdmittedRegistry::refused`），所有引用该条目的目录项都会被丢弃。

---

## 5. 如何新增模型或提供商

### 为已有提供商新增或更新模型（纯数据）

向已有提供商添加模型、别名、前缀规则或能力事实时，无需修改 Rust 代码：

1. **模型事实与种子选择：**
   - 如果该模型已在上游 Models.dev 中，在 `scripts/catalog/models_dev_seed.toml` 中引用它（或运行 `python3 scripts/catalog/catalog_models_dev.py seed discover --write`），并在 `crates/config/assets/catalog_corrections.json` 中补充所需的保留项或经官方来源核实的覆盖项。
   - 在 `crates/config/assets/catalog_corrections.json` 的 `reviewed.intrinsic`、`reviewed.public_models` 和 `reviewed.source_receipts` 中记录审核后的固有事实（`context_window`、`max_output`、`reasoning`、`thought_signatures_required`、`thinking_can_disable`、模态）及其厂商文档链接。
2. **命名规则：** 在 `crates/config/assets/provider_descriptors.json` 中对应提供商的 `models` 块里添加简写、退市 ID 重定向、`strip_prefixes` 条目或聚合商 `wire_slugs` 映射。
3. **重新生成并验证：**
   ```sh
   python3 scripts/catalog/catalog_models_dev.py seed render
   python3 -m unittest scripts/catalog/catalog_models_dev_test.py
   python3 scripts/check-provider-registry.py
   (cd web && node scripts/derive-facts.mjs && node scripts/check-facts.mjs)
   ```
   随后运行 `codewhale-config` 和 `codewhale-runtime` 单元测试（包含 `config::model_resolution_golden`）。

### 新增标准 OpenAI 兼容提供商（纯数据）

- **仅用于本机或当前项目（无需改仓库）：** 在 `~/.codewhale/config.toml` 中添加 `[providers.<name>]` 表，配置 `kind = "openai-compatible"`、`base_url`、`api_key_env` 和 `model`（或在 `/provider` 中直接粘贴 base URL 和密钥）。参见[配置说明](./CONFIGURATION.md#自定义-openai-兼容网关)。
- **作为 Codewhale 内置兼容主机（仅 JSON + 文档，零 Rust）：** 在 `crates/config/assets/provider_descriptors.json` 的 `"descriptors"` 中新增一条记录，包含 `id`、`label`、`wire: "openai-compatible"`、`base_url`、`api_key_env`、`default_model`、`discovery`（`"models_endpoint"`、`"public_models_endpoint"` 或 `"none"`）、可选的 `aliases` / `docs_url` / `credential_url` / `guidance`，以及 `models` 块（`"ids": "catalog"`、`accept: []`、`strip_prefixes: []`、`aliases: {}`、`wire_slugs: {}`）。在 `docs/PROVIDERS.md`（若面向用户，也包括 `docs/features.toml`）中补充文档，运行 `(cd web && node scripts/derive-facts.mjs)` 重新生成官网事实数据，并运行 `python3 scripts/check-provider-registry.py`。**不要**为标准 OpenAI 兼容主机新增 `ProviderKind` 枚举变体。

### 何时需要修改 Rust 代码

只有当提供商引入独立的线协议、认证机制（例如 OAuth PKCE 或设备码登录）或提供商专属计费/分时段计算规则时，才应编写 Rust 代码——并且应以描述符或目录字段为依据驱动行为，而不是在多个 crate 中散落提供商名称匹配分支。

---

## 6. 已规划，尚未发布

Engine 侧的单一解析器、统一已配置模型选择链、路由派生事实和签名 `registry.json` 拉取客户端均已入库。使 Platform 数据库成为唯一上游维护源头的跨仓库切换目前仍处于**规划阶段**（在当前检出版本中尚未部署或默认启用）：

- **Platform 注册表数据库（`CW-8249`）：** 在 Codewhale Platform 上建立带审核准入与来源回执的数据库注册表，导入 Engine 的目录资产并确定性导出 `registry.json`（`codewhale.registry.v1`），同时将账号级可用性与计费覆盖数据隔离在公共导出之外。
- **签名发布与快照同步（`CW-8253`）：** 负责验证并提供 `registry` 通道的官网中继（`web/app/api/facts/v1/[channel]/route.ts`）与发布脚本（`web/scripts/facts-publish.mjs`）已入库；激活公共通道记录、founder 签名以及通过 PR 定时同步更新 Engine 内置快照的任务，仍需等待签名密钥托管与部署授权。
- **Platform 消费方迁移：** 将 Platform API（`/v1/models`）与网页/账号界面迁移至读取同一注册表，并删除各自手工维护的模型与能力列表。Engine 已经支持读取账号 `/v1/models` 中的 `codewhale.pricing` 价格（`CW-8254`）。
- **Engine 资产切换（`CW-8255`）：** 在 Models.dev 接入迁移至 Platform 之后，由 Engine 在构建/启动时直接加载打包的 `registry.json` 导出文件，并退役拆分的 Engine 种子文件（`models_dev.bundled.json`、`catalog_corrections.json`、`scripts/catalog/catalog_models_dev.py`）与 `.github/workflows/catalog-refresh.yml`。
