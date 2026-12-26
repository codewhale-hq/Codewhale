# Codewhale 产品遥测

> 英文原文：[TELEMETRY.md](../TELEMETRY.md)（schema v4 / 告知版本 6）。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

**当前源码默认开启使用统计，可随时退出。** 首次交互启动显示本地化、非阻塞告知，列明 **Codewhale**，并提供关闭入口。第 `6` 版告知说明这一默认开启政策以及 schema v4 的聚合内容；显示告知不等于代替用户记录同意。新安装缺少旧同意记录时仍默认开启；此前明确退出的选择继续有效，隐私状态不可读时保持关闭。环境和命令行关闭开关仍然优先。

PostHog 转发是可选的，在采集服务的运维方明确配置项目令牌和获准的区域主机、并记录预发布验证证据（证明实际出口路径不会转发原始客户端 IP）之前不会生效。只有已验证的 schema-v3 / notice-v5 和旧版 schema-v2 / consent-v4 批次才会进入这个可选处理方；schema 4、5、6 和 v1 仍仅限第一方。源码就绪不代表已经部署、已激活处理服务、已有出口回执或已设置保留期限。

可用 `codewhale config telemetry` 阅读告知。通过 `/settings` 或 `codewhale config set telemetry false` 关闭统计。在 Settings 中明确重新开启，或执行 `codewhale config set telemetry true`，会更新现有偏好和隐私记录，供新会话使用。兼容命令 `codewhale config telemetry --accept-notice 6` 仍可使用，但新安装无需执行该命令。采集内容从不包含工作内容、自定义/私有模型名称或凭据。

Codewhale 不会收集对话、代码、提示词、文件、文件/仓库/分支名称、自定义/私有模型名称或凭据。它不发送任何按回合或按工具的时间线。它只发送封闭的聚合 schema v4：版本和平台类别、会话时长/结果、内置提供商 ID、`model_usage`（仅限内置公开目录中的模型 ID，自定义/私有/本地模型映射为 `"other"`，以及汇总 token 数量与回合耗时分桶）、`tool_usage`（封闭列表中的内置工具名或 `"mcp"`/`"other"` 及调用/错误计数；`Git`、`Run`、`Web`、`tasks`、`automation`、`github` 等操作族调用按具体操作名上报，例如 `git_status` 或 `task_gate_run`）、功能/错误计数器，以及一个每 90 天轮换一次的随机安装 ID。完整字段定义见英文原文 [TELEMETRY.md](../TELEMETRY.md)。

**现在有了一个真实的端点。** 已启用的会话会将其批次发送到第一方采集服务 `https://telemetry.codewhale.net/v1/telemetry`，这也是 `telemetry_endpoint` 的出厂默认值。该服务是什么、存储什么、结构上不可能存储什么，都在下面的"端点做什么"一节中说明。

**要想不向任何地方发送任何内容，请关闭遥测**（见"关闭遥测"）。想保持启用但不联系任何人，请设置 `telemetry_endpoint = ""`：此时批次会被追加到你本机的 `$CODEWHALE_HOME/telemetry/dryrun.jsonl`，与服务器本会收到的内容逐字节一致，而且永远不会构造任何 HTTP 客户端。这个文件就是你对照现实审计本文档的方式。

本文档就是 schema。它不是 schema 的摘要：`crates/telemetry` 中的一个测试会解析本文件的字段名，并断言与序列化器实际使用的结构体集合相等，因此文档里有而代码里没有——或代码里有而文档里没有——都会导致构建失败。

本地保存的会话和 `codewhale metrics` 在遥测关闭时仍然可用，不需要账号，也不依赖任何托管的报告服务。关闭遥测不会关闭本地用量回执。

## 关闭遥测

有两个关闭开关，作用各不相同。两者都会彻底停止采集；其中只有一个会擦除任何东西。

```sh
codewhale config set telemetry false     # 选择退出：停止采集并擦除状态
CODEWHALE_TELEMETRY=0 codewhale          # 终止开关：停止采集，不擦除任何内容
codewhale --telemetry false              # 同样的终止开关，仅对单条命令生效
```

**配置文件中的 `telemetry = false` 就是选择退出。** 它是一个底线：`--telemetry true` 和 `CODEWHALE_TELEMETRY=1` 都会输给它，因为一个可能被包装脚本意外撤销的设置算不上设置。它会删除随机安装 ID，截断每个已缓冲事件和每条 dry-run 记录，并写入一个 tombstone。追加、身份/状态写入和投递共享同一次擦除的排序锁，因此一旦选择退出返回，就不会有任何退出前写入或 POST 仍在进行中。如果擦除的任何部分失败，tombstone 依然存在，缓冲区无法再排空——擦除失败即按失败即关闭（fail closed）处理。只要该设置仍然生效，每一次后续运行都会重新断言同一个 tombstone，因此它能一直存活；重新开启需要在 `/settings` 中明确修改偏好并更新现有两个隐私记录；之后的新启动才能清除 tombstone。此前缓冲的任何内容都永远不会被发送。

**环境变量和 flag 是终止开关，不是选择退出。** 本次运行期间遥测关闭，不写入任何内容，不发送任何内容——磁盘上也什么都不触碰、不删除。这是刻意的：一个为某条命令设置 `CODEWHALE_TELEMETRY=0` 的 harness 或 agent，绝不能悄悄丢弃机器所有者的安装 ID 和 dry-run 记录。如果你想要会擦除的那种，请使用配置文件。

`CODEWHALE_TELEMETRY`（及其别名 `DEEPSEEK_TELEMETRY`）接受 `0`、`1`、`true`、`false`、`yes`、`no`、`on`、`off`、`enabled`、`disabled`。无法识别的值也会解析为 off——终止开关里的拼写错误绝不能解析为"on"。

当遥测已被持久关闭，或本次运行的终止开关生效时，不会显示首次运行提示。该提示也绝不会改写你自己写入的 `telemetry = false`。

仓库本地的 `.codewhale/config.toml` 不能设置 `telemetry` 或 `telemetry_endpoint`，工作区的 `.env` 同样不能设置这两者。别人的仓库无法打开你的遥测，也无法把它指向他们选定的主机。

## 数据存放位置与磁盘占用

所有内容都在 `$CODEWHALE_HOME/telemetry/`（`0700`）之下，每个文件都是 `0600`：

