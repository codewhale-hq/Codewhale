# 旧版 `.deepseek/` 兼容路径 —— 审计与迁移状态（#3068）

> 英文原文：[LEGACY_PATHS.md](../LEGACY_PATHS.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-27。

## v0.10.6 迁移决定

Codewhale 是从 DeepSeek-TUI 更名而来的。从 0.10.6 起，首次正常启动会把旧版
`~/.deepseek/` 状态一次性迁移到规范的 `~/.codewhale/` 树中，并告诉用户移动了
哪些内容。正常的读取和写入只使用 `~/.codewhale/`（或显式的 `CODEWHALE_HOME`）；
此前“保留为回退”的策略已被取代。旧目录绝不会被删除：被移动的条目会离开
`~/.deepseek/`，而被复制的条目以及和已有主目录数据冲突的条目会留在那里，供用户
检查并自行移除。

### 会移动什么，以及如何移动

- 归属：`crates/config/src/legacy_migration.rs`（`migrate_legacy_home_once()`、
  `migrate_legacy_home_and_report()`、`migrate_project_legacy_entry()`）。CLI、
  TUI 和 app-server 在启动时调用一次性主目录迁移；只读诊断命令（例如
  `codewhale doctor`、`codewhale setup --status`）不会迁移。
- 除 `skills`（兼容根目录发现输入）和操作系统元数据（`.DS_Store`、
  `Thumbs.db`）外，会考虑旧版主目录的每个顶层条目。目标位置空闲时，旧目录或
  文件通过重命名进入主目录（不支持重命名时使用原子复制）。目标已存在时，只复制
  目录中缺失的条目，绝不覆盖主目录已有数据；合并已有的 `sessions/` 目录时会跳过
  checkpoint 内部文件。
- 旧版符号链接目录不会被搬移；指向普通文件的链接会按真实内容复制。主目录一侧
  若是符号链接则保持原样，旧副本继续保留。复制出的文件保留权限，因此仅所有者
  可读的密钥文件仍是仅所有者可读。
- 部分失败会留在旧版一侧，并在下次启动时重试；当有条目被移动或复制时，通知也
  会列出保留主目录的条目。未完成的移动绝不会创建空的主目录，从而隐藏旧版数据。
- 显式 `CODEWHALE_HOME` 是隔离边界：在该根目录之外不会发生迁移或回退。
- 项目本地的旧副本（`<workspace>/.deepseek/...`）会在访问相应条目时迁移或被
  忽略；新的写入始终指向 `<workspace>/.codewhale/...`。符号链接形式的项目旧版
  条目会被拒绝。
- 针对 `.deepseek` 的密钥与私有路径保护继续保留，因为旧密钥文件可能仍留在磁盘
  上：`sandbox::read_guard`、凭据守卫和工作区沙箱策略继续阻止访问。
- 公司托管的系统文件在 Unix 上使用 `/etc/codewhale/`，在 Windows 上使用
  `%ProgramData%\Codewhale`。不再读取旧的 `/etc/deepseek/`；管理员需自行移动
  这些文件。平台配置目录中的 `deepseek/settings.toml` 仍会在首次加载设置时迁移。
- 新位置：stdio MCP 服务器设置使用 `~/.codewhale/mcp_server.toml`，shell
  execpolicy 规则使用 `~/.codewhale/execpolicy.toml`。两者都包含在主目录迁移中。
- `codewhale doctor` 保留只读的旧版审计（`legacy_state`）：它比较 `~/.deepseek/`
  与 `~/.codewhale/` 中已知状态路径和会话文件名，绝不迁移、改写或删除任一目录。
- 兼容其他工具的根目录只是只读发现输入，不是产品自有的迁移或删除目标。
  `~/.deepseek/skills` 仍是兼容的技能根目录；主目录迁移会跳过 `skills` 目录。

## v0.9.10 清理台账

这是发布窗口内针对残留物做出的决定记录——这些残留物在文本搜索里本来可能看起来
彼此可以互换。一条兼容条目必须指出仍然需要它的契约；
新的生产代码必须使用当前路径。

| 类别 | 对象 | 决定 / 契约 |
|---|---|---|
| DELETE | 已退役的 underwater 构建版本测试覆盖项 | 已在 `1cc4d1d1b` 中移除；所属测试此前已经删除，只剩生产版构建（production-only build）仍作准。 |
| MIGRATE | 跨任务 Agent Mail | `bd998495a` 与托管应用 `4ff7bc50d` 用一个可持久化的类型化运行时（runtime）协议，取代了靠猜的事件别名和同会话邮箱混用。 |
| MIGRATE | TUI `status_message` 写入 | 活跃残留；被触碰到的流程必须迁移到类型化的 toast/当前状态所有者。不允许新增写入。 |
| MIGRATE | `.deepseek/` 状态 | 自 0.10.6 起，启动时会把旧目录一次性迁移到 `~/.codewhale/` 并通知用户。已存储的提供商别名仍作兼容解码。详情见上、下文。 |
| COMPATIBILITY | `agent_message` 对话记录（transcript）/协议解码 | 已持久化的对话记录和工具线上取值需要解码；它不是跨任务 Agent Mail 传输。 |
| COMPATIBILITY | 托管运行时信封 schema 1 | 用于此前持久化/登记过的 runner 重放；当前本地 Codewhale Agent Mail 生产者是 schema 2，两者都会归一化为托管信封。 |
| CURRENT | DeepSeek 提供商支持 | 一个真实可选的提供商，不是产品品牌；按提供商划分的名称与配置保留。 |
| CURRENT | 同会话子智能体（subagent）邮箱 | Start/status/peek/message/followup/interrupt/wait/cancel 的作用域仍限于父级运行时会话。 |
| CURRENT | Web 语言字典 | 应用与文档路由没有页面本地的 `isZh` 分支；新文案继续走字典。 |
| CURRENT | 安全、授权、协议、持久化、迁移与数据完整性测试 | 它们保护外部或可持久化的契约，不是文案/布局清理的候选对象。 |

2026-08-19 的快照：`crates/tui` 下有 `10,954` 个 Rust `#[test]` 属性，
`523` 行 TUI `status_message` 源码，配套托管应用候选版里 `apps/web/app` 下的
页面本地 `isZh` 文件为零。计数是盘点信号，不是删除目标。

## 规范解析器（新代码请用它）

状态目录 API 由 `codewhale-config` 导出，实现在
`crates/config/src/state_dirs.rs`，迁移在
`crates/config/src/legacy_migration.rs`，根目录选择由
`crates/paths/src/lib.rs` 负责。本文路径表示默认值；`CODEWHALE_HOME` 可以选择
主目录，并禁止在该根目录之外迁移或回退。

| 符号 | 用途 |
|---|---|
| `CODEWHALE_APP_DIR` / `LEGACY_APP_DIR` | `codewhale-paths` 定义的默认目录名。 |
| `codewhale_home()` | 选定的主目录，默认是 `~/.codewhale`。 |
| `legacy_deepseek_home()` | 选定的旧版主目录，默认是 `~/.deepseek`；只用于迁移、只读 doctor 审计以及密钥/私有路径守卫。 |
| `migrate_legacy_home_once()` / `migrate_legacy_home_and_report()` | 启动时对旧主目录执行一次性迁移；报告形式会打印用户通知。 |
| `migrate_project_legacy_entry(workspace, subdir)` | 访问时迁移单个项目本地旧条目；返回规范路径 `<workspace>/.codewhale/<subdir>`。 |
| `resolve_state_dir(subdir)` | 只读取规范主目录。 |
| `ensure_state_dir(subdir)` | 在主目录下写入；为直接或无头调用方保留受保护的按需迁移，可搬移产品自有的旧子目录并报告变化。 |
| `system_config_dir()` | 受管策略目录：Unix 上为 `/etc/codewhale`，Windows 上为 `%ProgramData%\Codewhale`。 |

兼容其他工具的根目录只是只读发现输入，不是产品自有的迁移或删除目标。

## 逐路径决定

| 引用 | 是否经由规范解析器路由？ | 决定 |
|---|---|---|
| `crates/config/src/legacy_migration.rs` | 不适用（迁移归属） | MIGRATE —— 启动时一次性主目录迁移，保留主目录数据并重试部分失败。 |
| `config::resolve_state_dir` / `ensure_state_dir` | 不适用（解析器本身） | CURRENT —— 规范读写路径；直接调用方仍可使用按需迁移。 |
| `crates/skills/src/roots.rs`（`~/.deepseek/skills`） | 否 —— 兼容根目录枚举 | 保留只读兼容根目录发现；主目录迁移会跳过顶层 `skills`。 |
| `crates/engine/src/prompts.rs`（`handoff.md`） | 是 —— `migrate_project_legacy_entry` | MIGRATE —— 访问时把旧的 `.deepseek/handoff.md` 复制到 `.codewhale/handoff.md`；读取只用规范文件。 |
| `crates/engine/src/project_context.rs` | 是 —— `migrate_project_legacy_entry` | MIGRATE —— 项目 `instructions.md` 与全局 `AGENTS.md`/`instructions.md` 只读取 `.codewhale`/`.agents`；根 `instructions.md` 在加载时迁移。 |
| `crates/runtime/src/workspace_trust.rs` | 是 —— `ensure_state_dir` | CURRENT —— 写入 `~/.codewhale`；旧的 `workspace-trust.json` 随主目录迁移移动。 |
| `crates/engine/src/session_manager.rs` | 是 —— `ensure_state_dir` | CURRENT —— 规范会话存储；缺失的旧会话文件会被复制且不覆盖主目录数据，旧目录由主目录迁移移动。 |
| `crates/runtime/src/skill_state.rs` | 是 —— `codewhale_home()` | CURRENT —— 规范路径 `~/.codewhale/skills_state.toml`；旧文件随主目录迁移移动。 |
| `crates/engine/src/tools/skill.rs` | 实现使用技能根目录 | CURRENT —— 提示使用规范根目录；`~/.deepseek/skills` 仍作兼容发现。 |
| `crates/snapshot/src/paths.rs` | 是 —— `resolve_state_dir("snapshots")` | CURRENT —— 规范路径 `~/.codewhale/snapshots`；旧快照随主目录迁移移动。 |
| `crates/runtime/src/workspace_discovery.rs` | 否 —— 工作区文件发现 | CURRENT —— `.deepseek` 仍是可发现的 AI 工作区点目录，用于 `@` 提及/文件发现。 |
| `crates/secrets/src/lib.rs` | 自带一次性导入标记 | MIGRATE —— 旧密钥条目只会一次性复制进规范存储，不替换已有条目；不会把旧存储当普通路径读取。 |
| `crates/sandbox/src/read_guard.rs`、`crates/engine/src/tools/credential_paths.rs`、`crates/engine/src/extension_host/supervisor.rs` | 否 —— 安全守卫 | KEEP —— 继续阻止读取旧版密钥/凭据/私有路径与主目录。 |
| `crates/tui/src/lib.rs` doctor 的 `legacy_state` | 只读审计 | KEEP —— 报告旧版与规范目录的存在情况及会话文件名可恢复性，不迁移、不改写、不删除。 |
| `/etc/deepseek/` 受管文件 | 由 `system_config_dir()` 取代 | MIGRATE —— 规范路径是 `/etc/codewhale/`（Windows 上为 `%ProgramData%\Codewhale`）；管理员需自行移动系统文件。 |
| `<workspace>/.deepseek/` 项目状态 | 是 —— `migrate_project_legacy_entry` | MIGRATE —— 项目配置/notes/anchors/handoff/instructions/commands/state 按条目迁移或被忽略；写入始终指向 `.codewhale`。 |

## 后续源代码改动

触碰旧版引用时，先核对当前归属，并复用规范解析器或迁移辅助函数。保留显式主目录
隔离、主目录数据优先、符号链接拒绝、密钥权限以及安全守卫。本文不授权搬移或删除
其他工具的根目录。
