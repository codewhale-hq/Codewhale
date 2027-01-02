# 从 DeepSeek TUI 迁移到 Codewhale

> 英文原文：[REBRAND.md](../REBRAND.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-31。

终端命令已改为 `codewhale`。DeepSeek 仍是可选的[模型提供商](PROVIDERS.md)，
请保留 `DEEPSEEK_API_KEY` 和提供商配置。更改命令名无需更换密钥或新建项目。

## 实际迁移

1. 关闭其他会话，备份你想保留的状态。如果有 `~/.deepseek/` 或 `~/.codewhale/` 目录，
   也请一并备份。选择运行新命令的环境前，先检查 shell 是否设置了 `CODEWHALE_HOME`。
2. 参照[安装指南](INSTALL.md)选择安装方式。npm 包名为 `codewhale`，
   Cargo 包名为 `codewhale-cli`。升级时请使用原来的包管理器。
3. 运行 `codewhale --version` 和 `codewhale doctor --installs`。
   确认实际使用的路径和各副本的安装来源，再决定是否移除旧版本。
4. 将脚本中的 `deepseek` 或 `deepseek-tui` 改为 `codewhale`。部分发行包还提供 `codew`。
   `codewhale-tui-*` 文件仅供旧版更新程序使用，不会新增第三个命令。

### Homebrew

[Homebrew 说明](INSTALL.md#6-linux-上的-homebrew-与-nix)中列出了完整的 formula 名称。升级前请核对已安装的
formula 及其 tap。

### 升级后会话看起来不见了

在同一环境中运行 `codewhale doctor`。`codewhale doctor --json` 的
`legacy_state.session_recovery` 部分比较顶层会话文件名和元数据。
显式设置 `CODEWHALE_HOME` 后，Codewhale 会将所选目录中的状态与旧主目录隔离。

从 0.10.6 起，首次正常启动会将旧版状态从 `~/.deepseek/` 迁移到 `~/.codewhale/`，
并告诉你移动了哪些内容。备份现有目录后，运行 `codewhale sessions`。
如果新旧会话目录都存在，迁移时只会复制缺失的条目，不会覆盖已有会话或合并检查点内部文件。
再次运行 `codewhale doctor`，确认预期的会话都已列出。

如果仍有会话缺失，请保留备份。报告问题时，请提供版本、安装方式和脱敏的诊断信息，
不要在公开议题中附上聊天内容、密钥或私人路径。
关于迁移与只读发现的区别，详见[路径规则](LEGACY_PATHS.md)。
