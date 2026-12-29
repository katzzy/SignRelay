# Development and releases

Use Rust stable (minimum 1.88), Git 2.34+, GnuPG 2.4+ and Python 3.11+. GnuPG is an external dependency. Windows builds target MSVC. Use the latest Visual Studio build tools with the C++ workload and Windows SDK. Building for ARM64 on an x64 host requires the ARM64 C++ toolset too.

## Local checks

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked
python tests/e2e.py
cargo +1.88.0 check --locked --workspace
cargo deny check advisories licenses sources
```

Use python3 where necessary. Set TEST_GPG to the full GPG executable path if the default search finds the wrong installation. On Windows, the suite exercises DPAPI plus memory. On Unix the default is memory. To exercise a specific vault, set TEST_BACKEND to keychain, secret-service or systemd on a disposable test account supporting that backend. Such runs create and delete a real test entry. Use a fresh session bus and test keyring for Secret Service. The test isolates HOME, Git settings, GNUPGHOME and SIGNRELAY_HOME, generates an expiring Ed25519 key and starts disposable agents. Never point the harness at an existing private key directory.

The Rust CLI owns parsing, stdin and presentation. The core library contains Git configuration transactions, bounded child execution, GPG bridge operations, platform vaults and per-key IPC. A backend change must cover setup, silent read, cleanup, failure behavior and a protected-key test. Preserve the JSON envelope and error numbers. Add tests for every new accepted Git invocation and include a negative case. Review Cargo.lock changes with dependency updates.

## Package locally

From the repository root, build for the desired target using its matching toolchain and linker. For example, on Windows x64 run the following.

```sh
cargo build --locked --release --target x86_64-pc-windows-msvc
python scripts/package.py x86_64-pc-windows-msvc --tag v0.1.0
```

With an existing native build, pass `--binary target/release/signrelay.exe` or the corresponding Unix path. The script validates the tag, uses filtered Cargo metadata to generate a CycloneDX 1.5 dependency inventory, bundles documentation and third-party license files, then writes an archive, SBOM and SHA-256 list under dist. The inventory covers resolved Cargo dependencies, including build dependencies. It excludes external Git, GnuPG and OS libraries.

## Release checklist

1. Update workspace version and changelog. Review changes to privileges, secret handling and Git compatibility. Run the checks and inspect native vault results on supported hosts.
2. Push the reviewed commit and matching vX.Y.Z tag to a GitHub repository with Actions, artifact attestations and the required hosted runners enabled. Protect release tags. The workflow runs CI first, then builds x64 and ARM64 for MSVC Windows, GNU Linux and macOS. Linux binaries use Ubuntu 24.04 based runners and may require a recent glibc.
3. The release job checks all twelve archive and SBOM digests, creates provenance attestations and opens a draft with generated notes. Review compatibility, hashes and notes. Test extraction and a signed commit on each target before publishing manually.
4. Compare downloads against SHA256SUMS using `sha256sum -c SHA256SUMS --ignore-missing`, `shasum -a 256 FILE` or PowerShell `Get-FileHash FILE -Algorithm SHA256`. For GitHub provenance use `gh attestation verify FILE --repo OWNER/REPO`. These attestations do not provide Apple notarization or Authenticode signing.

Submit changes with a focused description, relevant test evidence and any compatibility impact. Do not include real credentials, state files or personal Git configuration.
