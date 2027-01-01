# 登录 Codewhale 账号

> 英文原文：[ACCOUNT.md](../ACCOUNT.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-22。

使用 Codewhale 并不需要账号。未登录状态下，使用你自己的提供商密钥或本地模型即可在本地正常运行；参见[提供商](./PROVIDERS.md)。账号提供超出单台机器范围的能力：云电脑、账号对话、已命名的智能体、保存在账号中的提供商密钥，以及用于 CI 的机器令牌。你的账号具体包含哪些能力，取决于账号本身以及所部署的服务。

## 登录

0.10.6 为已有账号恢复了终端登录。在 0.10.5 中，请改为在 Codewhale 桌面应用的 Settings > Account 中登录。

在同一台电脑上，桌面应用和终端在配置方案（profile）与服务一致时共享会话。终端依次使用 `--profile`、`CODEWHALE_PROFILE`、旧版 `DEEPSEEK_PROFILE`，最后使用 `default`。在任一端退出登录，都会同时退出该配置方案在两端的登录。

在终端界面中：

```text
/login
```

在 shell 中：

```sh
codewhale login
```

两者都会打开一个浏览器页面，由你在页面中批准登录。`codewhale login --no-open` 会打印登录地址而不打开浏览器，适合在远程 shell 中使用。该命令默认最多等待 10 分钟，可通过 `--timeout-seconds` 调整等待时长。在终端界面中你可以取消等待。

登录会保留你当前选中的模型，也不会上传本机上已有的任何密钥。仅登录账号本身并不会为你提供模型访问权限：请通过 `/connect` 连接模型，或继续使用你已有的模型配置。

查看当前登录的账号：

```sh
codewhale account status
```

## 退出登录

```text
/logout
```

```sh
codewhale logout
```

退出登录会移除当前 `--profile` 的账号会话，并在服务可达时向服务吊销该会话。你的本地模型连接、设置和对话都会保留。

`codewhale logout --all` 的行为不同：它会移除本机上所有已保存的提供商密钥、提供商登录状态和账号会话。执行前会先询问确认；`--yes` 可跳过确认提示，且当命令不是在终端中运行时必须提供 `--yes`。

## 保留在本机的内容

| 项目 | 存放位置 |
| --- | --- |
| 账号会话 | 私有的 Codewhale 密钥文件（权限 `0600`），按配置方案和账号服务地址隔离。它不会写入 `config.toml`，也不使用操作系统钥匙串。 |
| 你在本地设置的提供商密钥 | 你的本地配置和密钥存储。登录绝不会上传它们。 |
| 对话、记忆 | 保存在本地。在云电脑上发起的对话由服务端存储。如果你为某个本地对话开启[远程控制](RUNTIME_API.md)，服务端还会存储该对话最近的消息（包括开启之前的部分消息）以及之后的新消息和回复。关闭远程控制不会删除这些内容。 |
| 设置 | 保存在本地。开启[设置同步](#设置同步)后，其中四项选择可以跟随你的账号。 |

## 设置同步

> 设置同步目前尚不可用：账号服务还没有提供此功能。当服务回答该功能不存在或不可用时，下面的命令会如实提示，不做任何更改，Codewhale 也不会就此询问你。

设置同步默认关闭，直到你同意。它只包含四项选择：主题、语言、默认模型及其提供商，以及固定的模型。它绝不会发送权限设置、提供商密钥、浏览器登录、文件夹信任、`.env` 的值、文件路径、提供商地址或请求头，也不会发送动态效果与无障碍设置。

```sh
codewhale account pull --dry-run   # 显示账号会在本机更改什么
codewhale account pull             # 把这些选择带到本机
codewhale account push --dry-run   # 显示账号中会更改什么
codewhale account push             # 保存本机的选择
codewhale account sync on          # 让两边保持一致
codewhale account sync off         # 停止同步
```

`pull`、`push` 和 `sync on` 会先显示更改并询问。`--yes` 会跳过这个问题，但涉及新的提供商或不同账号时仍会询问。登录并完成一次请求后，Codewhale 也可能在终端应用中询问一次。选择“暂不”会被记住；之后可以运行 `codewhale account sync on` 开启。

在你回答这个问题之前，以及同步开启期间，已登录的终端每次打开时会向账号服务查询一次你同步的设置，在终端中登录后也会再查询一次。选择“暂不”或运行 `sync off` 之后不再查询。这项检查不会续期你的登录：如果登录已过期，检查会被跳过，直到你重新登录或再次打开 Codewhale 才会重试。

同步开启后：

- 来自账号的更改会等到你下次启动 Codewhale 时生效，不会改变正在运行的会话。如果启动是为了继续已保存的对话（使用 `--resume`、`--continue`、`codewhale resume` 或 `session_auto_resume` 设置），这些更改会继续等待。生效后，它们就是本机的设置：之后从 Codewhale 中打开已保存的对话时也会使用这些设置，与你自己更改设置的效果相同。
- Codewhale 只发送它确定由你选择的内容。默认值不会发送。以下内容也不会发送：不是通过模型选择器中的“设为启动模型”、`/model save-default`、`codewhale model set` 或 `codewhale config set model` 选定的默认模型，以及曾在早期版本中作为默认值的主题。在本机恢复为默认值不会更改你的账号。
- 如果仍想保存其中某个值，请运行不带 `--yes` 的 `codewhale account push`，它会逐项询问。
- 如果同一项设置在两边都有更改，两边都保持不变，Codewhale 会告诉你。如果 Codewhale 不能确定本机的值是由你选择的，则不算作更改，会改用账号中的选择。
- 不同的提供商只会作为建议提出。运行 `codewhale account pull` 即可接受。
- 如果某个提供商在本机使用自定义地址或请求头，它的模型只保留在本机。设置了自己的 `background_color` 时，不会使用账号中的主题；主题文件不会发送。
- 如果无法读取设置文件，则不会同步任何内容。
- `codewhale account sync off` 也会停止仍在进行的拉取、推送或检查。已经发出的保存请求无法撤回。

一个设置文件只属于一个账号。登录另一个账号后，在你看到更改并同意之前，不会同步任何内容。相关记录保存在 `settings.toml` 旁边的 `settings.sync.json` 中；其中包含上次同步的选择、你最近选定的默认模型和账号 ID 的哈希值，不包含账号 ID 本身。如果该文件已损坏，运行 `codewhale account sync off` 会替换它，下一次拉取或推送前会先询问是否使用当前登录的账号。

设置同步需要你自己在标准 Codewhale 服务上登录。使用 `CODEWHALE_API_KEY`、其他服务地址或设备登录时，它不会运行。

## 云电脑可用的密钥

如果你的账号支持此功能，运行 `codewhale login` 可以选择云电脑可以使用哪些已保存的 API 密钥或套餐密钥。确认目标账号，输入你要分享的密钥编号（用逗号分隔），再输入 `save` 确认。浏览器登录状态和环境变量仍留在你的设备上。请逐项查看每个密钥的确认结果。

要停止分享某个密钥，请再次运行 `codewhale login`，选择 `remove`，选中该密钥并确认。**正在运行的云电脑仍可能在内存中保留一份副本。** 对每台正在运行、且有已连接对话的云电脑，请使用该对话 ID 和删除后显示的内置提供商 ID 来清除。例如 Step 的两条计费路由都使用 `stepfun`。

```sh
codewhale dispatch --thread CONVERSATION_ID --clear-key stepfun
```

这会清除该云电脑上**每个会话**的当前提供商密钥，也包括后来为同一提供商 ID 手动输入的新密钥。其他云电脑和账号中已保存的密钥不受影响。要停止计算，请[暂停云电脑](../CLOUD_DISPATCH.md)。要让原始密钥在所有位置失效，请在提供商处吊销它。

## 保存在账号中的提供商密钥

支持保存提供商密钥的账号可以存放密钥，供云端对话使用。这类密钥是 Codewhale 提交给模型提供商的凭据。

```sh
codewhale account keys list
codewhale account keys set deepseek --api-key-stdin
codewhale account keys set deepseek --from-local
codewhale account keys remove deepseek
```

- `list` 显示已配置的提供商，绝不会打印密钥内容。
- `set` 保存密钥。`--api-key-stdin` 从标准输入读取密钥，避免密钥留在 shell 历史记录中；`--from-local` 上传本机已为该提供商解析到的密钥。这是本地密钥进入账号的唯一方式。
- `remove` 删除账号中的副本。它不会修改本地副本，也不会在提供商处吊销该密钥。

## 用于 CI 的机器令牌

机器令牌允许脚本或 CI 任务在不经过浏览器登录的情况下以你的账号身份运行。这类令牌是调用方提交给 Codewhale 的凭据。

```sh
codewhale account api-keys create --name "ci"
codewhale account api-keys list
codewhale account api-keys revoke TOKEN_ID
```

`create` 只会打印一次密钥原文，请妥善保存到你的 CI 密钥管理器中。可通过 `--expires-in-days` 和一个或多个 `--scope` 值（`account:read`、`agent:run`、`models:infer`；省略时默认全部包含）来限制有效期和权限范围。`list` 仅显示名称和 ID，绝不显示密钥原文。

在任务中将令牌设置为 `CODEWHALE_API_KEY`。设置该环境变量后，会优先使用它而不是浏览器会话，且 `codewhale account whoami` 会报告该令牌所认证的账号。管理云电脑、项目、GitHub 访问权限和智能体的命令需要交互式登录，会拒绝机器令牌。

GitHub 审查工作流就使用了机器令牌；参见 [GitHub 审查机器人](./GITHUB_ACTION.md)。

## 更多账号命令

| 命令 | 用途 |
| --- | --- |
| `codewhale account computers` | 列出、创建、暂停和管理云电脑。 |
| `codewhale dispatch`、`codewhale account session` | 在云电脑上发起或继续对话。参见[云电脑调度](../CLOUD_DISPATCH.md)。 |
| `codewhale account agents` | 管理已命名的智能体及其保存的模型。 |
| `codewhale account projects`、`codewhale account github` | 列出项目以及该账号可使用的 GitHub 仓库。 |

`codewhale cloud ...` 是 `codewhale account ...` 的旧写法，目前仍可使用。为任意命令加上 `--help` 可查看其选项。
