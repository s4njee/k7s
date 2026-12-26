# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

**Versioning.** A minor version (0.x) advances per release-map row in
[`backlog.md`](backlog.md) — each row is one themed release; a patch
(0.x.y) is a bug fix. Run `dev/bump.sh X.Y.Z-rc.N` before tagging a release
candidate. Candidate builds keep the notes in `[Unreleased]`. Run
`dev/bump.sh X.Y.Z` for the stable cut, then commit and tag `vX.Y.Z`.
CI checks that the tag, app metadata and lockfiles carry the same version.

## [Unreleased]

### Changed

- New releases ship GPUI packages for Apple Silicon, Linux x86-64 and Windows
  x86-64. Previous Tauri downloads remain available in releases through v0.6.0.

### Fixed

- Release checks preserve the extension script hash on Windows and wait for
  metrics-server before testing Service forwards. The reference harness now
  resolves Endpoints and EndpointSlices.
- Updated the Kubernetes client, updater and dependency lockfiles to use
  versions that pass the Tauri dependency audit.
- Column reordering works across table headers and stays in sync with the
  column menu. Saved views restore the saved column configuration and sort.
- Helm-owned metadata is read-only in Properties and rejected by the backend.
- Opted-in port-forward presets restart on their own cluster after reconnect.
  Service forwards select a published TCP port by default.
- Diagnostics exports include scoped watcher health and typed Kubernetes
  errors. The settings export includes only diagnostic preferences.

## [0.6.0] - 2026-08-18


### Added

- Cluster overview (B79) with capacity, node readiness, workload health,
  recent warnings and the most urgent Problems.
- Per-cluster saved views (B60) accessible from the toolbar or ⌘K.
- Configurable table columns and CSV export (B87).
- Label and annotation editing, RBAC-aware actions and kubectl previews (B88).
- Port-forward manager with editable local ports and reconnect presets (B89).
- Component contract tests, kind integration CI and nightly packaged-app
  smoke tests (B83).
- Keyboard navigation, modal focus management and axe coverage in both
  palettes (B84).
