# k7s production backlog

**Goal** — A maintainer can cut a release from a tag, a user can install the
right binary on a clean machine, and that installation can safely update to
the next version.

This expands B70–B72, B83 and B86 in [backlog.md](backlog.md). Check an item
only after recording the tag, commit, CI run and relevant host results in
[verification.md](docs/verification.md). Keep preview packages clearly labelled.

## What to ship

New tags publish native GPUI packages. The historical
[v0.6.0 Tauri downloads](https://github.com/s4njee/k7s/releases/tag/v0.6.0)
remain available. Document manual installation for users moving to GPUI and
for release candidates built without updater keys.

| GPUI target | User download | Signed payload in `gpui-latest.json` |
| --- | --- | --- |
| macOS Apple Silicon · `macos-aarch64` | `k7s-gpui-macos-arm64.zip` | `k7s-gpui-macos-arm64.app.tar.gz` |
| Windows 11 · `windows-x86_64` | `k7s-gpui_<version>_x64-setup.exe` | Same NSIS installer |
| Ubuntu 24.04 · `linux-x86_64` | `k7s-gpui_<version>_x86_64.AppImage` | Same AppImage |

## P0 — Produce a complete release from one tag

- [ ] **R1 — Make release candidates buildable.** [bump.sh](dev/bump.sh)
  supports `X.Y.Z-rc.N` across the bump script,
  [version check](dev/check-version.sh), lockfiles and package metadata.
  Preserve the final changelog entry when cutting successive candidates.
  **Accept** — Build two RCs and a stable version from clean checkouts with
  locked dependencies. A mismatched tag fails before signing. RCs publish
  as prereleases and leave the stable update endpoint unchanged.
  **Local verification** — The version gate rejected a mismatched tag. Two
  candidates and the stable version produced legacy Tauri macOS arm64 debug bundles from
  clean checkouts with locked dependencies. The candidates kept the stable
  notes available for the final changelog entry. Hosted package and publication
  acceptance remains open. See [R1 verification](docs/verification.md#release-candidate-versioning-r1).

- [ ] **R2 — Publish once, after verification.** The
  [GPUI workflow](.github/workflows/release.yml) stages all packages before
  publishing one draft. It waits for version checks, audits, tests, kind and
  every required platform build. Release writes are scoped to the publishing
  job and updater signing credentials are used on trusted tag builds.
  Verify the complete path on a hosted tag.
  **Accept** — A failed Linux build, failed audit or missing required file
  leaves the previous release current. A rerun can finish the draft without
  duplicating assets. A PR or branch build cannot sign or publish.

- [ ] **R3 — Ship the bytes the updater expects.** The
  [GPUI staging script](dev/gpui/stage-release.mjs) collects a macOS update
  archive and the versioned Linux and Windows installers with their signatures.
  It tests the asset layout and emits `SHA256SUMS` from the final downloads.
  Verify the published assets after a hosted tag run.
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

- [ ] **R5 — Establish updater key ownership (B72).** Configure the GPUI
  signing key and verify it matches the public key embedded in the GPUI build.
  Keep updater keys separate from OS signing credentials. Document backup,
  rotation and recovery if an installed client cannot trust the next key.
  **Accept** — A test package verifies with the embedded key. A wrong key
  fails before publication. Record the oldest installation that can upgrade
  directly and test the manual path for older builds.

- [ ] **R6 — Install each download on a clean host (B71).** Follow the wiki
  on macOS, Windows 11 and Ubuntu 24.04 without a developer toolchain. Run the
  [platform checklist](docs/verification.md#per-platform-manual-qa-checklist-b71)
  against kind. Include first launch, AppImage prerequisites,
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
  stay quiet offline. A [manual check](crates/k7s-gpui/src/ui/updates.rs) distinguishes
  failure from “up to date” and offers a retry. No downgrade is offered.

## P1 — Make releases repeatable

- [ ] **R8 — Rehearse withdrawal and repair.** Write a runbook for stopping
  a faulty update, restoring the last good feed, notifying users and shipping
  a higher patch version for machines already affected.
  **Accept** — In staging, a client still on N stops seeing the faulty N+1.
  Both N and N+1 can install N+2 without replacing a published tag.

- [ ] **R9 — Move new releases to GPUI.** Publish GPUI packages and use
  the GPUI updater feed on new tags. Retain historical Tauri releases and
  document manual installation for users moving from the Tauri app.
  **Accept** — Inspect the first RC's asset list for the three GPUI packages
  and checksums. Confirm the prior Tauri release is still downloadable and
  verify the documented migration on a clean host.

- [ ] **R10 — Record the 1.0 release decision (B83/B86).** Run two consecutive
  RCs through packaged e2e with outage recovery. Link the host results,
  signatures, upgrade evidence, known issues and tested installation steps
  from the release checklist.
  **Accept** — Both runs pass with zero live-harness failures. Every stable
  download has an install and upgrade result. Review the remaining
  [1.0 gates](backlog.md#b86--documentation-and-launch-gate) before promotion.
