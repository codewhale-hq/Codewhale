# Ubuntu Lighthouse bootstrap

Choose the trusted networks that may reach SSH before running the bootstrap:

```bash
sudo SSH_ALLOWED_CIDRS='203.0.113.4/32,2001:db8::/64' \
  bash scripts/tencent-lighthouse/bootstrap-ubuntu.sh
```

Replace the example networks with your own. Every IPv4 /8–/32 or IPv6 /16–/128
CIDR is validated before packages, users, files, or firewall rules change.
The script adds the narrow rules before removing the broad OpenSSH rule.
Keep the Lighthouse console firewall consistent with this policy.

If a public SSH endpoint is deliberately required, explicitly pass
`SSH_ALLOW_ANY_SOURCE=1` instead. Omitting both settings stops the bootstrap.
The final instructions install the unified CLI, which includes the TUI and
runtime server, using the [pinned toolchain](../../rust-toolchain.toml).

## Upgrading from an earlier release: reinstall the runtime unit and rotate the token

The runtime unit now reads `CODEWHALE_RUNTIME_TOKEN` from
`/etc/codewhale/runtime.env` and carries no token on its command line. Earlier
releases of `deploy/tencent-lighthouse/systemd/codewhale-runtime.service` and of
the unit written by `codewhale remote-setup` passed the token as `--auth-token`,
which other users on the machine could read in the process list. Upgrading the
`codewhale` binary does not change a unit that is already installed, so on every
host that has one:

1. Reinstall the unit from an updated checkout, or from a freshly generated
   `codewhale remote-setup` bundle:

   ```bash
   sudo install -m 0644 deploy/tencent-lighthouse/systemd/codewhale-runtime.service \
     /etc/systemd/system/codewhale-runtime.service
   sudo systemctl daemon-reload
   ```

   A `codewhale remote-setup` bundle carries the same unit as
   `codewhale-runtime.service`; install that file instead of the repository path.

2. Set a new token. Put the same new value in `/etc/codewhale/runtime.env` and in
   the bridge's env file, because the old one was readable while the unit ran:

   ```bash
   openssl rand -hex 32
   ```

3. Restart the runtime and the bridge, then check that the unit no longer
   carries a token argument (the command prints `0`):

   ```bash
   sudo systemctl restart codewhale-runtime
   sudo systemctl restart codewhale-feishu-bridge   # or codewhale-telegram-bridge
   systemctl cat codewhale-runtime | grep -c -- '--auth-token'
   ```

4. Delete any old `codewhale remote-setup` output directory (it holds the old
   token in plain files), or keep it only after replacing the token in it.

## 简体中文

运行上面的命令前，请把示例网段替换为允许访问 SSH 的可信来源。脚本接受逗号或
空格分隔的 IPv4 /8–/32 和 IPv6 /16–/128 CIDR，并在安装软件包、创建用户、修改
文件或防火墙规则之前验证整个列表。它先添加受限规则，再删除对所有来源开放的
OpenSSH 规则。Lighthouse 控制台防火墙也应采用一致的策略。

确实需要公开 SSH 时，必须显式设置 `SSH_ALLOW_ANY_SOURCE=1`。两个设置都未
提供时，脚本会停止。最后的安装步骤使用[仓库固定的工具链](../../rust-toolchain.toml)，安装包含 TUI 和
运行时服务的统一 CLI。

### 从早期版本升级：重新安装运行时单元并更换令牌

运行时单元现在从 `/etc/codewhale/runtime.env` 读取 `CODEWHALE_RUNTIME_TOKEN`，
命令行中不再带令牌。早期版本的
`deploy/tencent-lighthouse/systemd/codewhale-runtime.service`，以及
`codewhale remote-setup` 生成的单元，都用 `--auth-token` 传递令牌，机器上的其他
用户可以在进程列表中看到它。升级 `codewhale` 二进制不会修改已经安装的单元，所以
每台已安装单元的主机都需要：

1. 从更新后的代码库，或新生成的 `codewhale remote-setup` 输出中的
   `codewhale-runtime.service` 重新安装单元，
   然后运行 `sudo systemctl daemon-reload`。
2. 设置新的令牌：用 `openssl rand -hex 32` 生成，并把同一个新值写入
   `/etc/codewhale/runtime.env` 和桥接服务的环境文件。旧令牌在单元运行期间是可见的。
3. 重启运行时和桥接服务，再运行
   `systemctl cat codewhale-runtime | grep -c -- '--auth-token'`，应输出 `0`。
4. 删除旧的 `codewhale remote-setup` 输出目录（其中以明文文件保存旧令牌），或先替换其中的令牌。