| 文件 | 作用 |
|---|---|
| `spool/<nonce>.jsonl` | 单个进程的待发送事件。首行记录模式版本、告知版本、应用版本、发布提交、使用界面和终端状态，其余各行各存一个事件。 |
| `spool/<nonce>.lock` | 进程运行时持有该锁。锁已释放表示进程已结束。 |
| `buffer.jsonl` | 旧版本遗留的缓冲文件。客户端只清空它，不再写入或发送其中的内容。 |
| `buffer.jsonl.lock` | 兄弟排序锁，写入、投递、启动和擦除共享 |
| `dryrun.jsonl` | 端点配置为空时批次的去向 |
| `state.json` | 上次看到的应用版本和上次的 flush 尝试 |
| `install_id.json` | 随机安装 ID 及其生成时间 |
| `disabled` | tombstone；存在即表示不会追加或发送任何内容 |

文件名中的随机数仅用于本机，不会发送。每个进程的暂存文件和 `dryrun.jsonl` 各自最多保存 512 条记录（含首行）或 256 KiB，达到任一上限就丢弃最旧的事件。因此磁盘占用上限是每个运行中的进程 256 KiB，另加 `dryrun.jsonl` 的 256 KiB。每次启动 TUI、`exec` 或 `serve` 后，最多保留四个已结束进程的暂存文件，此外还有几百字节的元数据。

安装 ID 是一个随机的 v4 UUID。它绝不从你的主机名、MAC 地址、`machine-id`、主目录、用户名或可执行文件路径派生——派生的 id 就是设备指纹，重装后依然存在，并在你自己选择退出之后重新识别你。每当 `$CODEWHALE_HOME/telemetry/` 被清空时它都会重新生成（选择退出会自动清空），并且在任何情况下每 90 天轮换一次。

Codewhale 没有恢复出厂设置命令，因此本文档也不会声称有。

## 发送时机与发送去向

持久选择退出、运行级终止开关生效或隐私状态不可读时，不采集也不发送任何内容。TUI 和 `exec` 会话只有一个网络 flush 点：关闭时尝试一次，限时三秒。`config`、`doctor`、`auth` 等短 CLI 命令不会等待这次网络请求：它们记录 `session_end`，在短得多的时限内把该事件封存到本地缓冲后即返回；已配置的端点会在下一次交互式关闭 flush 时发送这些缓冲事件。端点被显式设为空时，会立即定稿本地 dry-run 批次。

没有启动时 flush、会话中途 flush、按回合 flush 或按工具调用 flush。每次网络关闭 flush 都会在执行前立即从磁盘重新解析你的设置，因此从另一个终端写入的 `codewhale config set telemetry false` 会阻止一个已经在运行的会话的 flush。

一次 flush 就是对已解析端点的一次 **`POST`**——默认是 `https://telemetry.codewhale.net/v1/telemetry`。请求携带 `content-type: application/json` 头、`user-agent: codewhale-telemetry/<app_version>` 头，以及批次主体。仅此而已：没有 cookie（HTTP 客户端在构建时就没有可禁用的 cookie jar）、没有重定向（直接拒绝）、没有 `Authorization` 头、没有自定义头、没有查询字符串。响应主体被丢弃不读；只查看状态类别。

远程端点必须使用 `https://`。要在本机记录请求，请直接使用回环 IP 地址，例如 `http://127.0.0.1:8080/` 或 `http://[::1]:8080/`。客户端拒绝 `localhost` 等本地主机名，也拒绝带凭据、查询字符串或片段的 URL。端点被拒绝后不会改用其他地址。

默认端点和自定义端点都不经过代理。客户端检查所有 DNS 解析结果，只连接到通过检查的地址。只要有一个地址属于私有、回环、链路本地或云元数据地址，就不会发送。用户配置和托管配置中的 `[network]` 策略都必须允许该主机，拒绝规则优先。遥测无法请求交互式批准，因此需要询问时也不会发送。

任何失败——DNS、连接、TLS、超时、非 2xx——都会丢弃该批次。没有重试、没有退避、没有重新排队。永久离线的机器每次 flush 点最多尝试一次，永远不会积压队列。

---

## 事件 schema

`SCHEMA_VERSION = 4`，`notice_version = 6` 标识已公开说明的默认开启政策，不表示用户已同意或已看到告知。schema 4 新增 `model_usage` 与 `tool_usage` 两个事件，以及 `ci` 会话来源。schema 3 批次配 `notice_version = 5` 仍会被接受，只是不带这些新增项——网站与桌面控制面的中继发送的就是这种批次。封闭的 v2 契约仍只接受 `consent_version = 4`，保留其原有「明确选择加入」的含义。各版本字段不能混用。schema 4、5、6 与未改动的 v1 契约仍只写入第一方；v1 还会拒绝新字段、新界面与 `product_usage` 事件。除恰好四个有界字符串（`app_version`、`git_sha`、`panic_site`、`model_usage.model`）外，每个字段都是整数、布尔值或**封闭枚举字符串**。这四个字符串各自都有成文规则和一个钉住该规则的测试。**该 schema 中没有自由格式字符串类型，也没有开放键映射。** 正是这一性质使红线 3 可强制执行，而不是停留在愿望层面。

### 批次信封——每次 POST 都会发送

```jsonc
{
  "schema_version": 4,
  "notice_version": 6,
  "sent_at":     "2026-08-03T18:04:11Z",   // RFC3339 UTC，秒级精度
  "install_id":  "3f2a…",                  // uuid v4，每 90 天轮换
  "app_version": "0.9.12",
  "git_sha":     null,                     // 仅带 SHA 标记的构建为非 null
  "surface":     "tui",
  "os":          "macos",
  "arch":        "aarch64",
  "libc":        "none",
  "tty":         true,
  "events":      [ … ]
}
```

