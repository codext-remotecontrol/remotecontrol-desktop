# Releasing RemoteControl

A tag `v2.x.y` builds, signs, notarizes and publishes RemoteControl for macOS, Windows and Linux. Installed apps
update themselves from the new release, and the website's download links point to it as soon as it is published.

## Cut a release

```sh
scripts/bump-version.sh 2.0.1          # sets the version everywhere and commits "Release v2.0.1"
git tag v2.0.1
git push origin HEAD v2.0.1            # the branch and the tag
```

`bump-version.sh` sets the version in `apps/desktop/package.json`, `apps/desktop/src-tauri/tauri.conf.json` (unless
it points to `../package.json`), the workspace `Cargo.toml`, `apps/desktop/src-tauri/Cargo.toml` (unless it inherits
the workspace version) and `Cargo.lock`. The release fails at once when the tag and these files disagree
(`scripts/check-version.sh 2.0.1` checks it locally).

Pre-releases: a tag like `v2.1.0-rc.1` is published as a pre-release that is never marked latest, so neither the
website nor installed apps pick it up. Its version files may say `2.1.0-rc.1` or `2.1.0`.

Then watch the run under Actions, "Release". It takes about 15 minutes (measured with the first app build on 2026-12-05; tag builds start without a Rust cache, so it grows with the app).

## What the workflow does

`.github/workflows/release.yml`, all on GitHub-hosted runners:

| Job | Runner | Result |
|---|---|---|
| Prepare | ubuntu-24.04 | Checks the tag against the version files, the signing secrets (certificate team and expiry, Azure login) and that the tag isn't released yet |
| Tests | ubuntu-24.04, macos-15, windows-2025 | `cargo test --workspace`, the frontend's lint/check/test/build scripts, the desktop crate's tests |
| macOS (universal) | macos-15 | `RemoteControl.app` for Apple Silicon and Intel, signed with the Developer ID, notarized and stapled; the DMG signed, notarized and stapled; the update bundle `.app.tar.gz` |
| Windows (x64, arm64) | windows-2025, windows-11-arm | NSIS installers; the app, the uninstaller and the installer are signed through Azure Artifact Signing and checked with Authenticode |
| Linux (x86_64, aarch64) | ubuntu-24.04, ubuntu-24.04-arm | AppImage, deb, rpm |
| Publish | ubuntu-24.04 | Runs only when every job above succeeded: checks every updater signature against the public key in `tauri.conf.json`, creates a draft release, uploads all files, checks their sizes and SHA-256 on GitHub, publishes and marks it latest (unless a newer release is already latest). On a failure or cancel it deletes the draft |
| Verify | macos-15, windows-2025, ubuntu-24.04 | `verify-downloads.yml`: downloads every stable file through `releases/latest/download/`, compares size and SHA-256, runs `spctl`/`codesign`/`stapler` on the DMG and the update bundle, Authenticode on the Windows installers and updates, checks the Linux packages and every `latest.json` signature against the updater public key |

All or nothing: when any build or test fails, nothing is published. A passing failure (network, notarization
service) only needs "Re-run failed jobs"; the successful jobs are kept. A fix in the code needs a new commit, the tag
moved to it and a new run (a re-run builds the old commit, and the publish job refuses a tag that moved).

`verify-downloads.yml` also runs every morning against the latest release and opens an issue when a download fails.

### Release files

Versioned files from Tauri (`RemoteControl_2.0.1_universal.dmg`, `RemoteControl_2.0.1_x64-setup.exe`, ...) plus
copies under stable names, which the website links as
`https://github.com/codext-remotecontrol/remotecontrol-desktop/releases/latest/download/<name>`:

| Stable name | Contents |
|---|---|
| `RemoteControl-macOS.dmg` | universal DMG |
| `RemoteControl-Windows-x64.exe`, `RemoteControl-Windows-arm64.exe` | NSIS installers |
| `RemoteControl-Linux-x86_64.AppImage`, `RemoteControl-Linux-aarch64.AppImage` | AppImages |
| `RemoteControl-Linux-amd64.deb`, `RemoteControl-Linux-arm64.deb` | Debian/Ubuntu packages |
| `RemoteControl-Linux-x86_64.rpm`, `RemoteControl-Linux-aarch64.rpm` | Fedora/openSUSE packages |
| `SHA256SUMS.txt` | SHA-256 of every file |
| `latest.json` | the updater manifest |

`latest.json` (endpoint `.../releases/latest/download/latest.json`) has entries for `darwin-aarch64` and
`darwin-x86_64` (both the universal `.app.tar.gz`), `windows-x86_64`, `windows-aarch64` (the signed installers) and
`linux-x86_64`, `linux-aarch64` (the AppImages), each with the versioned file's URL and its updater signature.

The release notes are a download table and the commits since the previous `v*` tag (a stable release skips
release candidates).

### Dry run

Actions, "Release", "Run workflow": pick a branch, enter a tag (e.g. `v2.0.1-rc.1`), keep "Dry run" ticked. Or:

```sh
gh workflow run release.yml --ref v2 -f tag=v2.0.1-rc.1 -f dry_run=true
```

(While `release.yml` is not on the default branch `main` yet, GitHub only finds it by its ID: `gh workflow run 442296362 ...`.)

It builds the existing tag, or the branch when the tag doesn't exist yet, signs and notarizes everything, and
publishes a pre-release that is not marked latest (the website and the updater ignore it). Delete it afterwards;
`--cleanup-tag` also deletes the tag, so leave it out when the tag existed before the dry run:

```sh
gh release delete v2.0.1-rc.1 --cleanup-tag --yes
```

A dispatch with "Dry run" unticked releases for real, like a pushed tag.

## Secrets

Repository secrets (Settings, Secrets and variables, Actions). The official repository fails instead of shipping
anything unsigned; a fork without them builds unsigned files with warnings.

| Secret | What it is |
|---|---|
| `TAURI_SIGNING_PRIVATE_KEY` | Updater signing key (minisign, from `pnpm tauri signer generate`). Its public key is `plugins.updater.pubkey` in `tauri.conf.json`. Losing it means installed apps can never update again: keep a copy in the vault |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Its password |
| `APPLE_CERTIFICATE` | Base64 of the `.p12` export of "Developer ID Application: Codext GmbH (STSYBH724K)" with its private key |
| `APPLE_CERTIFICATE_PASSWORD` | Password of that `.p12` |
| `APPLE_SIGNING_IDENTITY` | `Developer ID Application: Codext GmbH (STSYBH724K)` |
| `APPLE_TEAM_ID` | `STSYBH724K` |
| `APPLE_API_ISSUER` | App Store Connect API issuer ID (notarization) |
| `APPLE_API_KEY` | App Store Connect API key ID |
| `APPLE_API_KEY_P8` | Contents of that key's `AuthKey_<id>.p8` |
| `AZURE_TENANT_ID` | Entra ID tenant of the Azure Artifact Signing account |
| `AZURE_CLIENT_ID` | App registration with the role "Artifact Signing Certificate Profile Signer" on the certificate profile |
| `AZURE_CLIENT_SECRET` | Client secret of that app registration |
| `WINDOWS_SIGNING_ENDPOINT` | Region endpoint of the signing account, `https://neu.codesigning.azure.net/` |
| `WINDOWS_SIGNING_ACCOUNT` | Artifact Signing account, `codext-godmode` |
| `WINDOWS_SIGNING_PROFILE` | Certificate profile, `godmode-bot` (publisher "Codext GmbH") |

The `CSC_*` and `FTP_*` secrets belong to the old Electron releases and are not used.

### Rotate the Azure client secret

The Prepare job fails with "Azure refuses AZURE_CLIENT_ID/AZURE_CLIENT_SECRET" once it has expired.

