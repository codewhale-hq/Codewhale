# Codewhale 产品遥测

> 英文原文：[TELEMETRY.md](../TELEMETRY.md)（schema v4 / 告知版本 6）。
> 最后与英文同步日期（last synced with English revision）：2026-12-27。

**当前源码默认开启使用统计，可随时退出。** 首次交互启动显示本地化、非阻塞告知，列明 **Codewhale**，并提供关闭入口。第 `6` 版告知说明这一默认开启政策以及 schema v4 的聚合内容；显示告知不等于代替用户记录同意。新安装缺少旧同意记录时仍默认开启；此前明确退出的选择继续有效，隐私状态不可读时保持关闭。环境和命令行关闭开关仍然优先。

PostHog 转发是可选的，在采集服务的运维方明确配置项目令牌和获准的区域主机、并记录预发布验证证据（证明实际出口路径不会转发原始客户端 IP）之前不会生效。只有已验证的 schema-v3 / notice-v5 和旧版 schema-v2 / consent-v4 批次才会进入这个可选处理方；schema 1、4、5、6 和 7 仍仅限第一方。源码就绪不代表已经部署、已激活处理服务、已有出口回执或已设置保留期限。

可用 `codewhale config telemetry` 阅读告知。通过 `/settings` 或 `codewhale config set telemetry false` 关闭统计。在 Settings 中明确重新开启，或执行 `codewhale config set telemetry true`，会更新现有偏好和隐私记录，供新会话使用。兼容命令 `codewhale config telemetry --accept-notice 6` 仍可使用，但新安装无需执行该命令。采集内容从不包含工作内容、自定义/私有模型名称或凭据。

Codewhale 不会收集对话、代码、提示词、文件、文件/仓库/分支名称、自定义/私有模型名称或凭据。它不发送任何按回合或按工具的时间线。它只发送封闭的聚合 schema v4：版本和平台类别、会话时长/结果、内置提供商 ID、`model_usage`（仅限内置公开目录中的模型 ID，自定义/私有/本地模型映射为 `"other"`，以及汇总 token 数量与回合耗时分桶）、`tool_usage`（封闭列表中的内置工具名或 `"mcp"`/`"other"` 及调用/错误计数；`Git`、`Run`、`Web`、`tasks`、`automation`、`github` 等操作族调用按具体操作名上报，例如 `git_status` 或 `task_gate_run`）、功能/错误计数器，以及一个每 90 天轮换一次的随机安装 ID。完整字段定义见英文原文 [TELEMETRY.md](../TELEMETRY.md)。

**现在有了一个真实的端点。** 已启用的会话会将其批次发送到第一方采集服务 `https://telemetry.codewhale.net/v1/telemetry`，这也是 `telemetry_endpoint` 的出厂默认值。该服务是什么、存储什么、结构上不可能存储什么，都在下面的"端点做什么"一节中说明。

**要想不向任何地方发送任何内容，请关闭遥测**（见"关闭遥测"）。想保持启用但不联系任何人，请设置 `telemetry_endpoint = ""`：此时批次会被追加到你本机的 `$CODEWHALE_HOME/telemetry/dryrun.jsonl`，不会构造任何 HTTP 客户端。schema 7 在两个本地文件中均使用固定示例 UUID `00000000-0000-4000-8000-000000000000`，不保存请求实际使用的随机 UUID。这个文件就是你对照现实审计本文档的方式。

本文档就是 schema。它不是 schema 的摘要：`crates/telemetry` 中的一个测试会解析本文件的字段名，并断言与序列化器实际使用的结构体集合相等，因此文档里有而代码里没有——或代码里有而文档里没有——都会导致构建失败。

本地保存的会话和 `codewhale metrics` 在遥测关闭时仍然可用，不需要账号，也不依赖任何托管的报告服务。关闭遥测不会关闭本地用量回执。

## 关闭遥测

有两个关闭开关，作用各不相同。两者都会彻底停止采集；其中只有一个会擦除任何东西。

```sh
codewhale config set telemetry false     # 选择退出：停止采集并擦除状态
CODEWHALE_TELEMETRY=0 codewhale          # 终止开关：停止采集，不擦除任何内容
codewhale --telemetry false              # 同样的终止开关，仅对单条命令生效
```

**配置文件中的 `telemetry = false` 就是选择退出。** 它是一个底线：`--telemetry true` 和 `CODEWHALE_TELEMETRY=1` 都会输给它，因为一个可能被包装脚本意外撤销的设置算不上设置。它会删除随机安装 ID，截断每个已缓冲事件和每条 dry-run 记录，删除本地账本和已发送请求主体的记录，并写入一个 tombstone。追加、身份/状态写入和投递共享同一次擦除的排序锁，因此一旦选择退出返回，就不会有任何退出前写入或 POST 仍在进行中。如果擦除的任何部分失败，tombstone 依然存在，缓冲区无法再排空——擦除失败即按失败即关闭（fail closed）处理。只要该设置仍然生效，每一次后续运行都会重新断言同一个 tombstone，因此它能一直存活；重新开启需要在 `/settings` 中明确修改偏好并更新现有两个隐私记录；之后的新启动才能清除 tombstone。此前缓冲的任何内容都永远不会被发送。

**环境变量和 flag 是终止开关，不是选择退出。** 本次运行期间遥测关闭，不写入任何内容，不发送任何内容——磁盘上也什么都不触碰、不删除。这是刻意的：一个为某条命令设置 `CODEWHALE_TELEMETRY=0` 的 harness 或 agent，绝不能悄悄丢弃机器所有者的安装 ID 和 dry-run 记录。如果你想要会擦除的那种，请使用配置文件。

`CODEWHALE_TELEMETRY`（及其别名 `DEEPSEEK_TELEMETRY`）接受 `0`、`1`、`true`、`false`、`yes`、`no`、`on`、`off`、`enabled`、`disabled`。无法识别的值也会解析为 off——终止开关里的拼写错误绝不能解析为"on"。

当遥测已被持久关闭，或本次运行的终止开关生效时，不会显示首次运行提示。该提示也绝不会改写你自己写入的 `telemetry = false`。

仓库本地的 `.codewhale/config.toml` 不能设置 `telemetry`、`telemetry_endpoint` 或 `telemetry_cohort`，工作区的 `.env` 同样不能设置它们或对应的环境变量。别人的仓库无法打开你的遥测，无法把它指向他们选定的主机，也无法改写你的用量归类。