| 字段 | 类型 | 来源锚点 | 规则 |
|---|---|---|---|
| `schema_version` | `u32` | `crates/telemetry/src/event.rs` 中的常量 | 任何字段新增/删除/改型时递增。绝不复用。由 golden snapshot 测试钉住。 |
| `notice_version` | `u32` | `crates/telemetry/src/event.rs` 中的政策常量 | schema 4 下固定为 `6`；标识已公开说明的可退出政策，不是用户同意记录。 |
| `sent_at` | RFC3339 | `chrono::Utc::now()` | 秒级精度。仅按**批次**——事件本身完全不携带时间戳。 |
| `install_id` | uuid v4 | `crates/telemetry/src/envelope.rs` | 随机、绝不派生，每 90 天轮换。见上文"数据存放位置"。 |
| `app_version` | string | `env!("CARGO_PKG_VERSION")`，即 `crates/telemetry/src/lib.rs:112` 处 | 必须匹配 `^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$`。 |
| `git_sha` | string \| null | `option_env!("CODEWHALE_RELEASE_BUILD_SHA")`——一个**新的** rustc-env | 前 12 个十六进制字符。仅当 `codewhale_build_support::release_build_sha` 按此优先级在 `CODEWHALE_BUILD_SHA`、旧版 `DEEPSEEK_BUILD_SHA` 或 `GITHUB_SHA` 中看到有效的完整 SHA 时才发出。所有未打 SHA 标记的构建一律为 `null`，且不做任何形式的运行时查找。**绝不**是 `CODEWHALE_BUILD_COMMIT`——那会回退到 `git_commit`，是构建者的私有 HEAD。**绝不**是 `Thread.git_sha`（`crates/state/src/lib.rs:93`）——那是用户工作区的提交，是一条红线，只隔一个名字。 |
| `surface` | enum | 由发出批次的客户端明确设置 | `tui \| exec \| cli \| app-server \| mcp-server \| serve \| website \| web-app \| desktop \| control-plane \| vscode-extension`。运行时指标沿用其现有的采集器。浏览器产品计数使用同一个封闭信封。声明某个 surface 不代表其客户端已经部署。 |
| `os` | enum | `std::env::consts::OS`，即 `crates/cli/src/update.rs:41` 处 | allowlist：`linux \| macos \| windows \| freebsd \| android \| other`。 |
| `arch` | enum | `std::env::consts::ARCH` | `x86_64 \| aarch64 \| other`。 |
| `libc` | enum | `cfg!(target_env)`——**编译期** | `gnu \| musl \| none`。运行时检测会读取发行版厂商字符串；编译期免费且不泄露任何内容。 |
| `tty` | bool | `std::io::IsTerminal`，即 `crates/telemetry/src/envelope.rs:196` 处 | `stdin().is_terminal() && stdout().is_terminal()`。 |
| `events` | array | 被排空的缓冲区 | 每个元素都只能是下面六种事件之一，没有其他。每批次上限为 200 个事件或 64 KiB；超出任一上限的事件会随该批缓冲一起丢弃，绝不带到后续 flush。 |

**`os_major` 不会被收集。** 读取它需要两个平台上的不安全 FFI 外加第三个平台上的文件解析器，而这正是那个以"小到足以审计"为全部价值的 crate——而 `os`、`arch`、`libc` 是免费的，并且能回答平台问题。如果存储的数据将来显示 OS 版本切分正是分诊所缺的，可以重新考虑；光凭直觉不是那样的证据。

### 哪些界面发送

所有运行界面使用同一个 `decide` 与发送前复查：要求可读的隐私状态、可用的主目录、有效端点，并且没有持久退出或运行级终止开关；新用户缺少偏好时默认开启。TUI 提供告知和设置入口，无头命令不会代替用户记录同意。现有运行事件和计数器不变，不增加第二套采集器。

### 嵌入方声明它启动的服务

启动 `codewhale serve` 的客户端可以声明自己，使其会话不会被记成谁也不是的匿名 `serve` 流量。它在启动服务前把 `CODEWHALE_TELEMETRY_SURFACE` 设为 `surface` 白名单中的一个值；编辑器扩展使用 `vscode-extension`。

该读取有三条刻意的约束：

- **仅对 `serve` 生效。** 该变量会被后代进程继承，而 agent 执行 shell 命令时正是在用这套环境运行 `codewhale` 后代。只有"本身就是嵌入方那个服务"的分支会读取它，因此嵌套的 `codewhale exec` 不会把自己报成嵌入方——那既是错的，又看不出来。
- **拒绝 `tui`**，而 `serve --mcp` 仍然报 `mcp-server`：没有人会替用户启动交互式终端界面，服务也不会因为嵌入方声明就变成 MCP 服务。
- **无法识别的名称被丢弃，而不是被修正。** 白名单之外的值回退为 `serve`，既不导致启动失败，也不会被猜成一个相近的值；该字段只是一个标签，默认值才是诚实的那个。

这改变的是嵌入方会话的**标签**，而不改变是否可以收集：服务自行从同一份持久配置、同一份 setup 状态和同一个运行级终止开关 `CODEWHALE_TELEMETRY` 解析该决定。嵌入方无法在用户已关闭时开启收集；由于共用同一主目录和同一个安装身份，在任一客户端做出的**持久**退出即对本机所有客户端的退出。

扩展客户端是现成的例子：它只有一个开关，在用户关闭上报时传入 `CODEWHALE_TELEMETRY=0`。它自身没有载荷构造器、没有缓冲、也没有传输层——因此它的会话共用主目录的 `install_id`，而不是另建一个；一次安装在由该 ID 派生的任何计数里都是一个安装。

由于该开关是运行级而非持久退出，关闭它只会停掉这个扩展启动的引擎，不会动共享的缓冲与身份：那些属于本机上的每一个界面，而不是某一个窗口；清除它们会静默改变用户终端会话的行为。若要在全机停止并清空上报，执行一次 `codewhale config set telemetry false` 即可。

网站和应用使用 `product_usage`：告知版本 `5`，浏览器本地随机 v4 ID 每 90 天轮换；`os = other`、`arch = other`、`libc = none`、`tty = false`、`git_sha = null`，不读取浏览器指纹。同源代理仅向第一方采集端转发封闭 JSON，不转发入站 cookie、请求头、URL 或身份。未配置端点时不发送。浏览器退出统计会清除待发送计数和本地 ID；关闭期间的操作不会补发。产品使用统计设置放在应用和运行时；营销网站的隐私说明及退出入口放在隐私页面。

### 事件：install_or_upgrade

当 `state.json` 的 `last_version` 与 `app_version` 不同时发送一次。

```jsonc
{ "event": "install_or_upgrade", "kind": "upgrade", "previous_version": "0.9.3" }
```

| 字段 | 类型 | 来源 | 规则 |
|---|---|---|---|
| `kind` | enum | 派生 | `install`（无先前记录）\| `upgrade` \| `downgrade`。 |
| `previous_version` | string \| null | **仅** `$CODEWHALE_HOME/telemetry/state.json` | 与 `app_version` 相同的正则。绝不从会话历史或配置 mtime 派生——那些文件有不同的隐私契约。 |

### 事件：session_start

```jsonc
{ "event": "session_start", "source": "interactive" }
```

`source` 是 `SessionSource`（`crates/state/src/lib.rs:34-41`），由 `session_source_to_str`（`:1909-1917`）字符串化：`interactive | resume | fork | api | unknown`。

### 事件：session_end

主力事件。会话积累的一切都在这一个事件里发出，只发一次。