1. Azure portal, Microsoft Entra ID, App registrations, the app with the client ID of `AZURE_CLIENT_ID`,
   Certificates & secrets, New client secret (24 months at most).
2. `gh secret set AZURE_CLIENT_SECRET -R codext-remotecontrol/remotecontrol-desktop` and paste the value.
3. Delete the old secret in Azure. Re-run the failed release, or check with a dry run.

The signing certificate itself is managed by Azure (renewed every few days); nothing to rotate there. The identity
validation of Codext GmbH in the Artifact Signing account must stay valid.

### Renew the Apple certificate

Developer ID certificates last five years; the release warns 45 days before the end and fails afterwards. Signed
releases stay valid after expiry thanks to the timestamp.

1. developer.apple.com, Certificates, "+", Developer ID Application (Account Holder role needed), upload a CSR made
   with Keychain Access, Certificate Assistant.
2. Install the downloaded certificate, then in Keychain Access export it together with its private key as `.p12`
   with a password.
3. Set the secrets:
   ```sh
   base64 -i DeveloperID.p12 | gh secret set APPLE_CERTIFICATE -R codext-remotecontrol/remotecontrol-desktop
   gh secret set APPLE_CERTIFICATE_PASSWORD -R codext-remotecontrol/remotecontrol-desktop
   ```
   `APPLE_SIGNING_IDENTITY` stays the same unless the company name changes.
4. Check with a dry run.

The App Store Connect API key (`APPLE_API_*`) doesn't expire; when it is revoked, create a new one under Users and
Access, Integrations, App Store Connect API (role Developer), and set `APPLE_API_KEY` and `APPLE_API_KEY_P8`.

## Scripts

| Script | Purpose |
|---|---|
| `scripts/bump-version.sh` | Sets the version in all version files and commits |
| `scripts/check-version.sh` | Checks the version files against a release version |
| `scripts/windows-sign.sh` | Authenticode signing through Azure Artifact Signing with jsign (the Tauri `signCommand`) |
| `scripts/windows-verify.ps1` | Authenticode check: valid chain, signer Codext GmbH, timestamp |
| `scripts/macos-verify.sh` | Developer ID, hardened runtime, timestamp, notarization ticket, Gatekeeper, architectures |
| `scripts/release-stage.sh` | Collects a platform's bundles under versioned and stable names, with its `latest.json` entries |
| `scripts/release-latest-json.sh` | Merges the entries into `latest.json` |
| `scripts/release-notes.sh` | Download table and the changes since the previous release |
| `scripts/release-upload.sh` | Uploads release files with retries |
| `scripts/release-verify.sh` | Downloads release files and compares them with the release and `SHA256SUMS.txt`, checks `latest.json` |

## When something fails

- **Version mismatch**: run `scripts/bump-version.sh <version>`, commit, move the tag
  (`git tag -f v2.0.1 && git push -f origin v2.0.1`) as long as nothing was published.
- **Notarization**: the log shows Apple's verdict; `xcrun notarytool log <id>` lists the files Apple rejected.
- **"already released"**: a published release for that tag exists. Release a new version instead; installed apps
  may already have downloaded the old files.
- **Verify failed after publishing**: the release is live. Look at the failing check; when a file is broken, delete
  the release (the previous one becomes latest again) and release a new patch version.

## Repository protections (set 2026-12-05)

- Workflow tokens are read-only by default; only the release `publish` job gets `contents: write` (plus
  `id-token`/`attestations` for provenance). CI checkouts don't persist credentials.
- Ruleset "Release tags are immutable": `v*` tags can't be moved or deleted except by repository admins. Delete a
  dry-run tag by hand (`gh release delete <tag> --yes --cleanup-tag` as an admin).
- Every release file gets a signed build provenance attestation. Users can check a download with
  `gh attestation verify RemoteControl-macOS.dmg -R codext-remotecontrol/remotecontrol-desktop`.
