# Codewhale 教室 / 机房安装检查清单

> 英文原文：[CLASSROOM_INSTALL.md](../CLASSROOM_INSTALL.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-06。

面向 IT 管理员的逐步部署清单，用于在运行 Windows 的机房或教室计算机上部署 Codewhale。

> **适用对象**：IT 运维人员、助教、机房管理员。
> **前置要求**：如需使用当前版本的 Windows Terminal，请使用 Windows 10 2004（内部版本 19041+）或 Windows 11。较旧的 x64 部署环境请遵循 [Windows 兼容性目标与验收记录](ENVIRONMENTS.md#windows-支持与发布验收)；CLI 的目标最低版本为 1607，但仍需以最终发布版的实际启动与安装验收为准。

---

## 安装前检查清单（每台机器执行一次）

| # | 任务 | 完成？ |
|---|------|--------|
| 1 | 对照 [Windows 支持表](ENVIRONMENTS.md#windows-支持与发布验收) 确认操作系统、架构与终端环境。当前版本的 Windows Terminal 需要内部版本 19041+ 或 Windows 11。 | ☐ |
| 2 | 确认用户账号为**标准用户**（非本地管理员）。安装程序不需要提权。 | ☐ |
| 3 | 确认出站 HTTPS（443 端口）可访问 `api.openai.com`（或课程使用的任意 LLM 提供商）。 | ☐ |
| 4 | 获取安装程序：从最新[发布页](https://github.com/codewhale-hq/CodeWhale/releases/latest)或院系内部镜像下载 `CodeWhaleSetup.exe`。 | ☐ |
| 5 | 部署前对照 `codewhale-artifacts-sha256.txt` 校验 SHA-256 哈希值。 | ☐ |
| 6 | 注意：公开发布的安装程序目前尚未签名，可能会触发 Windows SmartScreen 拦截，除非贵机构在部署前自行签名。 | ☐ |

---

## 安装方式

NSIS 安装程序包含 x64 运行时二进制文件。对于原生 ARM64 机器，请改用 [INSTALL.md](INSTALL.md#windows-nsis-安装器) 中对应的压缩包或 npm 路径。导入验收与 ARM64 候选检查不能替代在干净机房环境中的安装验证，也不能替代最终的 1607 x64 发布验收回执。

### 方案 A — 静默安装（推荐用于系统镜像 / SCCM / Intune）

```powershell
# 以目标用户身份运行，或通过按用户分发的部署工具执行
CodeWhaleSetup.exe /S
```

静默安装程序会执行以下操作：
- 安装到 `%LOCALAPPDATA%\Programs\CodeWhale\bin`
- 将该 `bin` 目录添加到**当前用户**的 PATH 中
- 安装 `codewhale.bat` 以及当前用户的“开始”菜单快捷方式（优先使用 Windows Terminal 启动）
- 在 Windows“应用和功能”中注册卸载项

### 方案 B — 交互式安装

1. 双击 `CodeWhaleSetup.exe`。
2. 接受许可协议。
3. 选择安装目录（大多数场景使用默认路径即可）。
4. 点击 **Install**（安装）。

### 方案 C — 手动安装兜底方案（无需安装程序）

如果组策略拦截了 NSIS 安装程序，可以按以下步骤手动安装：

```powershell
# 1. 创建目录
$binDir = "$env:LOCALAPPDATA\Programs\CodeWhale\bin"
New-Item -ItemType Directory -Force -Path $binDir

# 2. 下载二进制文件（按需替换为内部镜像地址或指定发布标签）
$tag = (Invoke-RestMethod -Uri "https://api.github.com/repos/codewhale-hq/CodeWhale/releases/latest").tag_name
Invoke-WebRequest -Uri "https://github.com/codewhale-hq/CodeWhale/releases/download/$tag/codewhale-windows-x64.exe"     -OutFile "$binDir\codewhale.exe"
Invoke-WebRequest -Uri "https://github.com/codewhale-hq/CodeWhale/releases/download/$tag/codew-windows-x64.exe"         -OutFile "$binDir\codew.exe"

# 3. 添加到用户 PATH（持久化）
$currentPath = [Environment]::GetEnvironmentVariable("Path", "User")
$pathParts = @($currentPath -split ";" | Where-Object { $_ })
if ($pathParts -notcontains $binDir) {
    $newPath = (@($pathParts) + $binDir) -join ";"
    [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
}

# 4. 刷新当前会话的 PATH
$env:Path = [Environment]::GetEnvironmentVariable("Path", "User") + ";" + [Environment]::GetEnvironmentVariable("Path", "Machine")
```

---

## 安装后验证

在**每台机器**上运行以下命令（或抽样检查）：

| # | 命令 | 预期输出 | 完成？ |
|---|------|----------|--------|
| 1 | `codewhale --version` | 输出版本号字符串 | ☐ |
| 2 | `codewhale doctor` | 输出简短的离线诊断结论（哪些正常、哪些需要注意、下一步操作）；不会发起在线探测 | ☐ |
| 3 | `codew --version` | 输出相同的版本号字符串 | ☐ |

如果提示找不到 `codewhale`，用户可能需要重新打开一个**新的**终端窗口以使 PATH 变更生效。

## 机房验收检查清单

在一台干净的机房机器上完整执行一次，再在一台已经安装过旧版 Codewhale 的机器上执行一次：

| # | 场景 | 预期结果 | 完成？ |
|---|------|----------|--------|
| 1 | 在没有现有 Codewhale PATH 条目的机器上安装 | 仅精确添加 `%LOCALAPPDATA%\Programs\CodeWhale\bin` | ☐ |
| 2 | 重复安装两次 | PATH 不会出现重复条目 | ☐ |
| 3 | 在已有相似 PATH 条目（如 `C:\Tools\CodeWhale\bin-extra`）的机器上安装 | 原有相似条目保持不变 | ☐ |
| 4 | 用新版 `CodeWhaleSetup.exe` 覆盖安装旧版进行升级 | “应用和功能”中的版本号及两条 `--version` 输出均与新版本一致 | ☐ |
| 5 | 使用 `Uninstall.exe /S` 静默卸载 | 文件、卸载注册表项以及且仅安装程序写入的那条精确 PATH 条目被移除 | ☐ |

---

## API 密钥分发

每位学生都需要一个 API 密钥。可选方案如下：

| 方式 | 优点 | 缺点 |
|------|------|------|
| **每人独立密钥** | 可按个人追踪用量 | 密钥管理工作量较大 |
| **机房共享密钥** | 部署简单 | 难以审计；共享速率限制 |

### 通过环境变量部署共享密钥

```powershell
# 为当前用户设置（重启后依然生效）
[Environment]::SetEnvironmentVariable("OPENAI_API_KEY", "sk-...", "User")
```

或者在 `%APPDATA%\codewhale\` 下创建 `config.toml`：

```toml
[provider]
api_key = "sk-..."
base_url = "https://api.openai.com/v1"
```

### 使用 Intune / GPO 分发学生独立密钥

通过组策略首选项（Group Policy Preference）或 Intune PowerShell 脚本为每位用户设置 `OPENAI_API_KEY` 环境变量。具体环境变量名称取决于所选的 LLM 提供商，详见 [CONFIGURATION.md](CONFIGURATION.md)。

---

## 卸载

### 静默卸载

```powershell
& "$env:LOCALAPPDATA\Programs\CodeWhale\Uninstall.exe" /S
```

### 手动卸载（未使用安装程序时）

```powershell
$binDir = "$env:LOCALAPPDATA\Programs\CodeWhale\bin"
Remove-Item -Recurse -Force (Split-Path $binDir)

# 从 PATH 中移除
$currentPath = [Environment]::GetEnvironmentVariable("Path", "User")
$newPath = ($currentPath -split ";" | Where-Object { $_ -and ($_ -ne $binDir) }) -join ";"
[Environment]::SetEnvironmentVariable("Path", $newPath, "User")
```

---

## 故障排查

| 现象 | 处理方法 |
|------|----------|
| 安装后找不到 `codewhale` | 重新打开一个**新的**终端窗口。如果仍找不到，检查 PATH：`echo $env:Path` |
| 缺少短命令 `codew` | 确认 `codewhale.exe` 和 `codew.exe` 位于同一目录 |
| 出现 `TLS handshake` 错误 | 检查代理设置，或改用 CNB 镜像（见 [INSTALL.md](INSTALL.md)） |
| 杀毒软件隔离了二进制文件 | 将安装目录加入杀毒软件排除项 |
| `codewhale doctor --full` 将凭据可用性报告为 `unknown` / `not_probed` / `unavailable` | 这是安全的离线结果。已声明的环境变量、外部认证、OAuth、授权同意或密钥存储来源并不等同于凭据实际可用，也不证明 Setup/Fleet 已就绪。`unavailable` 表示该路由声明了旧版存储哨兵，但不允许使用该共享存储。仅在获准联网的机器上需要在线核验时，再使用 `codewhale doctor --probe-api`。 |

---

## 镜像制作 / 黄金镜像（Golden Image）说明

如果要制作黄金镜像（WIM/FFU）：

1. 使用方案 A（静默安装）或方案 C（手动安装）安装 Codewhale。
2. **不要**在镜像中写入 API 密钥——密钥应按用户或按学生单独配置。
3. 安装目录（`%LOCALAPPDATA%\Programs\CodeWhale\bin`）是按用户隔离的，因此只有执行安装的用户能直接使用。同一台机器上的其他用户需要再次运行安装程序或按方案 C 配置。
4. 也可以安装到共享目录（例如 `C:\Tools\CodeWhale\bin`），并将其加入**系统（Machine）** PATH：
   ```powershell
   [Environment]::SetEnvironmentVariable("Path", "$env:Path;C:\Tools\CodeWhale\bin", "Machine")
   ```

---

## 快速参考：所有文件路径

| 项目 | 默认位置 |
|------|----------|
| 二进制文件 | `%LOCALAPPDATA%\Programs\CodeWhale\bin\` |
| 用户配置 | `%APPDATA%\codewhale\config.toml` |
| 卸载程序 | `%LOCALAPPDATA%\Programs\CodeWhale\Uninstall.exe` |
| PATH 条目 | `HKCU\Environment\Path`（当前用户） |

---

*最后更新：2026-06-02*