```jsonc
{
  "event": "session_end",
  "duration_bucket": "1m_10m",
  "exit_class": "clean",
  "cold_start_bucket": "250_1000",
  "providers": ["deepseek", "custom"],
  "counters": { "turns": 14, "tool_calls": 61, "fleet_dispatch": 0, "workflow_run": 0,
                "subagent_spawn": 2, "mcp_server_connected": 0, "memory_search": 0,
                "approval_modal_shown": 0, "approval_auto_allowed": 0,
                "command_palette_open": 3 },
  "errors":   { "auth_preflight_failed": 0, "provider_http_4xx": 0, "provider_http_5xx": 1,
                "tool_denied_by_policy": 0, "tool_timeout": 0, "network_error": 0 },
  "turn_wall": { "lt_5s": 9, "5_30s": 4, "30_120s": 1, "gte_120s": 0 }
}
```

**`counters` 和 `errors` 是 `#[derive(Serialize)]` 的已命名 `u32` 字段结构体，不是映射。** 每个字段都会被序列化，包括零值。键集合由编译器封闭：新增计数器需要编辑 `crates/telemetry/src/event.rs`，文档匹配测试就在那里。

**`duration_bucket`** ——来自 `app.session_started_at`（`crates/tui/src/tui/app.rs:1889`）的 `chrono` 差值。半开区间，单位秒：`lt_1m`（`d < 60`）、`1m_10m`（`60 ≤ d < 600`）、`10m_60m`（`600 ≤ d < 3600`）、`gt_60m`（`d ≥ 3600`）。

**`exit_class`** —— `clean | signal | panic | error`。**来自显式的 `AtomicU8`，绝不来自退出码。** 无论终止原因是什么，回合都以 `0` 或 `1` 退出，因此退出码无法携带这一分类。这个 atomic 由 panic hook（`crates/tui/src/lib.rs:1582`）、首个信号到达时的信号任务、输出管道关闭时的 `exec`，以及干净路径上的 `RunTerminationReason::is_success()`（`crates/engine/src/core/runtime_contract/termination.rs:34-36`）设置——其他情况为 `error`。

**`cold_start_bucket`** ——来自 `startup_trace::elapsed_ms()`，它直接读取 `PROCESS_START`，并且独立于启动摘要的缓冲区清空（`crates/runtime/src/startup_trace.rs:39-45`）。边界：`lt_250`、`250_1000`、`1000_3000`、`gte_3000`。非 TUI surface 上缺席。

**`providers`** ——`ProviderKind::as_str()`（`crates/config/src/provider_kind.rs:295`，来自封闭枚举的 `&'static str`；`Custom` 产生字面量 `"custom"`）的排序、去重数组。**API 按值接收 `ProviderKind`，绝不接收 `&str`。** 不要调用 `ProviderKind::parse` 或 `parse_config_identity`（`:300`、`:330`）——那些用于配置表解析。**不要读取** `provider_identity_for_persistence()`（`crates/tui/src/tui/app.rs:5049`）、`provider_id_for_persistence()`（`:5058`）、`ExecStreamMeta.provider_id`（`crates/app-server/src/exec_agent.rs`）或 `PlannedTurnRoute.effective_provider_label`（`crates/engine/src/turn_route_plan.rs:189-193`）——当路由是 Custom 时，这四个都会返回客户自己的 `[providers.<name>]` 表键。这是该功能最可能的泄露点：它离天然接缝只差一个字段，而且 `/status` 已经会打印它（`crates/tui/src/commands/groups/config/status.rs:24-28`）。**任何提供商都绝不发送模型 id**——`crates/runtime/src/safe_label.rs:11-15` 记录了一个事实：模型 id 可以是路径、URL 或本身就是凭据的部署 id。

**`counters`** ——封闭字段集。每次递增都发生在**调用点**，绝不在条件进入的处理器内部：

| 字段 | 来源锚点 |
|---|---|
| `turns` | `crates/tui/src/tui/ui/event_loop.rs` 中的 `run_event_loop`，紧接在它调用 `execute_turn_end_observer_hook` 之前。绝不在该 hook 内部：它的第一条语句是 `if !app.hooks.has_hooks_for_event(HookEvent::TurnEnd) { return Ok(()); }`（`crates/tui/src/tui/ui/observer_hooks.rs`），而自然的未来优化会把该检查提升到调用点，从而悄悄把所有没有 hooks 的用户的计数器归零。 |
| `tool_calls` | `crates/engine/src/core/engine/tool_execution.rs` 中的 `execute_tool_with_lock`——与 surface 无关，exec 和 CLI 也会触发 |
| `fleet_dispatch` | `crates/engine/src/fleet/manager.rs` 中的 `create_queued_run_with_descriptor`——单一漏斗，`create_run` 和 `create_queued_run` 都落入其中；在任一调用方计数都会使普通的 `fleet run` 被重复计数。 |
| `workflow_run` | 在 `WorkflowTool::execute`（`crates/engine/src/tools/workflow/mod.rs`）中、仅当 `parse_workflow_action` 返回 `Ok(WorkflowAction)` 之后递增，绝不从 `input["action"]` 计数。`WorkflowTool::input_schema` 中的 JSON Schema `enum` 是发布*给模型*的——是声明，不是守卫；真正的解析还接受 `spawn\|wait\|list\|inspect\|stop\|abort`，其拒绝分支（`Invalid workflow action '…'`）会原样嵌入模型字符串，因此被拒绝的 action 永远不会被计数。 |
| `subagent_spawn` | `crates/tui/src/tui/ui/apply.rs` 中的 `apply_agent_spawned_status_and_observer` |
| `mcp_server_connected` | 在 `snapshot_from_config`（`crates/engine/src/mcp.rs`）中，服务器快照的 `.connected` 为 true 时递增；绝不统计 `name`、`command_or_url` 或 `error`——服务器名是用户自选的，往往是内部基础设施 |
| `memory_search` | `tool_name == "memory_search"`（在 `crates/engine/src/tools/native_memory.rs` 中注册的工具），在同一个 `execute_tool_with_lock` 瓶颈点计数 |
| `approval_modal_shown` | `run_event_loop` 的 `Event::ApprovalRequired` 分支（`crates/tui/src/tui/ui/event_loop.rs`；该事件定义于 `crates/engine/src/core/events.rs`） |
| `approval_auto_allowed` | `crates/engine/src/core/engine.rs` 中的 `tool_ask_rule_decision_for_context`。只计数。绝不统计 `matched_rule`、`reason()`、命令或 argv——`auto_allow` 模式是用户编写的命令字符串（`crates/execpolicy/src/command_safety.rs:35/309`） |
| `command_palette_open` | `run_event_loop` 中的命令面板按键路径（`crates/tui/src/tui/ui/event_loop.rs`）以及 `crates/tui/src/tui/mouse_ui.rs` 中的 `handle_context_menu_action` |

**`errors`** ——封闭字段集。每个值都是**变体判别值**，绝不是 `err.to_string()`：