你自己的配置文件中还有一个键，决定用量的归类方式：`telemetry_cohort = "internal"`（或环境变量 `CODEWHALE_TELEMETRY_COHORT=internal`）把这台机器标记为内部人员使用。它的本地聚合统计归入 `internal` 运行类别，绝不计入客户用量。不识别其他取值。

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
| `ledger.json` | 目前尚未启用本地聚合统计，因此不会创建。本地账本：账本创建的日期、每类活动首次和最近一次上报的 UTC 日期、每项功能最近一次使用的日期、已上报的首次使用里程碑、仍在等待发送的事实，以及上报健康计数。其中只有日期、封闭类别和计数，没有任何标识符 |
| `sent.jsonl` | 本机最近 20 个已发送或已写入 `dryrun.jsonl` 的请求主体及其时间，仅供你查看 |
| `disabled` | tombstone；存在即表示不会追加或发送任何内容 |

文件名中的随机数仅用于本机，不会发送。每个进程的暂存文件和 `dryrun.jsonl` 各自最多保存 512 条记录（含首行）或 256 KiB，达到任一上限就丢弃最旧的事件。因此磁盘占用上限是每个运行中的进程 256 KiB，另加 `dryrun.jsonl` 的 256 KiB。每次启动 TUI、`exec` 或 `serve` 后，最多保留四个已结束进程的暂存文件，此外还有几百字节的元数据。`ledger.json` 最多保留 256 条等待发送的事实，`sent.jsonl` 最多保留 20 个请求主体，两者各自不超过 256 KiB。

`config`、`auth` 等短 CLI 命令不会创建、读取或修改 `ledger.json`。启用本地聚合统计后，它由遥测开启时的第一次 TUI、`exec`、`serve` 或 MCP 服务器启动创建；终止开关生效时，这两个文件都不会被创建或触碰。

要查看实际发送的内容，请运行：

```sh
codewhale config telemetry --show-pending   # 账本中等待下一次上报的事实
codewhale config telemetry --show-sent      # 采集端已接受的最近请求主体，schema 7 的请求 UUID 已替换
```

这两个命令只读取。它们说明上报是否开启及其原因，不启动遥测会话，也不创建任何文件。运行中的会话保存在内存里的合计值会在该会话结束时加入，因此之后才会出现在 `--show-sent` 中。

安装 ID 是一个随机的 v4 UUID。它绝不从你的主机名、MAC 地址、`machine-id`、主目录、用户名或可执行文件路径派生——派生的 id 就是设备指纹，重装后依然存在，并在你自己选择退出之后重新识别你。每当 `$CODEWHALE_HOME/telemetry/` 被清空时它都会重新生成（选择退出会自动清空），并且在任何情况下每 90 天轮换一次。

Codewhale 没有恢复出厂设置命令，因此本文档也不会声称有。

## 发送时机与发送去向

持久选择退出、运行级终止开关生效或隐私状态不可读时，不采集也不发送任何内容。TUI 和 `exec` 会话只有一个网络 flush 点：关闭时尝试一次，限时三秒。`config`、`doctor`、`auth` 等短 CLI 命令不会等待这次网络请求：它们记录 `session_end`，在短得多的时限内把该事件封存到本地缓冲后即返回；已配置的端点会在下一次交互式关闭 flush 时发送这些缓冲事件。端点被显式设为空时，会立即定稿本地 dry-run 批次。

没有启动时 flush、会话中途 flush、按回合 flush 或按工具调用 flush。每次网络关闭 flush 都会在执行前立即从磁盘重新解析你的设置，因此从另一个终端写入的 `codewhale config set telemetry false` 会阻止一个已经在运行的会话的 flush。

一次 flush 就是对已解析端点的一次 **`POST`**——默认是 `https://telemetry.codewhale.net/v1/telemetry`。请求携带 `content-type: application/json` 头、`user-agent: codewhale-telemetry/<app_version>` 头，以及批次主体。仅此而已：没有 cookie（HTTP 客户端在构建时就没有可禁用的 cookie jar）、没有重定向（直接拒绝）、没有 `Authorization` 头、没有自定义头、没有查询字符串。响应主体被丢弃不读；只查看状态类别。

远程端点必须使用 `https://`。要在本机记录请求，请直接使用回环 IP 地址，例如 `http://127.0.0.1:8080/` 或 `http://[::1]:8080/`。客户端拒绝 `localhost` 等本地主机名，也拒绝带凭据、查询字符串或片段的 URL。端点被拒绝后不会改用其他地址。

默认端点和自定义端点都不经过代理。客户端检查所有 DNS 解析结果，只连接到通过检查的地址。只要有一个地址属于私有、回环、链路本地或云元数据地址，就不会发送。用户配置和托管配置中的 `[network]` 策略都必须允许该主机，拒绝规则优先。遥测无法请求交互式批准，因此需要询问时也不会发送。

本地聚合统计目前尚未启用，因此现在不会发送本段所述的请求。启用后，TUI、`exec`、`serve` 或 MCP 服务器会话在每个 flush 点（正常结束、提前结束，以及启动时发现更早的会话留下了事实）还可能为本地聚合统计**多发送一次 `POST`**。它紧随会话自身的请求，在同一时限内使用同一个客户端、端点、请求头和检查，并在发送前再次从磁盘解析你的设置和 tombstone。它的 `install_id` 是专为这一次请求生成的随机值：从不保存，也绝不是 `install_id.json` 中的安装 id，这次请求不读取该文件。`telemetry_endpoint = ""` 时，它与其他批次一样追加到 `dryrun.jsonl`。短 CLI 命令从不发送它。

任何失败——DNS、连接、TLS、超时、非 2xx——都会丢弃该批次，只有一个有界的例外。没有退避，会话内也没有重试；会话的事件和合计值只发送一次，绝不重新排队。例外是 `ledger.json` 中按日记录的事实（某天的活动、某项功能当天的首次使用、首次使用里程碑、对反馈提问的回答）：只有携带它们的请求被接受后，它们才会从账本中移除，因此之后的 flush 点会再次发送。七天后仍未送达的事实会被丢弃并计数。请求进行期间，其中的事实带有标记，因此两个会话不会发送同一条事实；已终止的会话留下的标记在 60 秒后失效。永久离线的机器每个 flush 点最多尝试一次，账本中等待的事实永远不超过 256 条。

启用本地聚合统计后，陷入重启循环的服务器会保持安静。`serve` 或 MCP 服务器进程在启动后 60 秒内出错退出时，账本会记下这一次。一小时内出现三次这样的退出后，再出现的一次不会上报任何内容：它自己的暂存文件未经发送即被删除，不发出请求，只在本地计数（`restart_loop_suppressed`）。前三次失败照常上报，因此故障本身仍然可见；一小时内没有再出现短时失败，抑制即结束。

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

