# Changelog

## 0.2.0 — 2026-12-30

- **Breaking change** — `signrelay enable` replaces `init` and requires a fresh passphrase and a verified challenge signature on every activation. Non-interactive callers must provide `--password-stdin`. Existing registrations continue to sign ordinary Git commits automatically.
- Re-enabling a key preserves its backend and signing deadline unless explicitly overridden. Failed passphrase checks leave the previous credentials and Git settings intact.

## 0.1.0 — 2026-12-30

- Per-user self-installation, read-only installation checks, repeatable upgrades and reversible PATH registration.
- Headless Git OpenPGP commit and tag signing with detached verification.
- DPAPI, Keychain, systemd user credentials, Secret Service and a session-only signing agent.
- Reversible repository and global Git activation, diagnostics and versioned CLI responses.
- Native integration tests, six release targets and draft release automation.
