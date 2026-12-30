# SignRelay development guidelines

These guidelines apply to the entire repository. SignRelay is a CLI-only tool for Windows, macOS and Linux. After setup in a trusted terminal, ordinary Git clients must be able to sign with OpenPGP without a desktop session or TTY.

## Before you start

1. Run `git status --short --branch` and review changes relevant to the task. Preserve the user's uncommitted work and avoid unrelated refactoring.
2. Read the [security model](./SECURITY.md) before changing signing, credentials or agents. For command or output changes, review the [CLI contract](./docs/cli.md) and [response schema](./docs/response.schema.json). See the [operations guide](./docs/operations.md) for installation and recovery.
3. Establish how the current behavior works and how to reproduce it. For bug fixes, add a regression test that reproduces the original problem. When adding platform-specific behavior, explain what happens on the other platforms.

## Code organization

Use Rust 2024 and support the minimum Rust version declared in the root [Cargo.toml](./Cargo.toml). Keep the project compatible with stable Rust. Write code, CLI help, error messages and commit subjects in English. Use Chinese by default when reporting changes to the repository maintainer.

| Location | Responsibility |
| --- | --- |
| [src/main.rs](./src/main.rs) | Argument parsing, terminal input, command dispatch, deadlines and output formatting |
| [core/src/lib.rs](./core/src/lib.rs) | Shared errors and exit codes, credential profiles, state storage and locking |
| [gpg.rs](./core/src/gpg.rs) and [process.rs](./core/src/process.rs) | Key selection, signing, verification, child processes and pipes |
| [vault.rs](./core/src/vault.rs) and [agent.rs](./core/src/agent.rs) | OS credential stores and the memory agent. Platform IPC lives in windows.rs and unix.rs |
| [git.rs](./core/src/git.rs) and [install/](./core/src/install/) | Managed Git settings, per-user installation, PATH registration and rollback |

Reuse existing core modules. Put platform-specific dependencies under the appropriate target in [core/Cargo.toml](./core/Cargo.toml). Document safety assumptions, resource ownership and cleanup for new `unsafe` code. Review and commit the corresponding [Cargo.lock](./Cargo.lock) changes when updating dependencies. Avoid unrelated upgrades.

## Behavior to preserve

- **Headless signing.** Prompt only during user-initiated setup or unlock. Automated signing must never open a window, wait for a password, start a desktop session or fall back to an unsigned commit. Preserve deadlines, input limits and child process cleanup. The default signing deadline is 15 seconds.
- **Credential protection.** Delegate signing to GnuPG. During enrollment, clear the selected key's cache, sign and verify a challenge, and check the full fingerprint. Accept passwords only through controlled input or private pipes. Keep them out of arguments, environment variables, plaintext files, logs, errors and JSON. Never switch credential backends during signing.
- **Agent isolation.** Preserve local peer authentication, access controls and message size limits. Expose only signing and lifecycle operations. Never export passwords. Repository-scoped activation does not isolate processes running under the same OS account.
- **Git compatibility.** Keep the Git bridge, direct signing and management commands distinct. Preserve every input byte. During Git signing, write only the signature to stdout and send Git status to the designated channel. Verification must work while locked. Explicitly match accepted Git argument patterns and reject arbitrary GPG options.
- **Third-party integrations.** Keep the `--json` envelope, error identifiers and exit codes stable. Prefer backward-compatible additions. Document versioning and migration steps for breaking changes. The CLI is the public interface. Storage formats and IPC protocols remain internal.
- **Reversible configuration.** `install` manages the executable and PATH. Every `enable` must require a freshly supplied passphrase and verify a real challenge signature before storing credentials or enabling Git signing. Default to the current repository and require explicit `--global` for user-wide changes. Use managed Git includes and absolute paths. Leave Git hooks and user GnuPG configuration untouched. Edit Unix shell startup files only with explicit `--configure-shell`. Repeated runs must not duplicate entries. Preserve and report conflicting user changes.
- **Removal.** Keep disabling, locking, forgetting credentials and uninstalling distinct. Remove only files and PATH entries managed by SignRelay. Preserve persistent credentials on ordinary uninstall. Limit `--purge` to registered credentials in the current GnuPG namespace. Never delete user private keys.

## Verification

Run the following checks from the repository root for Rust changes.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked
```

Select additional checks based on the change. See the [development guide](./docs/development.md) for prerequisites and the [CI workflow](./.github/workflows/ci.yml) for automated checks.

| Change | Additional checks |
| --- | --- |
| Signing, Git, credentials, agents or installation | After building, run `python tests/e2e.py` using `python3` if needed. Cover real commits and tags, incorrect passwords, locking, timeouts, concurrency, crash recovery and configuration restoration. |
| Git arguments or CLI interfaces | Test accepted and rejected inputs. Check stdout, stderr, exit codes and the JSON contract. |
| Installation or PATH | Cover first install, repeated installs, upgrades, concurrent edits, preservation of existing entries and uninstall. Verify that `install --check` writes no state. |
| Dependencies or toolchain | Run `cargo +1.88.0 check --locked --workspace` and `cargo deny check advisories licenses sources`. Update CI and documentation when the minimum Rust version changes. |
| Documentation or workflows | Check links and commands against the implementation. Run `actionlint` for workflow changes. Documentation-only changes do not require signing tests. |

Use the temporary repository, isolated HOME, GNUPGHOME and SIGNRELAY_HOME, and short-lived test keys created by [tests/e2e.py](./tests/e2e.py). Set `TEST_GPG` to an absolute GPG path when needed. When selecting a real vault with `TEST_BACKEND`, use a disposable account or isolated test vault. Use temporary registry subkeys on Windows. Never modify the developer's actual Git settings, keys, PATH, shell startup files or agent sessions for tests.

Check affected targets for cross-platform changes. Cross-compilation confirms build compatibility only. Verify native vaults, permissions and process behavior on the corresponding OS. Report which checks passed, failed or were skipped and explain any gaps.

## Documentation, commits and releases

- For user-facing changes, update the [English README](./README.md), [Chinese README](./README.zh-CN.md) and [changelog](./CHANGELOG.md). Update interface, operations and security documentation as applicable. Keep this file current when development practices change.
- When asked to commit, stage only relevant files. Review `git diff --cached --stat` and `git diff --cached --check`. Use Conventional Commits, such as `feat(cli): add per-user installation`, `fix(agent): close inherited handles` or `docs: document signing setup`.
- Preserve existing Git signing settings. Before cleaning or overwriting `dist/` or `target/`, run `git config --get gpg.openpgp.program` to check whether the signing executable lives there. Investigate signing failures without disabling signing. Verify signed commits with `git verify-commit HEAD`.
- Push, tag or publish only with user authorization. Confirm the branch and remote before pushing and verify the remote commit afterward. Exclude build artifacts, personal settings, credentials and test keys from commits.
- Follow the [release workflow](./.github/workflows/release.yml). Match the version tag to the workspace version. Use the [packaging script](./scripts/package.py) to generate archives, checksums and SBOMs. Keep GitHub releases in draft until the platform artifacts and test results have been reviewed.
