#!/usr/bin/env bash
# Cargo Packager 0.11.8 downloads AppRun with owner-only execute permission.
set -euo pipefail
arch="$(uname -m)"
case "$arch" in
  x86_64) digest=f30140a43a0a59e46db21bdefdf749b9e9f2c6946e92afabbacf98b8ae73fb4f ;;
  aarch64) digest=072f17c0895a85c490282fe5395c5007e5fc75da727e553b3b8fb680feb11578 ;;
  *) echo "Unsupported AppImage architecture" >&2; exit 1 ;;
esac
tools="${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage"
mkdir -p "$tools"
download=$(mktemp "$tools/AppRun-$arch.XXXXXX")
trap 'rm -f "$download"' EXIT
curl -fsSL --retry 3 -o "$download" "https://github.com/tauri-apps/binary-releases/releases/download/apprun-old/AppRun-$arch"
printf '%s  %s\n' "$digest" "$download" | sha256sum --check --status
install -m 0755 "$download" "$tools/AppRun-$arch"