| 字段 | 来源锚点 |
|---|---|
| `auth_preflight_failed` | `CredentialReadiness`（`crates/workflow/src/fleet_preflight.rs:37-58`）/ `ProviderAuthClass`（`crates/engine/src/provider_readiness.rs:32`）的判别值。只取判别值——`Missing { detail }` 携带自由文本 |
| `provider_http_4xx` | `status.as_u16() / 100 == 4`，在 `crates/engine/src/client/chat.rs:595` 和 `:673` 处、**在** `bail!` **之前**捕获。每字段一行，因为文档匹配测试会逐字段读取此表 |
| `provider_http_5xx` | `status.as_u16() / 100 == 5`，同样的捕获点 |
| `tool_denied_by_policy` | `crates/engine/src/core/engine/tool_execution.rs:512-531` 处 8 变体匹配的 `permission_denied` 分支 |
| `tool_timeout` | 同一匹配的 `timeout` 分支 |
| `network_error` | `retry_reason_label_and_human()` 的 `&'static str` 一半，`crates/engine/src/client.rs:2659` |

为什么只要判别值：`ToolError::PathEscape` 的 `Display` *就是*一个绝对路径（`crates/tools/src/lib.rs:61`）；`fim.rs:48-50` 的 `Display` *就是*模型发出的字面源码片段；`secrets/src/lib.rs:50` 的 `Display` 携带密钥库的绝对路径；每个 `LlmError` 变体都原样携带提供商的原始 HTTP 主体（`crates/engine/src/llm_client/mod.rs:327`），而内容过滤器的 400 通常会回显提示词。

**`turn_wall`** ——按会话的计数直方图，绝不是按回合的事件。`lt_5s`、`5_30s`、`30_120s`、`gte_120s`。由 `run_event_loop` 中紧挨 `turns` 递增处的 `observe_turn_secs` 记录，那里已经手握本回合耗时。

### 事件：panic

由 panic hook **同步**追加，因为 `session_end` 可能永远写不出来。

```jsonc
{ "event": "panic", "site": "crates/tui/src/lib.rs:1582:5" }
```

`site` 来自 `panic_info.location()`（`crates/tui/src/lib.rs:1597-1600`）或 `Location::caller()`（`crates/util/src/utils.rs:523`）。**allowlist 缩减，不是可选的：** 仅当 `file()` 以 `crates/` 开头时才原样发送；否则发送字面量 `"<dep>"`。必须匹配 `^crates/[A-Za-z0-9_/.-]+\.rs:\d+:\d+$` 或 `^<dep>$`。本仓库没有 `--remap-path-prefix`（没有 `.cargo/config.toml`；`Cargo.toml:69-74` 只设置 `lto`/`strip`/`codegen-units`），因此注册表依赖内部的 panic 会得到 `/Users/<builder>/.cargo/registry/src/…/ratatui-0.29.0/src/…`——**构建机器的用户名**，从每个用户的二进制里发送出去。

**panic 消息绝不发送。** `crates/tui/src/lib.rs:1590-1596` 处的 hook 从 payload 构建 `msg`；遥测绝不能读取它。切片（slicing）panic 会嵌入正在被切片的整个字符串，而本代码库在几十处切片用户和模型文本。

### 事件：product_usage

只统计明确的产品交互，所有字段均为饱和 `u32`，包括零值。不得包含页面路径、URL、来源页、搜索词、账号或会话 ID、文本或操作时间戳。页面退出或隐藏时汇总发送，不逐次发送操作。

```jsonc
{
  "event": "product_usage",
  "counters": {
    "page_view": 1,
    "docs_view": 0,
    "install_copy": 0,
    "download": 0,
    "signup": 0,
    "login": 0,
    "session_create": 0,
    "session_resume": 0,
    "turn_submit": 0,
    "turn_complete": 0,
    "settings_open": 0,
    "integration_connect": 0,
    "error_shown": 0
  }
}
```

`page_view` 是页面访问次数，`docs_view` 是文档访问次数，`install_copy` 和 `download` 是安装操作次数。`signup`、`login` 只统计成功操作，不含身份。`session_create`、`session_resume`、`turn_submit`、`turn_complete` 统计相应操作。`settings_open`、`integration_connect`、`error_shown` 不包含具体设置、集成名称、错误正文或工作内容。零值不代表某功能可用或已被使用。

### 事件：operations_summary

复用控制平面现有信号记录，汇总匿名服务健康状况。仅允许下列六个饱和 `u32` 字段，且界面必须为 `control-plane`。此路径要求独立于用户分析选择的明确运维投递/处理方配置。每批使用新的随机 v4 `install_id`，不关联用户、账号或会话。不允许逐请求记录、路由、请求摘要、ID、错误正文、追踪或时间序列。`requests` 和 `errors` 统计请求与失败；`duration_ms_total` 和 `duration_ms_max` 是汇总延迟；`probes` 和 `probes_failed` 统计健康探测。

```jsonc
{
  "event": "operations_summary",
  "requests": 10,
  "errors": 1,
  "duration_ms_total": 1500,
  "duration_ms_max": 300,
  "probes": 2,
  "probes_failed": 0
}
```

### 事件：model_usage

会话每用过一对提供商与模型，就发送一个事件，随 `session_end` 一并发出。Codewhale 用它决定先支持哪些提供商和模型、把哪些设为默认，以及提示词缓存是否确实生效。

```jsonc
{
  "event": "model_usage",
  "provider": "deepseek",
  "model": "deepseek-v4-flash",
  "counters": {
    "turns_ok": 12,
    "turns_failed": 1,
    "turns_interrupted": 0,
    "input_tokens": 418230,
    "output_tokens": 9120,
    "cache_read_tokens": 380001,
    "cache_write_tokens": 0
  },
  "turn_wall": { "lt_5s": 3, "5_30s": 8, "30_120s": 2, "gte_120s": 0 }
}
```

`provider` 沿用 `session_end` 的 `providers` 规则。只有当模型 id 出现在 Codewhale 随附的公开模型目录中时，`model` 才发送小写后的模型 id。其他任何名称都发送为 `other`，包括自定义、本地、微调或私有模型，以及 `[providers.<name>]` 路由。token 数量取提供商自己对主对话的用量：`input_tokens` 含缓存读取。回合计数按结果分类，`turn_wall` 按 `session_end` 的方式给每个回合的实际耗时分桶。一个会话最多上报 16 对提供商与模型，超出的配对计入 `other`。不发送任何按回合的时间线。

### 事件：tool_usage

会话每调用一个工具，就发送一个事件，随 `session_end` 一并发出。Codewhale 用它决定投入、修复或停用哪些内置工具。

```jsonc
{ "event": "tool_usage", "tool": "read_file", "calls": 41, "errors": 2 }
```

