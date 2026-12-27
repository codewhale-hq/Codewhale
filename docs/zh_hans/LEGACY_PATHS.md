# 旧版 `.deepseek/` 路径兼容

> 英文原文：[LEGACY_PATHS.md](../LEGACY_PATHS.md)。

升级和恢复步骤见[从 DeepSeek TUI 迁移](REBRAND.md)。Codewhale 可读取原有状态，
新状态写入所选的 Codewhale 主目录。

## 规范解析器（新代码请用它）

[主目录选择](../../crates/paths/src/lib.rs)和
[状态目录解析](../../crates/config/src/state_dirs.rs)是这些规则的实现。
要隔离安装，请把 `CODEWHALE_HOME` 设为绝对路径。

| 符号 | 用途 |
|---|---|
| `CODEWHALE_APP_DIR` / `LEGACY_APP_DIR` | `codewhale-paths` 定义的默认目录名。 |
| `codewhale_home()` | 选定的主目录，默认是 `~/.codewhale`。 |
| `legacy_deepseek_home()` | 选定的旧版主目录，默认是 `~/.deepseek`。 |
| `resolve_state_dir(subdir)` | 读取主目录；仅在该目录不存在且未显式选择主目录时回退。 |
| `ensure_state_dir(subdir)` | 优先使用主目录。若移动或复制自有状态失败，则继续使用旧目录，下次调用时重试。 |

兼容其他工具的根目录只是只读发现输入，不是产品自有的迁移或删除目标。

## 验证改动

请分别验证只有主目录、只有旧目录、两个目录并存以及显式指定主目录的情况。
读取时应保持两处文件不变。修改写入逻辑前，请先核对各子系统如何处理已有的
目标文件以及迁移中断后的恢复。[兼容技能发现](../../crates/skills/src/roots.rs)
与状态迁移分开处理。
