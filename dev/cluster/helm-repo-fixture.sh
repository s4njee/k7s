#!/usr/bin/env bash
# Serve two versions of fixture-app on localhost for Helm workflow checks.
# Usage: ./dev/cluster/helm-repo-fixture.sh DIRECTORY [PORT]
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="${1:?Choose a directory for the packaged charts}"
PORT="${2:-18093}"
mkdir -p "$REPO"
helm package "$HERE/charts/fixture-app" --destination "$REPO" --version 0.1.0 --app-version 1.0.0
helm package "$HERE/charts/fixture-app" --destination "$REPO" --version 0.2.0 --app-version 1.1.0
helm repo index "$REPO" --url "http://127.0.0.1:$PORT"
exec python3 -m http.server "$PORT" --bind 127.0.0.1 --directory "$REPO"
