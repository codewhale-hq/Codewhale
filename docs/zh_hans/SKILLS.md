# Skills 管理器

> 英文原文：[SKILLS.md](../SKILLS.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-27。
> 2026-10-06 补齐平铺根目录、冲突优先级与 Codewhale 专用扫描范围。

在终端中，`/skills` 会打开 **Plugins → Skills**。在某个 skill 上按 Enter 会打开专用管理器（也可直接用 `/skills manage` 打开），用于现有 skill 的安装、更新、移除和信任操作。`/skill <name>` 仍然用于激活 skill，显式的检查、远程、同步和建议子命令也仍然可用。

你添加到 Codewhale 的一切都叫插件：你手动设置的 skill 是 **Skill** 类插件；
插件包里的 skill 属于该插件。skill 仍在 Plugins → Skills 和 Customize › Skills 管理；把所有种类合并到单个插件列表属于后续规划，当前尚未提供。本页用“skill”指这一种类；文件、信任和 `/skills` 命令都不变。

Skills 是可复用的 `SKILL.md` 指令包。Codewhale 从多个根目录发现它们，但**只有 Codewhale 拥有的目录可写**。统一的 `/skills manage` 管理器是审计与变更的交互界面；斜杠别名共享同一条写入路径。

关于 Claude Code 插件边界，参见 [CLAUDE_PLUGIN_COMPAT.md](./CLAUDE_PLUGIN_COMPAT.md)。
关于 `skills_dir` 和 `[skills]` 配置键，参见 [CONFIGURATION.md](CONFIGURATION.md)。

同一范围内，`.codewhale/skills` 的同名技能优先于兼容目录。项目目录顺序为
`.codewhale`、`.agents`、`.claude`、`.opencode`、`.cursor`，最后才是显式启用的
`skills` 目录；全局顺序为 `.codewhale`、`.agents`、`.claude`、`.deepseek`。
项目范围优先于全局范围。覆盖警告同时显示两个副本的路径。

项目顶层 `skills/` 默认只出现在兼容审计中；设置 `[skills] flat_workspace_root = true`
或显式配置 `skills_dir` 后才参与加载。项目目录仍须通过工作区信任检查。

前置元数据里的嵌套字段保持嵌套，例如 `metadata.name` 不会覆盖顶层 `name`。
运行时和安装器共用验证器：运行时对缺少描述或只有 Markdown 标题的文件给出警告，
安装则要求完整的前置元数据、非空描述和安全的目录名称。名称与所在目录不一致时会警告。
`license`、`compatibility`、`metadata`、本地化描述与 `x-*` 字段无需警告；
未知字段及不支持的工具权限、模型选择、独立执行上下文会明确警告。

`disable-model-invocation: true` 只允许用户显式调用；`user-invocable: false` 隐藏用户菜单入口
并拒绝用户调用，仍允许模型选择。两者同时设置时，两种调用均被禁用。
支持 `true/false`、`yes/no`、`on/off`、`1/0`；无效布尔值按拒绝调用处理。
`argument-hint` 显示在用户菜单描述旁；`when_to_use` 以 `Use when:` 加入路由描述。
这些字段不授予工具、审批或插件信任权限。

## 架构（四层）

| 层 | 角色 |
| --- | --- |
| **Root catalog** | 优先级与所有权的单一来源（`SkillRootCatalog`）。 |
| **Audit** | 只读、未合并的磁盘清单（状态、摘要、动作）。 |
| **Mutation controller** | 安装 / 导入 / 更新 / 移除 / 信任的唯一写入者。 |
| **Skills manager view** | TUI：只发出事件；自身从不写文件。 |

运行时发现（`SkillRegistry`）仍会为模型合并 skills。审计刻意**不**合并——它展示磁盘上的每一份副本，让冲突和遮蔽保持可见。

## 所有权与根目录

**可写（Codewhale 拥有）**

| 范围 | 路径 |
| --- | --- |
| 项目 | `<workspace>/.codewhale/skills/` |
| 全局 | `~/.codewhale/skills/` |

**只读兼容**（仅作为发现 / 导入来源——绝不就地变更）

例如：`<workspace>/.agents/skills`、`./skills`、`.claude/skills`、`.cursor/skills`、`.opencode/skills`、`~/.agents/skills`、`~/.claude/skills`，以及其他类似的 harness 布局。

**仅审计（不参与运行时）**

- 平铺的 `<workspace>/skills` 默认只是审计候选；设置 `[skills] flat_workspace_root = true`
  后才参加发现，显式 `skills_dir` 也可以选中它。
- `.codex/skills` 会出现在**兼容**审计扫描中，方便操作员查看。它**不会**加入运行时发现集合。

配置的 `skills_dir` 如果不是 Codewhale 拥有的根目录之一，则保持只读。发现与管理器可以列出它；变更仍只作用于拥有的项目 / 全局根目录。

同一范围内，自有 `.codewhale/skills` 优先。项目顺序为 `.codewhale`、`.agents`、
`.claude`、`.opencode`、`.cursor`，最后是明确启用的平铺 `skills`；全局顺序为
`.codewhale`、`.agents`、`.claude`、旧 `.deepseek`。项目先于全局。
遮蔽警告说明两个副本；安装/更新选择该范围的自有副本。

`[skills] scan_codewhale_only = true` 将运行时扫描限制到自有项目/全局根及显式
`skills_dir`。管理器的兼容审计开关仍独立工作；它不会让只读来源获得写入权限。

工作区内的每个根目录——无论是 Codewhale 自有目录、兼容目录，还是解析到工作区内的自定义 `skills_dir`——都只会在工作区受信任后加载（`/trust on --save`）。在此之前，发现过程会在警告中列出跳过的目录，会话的技能目录则回退到全局目录。

## 斜杠命令

| 命令 | 行为 |
| --- | --- |
| `/skills` | 打开 Plugins → Skills（仅扫描 Codewhale 自有目录，**无网络**）。 |
| `/skills manage` | 打开专用的 Skills 管理器，用于审计和变更。 |
| `/skills <prefix>` | 按名称前缀过滤的文本列表。 |
| `/skills inspect` | 文本发现模式、搜索的目录与来源路径。 |
| `/skills --remote` | 显式 registry 列表（网络）。 |
| `/skills suggest <task>` | 为一个任务对最多三个远程 skills 排序，附带匹配证据和显式安装命令（网络；不安装）。 |
| `/skills sync` | 显式 registry → 本地缓存同步（网络）。 |
| `/skill <name>` | 为下一回合激活一个 skill。 |
| `/skill install [--project\|--global] <spec>` | 通过变更控制器安装。 |
| `/skill update [--project\|--global] <name>` | 从其 registry 来源更新一个受管理的 skill。 |
| `/skill uninstall [--project\|--global] <name>` | 移除一个受管理的 skill。 |
| `/skill trust [--project\|--global] <name>` | 写入绑定摘要的建议性信任。 |

说明：

- **没有** `/skills audit` 子命令。使用管理器（以及用 `c` 切换兼容根目录）或 `/skills inspect` 获取发现细节。
- 裸 `/skill install <spec>`（无范围标志）会安装到 Codewhale **全局**拥有根目录。
- `/skills suggest` 只通过现有网络策略读取精选 registry。它从不下载、信任、启用或激活 skill；每个结果都会给出一个单独的 `/skill install <name>` 命令供用户选择。
- 如果同一名称同时存在于项目与全局拥有根目录，update / uninstall / trust 需要 `--project` 或 `--global`。
- 如果某名称只存在于兼容的外部根目录下，写入会被拒绝；请通过 `/skills manage` 导入它，而不是编辑 harness 目录。

## Skills 管理器（TUI）

直接打开管理器：输入 `/skills manage` 并确认。该界面打开时零网络（仅审计 Codewhale 自有目录）。

| 按键 | 动作 |
| --- | --- |
| `↑`/`↓` 或 `j`/`k` | 移动选择 |
| `Enter` | 主要可用动作 / 确认待处理的提示 |
| `i` | 导入（外部 → 拥有） |
| `u` | 更新（受管理 + registry 来源） |
| `r` | 移除（受管理；先确认） |
| `t` | 信任（受管理；绑定摘要） |
| `s` | 切换导入目标：项目 ↔ 全局 |
| `c` | 切换扫描：仅拥有方 ↔ 兼容（仍只在本地磁盘） |
| `Esc` | 取消确认，或关闭管理器 |

该视图从不调用安装助手，也不触碰文件系统。它发出一个变更请求；宿主运行控制器、显示回执并重建清单。

## 系统预置技能

首次安装时，Codewhale 在 `$CODEWHALE_HOME/skills/.system/` 下写入六个技能。使用 `skill-creator`、`skill-installer` 和 `plugin-creator` 扩展 Codewhale，使用 `help` 查找提供商、模型、智能体路由、命令和设置，`forget` 管理记忆、`review` 审核改动。工作流、Office、个人应用和 Cordis 技能包可从 [Codewhale 插件市场](https://github.com/codewhale-hq/codewhale-plugin-marketplace/tree/main/skills)单独安装。同名的用户技能和受信任的工作区技能优先。

仓库保留了[贡献者引导与反馈指南](../skills/README.md)。仓库维护和发布操作 skills 已停用。

发现过程为每个技能目录分别缓存快照。不同工作树可以复用同一用户目录。技能文件、安装来源标记或工作区边界发生变化时，会重新检查相应目录。

### 调用与别名元数据

内置和用户 skills 可以在 frontmatter 中声明两个运行时路由字段：

| 字段 | 含义 |
| --- | --- |
| `invocation: model+user` | 默认值；该 skill 出现在模型的紧凑目录中，模型或用户都可加载它。 |
| `invocation: explicit-only` | 该 skill 仍可按显式名称加载，但从模型目录中省略，这样 opt-in 指令不会变成环境上下文。 |
| `aliases-for: name, other-name` | 同一规范 skill 的附加查找名称。别名不是独立的目录条目，也不复制提示内容。 |

缺失或未知的 invocation 值保留历史 `model+user` 行为。发生冲突时规范名称优先于别名。加载 skill 会报告其规范调用与别名，让回执保持可检查。

在用户消息中写入 `$review` 可为当前回合加载已启用的技能。若名称冲突，请链接已发现的技能文件。`allow_implicit_invocation: false` 或 `explicit_only: true` 要求用户显式调用。也可以在 `agents/openai.yaml` 中使用 `policy.allow_implicit_invocation`。首轮技能索引与 `always_load` 独立生效，并在压缩后恢复。

使用 `read` 读取当前生效、允许模型调用的本地 `SKILL.md` 并返回内容时，工具结果会记录技能名称和隐式访问。文件读取仍遵循工作区权限，调用策略用于控制技能发现和激活。

```text
[review](../../crates/skills/assets/skills/review/SKILL.md)
```

在 `agents/openai.yaml` 中按名称声明依赖。

```yaml
dependencies:
  tools:
    - type: mcp
      value: local-docs
    - type: tool
      value: read
```

用户提及技能时，Codewhale 可以按确切名称启动已启用、已批准的延迟加载 MCP 服务器。当前回合的工具限制仍然生效。这些工具的名称会一并显示，作为提示。新服务器须通过常规 MCP 设置流程配置和批准。

项目 MCP 审批只对已审核的配置内容生效。配置文件变更后，须重新审核并批准，技能才能启动该服务器。

### 运行配套脚本

运行配套文件列表中的脚本时，请在调用 `bash` 工具时传入 `skill_script`。将 `name` 设为已启用且允许模型调用的原生技能名，`path` 设为脚本相对于技能目录的路径。在 `command` 中，使用 `node` 运行 `.mjs` 文件，或使用 `sh`、`bash` 运行 `.sh` 文件，后接同一文件的绝对路径及所需的字面参数。运行这两类脚本都需要本机安装 Node.js。

技能脚本在本地前台运行，遵循常规的 shell 审批和沙箱规则。启动记录包含技能名、入口文件路径，以及交给解释器的源码的 SHA-256。可用 `skill_script.sha256` 指定所需的摘要。即使脚本最终因错误退出，仍可产生启动记录。

JavaScript 配套脚本需要 Node.js 的同步模块钩子，该功能在 22.15 和 23.5 版本中引入。相对导入从脚本原位置解析。在 Unix 上，shell 通过文件描述符读取经过校验的源码。`$0` 是脚本原路径，`$1`、`$2` 等是传入的字面参数。可用 `dirname "$0"` 定位脚本旁边的文件。在 Bash 中，`BASH_SOURCE[0]` 指向文件描述符。Windows 支持 JavaScript 配套脚本。[Node.js 模块钩子文档](https://nodejs.org/api/module.html#moduleregisterhooksoptions)

### 非 ASCII 名称与保存的启用状态

ASCII 名称保留现有命令拼写。包含非 ASCII 字符的名称会获得稳定的 ASCII ID：缩短后的旧 slug 加上 32 位十六进制 SHA-256 摘要，每个 skill 名称段最多 64 个字符。摘要使用去掉两端空白、仅对 ASCII 大小写折叠后的 UTF-8；不会音译，也不会合并不同的 Unicode 规范化形式。未限定命名空间的原始名称与 ID 指向同一正文，包目录不重命名。限定名称的查找必须使用已声明的规范命名空间，仅折叠 ASCII 大小写，不折叠标点：`Team.Plugin:技能` 不会选中 `team-plugin` 的 skill。

此前被禁用的 `skill`、`pdf` 等有损名称，会继续压制所有与之对应的改名后技能。显式启用一个目录 ID 只影响该身份；即使它是字面名称为 `skill` 的 ASCII skill，也不会启用原先发生冲突的其他 skill。切换请求必须使用 `GET /v1/skills` 返回的精确 ID。插件包信任仍是独立的门槛。

启用状态继续使用同一个 `skills_state.toml` 文件及其 `disabled` 数组。保留的 `!codewhale-skill-state:1:*` 条目在旧版本写入时保留历史禁用和精确启用选择，并复用原有锁与原子写入。列出或发现 skill 不会改写文件。未知版本或格式错误的保留条目会报错，原始内容不会被改写；现有恢复行为在无法读取策略时仍保留原生 skill，但隐藏已审核的插件 skill。

这**不代表不同版本同时运行时的启用状态兼容性**。v0.10.0 读取器无法执行新身份的独立禁用，其有损或无操作切换也无法表达所有新选择。在依赖一致的控制前，请升级共享该状态目录的所有运行时。旧写入器保留标记字符串，并不意味着旧程序理解新身份语义。

### 预置技能的名称和别名

`create-skill` 指向 `skill-creator`，`code-review` 指向 `review`。`help` 会列给模型，因此关于 Codewhale 本身的问题可以加载它。它路由到 `codewhale_info` 工具、`codewhale auth list`、`codewhale doctor --json`、`/fleet models` 和网站索引（`https://codewhale.net/llms.txt`），并告知模型绝不要读取 `config.toml` 或凭据文件来查找提供商。若不想让它出现在列表中，把 `help` 加入 `[skills.bundled] explicit_only`。可选技能包自行声明名称和别名。

### 目录夹具矩阵（无需提供商）

[`crates/skills/assets/skills-catalog-matrix.json`](../../crates/skills/assets/skills-catalog-matrix.json) 是一张**编写**的期望表，覆盖每个内置 skill：规范名称、`tier`、调用、别名、是否渲染为环境目录条目，以及它的哪些别名被另一个规范名称遮蔽。`crates/skills/src/catalog_matrix.rs` 中的测试断言该夹具与 `BUNDLED_SKILLS` 之间存在一一对应，因此随附包不能在没有显式夹具更新的情况下改变。

这些测试断言什么、不断言什么：

- 它们验证**确定性 registry / catalog / resolver 行为**：安装、解析、资格、显式加载、不激活、别名解析、explicit-only 排除、冲突优先级和提示预算。
- 它们**不验证任何关于语义 LLM 路由的内容**。模型是否为一个 stack trace 选择 `debug` 是需要真实提供商的实时问题；参见 [LIVE_SMOKE.md](LIVE_SMOKE.md)。

当前断言的冲突与提示预算不变量：

| 不变量 | 含义 |
| --- | --- |
| 规范优先 | 规范内置名称总是胜过另一个 skill 的别名（`docx` → `docx`，绝不会是 `documents`）。 |
| 单一别名所有者 | 不得有两个内置 skills 声称同一别名。 |
| 无重复条目 | 每个规范名称最多渲染一行目录；别名渲染零行。 |
| 预算余量 | 随附包单独渲染时低于随窗口缩放的 skills 预算（默认 128k 窗口下为 2,400 字符，即索引下限），且**没有**“additional skills omitted”行，因此用户 skills 永远不会被静默挤掉。 |
| 预览大小限制 | 技能目录预览中的描述保持单行，长度受 `[skills] listing_max_description_chars` 限制（默认 120）。 |

### 区域感知的路由元数据

支持 `description_<tag>` frontmatter（先是精确 tag，然后是主子标签，最后是规范描述——繁体中文被排除在简体的 `zh` 回退之外）。**没有内置 skill 附带本地化路由描述**，也不会伪造一个。因此随附契约是一个显式的、经过测试的回退：

- 对于包中每个 skill × `Locale::shipped()` 中每个 locale——全部 15 个：`en`、`ja`、`zh-Hans`、`zh-Hant`、`pt-BR`、`es-419`、`vi`、`ko`、`ca`、`de`、`fr`、`id`、`hi`、`ru`、`uk`（`crates/localization/src/lib.rs:70-88`）——`description_for_locale` 返回规范英文描述。
- 渲染的目录块在所有随附 locale 中逐字节相同。
- 精确 tag 匹配、主子标签回退（`pt-BR` → `description_pt`）和英文回退都针对一个合成的编写夹具覆盖，因此即使包本身仅英文，解析路径也保持被测试。

如果内置 skill 以后附带本地化路由元数据，对等测试会失败，直到为它添加来源支撑的覆盖——回退契约不能静默吸收一个翻译。

## 审计状态

每个被审计的行携带优先级与关系标志：

| 状态 | 含义 |
| --- | --- |
| **Active** | 扫描中该规范名称优先级最高的副本。 |
| **Shadowed** | 同一名称存在于更高优先级的根目录。 |
| **Duplicate** | 与另一副本具有相同规范名称和相同包摘要。 |
| **Conflict** | 同一规范名称、不同包摘要。 |

没有拥有方对等项（且有有效摘要）的外部 skills 是**导入候选**。与拥有副本冲突或完全重复的外部项仍可提供导入——重复 → 已存在；冲突 → 在所选导入范围中确认替换。

## 来源与标记

受管理的安装会在 skill 目录下写入 schema **v2** 元数据：

**`.installed-from`（v2）**——成功安装 / 导入时最后写入：

```json
{
  "schema_version": 2,
  "spec": "github:owner/repo",
  "url": "https://…",
  "source_checksum": "…",
  "content_digest": "…",
  "installed_name": "my-skill",
  "registry_version": null
}
```

- `content_digest` 是一个有界的包树哈希（不只是 SKILL.md）。
- URL 的显示会剥离 userinfo、query 和 fragment。
- 导入使用本地 `import:…` 来源，**不能**从 registry 更新；请改为重新导入或移除它们。
- 旧版 v1 标记在刷新前以 `LegacyMetadataUnknown` 完整性被识别为受管理。

**`.trusted`（v2）**——建议性、绑定摘要：

```json
{
  "schema_version": 2,
  "content_digest": "…"
}
```

信任记录审查意图。它**不**沙箱该 skill，也**不**自动批准工具。内容更新会清除信任，这样过期的标记就不能比字节活得更久。

手动 skills（拥有根目录、无受管理标记）可见，但无法通过受管理动作进行 update / remove / trust。

## 包摘要与安全

审计与变更共享一个有界的包摘要：

- 仅常规文件；逃逸 skill 根目录或形成循环的符号链接 → 失败即关闭（fail closed）。
- 对总大小、文件数和深度设上限。
- 变更在写入前重新检查期望摘要（TOCTOU）。
- 导入 / 替换保留一个 `.bak`，直到摘要 + 标记都成功完成；失败会恢复之前的拥有包。

## 就绪状态

审计模型有一个就绪状态字段和可选的就绪信息提供钩子（provider hook），用于将来的就绪缓存（[#4407](https://github.com/codewhale-hq/Codewhale/issues/4407)）。目前，当没有接入缓存时，就绪状态始终为 **`Unknown`**。管理器不运行就绪探针，也不会因就绪状态而阻止变更。

## 配置项

父会话会在 `skills_context` 历史消息中收到技能目录，执行 `/compact` 后会重新注入该目录。子智能体通过 `load_skill` 按需加载技能。`/context` 和 `codewhale doctor --context-json` 会估算技能目录预览的大小。该预览不占用静态系统提示词的 token。`[skills] listing_max_description_chars` 设置预览中单条描述的上限（1–40,000，默认 120）。`listing_budget_fraction` 设置预览占当前路由上下文窗口的比例（大于 0 且不大于 1，未设置时从 0.002 起算），按每 token 四个字符估算，最低 2,400 字符，最高 40,000 字符。显式配置方案中的两个值分别覆盖继承值。

技能目录较大时，请同时调整这两项设置。只提高描述上限，仍可能没有足够空间容纳完整列表。例如，上限设为 `400`、比例设为 `0.05` 时，在 128,000 token 的路由上，整个索引最多可用 25,600 个字符。用 `codewhale doctor --context-json` 检查结果。完整列表超出预算时，渲染器会先为每条描述最多保留 40 个字符，再分配剩余空间。如果未设置 `listing_budget_fraction`，预算会按需增加，最多可达 40,000 个字符。显式设置比例（包括 `0.002`）会固定该比例。如果仍然放不下这些预览，则只列出名称。自动压缩会保留最新的目录或其撤回记录。

预览优先保留触发条件（`Use when:` 以及本地化标记，如 `Триггеры:`、`触发条件：`），先缩短描述，再退到仅显示名称。如果描述被缩短，上下文报告会在预览详情中显示条目数量。描述超过配置上限且没有可识别的触发条件时会产生加载警告。`/skills inspect` 会显示包含实际上限的本地化提示。

### 阅读 skills 上下文诊断

`/context` 将 **Available skills** 列为省略的预览，静态提示词 token 数为零；该预览不属于静态系统提示词。当前父会话存在 `<codewhale:runtime_event kind="skills_context">` 历史消息时，`/context` 会将其有效贡献单独列为 **Skills context history**，并估算其历史 token 数。该贡献可以包含预加载的技能正文和目录；没有此类事件时，报告会明确说明。

`codewhale doctor --context-json` 使用相同的发现设置预览 **Available skills**，静态提示词 token 数仍为零，但 doctor 没有实时会话历史。它不会检查父会话中有效的 `skills_context` 事件；**Skills context history** 条目会说明该贡献不可用。预览描述的是当前文件与配置，而不是正在运行的会话实际发送的内容。

`load_skill name="list"` 显示项目技能和 Codewhale 技能的简短描述，并按来源统计全局兼容技能。使用 `name="list-all"` 或 `include_external=true` 逐项列出这些技能。多词 `query` 会搜索两组技能的名称、别名和完整描述。按确切名称加载可获取完整的技能正文。`listing_max_description_chars` 同样限制此列表中的描述长度，缩短时保留可识别的触发条件。对于文件系统中的技能，配套文件列表包含与 `SKILL.md` 同级的常规文件以及最多 4 层子目录中的文件，总数最多 128 个（每个目录最多 32 个），列表被截断时优先保留较浅层的文件；跳过隐藏条目、符号链接、`__pycache__` 和 `node_modules`，列表被截断时会说明还有多少文件未列出；插件技能不列出配套文件。位于工作区之外的全局技能，其配套文件需通过 shell 读取，因为 `read` 仅限工作区范围。

```toml
# 发现偏好的可选覆盖项（除非是 Codewhale 项目/全局拥有路径，否则不会自动成为写入目标）。
skills_dir = "/path/to/skills"

[skills]
# 为 true 时，运行时发现会跳过跨工具根目录（.claude、.agents 等）。
# 拥有方 Codewhale 根目录与显式 skills_dir 覆盖项仍然生效。
scan_codewhale_only = false
listing_max_description_chars = 120
listing_budget_fraction = 0.002
# 仅在明确需要把项目顶层 skills/ 当作技能目录时启用。
flat_workspace_root = false

# 由 --remote、sync 和 install 使用的可选 registry / 安装大小覆盖项。
# registry_url = "https://…"
# max_install_size_bytes = 5242880
```

完整配置面参见 [CONFIGURATION.md](CONFIGURATION.md)。


### 捆绑技能

可独立配置系统包的安装和发现。

```toml
[skills.bundled]
install = "auto"
disabled = ["forget"]
explicit_only = ["review"]
```

安装器将内容指纹和所选名称写入 `.system/.fingerprint`。`auto` 保留手动删除的选择，设置 `skills_dir` 时跳过自动安装。`all` 补装缺失的已启用技能，`none` 跳过安装。三种模式下均可继续发现技能。

`selected` 为空时启用整套预置技能，非空时只选择指定技能。`disabled` 优先，`explicit_only` 将调用权保留给用户。这些策略只适用于可识别的发行副本。升级旧版时，安装器核对正文和配套文件的哈希后才停用原始副本。用户编辑的副本、托管安装和含有新增文件的目录均保留。运行 `/skills inspect` 可查看所选路径和原因。

## 操作员清单

1. 日常管理优先使用 `/skills manage`；把 `--remote` / `sync` 保持显式。
2. 绝不手工编辑 `.claude` / `.agents` / `.cursor` 树来为 Codewhale“安装”——改为导入到 `.codewhale/skills`。
3. 把 `.trusted` 视为审查的建议性文档，而不是安全边界。
4. 在改变内容的 registry 更新之后，如果你仍想要建议性标记，请重新信任。
5. 同一名称的项目 + 全局双副本在 CLI 变更上需要显式范围标志。