`tool` 取自下面这份封闭清单的第一方工具名；任何 MCP 服务器工具记为 `mcp`，其他工具（插件和配置的工具）记为 `other`：
`agent`、`apply_patch`、`authenticate`、`automation_adopt`、`automation_create`、
`automation_delete`、`automation_list`、`automation_pause`、`automation_read`、
`automation_resume`、`automation_run`、`automation_update`、`bash`、
`code_execution`、`context_archive_search`、`create_goal`、`edit`、
`edit_file`、`exec_shell`、`execute_tools`、`fetch_url`、`file_search`、
`fim_edit`、`get_goal`、`git_blame`、`git_commit_plan`、`git_diff`、`git_fetch`、
`git_log`、`git_merge_tree`、`git_review_scope`、`git_show`、`git_status`、
`github_close_issue`、`github_close_pr`、`github_comment`、
`github_issue_context`、`github_pr_context`、`github_report_draft`、
`github_report_read`、`grep_files`、`handle_read`、`image_ocr`、
`list_dir`、`load_skill`、`lsp`、`memory_search`、`notify`、
`pandoc_convert`、`pr_attempt_list`、`pr_attempt_preflight`、`pr_attempt_read`、
`pr_attempt_record`、`present`、`read`、`read_file`、
`read_media`、`remember`、`request_plugin_install`、`request_user_input`、
`retrieve_tool_result`、`revert_turn`、`review`、`rlm`、`run_tests`、
`run_verifiers`、`send_later`、`session_search`、`show_data`、`speech`、
`start_mcp_server`、`task_cancel`、`task_create`、`task_gate_run`、`task_list`、
`task_read`、`task_shell_wait`、`terminal_cancel`、`terminal_reset`、
`terminal_run`、`terminal_send`、`terminal_wait`、`todo_write`、`tool_search`、
`tui_help`、`update_goal`、`validate_data`、`wait_for_dev_server`、
`web.run`、`web_search`、`workflow`、`write`、`write_file`。
操作族调用（`Git`、`Run`、`Web`、`tasks`、`automation`、`github`）按具体操作名上报，例如 `git_status` 或 `task_gate_run`。`errors` 统计返回错误的调用次数，绝不统计错误文本或参数。

### 端点做什么——发布门槛，而非脚注

本节曾是配置任何非回环端点的门槛。端点现在默认已配置，因此这是对已存在服务的描述，而不是对可能存在的服务的承诺。

**它是什么。** `https://telemetry.codewhale.net/v1/telemetry` ——一个名为 `codewhale-telemetry-ingest` 的 Cloudflare Worker，其完整源码就在本仓库的 [`telemetry-ingest/`](../../telemetry-ingest/) 中。它是唯一的 schema 与存储权威；浏览器应用可使用只转发主体的同源代理。没有遥测队列或第二套运行时采集器。它只写：Worker 中没有任何东西能回读已存储的内容，查询带外进行：所有者用令牌访问 Cloudflare 的 SQL API，或通过独立的私有 [`telemetry-stats/`](../../telemetry-stats/) Worker，它经账号绑定就地读取数据集，不使用令牌。主机名刻意自描述，因此任何检查自己网络流量的人光看名字就能知道它是什么。

**它存储什么。** 本文档中的一切，仅此而已，存放在 Workers Analytics Engine——每个事件一行。`telemetry-ingest/src/schema.ts` 中的校验器是一个**封闭**字段集：批次任意位置的未知键都会以 `400` 拒绝整个批次。未来某个客户端 bug 开始附带路径、提示词或提供商表名时，会被服务器拒绝，而不是被悄悄存储。`telemetry-ingest/test/schema-doc.test.ts` 会从*本文件*中解析出字段名和枚举拼写，并断言与校验器的集合相等；`telemetry-ingest/test/ingest.test.ts` 会发布 Rust 客户端自己钉住的 golden 批次，并断言它被逐字节接受——因此本文档、客户端和端点不会在没有红色测试的情况下彼此漂移。

批次在**采集时剥离 IP**。不存储、不记录 IP，也不与 `install_id` 关联——这是结构性的，而不是任何人都能翻转的设置。Analytics Engine 的一行恰好是 `_sample_interval`、`blob1`–`blob20`、`dataset`、`double1`–`double20`、`index1` 和 `timestamp`。这些列中的每一列都由 Worker 自己的 `writeDataPoint` 调用写入；没有隐式列，因此**没有 IP、国家或地理列**——即使代码想放也没有任何槽位可以占据。而且代码不可能想：

- handler 恰好读取**两个**请求头——`content-type` 和 `content-length`。其他任何东西，永远不会。
- 它从不触碰请求的 `cf` 属性，因此国家、colo、城市、地区、ASN、时区、坐标永远不在范围内。
- 构建每一存储行的函数根本看不到请求；它的输入类型是校验过的批次主体。
- 什么都不记日志。`invocation_logs` 在 `wrangler.jsonc` 中是关闭的——Cloudflare 将这类日志描述为"在调用上下文中携带 Cloudflare 可用的信息增强"，而这正是本服务不会保留的那类自动按请求记录——源码中也没有任何 `console.*` 调用。
- 限流以校验过主体中的 `install_id` 为键，绝不基于网络地址。按 IP 键控的限流器意味着这个 Worker 要处理 IP。以 `install_id` 为键的限流器确实比按 IP 键控更弱，但这是正确的取舍。
- `telemetry-ingest/test/no-ip.test.ts` 将已发布的源码作为文本读取，如果出现任何地址或地理名称、读取的头集合增长到两个以上、新增 `console.*` 调用，或构造带主体的 `Response`，构建就会失败。

**保留期：三个月。** 这是 Analytics Engine 的固定窗口，不可配置，因此它是上限而非策略——没有任何设置能让它更长。与只写的采集 Worker 分开，所有者运行一个受 Cloudflare Access 保护的私有统计页面，直接从 Analytics Engine 读取并只展示聚合图表（绝不显示安装 ID），另有每日汇总任务把不含安装 ID 的每日总数保存在我们自己的 Cloudflare 存储中、超过三个月，而原始行仍在三个月后过期。

