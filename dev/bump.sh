#!/usr/bin/env bash
# Update release metadata for X.Y.Z or X.Y.Z-rc.N. Only stable cuts stamp the changelog.
set -euo pipefail
cd "$(dirname "$0")/.."
exec node dev/release-version.mjs bump "$@"