- Integrated kubectl terminal (B82): ⌘T (or the statusbar "❯ terminal" pill)
  opens a per-cluster terminal that spawns your shell on a real pty
  (portable-pty — the VS Code/Lens-style crate) with `KUBECONFIG` pointed at a
  temp single-context file, so `kubectl` targets the viewed cluster with zero
  setup. The login-shell PATH is resolved at spawn (so a Finder-launched app
  finds kubectl and its exec plugins), a missing kubectl is called out with
  per-OS install hints, and the temp kubeconfig is 0600, deleted on close and
  swept at boot (the nodeshell discipline). Closing a tab or disconnecting the
  cluster terminates the shell itself (a pty child wouldn't die on its own),
  and an opening terminal grabs the keyboard. Multiple terminals with
  cluster-badged tabs, reusing the existing xterm/shell plumbing end to end.
- Local connection resilience and typed failure states (B74-L): command errors
  now serialize as a typed envelope — a stable `code`, a safe human `message`,
  whether it's retryable, and a specific next `action` — with the raw backend
  text kept in `detail` (diagnostics only, never the primary message), so a 403
  reads "permission denied — ask for the missing RBAC role" instead of a raw
  API string. Per-kind watcher health (`starting | live | backoff | forbidden |
  stopped`) streams to the UI: a forbidden kind shows a banner + nav dot and is
  never mistaken for a healthy empty table, and a backoff kind shows its
  last-update age. An unreachable cluster is now *stale*, not disconnected —
  rows are retained with an age, the switcher/status bar show an amber stale
  badge, and the next successful probe clears it automatically. Retry works at
  the kind and cluster level without dropping rows, and exec-credential plugins
  are exercised by a live harness (success, expiry re-exec, missing binary, bad
  output) with the login PATH resolved at boot so they work in a packaged app.
- Helm write path, phase 1 (B81): **rollback** and **uninstall**. A release's
  History panel now has a per-revision "roll back" button (like a Deployment's
  ReplicaSets), which applies that revision's stored manifest via server-side
  apply and writes a new revision Secret exactly as `helm rollback` does — the
  previously-deployed revision flips to superseded, so `helm history` reads the
  rollback in both directions and a later `helm rollback`/`upgrade` works
  without an SSA conflict. Uninstall is a context-menu action whose confirm
  enumerates the objects the chart installed before deleting them and the
  release's revision Secrets. The fixture gains a minimal chart
  (`dev/cluster/charts/fixture-app` + `dev/cluster/helm-fixture.sh`) and a
  write harness (`helm_write_check`) proving the interop against a real Helm
  4.2.3.
- Kind coverage sweep (B80): HorizontalPodAutoscalers (REFERENCE/TARGETS
  columns, tone on `ScalingLimited`), PodDisruptionBudgets (B61's MIN/MAX
  AVAILABLE, CURRENT HEALTHY, DISRUPTIONS ALLOWED), NetworkPolicies, ResourceQuotas
  (used/hard REQUEST/LIMIT like `kubectl get -o wide`), LimitRanges, and the
  Mutating/ValidatingWebhookConfigurations — each with a properties panel. The
  pod panel now answers which PDBs cover it and which NetworkPolicies select it;
  the Namespace panel shows its quota fill (used vs hard, toned at 80%/100%);
  and the drain confirm shows the PDB math *before* committing (a node's
  evictable pods, each budget's allowed disruptions), so a drain that would
  stall on a PDB is visible in advance. The fixture cluster and live harnesses
  (`kinds_check`, `related_links_check`, `drain_check`) cover the new tables and
  every new reference link.
- Automatic updates (B72): `tauri-plugin-updater` with its own Ed25519 signing
  keypair, a passive check in Settings ("Software updates" — current version +
  check/install/restart) and a quiet statusbar badge when a newer version
  exists. The release workflow signs updater artifacts and publishes the
  `latest.json` manifest when `TAURI_SIGNING_PRIVATE_KEY` is a CI secret;
  without it, builds are unchanged and updates simply aren't offered.
- Windows/Linux build scaffolding (B71): CI matrix producing NSIS/MSI and
  AppImage/deb/rpm, a session-end window-state save on Windows, kubeconfig
  separator tests that run on the matrix, and a per-platform QA checklist in
  `docs/verification.md`.
- Diagnostics & supportability (B73): rotating log file under the app log dir
  with a live Settings log-level control; frontend errors (window,
  unhandled-rejection, ErrorBoundary) forwarded to the same log; **File →
  Export Diagnostics…** zips the log tail, versions, redacted settings and the
  last error — scrubbed of server URLs, tokens, secret values and paths, safe
  to attach to a bug report; and opt-in crash reporting (panics + render errors
  only, off by default, no analytics/telemetry — the README says so as a
  feature).
- Security hardening (B75): a real CSP (`default-src 'self'` + the
  style/font/img/connect/worker carve-outs CodeMirror/xterm/plotly and the
  Tauri IPC need, with a dev-only relaxation for vite HMR); the capability set
  narrowed to the explicit minimum the frontend uses; `cargo audit` + `pnpm
  audit` gates and Dependabot in CI; a SECURITY.md with a disclosure contact;
  and a regression test pinning that a hostile pod name renders as text, not
  HTML (there is no `dangerouslySetInnerHTML` anywhere).
- Multi-cluster backend (B76): `ClientManager` is now keyed by cluster — several
  contexts connect side-by-side, each with its own lifecycle (`disconnect(cid)`
  tears down one cluster's watchers/streams/forwards, never anyone else's).
  Every event channel is namespaced by cid (`resource-update:{cid}`,
  `watch-status:{cid}`, `log-line:{cid}:{streamId}`, …) and every command takes
  the cluster id; the frontend passes a single active cid, so switching reuses
  a live connection (no teardown, the backend replays its retained snapshots).
  The store stays single-cluster — the cid-keyed UI is B77. Watch budgets
  deferred to B77. Manager lifecycle unit tests + a live `multi_cluster_check`
  harness.
- Multi-cluster UI (B77): the store is now cid-keyed (rows, metrics, forwards,
  drains, problems, cluster status, nav/namespace/detail per cluster), so
  switching between connected clusters is instant — no teardown, every panel
  re-points at the selected cluster's retained data. The sidebar gains a compact
  **cluster rail** (initial + colour, connection dot, worst-problem tint;
  ⌘1–9 to switch), the Problems view has an "all clusters" scope, notifications
  name their cluster, port-forwards and the detail header are badged by cluster,
  Settings has a per-cluster default namespace, and demo mode now produces
  per-cluster data (a same-named `default/web` pod with distinct status per
  cluster — the no-leakage fixture).
- Scale for the 10k-object cluster (B78): the row path is now **delta-driven** —
  watchers accumulate the changed uids from watch events and emit `upserts`/
  `deletes` keyed by uid instead of re-serialising a full snapshot every
  debounce tick, with a periodic full-snapshot resync as the escape hatch
  (watcher start, the Events kind, and re-switch still send snapshots). The
  store applies deltas by uid; `deriveProblems` is memoised by kind. The table
  only renders the virtual window (`React.memo` on rows, the scroll window
  memoised to row granularity), and high-churn channels (`resource-update`,
  per-node stats) are subscribed for the **active cluster only** — an unviewed
  background cluster costs no IPC while its low-churn rail channels stay live.
  Property tests pin delta ≡ snapshot on both sides.

## [0.5.0] - 2026-08-14

### Added

- CRD printer columns (B30) — discovered CRDs surface their `additionalPrinterColumns` in the table.
- Workload log bundles (B31) — previous/since/save across every pod in a workload at once.
- Problems view (B32) — crash loops, Pending, and eviction risks aggregated from the store.
- Workload rollout undo (B34b) — Deployment/StatefulSet/DaemonSet rollback to a prior revision.
- Discovery-based live harnesses (B45) — the `examples/*_check.rs` probes now find their own fixtures at runtime, so they run against any cluster.
- Pod resource sparklines with request/limit overlays (B44, B58), and appearance settings with a File → Settings menu (B44).
- Reference-link gap fixes (B46) — pod References section (image pull secrets, env sources), Helm release Objects table, PVC "mounted by" / PV state / ReplicaSet owner panels.
- Resource creation from YAML with a dry-run preview (B36), TLS certificate inspection via `x509-parser` (B48), RBAC kinds (B49), native desktop notifications (B50), a Diff tab against the last-applied/managed-fields baseline (B54), a topology graph (B55), per-context bookmarks (B56), and an event timeline (B57).
- MIT license, this changelog, and single-sourced versioning — `dev/bump.sh` + a CI consistency check (B69).

## [0.4.0] - 2026-07-25

### Added

- First CI-tagged release. Everything built since v0.1 lands here: Helm releases decoded from their storage Secrets; node CPU/memory/network plots from node-exporter with Prometheus backfill (B27, B38); the command palette (B28); a settings panel (B23); window-state persistence (B22); persisted kubeconfig imports (B17); CRD support with custom kinds folded under their API group (B15); properties, events, logs and dry-run-diff detail panels; exec shells and port-forwards (B4/B6/B16); drain/cordon/scale/restart actions (B3, B20); light/dark themes, node debug shells and bulk selection (B52/B53/B39); and release CI (B25).

### Fixed

- Clippy warnings that blocked the `-D warnings` gate, which CI enforces.

## [0.1.0] - 2026-07-15

### Added

- Initial release: the Lens-style Kubernetes monitor — live resource tables with filtering, sorting and keyboard navigation; detail panels with streaming logs; exec shells; port-forwarding; and persisted state (B1–B12).
