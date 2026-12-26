#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
packager="${CARGO_PACKAGER_BIN:-cargo-packager}"
umask 077
fixture="$(mktemp -d "${TMPDIR:-/tmp}/k7s-signed-update.XXXXXX")"
trap 'rm -rf "$fixture"' EXIT

mkdir -p "$fixture/bin" "$fixture/packages"
printf '#!/bin/sh\nprintf '\''%%s\\n'\'' 0.6.1\n' > "$fixture/bin/k7s-gpui"
chmod +x "$fixture/bin/k7s-gpui"
cat > "$fixture/config.toml" <<'TOML'
name = "k7s-gpui"
product-name = "k7s GPUI"
identifier = "io.k7s.gpui"
version = "0.6.1"
binaries-dir = "bin"
[[binaries]]
path = "k7s-gpui"
main = true
TOML

"$packager" packager signer generate --ci --password "" --path "$fixture/fixture.key" > "$fixture/keygen.log" 2>&1
CARGO_PACKAGER_SIGN_PRIVATE_KEY="$fixture/fixture.key" CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD="" \
  "$packager" packager --config "$fixture/config.toml" --formats app --out-dir "$fixture/packages"

cd "$root/crates/k7s-gpui"
K7S_GPUI_UPDATE_FIXTURE="$fixture" cargo test --locked signed_package_replaces_the_app -- --ignored
