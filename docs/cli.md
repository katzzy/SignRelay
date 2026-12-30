# CLI integration contract v1

Invoke the executable directly, without a shell, with a working directory inside the intended repository. Use `--json --non-interactive` for management. Close stdin after writing. Read stdout and stderr concurrently and set a client deadline. Use the [JSON Schema](response.schema.json) for the management envelope. Consumers should ignore unknown fields and reject unsupported major schema versions. Human text is diagnostic and may change.

| Command | Behavior |
| --- | --- |
| `install` | Copy this build to the per-user location and configure Windows user PATH. On Unix, `--configure-shell` opts into a marked startup block. Returns installation status plus `binary_changed` and `path_changed`. |
| `install --check` | Read-only. Inspect `installed`, `managed`, `version`, `executable`, `path_configured`, `path_managed`, `on_path`, `active` and `hint`. A successful inspection can report an absent installation. |
| `keys` | Returns `keys[]` with signing fingerprint, primary fingerprint, GnuPG keygrip and UID. UID comes from GPG colon output and can be escaped. |
| `init` | Register and enable. Use `--key`, `--backend`, `--timeout`, `--gpg-path` and `--password-stdin` as needed. Reuses an available registration on ordinary repeated setup. |
| `enable` / `disable` | Install or remove a managed Git include. Default scope is local. |
| `status` | Inspect effective configuration and whether the selected credential can be read. No signature is generated. |
| `doctor` | Include GPG path, version, home, available key count, Git config path and state directory. `--gpg-path` tests a discovery override. |
| `test` | Sign and verify a fresh challenge using the registered executable and key. |
| `sign` | Binary stdin to detached ASCII armor on stdout. No JSON success envelope. |
| `lock` / `unlock` | Block or resume signing. Supply a password to restart a memory session. Persistent unlock checks vault access. |
| `agent start` / `agent stop` / `agent status` | Start, stop or query the selected memory profile. Start can take `--password-stdin`. |
| `forget` | Delete one enrollment. Enabled repositories using it fail closed. |
| `uninstall` | Restore recorded scopes, remove the self-installed binary and undo owned PATH changes. Returns `installation_removed`. With `--purge`, forget all registrations for the active GnuPG home. |

`--global` targets user Git settings. `--local` is the default and reads effective settings, including inherited values. A global configuration may be overridden inside a repository. `--key` takes a complete hexadecimal fingerprint. Use the exact signing subkey fingerprint when multiple keys match. After setup use the returned fingerprint, especially outside a repository or after disabling a scope. No private keys or passwords appear in responses.

## Example client

```python
import json
import subprocess

def register(executable, repo, fingerprint, password_bytes):
    args = [executable, "init", "--non-interactive", "--json",
            "--key", fingerprint, "--password-stdin"]
    proc = subprocess.run(args, cwd=repo, input=password_bytes,
                          capture_output=True, timeout=55)
    reply = json.loads(proc.stdout)
    if reply["schema_version"] != 1:
        raise RuntimeError("Unsupported response schema")
    if proc.returncode != 0 or not reply["ok"]:
        raise RuntimeError(reply["error"]["code"])
    return reply["data"]
```

Acquire password bytes through your own protected input channel. Never interpolate them into a command or diagnostic. Send 1–4096 bytes without NUL, CR or LF. A single trailing LF or CRLF is accepted. A password input pipe must reach EOF. Handle `backend == "memory"` by offering an explicit unlock action on future sessions.

```json
{"schema_version":1,"ok":true,"data":{"enabled":true,"scope":"local","backend":"memory","fingerprint":"0123456789ABCDEF0123456789ABCDEF01234567","credential_available":true,"locked":false}}
```

| Exit | Stable error code | Client action |
| --- | --- | --- |
| 0 | Success | Inspect data. Status can succeed while locked. |
| 2 | INVALID_INPUT | Check flags, length and input channel. |
| 3 | KEY | Choose a protected local signing key. |
| 4 | GPG | Check passphrase, GPG installation, key validity or signature. |
| 5 | LOCKED | Offer unlock or enrollment. |
| 6 | BACKEND | Check OS vault or memory agent access. |
| 7 | TIMEOUT | Check stalled input or signing process. |
| 8 | CONFLICT | Inspect Git changes or wait for a concurrent operation. |
| 9 | GIT | Check working directory and Git. |
| 10 | IO | Inspect local files, pipes and executable access. |
| 11 | STATE | Inspect metadata or protocol version. |

## Git interface

Git invokes SignRelay directly for `--status-fd=2 -bsau FINGERPRINT!`. The bridge accepts only its Git argument patterns. Signing emits armor on stdout and SIG_CREATED on stderr. Detached verification with `--verify SIGNATURE -` relays GPG status to stdout and human diagnostics to stderr, even if SignRelay is locked. Git and direct signing accept at most 32 MiB of data per request. The default sign deadline is 15 seconds. Store a value from 1 to 300 using `init --timeout SECONDS`. Direct sign and test support per-call deadlines. Verification has a 15-second ceiling. Management operations can take longer.

Use the CLI as the compatibility boundary. The Rust core, files and local IPC protocol are internal. SignRelay never sends network requests on behalf of an integration.