**可选 PostHog 数据处理方。** 第一方存储完成后，明确配置的采集服务可把已验证的 schema-v3 / notice-v5 批次及保留原有含义的 schema-v2 / consent-v4 批次发往 [PostHog 批量采集 API](https://posthog.com/docs/api/capture)。只允许 `https://us.i.posthog.com` 和 `https://eu.i.posthog.com`；schema 4、5、6 与 v1 批次永不进入此路径。PostHog 接收相同的有限字段，以批次时间作为事件时间，以 `codewhale:<install_id>` 作为匿名 `distinct_id`；事件名分别为 `codewhale_install_or_upgrade`、`codewhale_session_start`、`codewhale_session_end`、`codewhale_panic`、`codewhale_product_usage` 或 `codewhale_operations_summary`。固定设置 `$process_person_profile = false`、`$geoip_disable = true`、`$ip = null`。不转发请求元数据、身份识别、自动采集、会话回放、广告或工作内容，不添加 SDK。全新的服务端请求不携带用户 cookie 或身份验证头，不跟随重定向，限时 1.5 秒，不重试、不记录日志；处理方失败不改变已成功的第一方响应。

PostHog 项目的保留期限和隐私设置是单独的部署配置，启用前必须复核。Analytics Engine 的三个月上限不能代表 PostHog 的保留期限。本地退出统计不会删除已经发送到处理方的数据；客户端没有远程删除 API。

**边缘网络出口还需预发布验证。** [Cloudflare 文档](https://developers.cloudflare.com/fundamentals/reference/http-headers/#cf-connecting-ip-in-worker-subrequests)说明，Worker 向非 Cloudflare 区域发出的子请求可能被平台添加客户端 IP 请求头。新建 JavaScript 请求头和本地 fetch 模拟测试无法证明平台不会添加这些头。除主机和令牌外，`POSTHOG_IP_SAFE_EGRESS_VERIFIED="true"` 是单独的运维前提；在实际部署和所选区域目的地的验证证据确认所有接收头（包括 `CF-Connecting-IP`、`X-Forwarded-For`、`X-Real-IP`）均不含原始客户端 IP 之前，必须保持未设置。该标志本身不删除平台头。出口变化后需重新验证；若无法满足要求，保持转发关闭，或将发送环节移到与入站请求上下文分离的第一方环境。此源码变更不构成任何线上出口验证。

**每个响应都是带空主体的裸状态码**——`204` 接受、`400` schema 违规、`404`/`405` 路径或方法错误、`413` 过大、`415` 内容类型错误、`429` 被限流、`500` 内部错误。端点无法回显它收到或持有的内容，而且由于客户端会在任何非 2xx 时丢弃批次，拒绝对你而言在构造上就是不可见的，服务器错误也永远不会表现为客户端可见的失败。

`install_id` 每 90 天在客户端轮换（`install_id.json` 中的 `rotated_at`），因此没有任何单一标识符跨越很长的历史。这牺牲了纵向准确性，文档也如实说明：**任何由 `install_id` 推导出的计数都不是用户数。** 它是某个窗口内不同机器安装数的下界，并且会在一次轮换中少算一个回访用户。

**关闭它会删除本地保留的内容，而不是已经发送的内容。** `codewhale config set telemetry false` 会擦除你机器上的安装 ID、缓冲区和 dry-run 记录，并停止后续一切。端点已经接受的行只由现在已消失的轮换随机 id 键控；其中第一方的行随三个月窗口一起过期。如果启用了 PostHog 处理，已投递给处理方的记录遵循该项目自行配置的保留期限。客户端没有远程删除 API，也不声称本地退出统计会擦除已投递的记录。

### 所有者回读的内容——观察到的活跃安装数

从这些数据推导出的首要产品指标是**观察到的活跃安装数（observed active installs）**：在一个 UTC 日内产生 `session_start` 事件的不同轮换匿名安装 ID 的数量。这就是该指标的全部定义。它不是人数、不是账号数、也不是安装总数——id 按安装存在，每 90 天轮换，选择退出时被删除，因此任何由它推导出的数字都不可能是这些。私有统计页还会绘制按版本、界面（surface）和操作系统（OS）划分的活跃安装数和会话数，聚合的回合数与工具调用数，按工具统计的工具调用数与错误数，按提供商和目录模型统计的模型回合与令牌，以及原生与网站漏斗；见 [`telemetry-stats/README.md`](../../telemetry-stats/README.md)。

所有者的确切命令已签入仓库，因此例行查询是可审阅的代码，而不是从聊天里粘贴的 SQL：

```sh
cd telemetry-ingest
CF_ACCOUNT_ID=... CF_API_TOKEN=... npm run report:active-installs
```

它打印每日序列、完整 UTC 日上的 7 天趋势、最新摄入事件的时效性，以及——连同数字，在文本和 `--json` 输出中都有的——覆盖率注意事项：比遥测功能更老的客户端、选择退出的安装、不发送的环境（终止开关、fleet worker、离线关机、被丢弃的 flush）都是不可见的，因此每个计数都是下界；又因为 id 会轮换，周与周的比较不是留存指标。报告的读取路径本身也经过测试：安装 ID 只出现在聚合内部，不选择任何 payload 列，措辞也绝不会漂移成把结果称为用户。（`npm run report:dau` 仍是同一报告的兼容别名。）

### 绝不收集的内容——公开红线清单

提示词；补全；工具参数；diff；补丁；文件内容；文件名；绝对或相对路径；git remote；仓库名；分支名；工作区提交 SHA；记忆条目；聊天历史；API 密钥、令牌、cookie 或 `Authorization` 头（包括任何断言密钥存在的布尔值）；任何种类的模型 id；自定义提供商表名；MCP 服务器名、命令或 URL；审批规则文本；错误消息主体；panic 消息文本；按事件的时间戳；按键；剪贴板；截图；麦克风；摄像头；位置；以及任何第三方广告或分析 SDK——运行时二进制中没有，也不得添加。

给实现者的两处已命名的陷阱。`crates/state/src/lib.rs` 在线程表上持久化 `git_sha`、`git_branch`、`git_origin_url`、`cwd` 和 `path`（`:93, :399, :653`）：一个接受 `Thread` 或 `ThreadMeta` 并 `derive(Serialize)` 的 payload 构建器一行就违反契约。**绝不在现有状态类型上派生 `Serialize`**——从零开始、用显式字段构建每个遥测结构体。而 `crates/core/src/lib.rs:1389-1398` 是整棵树中 `telemetry` 一词与 `prompt`、`base_url`、`has_api_key` 同处一个 JSON 对象的唯一位置。它是某人会复制的那一个对象。不要复制。

---

## 源码候选版本的网站漏斗聚合统计

网站扩展使用 `FUNNEL_SCHEMA_VERSION = 5` 和告知版本 `7`。Rust 运行时仍使用
`SCHEMA_VERSION = 4`、告知版本 `6`；现有浏览器 schema `3`、告知版本 `5`，以及
旧 schema `1` 和 `2` 均保留原有约定。显示新版告知不会覆盖退出选择，也不代表
用户接受。Schema 5 仅进入第一方采集，不会启用 PostHog。

Schema 5 的批次保持原有十二个字段。`surface` 必须是 `website`，`git_sha` 为 null，
`os` 和 `arch` 为 `other`，`libc` 为 `none`，`tty` 为 false。一个批次包含一至
200 个聚合事件，每个事件只能是保留原有十三个计数器的 `product_usage`，或新增
的 `funnel_usage`。下面十四个计数器全部必填，且只能是无符号 32 位整数。
未知字段或越界值会使整个批次被拒绝。此 JSON 仅属于网站扩展，并非新增的
Rust 运行时事件。

```json
{
  "event": "funnel_usage",
  "counters": {
    "home_view": 0,
    "install_view": 0,
    "quickstart_view": 0,
    "contribute_view": 0,
    "install_intent": 0,
    "install_confirmed": 0,
    "star_exit": 0,
    "issue_exit": 0,
    "help_wanted_exit": 0,
    "guide_exit": 0,
    "docs_search": 0,
    "docs_search_empty": 0,
    "docs_search_result": 0,
    "quickstart_confirmed": 0
  }
}
```

前四个计数器统计固定页面类别。`install_intent` 统计成功复制安装命令的操作。
`install_confirmed` 统计读者运行版本检查后明确确认的操作；`quickstart_confirmed`
统计读者对照引用文件行检查回答后明确确认的操作。这些都是用户自报的交互，
不证明实际安装、模型执行或结果有用。四个出口计数器统计前往 GitHub Star、
issue、help wanted 工作和贡献指南的链接操作。三个搜索计数器统计搜索、无结果
和选中结果的操作，不发送搜索文本或结果网址。

不新增页面网址、查询、语言标识、来源、账号、工作内容、凭据或网站与 CLI
关联标识。网站和运行时的轮换 ID 保持独立，报告不会将两者关联。现有退出机制、
有上限的本地存储、不重试投递和网站隐私控制仍然适用。计数并非独立访客数：
重复操作可能重复计数，丢弃的投递可能丢失数据，采集服务也不保证恰好一次或
重放去重。

`telemetry-ingest/schema/website-funnel-v5.schema.json` 从现有校验器生成。
Analytics Engine 使用原有聚合 JSON 列保存这些计数，二十个位置列保持不变。
旧 schema 3/4 的产品计数保留为独立历史序列，不能悄悄改成新漏斗指标。

### 安装和任务指标能够证明什么

安装程序只在本地写入带校验和的 `.codewhale-install.sha256` 回执，不发送安装
完成事件。运行时的 `install_or_upgrade`、`kind=install` 记录启用遥测状态的首次
初始化；旧安装在重新开启统计或丢失本地状态后也可能出现此记录。因此它只是
观察到的启动代理指标，不代表全部安装或人数。

运行时 `model_usage` 的 `turns_ok > 0` 表明观察到模型回合技术性完成，不证明
用户首次主任务完成或结果有用。提供商未上报用量的回复可能被省略，同进程子任务
可能计入，当前实现的计数后也可能发生晚到的取消。批次时间是投递时间而非任务
准确发生时间。报告说明这些局限，并将浏览器中的自报确认单列。

维护者报告使用现有第一方 Analytics Engine 行或明确标注的离线回执。运行时群组
仅使用运行时 ID 和足够的后续观察历史；历史不完整时显示不可用，而不是零。
GitHub 首个公开 issue 和首个已合并 PR 群组使用另外的完整公开历史导出，只输出
聚合结果。不作访客归因，也不向遥测发送 GitHub 身份。

### 部署仍是独立操作

这些约定和本地测试只是源码候选版本证据，不证明采集器已配置、已部署、已接收
生产流量或转化有所改善。获得明确部署授权后，先部署向后兼容的采集服务，再让
网站发送 schema 5。旧采集服务会拒绝 schema 5；即使网站转发路由返回 HTTP 200，
客户端也必须将 `{ accepted: false }` 视为未接收。本文档和本地测试通过均不授权部署。

### 使用维护者报告，不改变采集行为

以下命令在 `telemetry-ingest/` 中运行。离线夹具明确标记为合成数据，只验证报告
计算，不代表真实流量：

```sh
npm run report:funnel -- --input test/golden/funnel-report-synthetic.json
npm run report:contributions -- --input test/golden/contributions-synthetic.json
npm run report:funnel -- --sql --from 2026-10-01T00:00:00Z --to 2026-11-01T00:00:00Z
```

不传 `--input` 或 `--sql` 时，漏斗报告通过现有的 `CF_ACCOUNT_ID` 和
`CF_API_TOKEN` 查询现有 Analytics Engine SQL API，不写入凭据，也不部署。
日期使用 UTC，`--from` 包含起点，`--to` 不包含终点，默认覆盖此前 30 个完整
UTC 日。查询达到行数上限时会失败，不会把截断结果当作完整数据。`--sql` 只输出
查询计划，不读取凭据或访问网络。本地测试不证明查询已经通过托管 SQL 服务验证。

离线格式为 `codewhale-funnel-receipt-v1`，包含明确的 `source`、带 `from`、
`to`、`complete` 和 `accepted_only` 的 `coverage`，以及 `website_rows` 和
`native_rows`。合成夹具展示规范化格式，本地原始缓冲不能当作已接收流量。
报告输出来源、范围、新鲜度、计数和局限，不输出内部使用的运行时轮换 ID。

网站输出只有固定交互计数，不会将全站安装命令复制数除以安装页浏览数，也不作
因果推断。运行时的七日后续观察独立计算：分母为出现
`install_or_upgrade(kind=install)` 且报告截止前已有完整七日观察期的不同运行时
ID；分子为其中在该观察期内出现 `model_usage(turns_ok > 0)` 的 ID。
运行时数据有抽样、覆盖不完整或没有合格群组时，比例显示为不可用，而不是零。
任何观察到 CI 启动的 ID 都会整体排除，因为聚合模型行不能分配给具体会话。
此比例既不是人的留存率，也不是网站转化率。

不传 `--input` 时，贡献报告通过维护者现有登录状态的 `gh` CLI 读取标准公开
仓库。它先确认仓库公开，再在每个端点最多 100 页的范围内读取全部 issue 和 PR；
若分页未结束，就拒绝生成群组报告。报告按公开作者分别计算最早 issue 创建和
最早 PR 合并，排除机器人和已删除作者，只输出每日聚合计数。它不会将 GitHub
可变的首次贡献徽章当作历史证据。`--from` 和 `--to` 过滤的是计算后的群组，而非
确立首次记录所需的历史。不输出公开作者账号或 API 响应内容，也不向遥测发送。
完整的可访问导出仍无法恢复已删除的历史，也不是原子快照。
