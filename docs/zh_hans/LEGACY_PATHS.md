# 旧版 `.deepseek/` 兼容路径 —— 审计与迁移状态（#3068）

> 英文原文：[LEGACY_PATHS.md](../LEGACY_PATHS.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-31。

升级和恢复步骤见[从 DeepSeek TUI 迁移到 Codewhale](REBRAND.md)。

## v0.10.6 迁移决定

Codewhale 是从 DeepSeek-TUI 更名而来的。从 0.10.6 起，首次正常启动会把旧版
`~/.deepseek/` 状态一次性迁移到规范的 `~/.codewhale/` 树中，并告诉你移动了
哪些内容。正常的读取和写入只使用 `~/.codewhale/`（或显式的 `CODEWHALE_HOME`）；
此前“保留为回退”的策略已被取代。旧目录绝不会被删除：被移动的条目会离开
`~/.deepseek/`，而被复制的条目以及和已有主目录数据冲突的条目会留在那里，供你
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
  检查点内部文件。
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
- Codewhale 仅以只读方式在其他工具的兼容根目录中发现内容，不会迁移或删除这些目录。
  `~/.deepseek/skills` 仍是兼容的技能根目录，主目录迁移会跳过 `skills` 目录。

## 规范解析器（新代码请用它）

`codewhale-config` 导出[状态目录 API](../../crates/config/src/state_dirs.rs)。
[迁移逻辑](../../crates/config/src/legacy_migration.rs)和[主目录选择](../../crates/paths/src/lib.rs)各自独立。
本文列出的是默认路径。设置 `CODEWHALE_HOME` 后，Codewhale 以指定目录为主目录，
不会在该目录之外迁移或回退。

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

Codewhale 仅以只读方式在其他工具的兼容根目录中发现内容，不会迁移或删除这些目录。

## 验证改动

请分别验证只有主目录、只有旧目录、两个目录并存以及显式指定主目录的情况。
读取时应保持两处文件不变。修改写入逻辑前，请先核对各子系统如何处理已有的
目标文件以及迁移中断后的恢复。[兼容技能发现](../../crates/skills/src/roots.rs)
与状态迁移分开处理。
