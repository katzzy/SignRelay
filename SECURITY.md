# Security model

## Trust boundary

An unattended signature proves use of the private key. It does not establish who reviewed the change. Git's signing interface accepts arbitrary bytes. Any process running as the user may invoke the CLI directly, access an available vault or sign via an unlocked agent. A repository-scoped include limits automatic configuration only. Use a dedicated OS account and signing subkey for delegated workloads. Restrict write access to the executable, GnuPG installation, state directory, user environment, SSH account and Git configuration.

Do not enable unattended signing in a shared account, an untrusted PR job, or a container that runs arbitrary code with access to the host's vault. Keep untrusted plugins, shell profiles and repository hooks away from the signing account. Consider explicit review or hardware-backed signing for high-assurance releases. Touch-required keys, smartcard stubs, SSH and X.509 signing are outside this tool's scope.

## Data flow

1. Every `enable` requires a freshly supplied passphrase, even for a registered key. Enrollment selects a local signing fingerprint, clears its GnuPG keygrip cache and rejects keys that can already sign without a password. It signs a random challenge using the supplied password and checks the resulting VALIDSIG fingerprint. This can evict an existing GnuPG cache entry. Avoid simultaneous enrollment and external GPG operations on that key.
2. GnuPG receives a single LF-terminated passphrase followed by the exact binary message on an anonymous stdin pipe. The invocation sets batch, no-tty, loopback and passphrase-fd 0. No password is placed in argv, an environment variable or a temporary file. Challenge verification writes only the detached signature to a temporary file. Signing ignores gpg.conf and automatic key retrieval. The agent's own policy still applies.
3. DPAPI binds encrypted bytes to the Windows user and profile ID. Keychain UI is suppressed. systemd-creds uses user scope and disables password requests. Secret Service uses its plain session protocol over a local Unix D-Bus transport, so the session bus and daemon are trusted. SignRelay never invokes Unlock or Prompt. Automatic fallback occurs only during enrollment. Back up the actual OpenPGP key and remember the password independently.
4. Each memory agent gets its credential from a private inherited pipe. The local protocol supports ping, signing and stop only. Windows restricts the pipe to the owner, rejects remote clients and checks the server PID. Unix uses a private-mode socket and checks peer UID. A random per-profile identifier authenticates requests. The agent attempts memory locking and Unix core-dump suppression. Zeroization and memory locking cannot guarantee removal from every library buffer, swap, crash dump, debugger or system backup.
5. SignRelay's lock blocks its signing path and asks GnuPG to clear the selected cache entry. A persistent vault can be reopened by the same user. A crashed agent cannot clear independent GnuPG caches. Forget removes the stored credential without deleting any private key. Neither operation revokes a key or prevents other GPG clients from using it.

## Reporting

Use the project's private vulnerability reporting channel when available. Exclude private keys, passphrases, vault blobs, agent identifiers, configuration backups and sensitive paths. Reproduce issues with disposable test keys. For suspected exposure, isolate the host, stop the agent, remove saved credentials and follow your organization's key rotation or revocation process.
