# SignRelay

[English](README.md) · [命令与集成接口](docs/cli.md) · [安全模型](SECURITY.md) · [开发与发布](docs/development.md)

SignRelay 是一个用于 Git OpenPGP 自动签名的 Rust 命令行工具，支持 Windows、macOS 和 Linux。配置时输入一次 GPG 密码，之后 Codex、Claude Code、SSH 终端和其他调用系统 Git 的客户端都可以直接提交。签名阶段不需要桌面会话或交互式密码窗口。

## 安装和首次使用

准备 Git 2.34+、GnuPG 2.4+ 及一个有密码保护的本地签名私钥。GnuPG 安装目录还需要包含 gpgconf 和 gpg-connect-agent。校验发布包的 SHA-256 后解压，在解压目录执行自安装命令，无需管理员权限。

**Windows PowerShell**

```powershell
.\signrelay.exe install
.\signrelay.exe install --check
```

安装目录为 `%LOCALAPPDATA%\Programs\SignRelay`。程序会写入当前用户的 PATH 并通知系统刷新。请重新打开终端。如果由 IDE 启动，可能还需重启 IDE。

**macOS 和 Linux**

```sh
./signrelay install
./signrelay install --check
```

安装目录为 `~/.local/bin`。如果它不在 PATH 中，可以手动添加，或运行 `./signrelay install --configure-shell` 允许程序向 Shell 启动文件追加带标记的配置。普通安装不会修改启动文件。

升级时先停止内存代理，再从新版解压目录运行相同的安装命令。原仓库如果仍使用旧下载路径，请在删除旧文件前运行 `signrelay enable`，全局配置加 `--global`。也可以用 Rust 1.88+ 在源码根目录运行 `cargo install --locked --path .`，此时程序由 Cargo 管理。

登录实际执行 Git 的主机，使用提交账户在目标仓库中运行以下命令。

```sh
signrelay keys
signrelay enable
signrelay test
signrelay status
```

按提示选择密钥，也可以用 `signrelay enable --key 完整指纹` 指定密钥。默认只配置当前仓库，使用 `signrelay enable --global` 可启用用户级配置。

每次执行 `enable` 都必须输入 GPG 密码，包括重复启用和在其他仓库启用同一密钥。SignRelay 会用本次输入的密码签署随机数据并验签，成功后才保存凭据并开启 Git 提交签名。日常提交仍然自动签名，无需再次输入密码。

暂存改动后即可正常提交并验证。

```sh
git commit -m "完善签名配置"
git verify-commit HEAD
git log -1 --show-signature
```

支持 `git tag -s`，保留原有的自动标签签名设置。托管平台的认证标记还取决于公钥上传和提交邮箱等条件。

## 密码保存与恢复

| 环境 | 默认选择 |
| --- | --- |
| Windows | 当前用户的 DPAPI |
| macOS | 可静默访问的 Keychain |
| Linux | systemd-creds 256+ 用户凭据，其次是本地 D-Bus 上已解锁的 Secret Service |
| 以上均不可用 | SignRelay 内存代理 |

检查启用结果中的 `backend`。通过 `--backend memory` 可主动选择会话模式。指定 `dpapi`、`keychain`、`systemd` 或 `secret-service` 时，指定后端不可用会直接报错。签名阶段不会切换存储方式。

内存代理存活期间可以持续签名，即使 GPG 缓存已过期。代理退出、主机重启后运行 `signrelay unlock` 重新输入密码。持久化后端需要相同的系统账户及可用的凭据库。签名失败会阻止本次签名提交，默认超时为 15 秒。

**同一账户下的其他程序也可能使用已解锁的密钥签名。** 只在可信环境中启用。建议为自动化单独准备签名子密钥和系统账户。

## 管理与卸载

- `signrelay doctor` 检查 GnuPG 路径和 Git 配置。
- `signrelay lock` 锁定当前密钥并清理对应的 GPG 缓存，`signrelay unlock` 重新启用。
- `signrelay disable` 移除当前仓库的托管配置。加 `--global` 移除全局配置。恢复后 Git 可能继续沿用原先的签名设置。
- `signrelay forget --key 完整指纹` 删除该密钥在多个仓库间共享的凭据。
- `signrelay uninstall` 恢复已登记的 Git 配置，移除自安装的程序及其添加的 PATH 配置，保留持久化凭据。加 `--purge` 同时清除当前 GnuPG 主目录对应的凭据。通过包管理器安装的程序仍需通过原包管理器卸载。

更多信息请参阅[远程环境与故障排查](docs/operations.md)。采用 MIT 许可证。