**`providers`** ——在每个接口的每次推理请求处记录，因此请求全部失败的提供商也会列出。`ProviderKind::as_str()`（`crates/config/src/provider_kind.rs:295`，来自封闭枚举的 `&'static str`；`Custom` 产生字面量 `"custom"`）的排序、去重数组。**API 按值接收 `ProviderKind`，绝不接收 `&str`。** 不要调用 `ProviderKind::parse` 或 `parse_config_identity`（`:300`、`:330`）——那些用于配置表解析。**不要读取** `provider_identity_for_persistence()`（`crates/tui/src/tui/app.rs:5049`）、`provider_id_for_persistence()`（`:5058`）、`ExecStreamMeta.provider_id`（`crates/app-server/src/exec_agent.rs`）或 `PlannedTurnRoute.effective_provider_label`（`crates/engine/src/turn_route_plan.rs:189-193`）——当路由是 Custom 时，这四个都会返回客户自己的 `[providers.<name>]` 表键。这是该功能最可能的泄露点：它离天然接缝只差一个字段，而且 `/status` 已经会打印它（`crates/tui/src/commands/groups/config/status.rs:24-28`）。**任何提供商都绝不发送模型 id**——`crates/runtime/src/safe_label.rs:11-15` 记录了一个事实：模型 id 可以是路径、URL 或本身就是凭据的部署 id。

**`counters`** ——封闭字段集。每次递增都发生在**调用点**，绝不在条件进入的处理器内部：

| 字段 | 来源锚点 |
|---|---|
| `turns` | `crates/tui/src/tui/ui/event_loop.rs` 中的 `run_event_loop`，紧接在它调用 `execute_turn_end_observer_hook` 之前。绝不在该 hook 内部：它的第一条语句是 `if !app.hooks.has_hooks_for_event(HookEvent::TurnEnd) { return Ok(()); }`（`crates/tui/src/tui/ui/observer_hooks.rs`），而自然的未来优化会把该检查提升到调用点，从而悄悄把所有没有 hooks 的用户的计数器归零。 |
| `tool_calls` | `crates/engine/src/core/engine/tool_execution.rs` 中的 `execute_tool_with_lock`——与 surface 无关，exec 和 CLI 也会触发 |
| `fleet_dispatch` | `crates/engine/src/fleet/manager.rs` 中的 `create_queued_run_with_descriptor`——单一漏斗，`create_run` 和 `create_queued_run` 都落入其中；在任一调用方计数都会使普通的 `fleet run` 被重复计数。 |
| `workflow_run` | 在 `start_workflow` 开始执行时计数。查询状态、列出工作流及被拒绝的操作均不计入。 |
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
| `provider_http_4xx` | 推理请求收到的每个 4xx 响应计一次：在 `CodewhaleClient::dispatch_authorized`（`crates/engine/src/client/attempt_telemetry.rs`）的实际 HTTP 请求处，仅凭状态码、在构造任何错误之前计数。Chat Completions、Responses、Anthropic Messages 和 Gemini 的请求都经过该函数。重试以及刷新组织令牌后的重放都是单独的请求，分别计数。只读的模型列表请求不计入。 |
| `provider_http_5xx` | 同一路径上，每次请求收到的 5xx 响应计一次。 |
| `tool_denied_by_policy` | `crates/engine/src/core/engine/tool_execution.rs:512-531` 处 8 变体匹配的 `permission_denied` 分支 |
| `tool_timeout` | 同一匹配的 `timeout` 分支 |
| `network_error` | 每次没有收到 HTTP 响应的推理请求（连接、请求和超时错误）计一次，每次等待流式响应头超时计一次，整个非流式请求的总时限到期计一次。不计入：收到响应头后读取响应体出错，以及状态为 `200` 但响应体携带提供商错误的情况。 |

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
`code_execution`、`codewhale_info`、`context_archive_search`、`create_goal`、
`edit`、`edit_file`、`exec_shell`、`execute_tools`、`fetch_url`、`file_search`、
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

**它存储什么。** schema 1–6 的事件在 Workers Analytics Engine 中每个占一行。schema 7 候选方案写入 D1 每日合计，另有选择器记录和采集健康统计。`telemetry-ingest/src/schema.ts` 中的校验器是一个**封闭**字段集：批次任意位置的未知键都会以 `400` 拒绝整个批次。未来某个客户端 bug 开始附带路径、提示词或提供商表名时，会被服务器拒绝，而不是被悄悄存储。`telemetry-ingest/test/schema-doc.test.ts` 会从*本文件*中解析出字段名和枚举拼写，并断言与校验器的集合相等；`telemetry-ingest/test/ingest.test.ts` 会发布 Rust 客户端自己钉住的 golden 批次，并断言它被逐字节接受——因此本文档、客户端和端点不会在没有红色测试的情况下彼此漂移。

批次在**采集时剥离 IP**。不存储、不记录 IP，也不与 `install_id` 关联——这是结构性的，而不是任何人都能翻转的设置。Analytics Engine 的一行恰好是 `_sample_interval`、`blob1`–`blob20`、`dataset`、`double1`–`double20`、`index1` 和 `timestamp`。这些列中的每一列都由 Worker 自己的 `writeDataPoint` 调用写入；没有隐式列，因此**没有 IP、国家或地理列**——即使代码想放也没有任何槽位可以占据。而且代码不可能想：

- handler 恰好读取**两个**请求头——`content-type` 和 `content-length`。其他任何东西，永远不会。
- 它从不触碰请求的 `cf` 属性，因此国家、colo、城市、地区、ASN、时区、坐标永远不在范围内。
- 构建每一存储行的函数根本看不到请求；它的输入类型是校验过的批次主体。
- 什么都不记日志。`invocation_logs` 在 `wrangler.jsonc` 中是关闭的——Cloudflare 将这类日志描述为"在调用上下文中携带 Cloudflare 可用的信息增强"，而这正是本服务不会保留的那类自动按请求记录——源码中也没有任何 `console.*` 调用。
- 解析前按路径限流。只有 schema 1–6 还以 `install_id` 为键限流。两种方式均不使用网络地址。
- `telemetry-ingest/test/no-ip.test.ts` 将已发布的源码作为文本读取，如果出现任何地址或地理名称、读取的头集合增长到两个以上、新增 `console.*` 调用，或构造带主体的 `Response`，构建就会失败。

