#!/usr/bin/env bash
# Check release metadata and lockfiles, and match the source version to any release tag.
set -euo pipefail
cd "$(dirname "$0")/.."
exec node dev/release-version.mjs check
