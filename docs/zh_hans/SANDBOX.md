# 沙箱威胁模型

> 英文原文：[SANDBOX.md](../SANDBOX.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

Codewhale 可以执行由模型提出的 shell 命令。审批策略、感知工作区的工具，
以及操作系统层面的命令包装器，这三套是彼此独立的控制手段：一次审批不等于沙箱，
选择 `workspace-write` 也不代表当前平台真的提供了可用的操作系统包装器。

本文只描述已经接入命令执行路径的行为。至于执行到达这条边界之前会先经过哪些
策略层，见 [授权顺序（Authorization order）](AUTHORIZATION_ORDER.md)。

## 平台概览

| 机制 | 平台 | 选择方式 | Codewhale 报告的结果 |
|---|---|---|---|
| Seatbelt（`sandbox-exec`） | macOS | 运行时探测成功时自动启用 | `macos-seatbelt` |
| Bubblewrap（`/usr/bin/bwrap`） | Linux | 默认启用，前提是已安装且探测包装运行成功；`prefer_bwrap = false` 可退出 | `linux-bwrap` |
| 无操作系统包装器 | Linux，bwrap 不可用或已退出 | `prefer_bwrap = false`，或 bwrap 不存在/不可用 | `none` |
| 无操作系统包装器 | Windows | 当前实现 | `none` |
| 兼容 OpenSandbox 的服务 | 任何受支持的主机 | `sandbox_backend = "opensandbox"` | 外部执行路径 |

仓库里有一份面向未来的 Windows 辅助程序契约（helper contract）。它没有接入
子命令的启动流程，所以 Codewhale 不会对外声明它是生效中的沙箱。光有沙箱
源码，不能证明某条命令真的被限制过。

## macOS：Seatbelt

Codewhale 用一个最小 profile 探测 `/usr/bin/sandbox-exec`。当探测通过、
并且选定的 `SandboxPolicy` 要求沙箱时，子命令外面会套上一层生成的
Seatbelt profile。

这层 profile 可以提供：

- 大范围的文件系统读取；
- 写入受所选策略限制，范围包括工作区，以及受支持工具所需的特定运行时/缓存路径；
- 只有在策略允许时才放开网络访问。带网络的 `read-only` 策略（智能体的
  `read_only: true` shell 模式）只获得出站 IPv4 和系统 DNS 解析器。IPv6 以及本机
  自己的地址（包括回环地址）都被拒绝，只有 `HTTP_PROXY`、`HTTPS_PROXY` 或
  `ALL_PROXY` 指定的本地代理服务器端口例外；其他本地套接字仍被拒绝。

探测失败，或 `sandbox-exec` 不可用时，Codewhale 会报告未启用操作系统沙箱，
直接启动命令，不套 Seatbelt 包装器。这条回退路径上也不会打任何 Seatbelt 标记。

在 `read-only` 策略下（例如智能体的 `read_only: true` 模式），shell 命令会拿到一个私有的、空的、可写的临时目录作为 `TMPDIR`，同时也设 `TMP`、`TEMP` 和 zsh 的 `TMPPREFIX`。该目录建在 Darwin 的每用户临时目录下，那里不可用时回退到 `/private/tmp`，始终位于工作目录之外；它会阻止别人 unlink 掉这个根目录本身，并在命令结束时把整个目录删掉。因此 `zsh` 的 here-doc（通过 `TMPPREFIX` 传 `<<EOF`）、`mktemp -p "$TMPDIR"` 以及遵循 `TMPDIR` 的工具都能正常工作。而在 macOS 上直接运行 `mktemp`，或在 macOS 的 `/bin/sh`、`/bin/bash` 里用 here-doc（`<<EOF`），都会忽略 `TMPDIR` 而落到共享的每用户目录或 `/var/tmp`，这类命令会被拒绝。

除此之外没有任何可写位置：工作区、主目录、Git 元数据和缓存都保持只读，所以 `git fetch`（要写 `.git/FETCH_HEAD`）会被拒绝，而 `git ls-remote` 只读取远端引用、不写盘。通过系统安全服务读取钥匙串不会被阻断，所以只要本次运行有网络，`gh` 就能找到已保存的令牌。Seatbelt 在任何沙箱里都不启动 setuid 程序，因此 `ps` 和 `top` 会以 `Operation not permitted` 失败，要列进程请改用 `pgrep -lf` 和 `lsof`。信号只能到达同一沙箱内的进程。

## Linux：默认启用的 bubblewrap

只要 bubblewrap 可用，Linux 下的命令沙箱默认启用。退出使用顶层配置项：

```toml
prefer_bwrap = false
```

只有当 `/usr/bin/bwrap` 是普通的可执行文件，且一次实际的包装探测运行证明
它能在这台主机上创建命名空间时，Codewhale 才会选用 bubblewrap —— 仅有可执行
位会骗人：在限制用户命名空间的主机上（例如开启了 `kernel.apparmor_restrict_unprivileged_userns`
的 Ubuntu 24.04），每条被包装的命令都会失败，而不是以未沙箱化方式运行。
包装器根据解析后的 `SandboxPolicy` 推导自己的挂载点和网络命名空间：

```text
/usr/bin/bwrap \
  --unshare-all \
  [--share-net] \
  --ro-bind / / \
  --dev /dev \
  --proc /proc \
  --tmpfs /tmp \
  [--dev-bind <device-root> <device-root> ...] \
  --bind <writable-root> <writable-root> ... \
  --ro-bind <protected-descendant> <protected-descendant> ... \
  [--ro-bind <extra-ro-root> <extra-ro-root> ...] \
  --chdir <cwd> \
  -- <program> <args>
```

沙箱总会拿到私有的 `/dev`（全新的设备节点，所以 `>/dev/null` 照常可用）、
私有的 `/proc`，以及 tmpfs 挂载的 `/tmp`（#5410）。随后 `workspace-write` 策略会把
宿主 `/tmp`（及 `TMPDIR`）绑定覆盖到这个 tmpfs 之上，除非显式排除它们，所以默认情况下
沙箱命令与宿主共享可写的 `/tmp`，并沿用通常的 sticky bit 规则。还有两个可选的顶层配置项
可以扩展挂载：`bwrap_ro_roots` 把额外的主机路径以只读方式 bind mount 进来，
最后才应用，因此能够收窄策略允许写入的路径；`bwrap_dev_roots` 把主机的
字符/块设备节点以读写方式 bind mount 进来，目录一律不予采纳。路径不存在时
静默跳过。

这样，子进程看到的是一个只读的根视图。在 `workspace-write` 下，每一个安全且
确实存在的策略根都会以读写方式挂载：工作目录、配置的额外根目录、未被排除的
`/tmp` 和 `TMPDIR`，以及经过校验的 Git worktree 元数据根。已经存在的
`.codewhale` 和 `.deepseek` 子路径，会在可写父目录挂好之后重新挂为只读。不存在的
路径、非目录路径以及 `/`，都不会被提升为可写挂载。

在 `read-only` 下没有任何可写绑定，所以工作目录仍留在只读根视图里。
`--unshare-all` 默认隔离网络命名空间；只有当策略中的 `network_access` 为 true
时，Codewhale 才补上 `--share-net`。智能体的 `read_only: true` shell 模式只在 Full
Access（完全访问）下开启网络（见 [子智能体](SUBAGENTS.md)）；此时它与联网的
`workspace-write` shell 一样共享主机网络命名空间，包括回环地址和抽象 unix 套接字，
bubblewrap 对两者都不做过滤。`danger-full-access` 和 `external-sandbox`
完全绕过本地包装器。

如果用户选择退出，或者 `/usr/bin/bwrap` 不存在、不可执行、或实际上无法
限制子进程，Codewhale 会报告 `none`，直接启动命令，不带任何 Linux 操作
系统包装器。这里没有回退做法：不会只打个标记，就把它当成另一种 Linux 沙箱。

在 Linux 上获得强制力，请另行安装 bubblewrap：

- Ubuntu/Debian：`apt install bubblewrap`
- Fedora：`dnf install bubblewrap`
- Arch：`pacman -S bubblewrap`

Codewhale 不自带 bubblewrap。

### 以另一个用户运行工具

如果宿主必须让工具命令碰不到引擎自己的文件（例如云电脑），
它可以把每条沙箱化的命令都放到一个独立的 Linux 用户下运行。
受管配置里设置一个切换用户的 argv 前缀，并在旁边固定一个沙箱化模式：

```toml
sandbox_mode = "workspace-write"
tool_launcher = ["/usr/bin/sudo", "-n", "-u", "agent", "--", "/usr/local/bin/agent-exec"]
```

启动器放在 bubblewrap 前面，而不是里面。所有非特权隔离都会设置
no-new-privileges，而在它下面启动的 setuid 程序无法切换用户。
命令最终是 `<launcher...> /usr/bin/bwrap ... -- <program> <args>`，
所以工具以另一个用户的身份运行，带着 no-new-privileges，处在与本地命令相同的
挂载、遮蔽和网络命名空间里。`--die-with-parent` 仍然保留，
因此取消或超时杀掉启动器时，整个沙箱也一起结束。

这个键只从 `CODEWHALE_MANAGED_CONFIG_PATH` 指定的受管配置文件读取，
或从默认受管路径读取；只在 Linux 上，且只在该文件及其所有上层目录
都无法被引擎自身的用户改动时生效。其他位置的受管文件一律拒绝，
例如用户配置通过 `managed_config_path` 指向的那份。
在用户 `config.toml` 或配置方案里出现这个键，会直接变成加载错误。
受管文件还必须自己设置 `sandbox_mode`，用户配置里的沙箱化模式不算数。
没有这个键时，本页其余内容都不变。

依赖启动器的宿主，应把受管文件放在 root 拥有的位置，
并为引擎服务设置 `CODEWHALE_MANAGED_CONFIG_PATH` 指向它。
这个变量的优先级高于用户配置的 `managed_config_path`。Fleet 本地智能体
（一个子 `codewhale exec`）虽会清理环境，但仍会拿到父进程的变量，
且智能体请求无法替换它。其他 `codewhale` 进程只有在启动时带着这个变量，
才会看到该变量指定的文件。以 `codewhale serve --mcp` 启动的 MCP 服务器条目
会在清理过的环境中启动，因此拿不到它。所以依赖启动器的宿主还应把文件
留在默认受管路径，或在每个这类条目里设置该变量。变量或 `managed_config_path`
指定的文件缺失或无法读取时，结果是加载错误，而不是“没有受管层”；
用户配置也不能把 `managed_config_path` 从默认受管路径上已有的文件挪走。
只有当默认路径下没有文件、且没有任何东西指向别的文件时，才表示没有受管层。
放在另一个普通用户主目录下的文件同样能通过“引擎用户无法改动”的检查，
所以该文件应归 root 所有。用 `GET /v1/runtime/info` 检查 `sandbox.tool_launcher`：
该路由读取的是实时配置，而启动时做的一次检查覆盖不了之后的重新加载，
所以重新加载后要再问一次。

启动器的第一个程序以引擎用户身份运行，继承引擎的允许环境列表、
模型选定的工作目录和 stdin，因此它必须忽略这三样东西：
用 `sudo -n` 这类 setuid 切换程序，不要用 shell 脚本。

配置了启动器之后：

- **失败关闭。** 命令要么在 bubblewrap 下运行，要么根本不运行。
  引擎在第一条命令之前探测启动器：先查它的用户与组，再跑一次带拒绝遮蔽的
  `/bin/true` 包装。探测失败、`prefer_bwrap = false`，或策略会跳过沙箱
  （`danger-full-access`、`external-sandbox`，含已批准的逐命令提权），
  都会带原因拒绝该命令，什么也不执行。受管的 `sandbox_mode` 必须是
  `workspace-write` 或 `read-only`。
- **为另一个用户做遮蔽。** Bubblewrap 以启动器用户的身份创建每一条遮蔽，
  所以每条命令的遮蔽与绑定都按该用户计算：它无法搜索的目录之下的被拒路径，
  会在最高的那个目录处遮蔽；它够不到的绑定会被丢掉。内置拒绝列表保持开启，
  它同样守护引擎自己的文件工具。
- **私有 `/tmp`。** 每条命令拿到一个新的 tmpfs `/tmp`；宿主 `/tmp` 与 `TMPDIR`
  都不绑定，所以工具用户无法在那里给引擎用户留文件。
  需要跨命令存活的临时文件应放在工作区里。
- **网络**与其他地方一样遵循策略：受管配置的 `sandbox_network_access = true`
  会加上 `--share-net`，此后只有宿主自身针对工具用户的防火墙规则约束它。
- **运行时信息。** `GET /v1/runtime/info` 报告 `sandbox.kind`
  （启动器探测通过后为 `linux-bwrap`）和 `sandbox.tool_launcher`。

限制：只有沙箱管理器准备的命令会走启动器，也就是 shell 命令、终端会话、
工作区运行器、`code_execution` 和 Python 内核。进程内的文件工具、MCP 服务器、
钩子、LSP 服务器、插件宿主、外部 ACP 智能体，以及引擎自己的 `git`、格式化器
和诊断辅助程序，仍以引擎用户身份运行。语言服务器只会在你永久信任并为该服务器
批准过的文件夹里启动（`/lsp approve <name>`）；批准之后，它可以运行项目的
构建脚本、插件和工具链文件。Fleet 本地智能体自己就是一个引擎，
所以它的 shell 命令走启动器，只是因为加载了同一份受管文件。
`codewhale serve --mcp` 不通过启动器运行命令。它加载的受管文件设置了启动器时，
无论自己的 `expose_tools` 列了什么，它都不暴露 `shell` 或 `exec_shell`；
它的文件工具只用内置的读取拒绝列表。若设了 `sandbox_backend = "opensandbox"`，
shell 命令会在查询启动器之前就发往远端后端，因此使用启动器的宿主应在受管文件里
固定 `sandbox_backend = "none"`、`prefer_bwrap = true` 和 `sandbox_network_access`。
项目配置里的 `tool_launcher` 会让交互式启动报错停下；`serve` 与 `exec` 不读项目配置，
所以那里会忽略这个键。在启动器下不套用拒绝列表例外。
搜索权限来自模式位与组成员关系，与 ACL 无关。引擎自身退出后进程继续运行，
直到 bubblewrap 的父进程退出。


## Windows：不声明任何操作系统沙箱

Windows 上的命令路径目前报告未启用操作系统沙箱。源码树里有一份面向未来的辅助
程序契约，用于清理 Job Object 进程树，但它没有接入选择逻辑，也不能说成
下面任何一种能力：

- 只读文件系统或 workspace-write 的强制执行；
- 网络阻断；
- 注册表隔离；
- 受限令牌（restricted token）或 AppContainer 隔离。

Windows 主机的权限和审批策略仍然适用，但它们不是 Codewhale 的操作系统命令沙箱。

## Linux 的进程加固不等于命令沙箱

在 Linux 上启动时，Codewhale 会尽力对自己的进程设置 `PR_SET_DUMPABLE=0`、
`PR_SET_NO_NEW_PRIVS=1` 和 `RLIMIT_CORE=0`。任何一项失败都会记录日志，
启动继续进行。这些控制可以降低进程被窥探、权限被提升以及产生 core dump 的风险；
它们不为子命令建立文件系统或网络隔离，也不会被列为沙箱后端。

唯一的例外是启动姿态（posture）本身。当启动沙箱模式解析为
`danger-full-access`（通过 `CODEWHALE_SANDBOX_MODE` 或配置文件里的
`sandbox_mode` 键）时，Codewhale 会跳过 `PR_SET_NO_NEW_PRIVS`，好让
`sudo`/`su`/setuid 辅助程序能在智能体的 shell 里照常工作（#5723）——
Full Access（完全访问）指的就是这种姿态。任何更窄的启动姿态都会保留该标志作为纵深防御，
而 `CODEWHALE_NO_NEW_PRIVS` 可以双向覆盖姿态（#5413）：假值一律跳过该标志，
真值一律设置它。该标志对整个进程树都不可逆，所以只能在启动时决定；会话内单次调用升级沙箱，
也无法解除它。

## 外部 OpenSandbox 执行

配置 `sandbox_backend = "opensandbox"` 后，shell 执行会发往配置好的、兼容
OpenSandbox 的 HTTP 端点，而不是在本地启动子进程。Codewhale 会校验请求与响应
的契约，但隔离保证归所配置的服务及其运维方所有。

```toml
sandbox_backend = "opensandbox"
sandbox_url = "http://localhost:8080"
sandbox_api_key = "YOUR_API_KEY"
```

`sandbox_backend = "none"`（或省略该键）会保持本地执行。不受支持的后端设置
会拒绝 shell 执行，绝不会悄悄改用本地执行。请选择受支持的后端，或显式指定
`none`。

## 策略与回退

### 命名沙箱配置

Codewhale 定义了四个已命名的沙箱配置（`SandboxProfile`）：

| 配置 | 策略 | 默认 | 说明 |
|---|---|---|---|
| `workspace` | `workspace-write`（无网络） | 操作系统探测成功时**默认启用** | 允许在工作区和临时目录内写入；`~/.ssh`、`~/.aws`、`.env` 和 `.env.*` 默认保持阻断 |
| `read-only` | `read-only`（无网络） | | 阻止 shell 写入；读取仍受拒绝 glob 规则约束 |
| `strict` | `workspace-write`（无网络，排除 `/tmp` 和 `TMPDIR`） | | 最严格的可写姿态；不开放共享宿主机临时目录且无网络 |
| `off` | `danger-full-access` | | 完全绕过本地操作系统包装器 |

### 项目覆盖（`.codewhale/sandbox.toml`）

工作区可以附带可选的 `.codewhale/sandbox.toml` 覆盖文件，用来自定义当前生效的沙箱配置与内核强制规则：

```toml
extends = "strict"           # workspace | read-only | strict | off
restrict_network = true      # false 允许网络；Linux 使用网络命名空间隔离（--unshare-all / --share-net）
read_only = ["docs"]         # 即使在可写工作区内也收窄为只读
read_write = ["target"]      # 额外的可写目录
deny = ["secrets/*.key", "**/*.pem"]
```

- **单调收紧：** 仓库级 `.codewhale/sandbox.toml` 只能收窄调用方当前的策略——绝不能把 `workspace` 或 `read-only` 放宽为 `off`，不能在调用方禁用网络时重新开启网络，并且将 `read_write` 严格限制在工作区内部（在 `read-only` 模式下忽略 `read_write`）。符号链接形式的 `.codewhale` 目录或 `sandbox.toml` 文件以及控制字符均会被拒绝。
- **默认拒绝 glob：** `~/.ssh`、`~/.aws`、`.env` 和 `.env.*` 在所有沙箱化配置中默认保持阻断（无论是否存在覆盖文件）。
- **macOS（Seatbelt）：** `read_only` 生成后匹配优先的 `(deny file-write* (subpath ...))` 规则，`deny` glob 会编译为锚定的 `(deny file-read* file-write* (regex #"..."))` 规则并由内核强制执行。
- **Linux（bubblewrap）：** `read_only` 路径会在可写绑定之后以 `--ro-bind` 重新挂载，`deny` glob 会展开为匹配路径并用 `--tmpfs`（目录）或 `--ro-bind /dev/null`（文件）遮蔽；网络命名空间隔离（使用 `--unshare-all` 而不传 `--share-net`）仅在 Linux 上提供。
- **Windows：** 不对外声明本地操作系统沙箱包装器；`.codewhale/sandbox.toml` 在 Windows 上不会创建操作系统级文件系统或网络隔离。

本地 `sandbox_mode` 的取值有：

```toml
sandbox_mode = "workspace-write" # read-only | workspace-write | danger-full-access | external-sandbox
```

- 只有当对应的包装器被选中且可用时，`read-only` 和 `workspace-write` 才由
  Seatbelt 或 bubblewrap 强制执行。
- 配置值只能收窄权限姿态选定的沙箱：Full Access（`yolo`）不套包装器，Ask 和
  Auto-Review 使用 `workspace-write`，Plan 使用 `read-only`。因此配置的
  `danger-full-access` 或 `external-sandbox` 只在 Full Access 下生效，绝不会放宽
  Ask 或 Auto-Review。
- `danger-full-access` 有意绕过本地操作系统包装器。在 Linux 上，它还会在启动时
  跳过 `PR_SET_NO_NEW_PRIVS` 进程加固标志，让 `sudo`/setuid 工作流继续可用
  （#5723）；见上面的进程加固一节。
- `external-sandbox` 表示执行已经在外部隔离，因此不再套第二层本地包装器。
- 没有选中任何包装器时，shell 命令运行时就没有 Codewhale 的操作系统隔离。
  审批规则和感知工作区的原生文件工具仍是彼此独立的控制手段。
- 常驻的 Python 内核（`rlm` 会话、内联的 `repl` 代码块）遵循同一套策略。
  它们经 `code_execution` 所用的启动器启动，所以收窄 Full Access 的 `sandbox_mode` 同样收窄它们；
  没有可强制执行的包装器时，`read-only` 策略拒绝启动内核；`opensandbox` 后端不启动任何本地内核。
  内核启动时依据的沙箱策略一旦改变，该内核会被丢弃；丢弃停止的是解释器，
  不是它的代码之前已经启动的后台进程。它的长输入经 stdin 传输，
  所以私有的 `/tmp` 或只读文件系统不会把它挡住。

`sandbox_mode` 和外部后端都有规范的环境变量覆盖方式：

- `CODEWHALE_SANDBOX_MODE`
- `CODEWHALE_SANDBOX_BACKEND`
- `CODEWHALE_SANDBOX_URL`
- `CODEWHALE_SANDBOX_API_KEY`

`CODEWHALE_PREFER_BWRAP`（旧别名 `DEEPSEEK_PREFER_BWRAP`）可显式覆盖此偏好；
顶层 `prefer_bwrap` 配置项是持久设置。

## 诊断与失败归因

`codewhale setup --status`、`codewhale doctor`、`codewhale doctor --json` 以及
`diagnostics` 工具，都会先应用解析后的 bubblewrap 偏好，再报告本地可用的
包装器。只要某条命令的策略不要求沙箱，它仍然可以绕过这个包装器。在 Linux 上，
仅仅找到某个与沙箱相关的系统调用或源码模块，并不会让 `sandbox_available`
变成 true。

拒绝归因刻意做得很保守：

- Seatbelt 用的是它自己那套包装器专属的拒绝模式。
- Bubblewrap 的设置错误必须以 `bwrap:` 开头；bwrap 文件系统视图报出的只读
  文件系统错误，也能标识出这条边界。
- 子命令报出的通用 `Permission denied` 或 `Operation not permitted`，
  本身不能证明是 Codewhale 的沙箱挡下了它。
- 没在沙箱中运行的命令一旦失败，永远不会被标成沙箱拒绝。

## 局限

- 本地 stdio MCP 服务器以普通子进程启动，环境经过清理，外面没有操作系统沙箱包装器，Codewhale 也不拿 MCP 工具的参数去对照工作区边界、读取拒绝列表（`sandbox_denied_read_paths`）或仓库保护规则。实际起作用的是审批、按精确名称匹配的权限规则（不带 `path`），以及服务器上的 `enabled_tools`／`disabled_tools`；见 [MCP](MCP.md#安全说明)。
- 可用性在启动前检查；选中的包装器仍可能因为主机策略、容器限制，或探测之后
  出现的竞态而失败。
- 如果配置的可写根不存在、不是目录，或规范化之后等于 `/`，bubblewrap 会忽略它；
  路径也可能在策略解析与包装器启动之间消失。
- Seatbelt profile 在运行时生成，必须拿它要支持的那些命令实测过。
- Windows 上目前没有任何本地包装器对外声明。
- 外部沙箱后端的安全性，只取决于它所配置的服务。
- 没有任何沙箱能防住内核漏洞，也不能覆盖所有资源耗尽攻击与侧信道攻击。

## 实现参考

- `crates/sandbox/src/lib.rs` — 如实报告的选择逻辑与公开能力标记
- `crates/sandbox/src/seatbelt.rs` — macOS 包装器与可用性探测
- `crates/sandbox/src/bwrap.rs` — Linux 主动启用式包装器
- `crates/sandbox/src/process_hardening.rs` — Linux 父进程加固
- `crates/sandbox/src/backend.rs` — 外部后端选择
- `crates/engine/src/tools/diagnostics.rs` — 机器可读的诊断信息