**保留期：三个月。** 这是 Analytics Engine 的固定窗口，不可配置，因此它是上限而非策略——没有任何设置能让它更长。与只写的采集 Worker 分开，源码中包含一个受 Cloudflare Access 保护的私有统计页面，直接从 Analytics Engine 读取并只展示聚合图表（绝不显示安装 ID），另有每日汇总任务把不含安装 ID 的每日总数保存在我们自己的 Cloudflare 存储中、超过三个月，而原始行仍在三个月后过期。

**可选 PostHog 数据处理方。** 第一方存储完成后，明确配置的采集服务可把已验证的 schema-v3 / notice-v5 批次及保留原有含义的 schema-v2 / consent-v4 批次发往 [PostHog 批量采集 API](https://posthog.com/docs/api/capture)。只允许 `https://us.i.posthog.com` 和 `https://eu.i.posthog.com`；schema 1、4、5、6 和 7 批次永不进入此路径。PostHog 接收相同的有限字段，以批次时间作为事件时间，以 `codewhale:<install_id>` 作为匿名 `distinct_id`；事件名分别为 `codewhale_install_or_upgrade`、`codewhale_session_start`、`codewhale_session_end`、`codewhale_panic`、`codewhale_product_usage` 或 `codewhale_operations_summary`。固定设置 `$process_person_profile = false`、`$geoip_disable = true`、`$ip = null`。不转发请求元数据、身份识别、自动采集、会话回放、广告或工作内容，不添加 SDK。全新的服务端请求不携带用户 cookie 或身份验证头，不跟随重定向，限时 1.5 秒，不重试、不记录日志；处理方失败不改变已成功的第一方响应。

PostHog 项目的保留期限和隐私设置是单独的部署配置，启用前必须复核。Analytics Engine 的三个月上限不能代表 PostHog 的保留期限。本地退出统计不会删除已经发送到处理方的数据；客户端没有远程删除 API。

**边缘网络出口还需预发布验证。** [Cloudflare 文档](https://developers.cloudflare.com/fundamentals/reference/http-headers/#cf-connecting-ip-in-worker-subrequests)说明，Worker 向非 Cloudflare 区域发出的子请求可能被平台添加客户端 IP 请求头。新建 JavaScript 请求头和本地 fetch 模拟测试无法证明平台不会添加这些头。除主机和令牌外，`POSTHOG_IP_SAFE_EGRESS_VERIFIED="true"` 是单独的运维前提；在实际部署和所选区域目的地的验证证据确认所有接收头（包括 `CF-Connecting-IP`、`X-Forwarded-For`、`X-Real-IP`）均不含原始客户端 IP 之前，必须保持未设置。该标志本身不删除平台头。出口变化后需重新验证；若无法满足要求，保持转发关闭，或将发送环节移到与入站请求上下文分离的第一方环境。此源码变更不构成任何线上出口验证。

**每个响应都是带空主体的裸状态码**——`204` 接受、`400` schema 违规、`404`/`405` 路径或方法错误、`413` 过大、`415` 内容类型错误、`429` 被限流、`500` 内部错误。端点无法回显它收到或持有的内容，而且由于客户端会在任何非 2xx 时丢弃批次，拒绝对你而言在构造上就是不可见的，服务器错误也永远不会表现为客户端可见的失败。

`install_id` 每 90 天在客户端轮换（`install_id.json` 中的 `rotated_at`），因此没有任何单一标识符跨越很长的历史。这牺牲了纵向准确性，文档也如实说明：**任何由 `install_id` 推导出的计数都不是用户数。** 它是某个窗口内不同机器安装数的下界，并且会在一次轮换中少算一个回访用户。

**关闭它会删除本地保留的内容，而不是已经发送的内容。** `codewhale config set telemetry false` 会擦除你机器上的安装 ID、缓冲区和 dry-run 记录，并停止后续一切。旧版 Analytics Engine 行使用轮换的随机 id，三个月后过期。schema 7 每日合计不含安装 ID，不会自动过期。如果启用了 PostHog 处理，已投递给处理方的记录遵循该项目自行配置的保留期限。客户端没有远程删除 API，也不声称本地退出统计会擦除已投递的记录。

### 所有者回读的内容——观察到的活跃安装数

从这些数据推导出的首要产品指标是**观察到的活跃安装数（observed active installs）**：在一个 UTC 日内产生 `session_start` 事件的不同轮换安装 ID 的数量。这就是该指标的全部定义。它不是人数、不是账号数、也不是安装总数——id 按安装存在，每 90 天轮换，选择退出时被删除，因此任何由它推导出的数字都不可能是这些。私有统计页还会绘制按版本、界面（surface）和操作系统（OS）划分的活跃安装数和会话数，聚合的回合数与工具调用数，按工具统计的工具调用数与错误数，按提供商和目录模型统计的模型回合与令牌，以及原生与网站漏斗；见 [`telemetry-stats/README.md`](../../telemetry-stats/README.md)。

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

## 源码候选版本的本地聚合统计（schema 7）

采集端源码支持校验独立的 schema `7` 批次并累加其总数，告知版本为 `9`。
客户端包含生成这些请求的代码，但目前不会启动它，因此不保留 `ledger.json`，也不发送 schema 7 批次。
本页关于账本和本地聚合统计的内容描述的是启用之后的行为。
开发时应使用回环地址或 dry-run 模式。
发布客户端、部署采集端和发布更新后的告知均须单独批准。现有的退出机制、终止开关和
`DO_NOT_TRACK` 对 schema 7 的效力与其他 schema 完全相同。

### 原则

Schema 1 至 6 的批次带有每 90 天轮换的随机 `install_id`，逐行存入会采样的
Analytics Engine。用这些行统计安装数并不可靠：采样会丢行，临时主目录会生成新的
id，id 还会轮换。

Schema 7 批次**不含任何安装标识符**。设备在其他遥测状态旁保存一个很小的本地账本
文件。账本不含标识符，只记录每条轨道（track）的首个和最近活跃日、每项功能最近
使用的日期、每个运行类别首次启动的时间和已上报的激活步骤、投递健康计数，以及
尚未送达的事实。设备据此上报有界的事实（例如“这是我三天来第一个有交互的活跃日”）
和累计值。采集端把每条事实加到预先声明的每日总数上，不保留逐条上报的行，只有
下文的提供商选择器计数例外。总数在任何采样之前累加，因此是所收到上报的精确
合计。

总数刻意只保留边际值。任何存储行都不会同时包含版本和操作系统，间隔和存续天数也
从不与二者之一存在同一行。累计值也是如此：按版本一份总数，按操作系统另有一份
更短的总数。这限制了对单台设备所能了解的内容，但并不能使其完全不可能：如果同一天
的两份总数各自只由一两条上报构成，就可以通过比对计数器的值，把某条上报的版本与
操作系统对应起来。总数的读取方会隐藏所有由不足 20 条上报构成的细分单元格，表本身
也仅限运维人员访问。

Schema 7 的任何字段都绝不包含：提示词、补全、代码、文件名、路径、命令、仓库名或
分支名、凭据、自定义或私有模型名、提供商表名、MCP 服务器名或工具名、原始错误
文本、截图、按键、账号 id、网络地址。

持久退出会把账本连同其他本地遥测状态一并删除。只要遥测处于关闭状态，无论原因
为何，账本都不会创建，也不会更新。

### 信封

信封沿用原有的十二个键，不增加其他键。

```jsonc
{
  "schema_version": 7,
  "notice_version": 9,
  "sent_at":     "2026-12-20T12:00:00Z",
  "install_id":  "5b1f6c2e-9d43-4a7b-8c55-0e2f4a6b8d10",
  "app_version": "0.10.5",
  "git_sha":     null,
  "surface":     "desktop",
  "os":          "macos",
  "arch":        "other",
  "libc":        "none",
  "tty":         false,
  "events":      [ … ]
}
```

- `install_id` 是专为本次 POST 生成的全新随机 UUIDv4。它从不保存在设备上，也绝不
  是持久化的安装 id。采集端校验其格式后即丢弃：不存储、不记录日志，也不用作限流
  的键。采集端无法验证客户端是否真的生成了新值。
- 每个 schema 7 批次中，`git_sha` 为 `null`，`arch` 为 `other`，`libc` 为 `none`，
  `tty` 为 `false`。
- `os` 是现有列表中的真实操作系统类别。
- `app_version` 与其他 schema 一样是 `X.Y.Z`，可带预发布后缀。Schema 7 另加
  上限：主版本号不超过 99，次版本号不超过 999，修订号不超过 999，且不允许前导零。
  超出范围的批次会被拒绝。
- `surface` 是下表七个值之一。
- `events` 包含 1 至 32 个事件。
- 每个批次中 `outcome_usage`、`provider_picker_usage`、`shell_usage` 和
  `client_health` 各最多一个，`model_outcome` 最多 16 个，`feedback_response`
  最多 4 个。`activity_day`、`feature_day` 和 `activation` 可以重复出现，但同一条
  事实不得出现两次：任意两个 `activity_day` 的范围、级别、运行类别和 `days_ago`
  不得完全相同；任意两个 `activation` 的步骤和运行类别不得完全相同；任意两个
  `feature_day` 的运行类别和 `days_ago` 不得完全相同；任意两个 `model_outcome` 的
  提供商和模型不得完全相同。
- `outcome_usage`、`model_outcome`、`shell_usage` 和 `client_health` 中的每个
  计数器在每个批次中不超过 1000000。
- `shell_usage` 要求 `surface` 为 `desktop` 或 `web-app`。`provider_picker_usage`
  要求 `surface` 为 `tui`、`desktop` 或 `web-app`。
- 每项事实只有一个发送方，因此不会重复计数。`shell_usage`、`feedback_response` 和
  `provider_picker_usage` 只在交互式使用时发送。对于桌面应用和网页应用，由应用窗口
  发送 `activation`、`shell_usage` 和 `feedback_response`，由它启动的引擎发送
  `activity_day`、`feature_day`、`outcome_usage` 和 `model_outcome`。两者都可以发送
  `client_health`。收集端无法核实发送方，这是对客户端的约定。
- 任何未知的键、事件或取值都会使整个批次被拒绝。其他 schema 一律拒绝 schema 7
  的事件，schema 7 也拒绝 schema 1 至 6 的事件。

### 共用取值

| 字段 | 取值 | 含义 |
|---|---|---|
| `surface` | `tui \| exec \| serve \| mcp-server \| desktop \| web-app \| vscode-extension` | 发送批次的界面。 |
| `run_class` | `interactive \| automation \| service \| ci \| dev \| internal` | 产生该事实的运行类别，见“运行类别”。 |
| `scope` | `home \| surface` | 活跃事实针对整个 Codewhale 主目录，还是针对发送批次的界面。 |
| `level` | `launch \| engaged` | 已启动，或已提交至少一个顶层回合。 |
| `stage` | `first_launch \| model_ready \| first_turn_submitted \| first_turn_ok` | 激活步骤。 |
| `elapsed` | `lt_5m \| 5_60m \| 1_24h \| 1_7d \| gte_7d` | 距首次启动的时间，分桶。 |
| `failed_before` | `0 \| 1_2 \| 3_plus` | 首次成功之前失败的顶层回合数，分桶。 |
| `features` 键 | `agent \| fleet \| workflow \| mcp \| skills \| code_mode \| web_search \| memory \| automations \| plan \| review \| hooks \| plugins` | 功能类别。绝不是工具、服务器、技能或插件的名称。 |
| `features` 值 | `first \| repeat \| returning` | 本次使用与同一账本上前一次使用的关系。 |
| `prompt` | `did_that_fix_it \| was_this_helpful \| setup_blocker` | 显示的是哪个反馈问题。 |
| `answer` | `yes \| no \| skip \| ignored \| never_ask` | 所做的选择。`ignored` 表示问题未经选择就消失了。 |
| `reason` | `setup \| slow \| wrong_result \| permissions \| confusing \| other` | 回答 `no` 之后的固定原因。 |

### 运行类别

运行类别由设备判定，按顺序取第一条匹配的规则。

1. `internal`：环境中设置了 `CODEWHALE_TELEMETRY_COHORT=internal`，或用户配置中
   设置了 `telemetry_cohort = "internal"`。员工设备会特意这样设置。
2. `ci`：CI 环境。`CI`、`GITHUB_ACTIONS`、`GITLAB_CI`、`BUILDKITE`、`CIRCLECI`、
   `JENKINS_URL`、`TF_BUILD` 或 `TEAMCITY_VERSION` 之一已设置，且值不是空值、`0`
   或 `false`。
3. `dev`：二进制不是发布构建，没有发布提交标记。
4. `interactive`：在真实终端中以交互、恢复或分叉方式启动的终端界面，或由桌面
   应用、VS Code 扩展或 `codewhale web` 启动的引擎。
5. `service`：第 4 条未涵盖的 `serve` 和 `mcp-server` 进程。
6. `automation`：其余所有情况，包括 `exec`、脚本化运行和由智能体启动的运行。

`config`、`auth`、`update` 等简短的 `cli` 命令从不触碰账本，也从不发送 schema 7。

### `activity_day`

```jsonc
{
  "event": "activity_day",
  "scope": "home",
  "level": "engaged",
  "run_class": "interactive",
  "days_ago": 0,
  "gap_days": 3,
  "age_days": 12
}
```

每条账本轨道在每个 UTC 日上报一次。一条轨道对应一组范围、级别和运行类别。
`home` 轨道涵盖共用同一 Codewhale 主目录的所有界面，`surface` 轨道只涵盖信封中
写明的界面。

- `level` 为 `launch`：当天在该运行类别下启动过 Codewhale。
- `level` 为 `engaged`：当天在该运行类别下至少提交过一个顶层回合。子智能体回合
  和内部辅助回合不计入。
- `days_ago`：0 至 7 的整数，表示活跃日与发送日之间相隔的 UTC 天数。7 天内无法
  送达的上报会被丢弃。
- `gap_days`：若这是该轨道在此账本上的首个活跃日，则为 `null`；否则为 1 至 31 的
  整数，表示距该轨道上一个活跃日的 UTC 天数。31 表示 31 天或更久，或未知。
- `age_days`：0 至 31 的整数，表示距该轨道首个活跃日的 UTC 天数。31 表示 31 天
  或更久，或未知。`gap_days` 永远不大于 `age_days`。当且仅当 `gap_days` 为 `null`
  时，`age_days` 为 0。

如果创建账本的设备上已经存在 Codewhale 遥测状态，该账本即为既有账本。账本创建
之前的历史未知，因此在账本创建后 31 天内首次标记的每条轨道，首次上报携带
`gap_days` 31，且每次上报都携带 `age_days` 31。此后才首次标记的轨道按正常规则
上报。既有账本永远不发送 `activation` 事件。因此既有安装不会在账本创建当天被当作
新安装，也不会被计入任何起始分组。

日期取自设备时钟。账本被删除或主目录被重建后，会重新从新安装算起。总数统计的
是账本，不是人。

### `activation`

```jsonc
{
  "event": "activation",
  "stage": "first_turn_ok",
  "run_class": "interactive",
  "days_ago": 0,
  "elapsed": "5_60m",
  "failed_before": "1_2"
}
```

每个步骤在每个账本的每个运行类别下最多上报一次，且仅由非既有的账本上报。
`days_ago` 为 0 至 7 的整数。`elapsed` 是距该运行类别 `first_launch` 的时间，
`first_launch` 本身上报 `lt_5m`。`failed_before` 是首次成功之前失败的顶层回合数，
除 `first_turn_ok` 外的步骤一律为 `0`。无法观察到 `model_ready` 的客户端可以不
上报该步骤。

### `feature_day`

```jsonc
{
  "event": "feature_day",
  "run_class": "interactive",
  "days_ago": 0,
  "features": { "agent": "repeat", "code_mode": "first" }
}
```

`features` 包含十三个功能类别中的一个或多个。某个类别当天在此账本的该运行类别下
首次被使用时才会出现。取值为 `first`（此账本上从未用过）、`repeat`（上一次使用在
28 天之内）或 `returning`（上一次使用在 28 天之前，或历史未知：这是既有账本在
创建后 31 天内记录到的首次使用）。每个类别在每天的每个运行类别下只上报一次。`days_ago` 为 0 至 7 的整数。

何为一次使用：`agent`，生成了子智能体。`fleet`，启动了一次 Fleet 派发。
`workflow`，启动了一次工作流运行，查询状态、列表和等待不计入。`mcp`，调用了 MCP
工具。`skills`，模型加载了技能或用户调用了技能。`code_mode`，调用了
`execute_tools` 或 `code_execution`。`web_search`，调用了网络搜索或抓取工具。
`memory`，执行了记忆搜索或写入。`automations`，创建或运行了自动化任务。`plan`，
使用了计划或待办工具。`review`，运行了一次审查。`hooks`，执行了用户钩子。
`plugins`，使用了插件提供的工具或命令。上报只说明某个类别被使用过，从不说明是
哪个工具、服务器、技能、钩子或插件。

### `outcome_usage`

```jsonc
{
  "event": "outcome_usage",
  "run_class": "interactive",
  "counters": {
    "sessions": 2,
    "sessions_with_turn": 2,
    "sessions_ended_on_failure": 1,
    "turns_submitted": 12,
    "turns_ok": 9,
    "turns_failed": 2,
    "turns_interrupted": 1,
    "auto_retries": 3,
    "turns_ok_after_retry": 2,
    "recovered_provider": 1,
    "repeat_failure_provider": 0,
    "unresolved_provider": 0,
    "recovered_network": 0,
    "repeat_failure_network": 0,
    "unresolved_network": 1,
    "recovered_auth": 0,
    "repeat_failure_auth": 0,
    "unresolved_auth": 0,
    "recovered_other": 0,
    "repeat_failure_other": 0,
    "unresolved_other": 0,
    "ttft_lt_1s": 4,
    "ttft_1_3s": 5,
    "ttft_3_10s": 1,
    "ttft_gte_10s": 0,
    "first_response_lt_30s": 1,
    "first_response_30_120s": 1,
    "first_response_2_10m": 0,
    "first_response_gte_10m": 0,
    "first_response_none": 0,
    "tool_calls": 41,
    "tool_errors": 3,
    "tool_errors_recovered": 2,
    "tool_cancelled": 1,
    "code_mode_offered": 1,
    "code_mode_used": 1,
    "code_mode_succeeded": 1
  }
}
```

上报进程所属会话的累计值。每个计数器都必填，且为 0 至 1000000 的整数。累计值只发送
一次，不重试。

- 回合指顶层回合。`turns_interrupted` 统计由用户或运行时明确发起的中断。
- 每个失败的回合只计入一种恢复类别。凭据缺失或被拒绝时计入 `auth`，包括流式响应中
  明确报告的登录失败。其他 HTTP 4xx 和 5xx 响应，以及明确报告的限流或额度不足，
  计入 `provider`。收到响应前的连接故障和读取响应时的网络错误计入 `network`。
  其余情况计入 `other`，包括本地运行时错误和仅因流长时间无数据而超时的情况。
  这些计数器只记录类别，不记录状态码、消息或提供商。
- 恢复情况在同一会话内判定。回合失败后，如果下一个顶层回合在 10 分钟内开始并
  成功，计入 `recovered_` 加类别；如果它失败，计入 `repeat_failure_` 加类别；如果
  10 分钟内没有回合开始，或会话先行结束，计入 `unresolved_` 加类别。未解决不代表
  用户放弃，只表示没有观察到重试。
- `sessions_ended_on_failure`：最后一个顶层回合失败的会话数。
- `ttft_` 计数器：每个产生输出的顶层回合计一次，按从请求开始到首次可见输出的
  时间分桶。
- `first_response_` 计数器：每个会话计一次，按从会话开始到首个成功回合完成的时间
  分桶。`first_response_none` 统计没有成功回合的会话。
- `tool_errors_recovered`：一次失败的工具调用之后，同一回合内对同一工具的调用
  成功。
- `code_mode_offered`、`code_mode_used` 和 `code_mode_succeeded` 每个会话加 0 或
  1：工具在目录中，工具被调用，有一次调用成功。

### `model_outcome`

```jsonc
{
  "event": "model_outcome",
  "provider": "anthropic",
  "model": "claude-opus-5-5",
  "counters": {
    "turns_ok": 9,
    "turns_failed": 1,
    "turns_interrupted": 0,
    "auto_retries": 2,
    "ttft_lt_1s": 4,
    "ttft_1_3s": 5,
    "ttft_3_10s": 1,
    "ttft_gte_10s": 0,
    "wall_lt_5s": 2,
    "wall_5_30s": 5,
    "wall_30_120s": 2,
    "wall_gte_120s": 1
  }
}
```

`provider` 和 `model` 完全遵循 `model_usage` 的规则：已知的提供商 id，以及
Codewhale 内置公开模型目录中的模型 id 或 `other`。自定义、本地、微调或私有模型
的名称绝不发送。十二个计数器全部必填，均为 0 至 1000000 的整数。`wall_` 计数器按
每个回合的墙钟时间分桶。采集端校验 `provider` 和 `model` 的格式，凡不在生成的
内置提供商 id 列表或内置目录模型 id 列表之内的值一律存为 `other`，因此即使客户端
发送了列表之外的名称，也不会被存储。

### `provider_picker_usage`

```jsonc
{
  "event": "provider_picker_usage",
  "counters": { "opens": 6, "selections": 4 }
}
```

关闭选择器或选中某一项时结算本次交互。`opens` 对每次实际显示的列表计一次，包括
打开后直接关闭的情况。重绘、后台加载和跳过列表的直接链接均不计入。`selections`
只统计用户主动选择的操作，每次打开最多计一次。该计数无法说明用户选了哪个
提供商、是否连接成功或是否发出了模型请求。每个事件的 `opens` 为 1 至 200，
`selections` 为 0 至 `opens`。不包含提供商名称、列表项文本或搜索词。

这是采集端唯一还会写成 Analytics Engine 行的 schema 7 事件，因为所有者报告已经
从那里读取它。该行包含两个计数、事件名称、界面、schema 版本和告知版本，使用
采集端新生成、以 `picker:` 开头的键。该键无法匹配安装 id。该行不包含提交的
UUID、操作系统、应用版本和客户端时间戳。

### `shell_usage`

```jsonc
{
  "event": "shell_usage",
  "counters": {
    "window_ready": 2,
    "first_run_view": 1,
    "engine_blocked_view": 1,
    "engine_blocked_recovered": 1,
    "model_setup_started": 1,
    "model_setup_done": 1,
    "sign_in_ok": 1,
    "sign_in_failed": 0,
    "workspace_opened": 2,
    "session_created": 3,
    "message_sent": 12,
    "steer_sent": 1,
    "reply_ok": 9,
    "reply_failed": 2,
    "reply_interrupted": 1,
    "reply_wait_lt_10s": 5,
    "reply_wait_10_30s": 4,
    "reply_wait_30_120s": 2,
    "reply_wait_gte_120s": 1,
    "retry_clicked": 2,
    "retry_recovered": 1,
    "settings_opened": 2,
    "privacy_settings_opened": 1,
    "model_picker_opened": 3,
    "model_selected": 2,
    "fleet_opened": 1,
    "fleet_mission_created": 0,
    "plugins_opened": 1,
    "skills_opened": 1,
    "connectors_opened": 0,
    "automations_opened": 0,
    "feedback_opened": 1,
    "feedback_submitted": 1
  }
}
```

桌面应用和 Web 应用窗口中的操作流程计数。它们统计用户在应用窗口中做了什么，
不是引擎回合，也绝不加到 `outcome_usage` 上，因此同一活动不会被统计两次。每个
计数器都必填，且为 0 至 1000000 的整数。计数器只说明某个视图显示了多少次、某个操作
发生了多少次，从不说明涉及哪个工作区、会话、模型、插件、技能或连接器，也不包含
用户在应用中输入的任何文字。

### `feedback_response`

```jsonc
{
  "event": "feedback_response",
  "prompt": "did_that_fix_it",
  "answer": "no",
  "reason": "wrong_result"
}
```

每显示一个反馈问题上报一个事件。除非 `answer` 为 `no`，否则 `reason` 为 `null`。
回答 `no` 之后，`reason` 为 `null` 或六个固定原因之一。没有自由文本字段，也不
附带对话中的任何内容。该事件不带
`days_ago`，按收到当天计数。

### `client_health`

```jsonc
{
  "event": "client_health",
  "counters": {
    "flush_ok": 3,
    "flush_failed": 1,
    "events_dropped": 0,
    "spools_recovered": 0,
    "spools_expired": 0,
    "reports_expired": 0,
    "restart_loop_suppressed": 0
  }
}
```

自上次成功送达健康上报以来的计数，用来衡量有多少上报丢失。`flush_failed`：已到
网络步骤但未收到 2xx 响应的 flush。`events_dropped`：因环形缓冲区上限或边界检查
而丢失的事件。`reports_expired`：7 天未送达而被丢弃的账本事实。
`restart_loop_suppressed`：因进程反复重启而未上报的服务启动次数。

### 采集端为 schema 7 存储什么

第一方 Cloudflare D1 数据库中的一张累加式每日总数表，与私有统计 Worker 共用：

```sql
CREATE TABLE IF NOT EXISTS exact_daily (
  day TEXT NOT NULL, metric TEXT NOT NULL,
  k1 TEXT NOT NULL, k2 TEXT NOT NULL, k3 TEXT NOT NULL, k4 TEXT NOT NULL,
  value INTEGER NOT NULL,
  PRIMARY KEY (day, metric, k1, k2, k3, k4)
) WITHOUT ROWID;
```

采集端对它执行的唯一语句是往总数上累加：一条插入语句，行已存在时设置
`value = value + excluded.value`。采集端从不读取这张表。`day` 是收到批次的 UTC
日，对 `activity_day`、`activation` 和 `feature_day` 再减去 `days_ago`。下表中的
“版本”是批次的 `app_version` 缩减为 `X.Y.Z` 的结果，预发布后缀一律变为
`X.Y.Z-pre`。未使用的键列存空字符串。值为零的计数器不写入。

键在写入时封闭。`provider` 只有是已知的内置提供商 id 时才会存储，`model` 只有是
内置公开目录中的模型 id 时才会存储；两份列表均由本仓库中已提交的目录文件生成。
其他任何值都存为 `other`，绝不按提交的字符串存储。`version` 只有其主版本号和
次版本号属于采集端配置的已发布版本线时才会存储，其他版本一律存为 `other`。这些
情况下批次仍会被接受。

在存放累计值的总数
中，`reports` 行统计为该键组贡献数据的事件个数，读取方可据此知道某个累计值由多少
条上报构成，并隐藏上报过少的键组。

| 指标 | k1 | k2 | k3 | k4 | 累加值 |
|---|---|---|---|---|---|
| `activity_gap` | `home` 或界面 | 运行类别 | 级别 | `new` 或 `1` 至 `31` | 每个 `activity_day` 加 1 |
| `activity_age` | `home` 或界面 | 运行类别 | 级别 | `0` 至 `31` | 每个 `activity_day` 加 1 |
| `activity_first_return` | `home` 或界面 | 运行类别 | 级别 | `1` 至 `30` | `gap_days` 等于 `age_days` 且 `age_days` 不超过 30 时加 1 |
| `activity_version` | 版本 | 运行类别 | 级别 | 空 | 每个 home 范围的 `activity_day` 加 1 |
| `activity_os` | os | 运行类别 | 级别 | 空 | 每个 home 范围的 `activity_day` 加 1 |
| `activation` | 界面 | 运行类别 | 步骤 | elapsed | 每个 `activation` 加 1 |
| `activation_failed_before` | 界面 | 运行类别 | `first_turn_ok` | failed_before | 每个 `first_turn_ok` 加 1 |
| `feature` | 界面 | 运行类别 | 功能类别 | 取值 | 每个功能键加 1 |
| `outcome` | 界面 | 运行类别 | 版本 | 计数器名或 `reports` | 计数器的值，`reports` 加 1 |
| `outcome_os` | os | 运行类别 | 空 | 九个计数器名之一或 `reports` | 计数器的值，`reports` 加 1 |
| `model` | 提供商 | 模型 | 版本 | 计数器名或 `reports` | 计数器的值，`reports` 加 1 |
| `picker` | 界面 | 空 | 空 | `opens`、`selections` 或 `batches` | 两个计数，`batches` 加 1 |
| `shell` | 界面 | 空 | 版本 | 计数器名或 `reports` | 计数器的值，`reports` 加 1 |
| `shell_os` | 界面 | os | 空 | 九个计数器名之一或 `reports` | 计数器的值，`reports` 加 1 |
| `feedback` | 界面 | prompt | answer | reason 或 `none` | 每个回应加 1 |
| `health` | 界面 | 空 | 版本 | 计数器名或 `reports` | 计数器的值，`reports` 加 1 |
| `ingest` | `7` | 空 | 空 | `batches` 或 `events` | 加 1，以及事件个数 |

按操作系统的总数只保留一小部分计数器，以免重复按版本总数的整套计数器。
`outcome_os` 保留 `sessions`、`sessions_with_turn`、`sessions_ended_on_failure`、
`turns_submitted`、`turns_ok`、`turns_failed`、`turns_interrupted`、`tool_calls`
和 `tool_errors`。`shell_os` 保留 `window_ready`、`first_run_view`、
`engine_blocked_view`、`engine_blocked_recovered`、`model_setup_started`、
`model_setup_done`、`message_sent`、`reply_ok` 和 `reply_failed`。

Schema 7 批次中的其他内容一概不存储。提交的 UUID、`sent_at` 和完整的版本字符串
不写入任何位置，也没有任何一行描述单次上报。上文所述的选择器行是 schema 7 批次
产生的唯一一行 Analytics Engine 数据。

采集端等总数写入完成后才回应。这次写入是一个事务：批次中的所有总数要么全部
累加，要么一个都不累加。写入成功时，采集端先写入选择器行，再回应 `204`；总数一旦
存入，即使选择器行或健康计数无法写入，回应仍是 `204`。总数数据库或按路由的限流器
未绑定到采集端，或写入失败时，采集端回应 `503` 且不写入任何内容，选择器行
也不写；失败会被计数，但不会记录关于该批次的任何日志。收到 `503` 后，设备保留
按日事实（`activity_day`、`activation`、`feature_day` 和 `feedback_response`），
并在最多 7 天内重新发送。该批次中的累计值（`outcome_usage`、`model_outcome`、
`provider_picker_usage` 和 `shell_usage`）只发送一次，就此丢失。按路由的限流适用于
schema 7，也是它唯一的限流。以 `install_id` 为键的限流不用于 schema 7，因此一次性
的 UUID 不会离开承载它的那次请求。

采集端源码还会在第二个 Analytics Engine 数据集中统计自身的处理结果，使被拒绝的
批次可见。对每个进行到主体大小检查的请求，它写入一行，包含三个值；因方法、路径
或内容类型错误而更早被拒绝的请求不计入。这三个值是：结果（`accepted`、
`rejected`、`rate_limited` 或 `tally_failed`）；主体可解析且写明已知版本时的
schema 版本（否则为 `unknown`）；以及拒绝时的一个固定类别（`not_json`、
`schema_version`、`envelope`、`event` 或 `too_large`）。该行绝不包含原因、出错的
字段或主体中的其他任何内容。与本节其余内容一样，它尚未部署。

健康数据行会随 Analytics Engine 固定的三个月窗口过期。每日总数没有自动过期
机制：D1 中的行在被删除之前一直保留，而采集端无法删除。总数的保留期尚未确定，
确定保留期是部署前仍需完成的事项之一。

### 这些总数能说明什么，不能说明什么

上报由设备生成，采集端既无法验证，也无法去重。写入已成功、但回应在返回途中丢失
的上报可能再次发送并被统计两次。账本丢失后会从新安装重新算起。设备时钟不准会把事实记到错误的
日期，时钟回拨时则什么都不上报。已退出的安装和早于 schema 7 的客户端完全不在
总数之内。总数统计的是账本，而账本不等于人：一个人有两台设备就有两个账本，多人
共用一个主目录则只有一个。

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
