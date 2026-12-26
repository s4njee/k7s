#!/usr/bin/env bash
#
# dev/check-version.sh — the application version files must agree, and on a tag push
# the tag must too (B69).
#
# This gate runs in CI and before dev/bump.sh to keep both front ends and the
# shared core on the release version.
#
# CI tag check: when GITHUB_REF_TYPE=tag (a `v*` tag push), the tag's version
# must equal the files'. A tag of v0.6.0 pointing at a tree that says 0.5.0 is
# a release nobody intended.
#
# Usage:  dev/check-version.sh           # exit 0 on consistency, 1 otherwise

set -euo pipefail
cd "$(dirname "$0")/.."

read_version() {
  case "$1" in
    *.json) sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$1" ;;
    *.toml) sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$1" ;;
  esac | head -1
}

pkg=$(read_version package.json)
[[ -n "$pkg" ]] || { echo "could not read the version in package.json" >&2; exit 1; }
for file in src-tauri/tauri.conf.json src-tauri/Cargo.toml crates/k7s-core/Cargo.toml crates/k7s-gpui/Cargo.toml; do
  version=$(read_version "$file")
  if [[ "$version" != "$pkg" ]]; then
    echo "$file has version '$version', expected '$pkg' from package.json" >&2
    exit 1
  fi
done

echo "versions agree: $pkg"

# On a tag push, the tag name is the source of truth for the release version.
if [[ "${GITHUB_REF_TYPE:-}" == "tag" ]]; then
  tag="${GITHUB_REF_NAME#v}"
  if [[ "$tag" != "$pkg" ]]; then
    echo "tag v$tag disagrees with the tree's version $pkg" >&2
    exit 1
  fi
  echo "tag matches: v$tag"
fi
