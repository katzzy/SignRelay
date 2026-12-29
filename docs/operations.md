# Remote use and recovery · 远程使用与恢复

## Host setup

Run setup where Git runs. An SSH client, SSH host, WSL distro and container can have different accounts, executables and GPG homes. Do not copy a DPAPI blob or systemd credential to another host. Provision the signing key through your normal secure key management workflow. SignRelay does not generate, import or export your private keys.

| Host | Discovery and state |
| --- | --- |
| Windows | Searches absolute PATH entries and common GnuPG and Git installations under Program Files. State defaults to the user's local application data under SignRelay. |
| macOS | Install GnuPG separately, for example with `brew install gnupg`. State lives in `~/Library/Application Support/SignRelay`. An SSH login may have no unlocked Keychain. |
| Linux | Install the distribution's GnuPG tools. State lives in `$XDG_DATA_HOME/SignRelay` or `~/.local/share/SignRelay`. Use memory mode on minimal systems. |

Choose the matching installation with `signrelay keys --gpg-path /absolute/path/to/gpg` and use the same override for init. On Windows try `signrelay keys --gpg-path "C:\Program Files\Git\usr\bin\gpg.exe"`. Native Windows GnuPG and Git's MSYS GPG can see different keys. Check the home reported by `doctor`.

Keep `GNUPGHOME` consistent across setup, agents and Git. Use an absolute path. Changing the environment variable selects a different enrollment namespace, even when an explicit path points to the default home. An absolute `SIGNRELAY_HOME` overrides the state location. Use a private, trusted user directory with Unix mode 0700 or restrictive Windows ACLs. Do not place it in the repository or a synchronized folder.

## Codex, Claude Code and containers

Configure once from a trusted terminal. Run `signrelay test` under the same identity and working directory used by the client. Let the tool call normal `git commit`. No client-specific prompts or hooks are needed. The client needs execution permission for Git, SignRelay and GnuPG, access to the state and GPG home, and access to the vault or agent socket. A sandbox may intentionally prohibit these. Do not grant broad access simply to make a test pass.

Memory agents are detached from the CLI, but a session manager, service supervisor or container can terminate descendants when a job exits. Unix clients need the same /tmp socket namespace. Start a fresh session with `signrelay unlock` if needed. On Linux the optional Secret Service fallback requires a trusted local session bus with an unlocked default collection. No desktop is needed for memory mode or systemd credentials.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| No signing key | Run `signrelay keys` and compare `gpg --list-secret-keys --with-keygrip`. Check subkey capabilities, expiration, agent policy and chosen GPG installation. |
| Wrong password or GPG failure | Ensure loopback is allowed and the key needs a passphrase. Refresh credentials with `init --backend NAME`. SignRelay leaves GPG configuration untouched. |
| Signing still disabled | Run `git config --show-origin --get-regexp '^(gpg[.]\|commit[.]gpgsign\|user[.]signingkey)'` or inspect `git config --show-origin --list` locally. Look for later includes, worktree settings and command-line overrides. Never publish raw configuration. |
| Vault locked or changed | Restore the OS login context, then run `signrelay unlock`. To change stores explicitly, rerun init with a chosen backend. An unavailable old vault may require manual cleanup. |
| Timeout or stale agent | Check stdin closure, permissions, GPG locks and `agent status`. After a crash, unlock restarts the agent. Ensure no active process owns a lock before manual recovery. |
| Modified include or moved repository | Disable before moving. If already moved, restore the original path or reconcile the marked SignRelay block manually after backing up Git settings. Review stale .scope records before removing them. |
| App bypasses signing | Embedded Git implementations may ignore custom signing programs. Explicit `--no-gpg-sign` also bypasses Git signing. Use a server-side policy if signatures are mandatory. |

## Upgrade and removal

Stop memory agents first. Replace the binary in place, then run `doctor` and `test`. Re-run enable for affected repositories after a path change. Managed includes use absolute paths. Git settings remain in their original scopes. Editing an included file can prevent safe removal.

Before removing the binary, run `signrelay uninstall` and inspect each Git scope. To delete stored credentials too, run `signrelay uninstall --purge` for each GnuPG namespace. This leaves the GPG keyring alone. Empty state directories and lock files can be removed after verifying that no other profiles remain.

## 中文速查

在实际运行 Git 的远程主机或容器内完成初始化，保持账户、GNUPGHOME、SIGNRELAY_HOME 以及代理通信环境一致。Codex 和 Claude Code 直接执行 Git 提交即可。客户端若使用内置 Git 或明确关闭签名，请检查客户端设置。

无桌面环境可指定 `signrelay init --backend memory`。SSH 断开后若主机结束了后台进程，重新登录时使用 `signrelay unlock`。凭据库锁定、密钥过期、权限不足或配置冲突时，先运行 `signrelay doctor`，再执行 `signrelay test`。移动仓库或程序前先停用托管配置，保留原始文件以便恢复。
