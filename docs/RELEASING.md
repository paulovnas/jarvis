# Mutira releases and updates

New builds and releases target macOS Apple Silicon (`aarch64-apple-darwin`) through [GitHub Releases](https://github.com/paulovnas/mutira/releases). Previous Windows and Linux installers are available in the release history. Beta installations accept previews and stable releases. Stable installations only accept stable releases. Clients look for their platform manifest in published releases.

## Publish a macOS release

Start from a clean, committed `main` with Bun, Git, an authenticated GitHub CLI, Rust with Clippy and the native build prerequisites. On macOS, install the Xcode Command Line Tools, CMake and Ninja. Before publication, push the intended source separately so the remote `main` points to the local source commit.

```sh
bun run release 2.0.8 --notes-file path/to/notes.md
```

The launcher reads the remote branch and tag IDs with `git ls-remote` and builds the release commit from the local checkout. It synchronizes the version in package.json, Tauri and Cargo, creates the version commit and runs locked dependency installation, `bun run check`, `cargo clippy --locked --all-targets -- -D warnings` and the complete Rust test suite locally. Rust tests use two threads. After the checks, it verifies HEAD, branch and working tree again, creates an annotated tag recording the validated commit, atomically pushes the commit and tag, and dispatches **Release macOS** (`release-macos.yml`).

The `Jarvis-Local-Checks-v1` tag trailer is the maintainer's declaration that all local gates passed for its SHA; it is not a remote test run or a signed attestation. It is excluded from public release notes. There is no skip-checks flag. A retry can reuse the declaration only while the tag points to the same validated commit.

```sh
bun run release 2.0.8 --dry-run
gh run list --workflow release-macos.yml
gh run watch RUN_ID --exit-status
```

The dry-run reads the local checkout. For publication, pass a notes file or let GitHub generate the release notes. Use canonical SemVer without a leading `v` in the launcher. Previews use `-beta`. Advance the version for the next preview. Published versions and existing tags are never overwritten. The launcher schedules the build. A successful publish job confirms delivery.

## CI and publication boundaries

The release build runs on `macos-15` for `aarch64-apple-darwin`. The publication job downloads that build's artifact by name.

1. Validate the official repository, `main`, tag ancestry, commit and matching versions.
2. Match the tag's local validation declaration to the source SHA before publication. The workflow loads the launcher from its main revision first, then selects the requested source tag. Install locked dependencies and prepare the native toolchain. Tauri compiles the frontend and native application for the release bundle. The full test suites run locally before the tag.
3. Build the macOS app and DMG using the existing identity imported into a temporary Keychain. Sign the updater archive with the existing Tauri updater key.
4. Verify the Apple signer fingerprint, app and DMG signatures, and the updater signature against the public key embedded in Jarvis.
5. Upload the package and build metadata to CI with seven-day retention. Remove temporary macOS keys even after failures.
6. The publication job verifies the version, commit, target and updater signature again, generates the manifests and uploads the Mac assets to a draft. It promotes the draft only when the asset set and file sizes match.

Only the publication job has repository contents write permission. The build uses the protected `macos-release` environment and gives Apple secrets to the signing and verification steps. The release workflow runs from `main` of the official repository. Actions are pinned by commit SHA.

**Native integrations** (`native-validation.yml`) is a separate, read-only CI workflow for changes to native sources, scripts, manifests, lockfiles or workflows on pushes to main and pull requests. It compiles on macOS and runs focused suites for processes, terminals, shell/sandbox, credentials, notifications, MCP subprocesses, Claude CLI and updates. A comparison of the changed manifests skips commits that only update Jarvis's version. Dependency and configuration changes run the suites, as does manual dispatch.

The Mac packages use the existing Apple signing identity and Tauri updater signature. Apple notarization requires separate configuration.

## Validate without publishing

In **Actions → Release macOS → Run workflow**, use `main`, leave the tag empty and disable `publish`, or run:

```sh
gh workflow run release-macos.yml --ref main -f publish=false
```

The workflow produces Mac packages and verifies their signatures in CI. Use **Native integrations → Run workflow** to rerun the macOS integration tests.

## Signing setup and recovery

The existing Mac with the original signing identity can configure the protected GitHub environment with:

```sh
bun run release:setup
```

This reads `~/.jarvis/release/updater.key` and verifies its `.pub` against `plugins.updater.pubkey`. Alternatively, `TAURI_SIGNING_PRIVATE_KEY` can point to a key file with its `.pub` beside it. Set `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` for an encrypted key.

Setup exports only the selected Apple identity to a temporary password-protected PKCS#12, sends secrets through GitHub CLI stdin and removes temporary files. macOS may request Keychain access. With multiple identities, select the original fingerprint through `APPLE_SIGNING_IDENTITY`. Setup refuses an environment allowing other branches and preserves existing protection rules.

| Secret in `macos-release` | Purpose |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | Existing updater private-key contents. |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Optional updater key password. |
| `APPLE_CERTIFICATE` | Original Apple identity and private key as base64 PKCS#12. |
| `APPLE_CERTIFICATE_PASSWORD` | PKCS#12 password. |
| `APPLE_SIGNING_IDENTITY` | Original certificate SHA-1 fingerprint. |

Keep secure backups of the secrets outside Git. Replacing the updater key breaks trust for existing installations.

## Failure and retry

A failed local gate leaves the version commit locally but creates no tag and sends nothing to GitHub. Fix and commit any code changes, synchronize main and rerun the release command. If the failure was transient, the unchanged local version commit can be retried directly; the gates run again.

A missing Mac asset or failed signature check prevents publication. Inspect Actions logs, then rerun **all jobs** for transient failures so the publish job receives the Mac artifact for that attempt. If dispatch failed after push, repeat the launcher command while the validated tag points to HEAD and omit the notes file on the retry. If `main` advanced, manually dispatch on `main` with the original validated tag and `publish=true`. Use `publish=false` to compile an older tag without the local validation declaration.

An incomplete draft can be resumed. Code corrections require a new version after publication. To remove a problematic release from update discovery without changing installed apps:

```sh
gh release edit vVERSION --draft
```

Publish fixes with a higher version; the updater does not downgrade.

## Published files and client behavior

Each macOS release contains five assets.

- macOS DMG, `.app.tar.gz` updater package and `.app.tar.gz.sig`.
- `latest.json` and `latest-darwin-aarch64.json`, both containing the `darwin-aarch64` updater entry.

Both manifests contain the updater URL and signature alongside the version, date and notes. The updater only accepts assets under the corresponding `v<version>` tag in the official repository, including the former `paulovnas/jarvis` URLs in published manifests. Build metadata stays in CI artifacts.

Mutira 2.1.0 checks for the former repository name in asset URLs. Upgrading from that version after the GitHub rename requires installing the next release from its DMG. Subsequent upgrades use automatic discovery in `paulovnas/mutira`.

The update UI shows download progress and verifies the package before installation. Agents, compactions, terminals and Core installations must finish first. New executions are blocked during the update and layout preferences are persisted.

Install Mutira on macOS by copying the app from the DMG to Applications. The new process confirms native-window creation with the expected version and a temporary local handshake. If reopening fails, the previous window offers a retry using the downloaded package. In-place updates require a writable installed app.

Unit tests cover channel and platform discovery, signed manifests, asset sets, version and commit mismatches, tampering, launcher guards and the update UI. Verify an upgrade between two installed versions on macOS to exercise the native restart.

## References studied

Codex's `rust-ci.yml` and `rust-release.yml` separate validation from release construction, and `rust-release-provisioned-macos.yml` verifies signed Apple artifacts. OpenCode's `publish.yml` and OMP's `ci.yml` bind platform assets to the build before publication. Jarvis applies those patterns with local checks, native macOS validation, and a publish job that verifies the artifacts before promotion.
