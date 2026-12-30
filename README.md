# SignRelay

[简体中文](README.zh-CN.md) · [CLI and integration](docs/cli.md) · [Security model](SECURITY.md) · [Development](docs/development.md)

Sign Git commits over SSH, in a container or from a coding agent. SignRelay is a Rust CLI for Windows, macOS and Linux. It asks for the passphrase during setup and delegates actual OpenPGP signing to the installed GnuPG. No desktop, pinentry window or Git hooks are needed.

## Get started

Use Git 2.34+ and GnuPG 2.4+ with a local, passphrase-protected signing key. GnuPG must include gpgconf and gpg-connect-agent. Verify the archive's SHA-256, extract it and run the installer as your normal user.

| Platform | Install command | Destination |
| --- | --- | --- |
| Windows PowerShell | `.\signrelay.exe install` | `%LOCALAPPDATA%\Programs\SignRelay` |
| macOS and Linux | `./signrelay install` | `~/.local/bin` |

Windows setup updates user PATH and broadcasts a change notification. Unix users can opt into a startup file edit with `./signrelay install --configure-shell`. Reopen the terminal and run `signrelay install --check`. To upgrade, stop memory agents and run install from the new archive. For Cargo-managed installation use `cargo install --locked --path .` with Rust 1.88+ instead.

Run these commands as the account that will commit, in the repository on the machine where Git runs.

```sh
signrelay keys
signrelay enable
signrelay test
signrelay status
```

Choose a signing key if asked, or specify `signrelay enable --key FULL_FINGERPRINT`. Use `signrelay enable --global` for user-wide settings. Every enable operation requires your passphrase, even for a previously registered key. SignRelay signs and verifies a fresh challenge before saving credentials and enabling Git commit signing. Ordinary commits then sign automatically.

Commit as usual. With changes staged, try the following.

```sh
git commit -m "Document remote signing"
git verify-commit HEAD
git log -1 --show-signature
```

This also handles explicit `git tag -s`. SignRelay leaves automatic tag signing unchanged. Hosting services have separate requirements for verified badges, including a matching account and uploaded public key.

## Where the passphrase lives

| Platform | Default preference |
| --- | --- |
| Windows | User-scoped DPAPI |
| macOS | Keychain with interactive authorization disabled |
| Linux | systemd-creds 256+ user credentials, then an unlocked Secret Service on a local D-Bus session |
| All | An in-memory signing agent when silent persistence is unavailable at enrollment |

Check the returned `backend`. To require a specific backend, use `--backend` with `dpapi`, `keychain`, `systemd`, `secret-service` or `memory`. A forced backend fails if unavailable. An existing profile never switches stores during signing.

With `memory`, run `signrelay unlock` after restart or agent exit. It can sign beyond GnuPG's own cache lifetime. Persistent credentials require the same OS identity and an accessible vault. SignRelay fails closed when locked or unavailable. The default signing deadline is 15 seconds.

**Any software running as the same account can potentially sign with an unlocked key.** Only enable this on trusted machines and for trusted workloads. Read [SECURITY.md](SECURITY.md) before global use.

## Maintenance

- `signrelay doctor` checks GnuPG discovery and effective Git settings.
- `signrelay lock` blocks the selected profile and clears its GnuPG cache. `signrelay unlock` reopens it.
- `signrelay disable` removes the repository include. Use `--global` to remove the user-wide include. Inherited Git settings may still sign.
- `signrelay forget --key FULL_FINGERPRINT` removes a credential shared across repositories.
- `signrelay uninstall` restores tracked Git scopes and removes the self-installed binary and owned PATH entry. Add `--purge` to also forget credentials for the current GnuPG home. Use the original package manager to remove package-managed binaries.

See the [operations guide](docs/operations.md) for troubleshooting, upgrades, remote clients and platform-specific paths. MIT licensed.
