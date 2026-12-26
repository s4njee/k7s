# k7s production backlog

**Goal** — A maintainer can cut a release from a tag, a user can install the
right binary on a clean machine, and that installation can safely update to
the next version.

This expands B70–B72, B83 and B86 in [backlog.md](backlog.md). Check an item
only after recording the tag, commit, CI run and relevant host results in
[verification.md](docs/verification.md). Keep preview packages clearly labelled.

## What to ship

Start with the [documented v0.6.0 downloads](wiki/pages/getting-started/installation.mdx).
That release has no updater manifest. The first signed release must include
manual installation instructions for anyone who cannot update in place.

| Tauri target | User download | Payload referenced by `latest.json` |
| --- | --- | --- |
| macOS Apple Silicon · `darwin-aarch64` | `k7s-macos-arm64.zip` | Signed `k7s.app.tar.gz` |
| Windows 11 · `windows-x86_64` | `k7s_<version>_x64-setup.exe` | Same NSIS installer |
| Ubuntu 24.04 · `linux-x86_64` | `k7s_<version>_amd64.AppImage` | Same AppImage |

Treat the DMG as optional. Reconcile references to MSI, deb and rpm with
the actual build matrix before advertising them. Keep GPUI as a separate
preview until its own install and update tests pass.

## P0 — Produce a complete release from one tag

- [ ] **R1 — Make release candidates buildable.** [bump.sh](dev/bump.sh)
  accepts only `X.Y.Z`, while [packaged e2e](.github/workflows/e2e-nightly.yml)
  listens for `v*-rc.*`. Support `X.Y.Z-rc.N` across the bump script,
  [version check](dev/check-version.sh), lockfiles and package metadata.
  Preserve the final changelog entry when cutting successive candidates.
  **Accept** — Build two RCs and a stable version from clean checkouts with
  locked dependencies. A mismatched tag fails before signing. RCs publish
  as prereleases and leave the stable update endpoint unchanged.
  **Local verification** — The version gate rejected a mismatched tag. Two
  candidates and the stable version produced macOS arm64 debug bundles from
  clean checkouts with locked dependencies. The candidates kept the stable
  notes available for the final changelog entry. Hosted package and publication
  acceptance remains open. See [R1 verification](docs/verification.md#release-candidate-versioning-r1).

- [ ] **R2 — Publish once, after verification.** In [release.yml](.github/workflows/release.yml)
  platform jobs currently attach files independently. Stage all packages in
  CI, then assemble one draft after version checks, audits, tests, kind and
  every required platform build pass. Limit release writes to the publishing
  job and signing credentials to trusted release steps.
  **Accept** — A failed Linux build, failed audit or missing required file
  leaves the previous release current. A rerun can finish the draft without
  duplicating assets. A PR or branch build cannot sign or publish.

- [ ] **R3 — Ship the bytes the updater expects.** Collect each payload with
  its matching `.sig`. The macOS job currently attaches only the ZIP. Preserve
  the signed app archive before the optional DMG step. Match the versioned
  Windows filename instead of the literal `k7s-setup.exe`. Add tests for the
  [manifest generator](dev/updater-manifest.mjs) that compare generated URLs
  with staged files. Generate `SHA256SUMS` from the final signed downloads.
  **Accept** — Each target resolves to exactly one payload on the same tag.
  Missing, duplicate, renamed or modified files block publication. Download
  the published assets and verify every checksum and updater signature.

- [ ] **R4 — Sign the distributable binaries (B70).** Sign and notarize the
  macOS app with Developer ID, staple the ticket and verify the extracted
  download. Measure separate Intel and Apple Silicon builds against a universal
  bundle before adding Intel support. Sign and timestamp the Windows executable
  and installer. Document how Linux users verify the AppImage.
  **Accept** — Gatekeeper accepts the downloaded app, Windows reports the
  expected verified publisher, and a modified AppImage fails verification.
  Missing credentials or failed notarization block promotion to stable.

## P0 — Prove installation and signed updates

- [ ] **R5 — Establish updater key ownership (B72).** Verify that the Tauri
  signing key matches the public key in [tauri.conf.json](src-tauri/tauri.conf.json).
  Keep updater keys separate from OS signing credentials. Document backup,
  rotation and recovery if an installed client cannot trust the next key.
  **Accept** — A test package verifies with the embedded key. A wrong key
  fails before publication. Record the oldest installation that can upgrade
  directly and test the manual path for older builds.

- [ ] **R6 — Install each download on a clean host (B71).** Follow the wiki
  on macOS, Windows 11 and Ubuntu 24.04 without a developer toolchain. Run the
  [platform checklist](docs/verification.md#per-platform-manual-qa-checklist-b71)
  against kind. Include first launch, WebView2 or AppImage prerequisites,
  relaunch and uninstall.
  **Accept** — Record OS, architecture, filename, digest and results per host.
  Confirm the installed app opens a window, connects to kind and reports the
  tagged version. Keep unverified targets in preview.

- [ ] **R7 — Exercise N → N+1 and failure recovery (B72).** Rehearse with two
  signed versions on an isolated feed, then repeat through the published
  endpoint. Check Settings, release notes, install, restart and a second check.
  Test a modified payload, interrupted download, unavailable feed and older
  version on the isolated feed.
  **Accept** — Every supported package upgrades once, preserves preferences
  and reconnects to kind. Failed updates leave N usable. Background checks
  stay quiet offline. A [manual check](src/lib/updates.ts) distinguishes
  failure from “up to date” and offers a retry. No downgrade is offered.

## P1 — Make releases repeatable

- [ ] **R8 — Rehearse withdrawal and repair.** Write a runbook for stopping
  a faulty update, restoring the last good feed, notifying users and shipping
  a higher patch version for machines already affected.
  **Accept** — In staging, a client still on N stops seeing the faulty N+1.
  Both N and N+1 can install N+2 without replacing a published tag.

- [ ] **R9 — Publish GPUI preview packages independently.** The
  [native workflow](.github/workflows/gpui.yml) stages signed packages and
  `gpui-latest.json` for manual upload. Automate attachment to the matching
  draft with distinct asset names and the GPUI key. Account for both feeds
  using GitHub’s latest release when a stable tag omits GPUI.
  **Accept** — Install both apps side by side. Each receives only its own
  packages, rejects the other app’s payload and keeps a working update URL
  across a Tauri-only release.

- [ ] **R10 — Record the 1.0 release decision (B83/B86).** Run two consecutive
  RCs through packaged e2e with outage recovery. Link the host results,
  signatures, upgrade evidence, known issues and tested installation steps
  from the release checklist.
  **Accept** — Both runs pass with zero live-harness failures. Every stable
  download has an install and upgrade result. Review the remaining
  [1.0 gates](backlog.md#b86--documentation-and-launch-gate) before promotion.
