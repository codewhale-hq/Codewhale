# 从 DeepSeek TUI 迁移到 Codewhale

[英文原文](../REBRAND.md)

终端命令已改为 `codewhale`。DeepSeek 仍是可选的[模型提供商](PROVIDERS.md)，
请保留 `DEEPSEEK_API_KEY` 和提供商配置。更改命令名无需更换密钥或新建项目。

## 实际迁移

1. 关闭其他会话，备份已有的 `~/.deepseek/` 和 `~/.codewhale/`。
   检查终端是否设置了 `CODEWHALE_HOME`。
2. 参照[安装指南](INSTALL.md)选择安装方式。npm 包名为 `codewhale`，
   Cargo 包名为 `codewhale-cli`。升级时请使用原来的包管理器。
3. 运行 `codewhale --version` 和 `codewhale doctor --installs`。
   确认实际使用的路径和各副本的安装来源，再决定是否移除旧版本。
4. 将脚本中的 `deepseek` 或 `deepseek-tui` 改为 `codewhale`。部分发行包还提供 `codew`。
   `codewhale-tui-*` 文件仅供旧版更新程序使用。

### Homebrew

请参照[安装指南](INSTALL.md)中的完整 formula 名称。升级前请核对已安装的
formula 及其 tap。

### 升级后会话看起来不见了

在同一环境中运行 `codewhale doctor`。`codewhale doctor --json` 的
`legacy_state.session_recovery` 部分比较顶层会话文件名和元数据。
显式设置 `CODEWHALE_HOME` 后，不会回退到默认旧目录。

备份两个目录后，运行 `codewhale sessions`。如果只有旧版会话目录，
解析器可能将它**移动**到主目录。如果两处目录都存在，
[会话管理器](../../crates/engine/src/session_manager.rs)会复制缺失条目，
跳过 `checkpoints` 及已有文件和子目录。再次运行 `codewhale doctor` 并核实会话列表。

如仍有缺失，请保留备份。报告问题时提供版本、安装方式和脱敏的诊断信息，
请勿公开聊天内容、密钥或私人路径。详见[路径规则](LEGACY_PATHS.md)。
