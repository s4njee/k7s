# k7s

[![Documentation](https://img.shields.io/badge/docs-Nextra%20Wiki-blue?style=flat)](https://s4njee.github.io/k7s/)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)

> 📖 **Primary Documentation:** The complete user guide, architecture breakdown, and reference manual are hosted on the [**k7s Documentation Wiki**](https://s4njee.github.io/k7s/).

A Lens-style **Kubernetes visual monitor** built as a [Tauri](https://tauri.app) desktop app — a Rust backend talking to the Kubernetes API, with a React + TypeScript frontend that recreates the design in [`design/`](design/).

Left navigation over all common resource kinds, live resource tables with namespace filtering, and a pod detail panel with **streaming logs**, **YAML view/edit/apply**, and **Events**.

<!-- BEGIN GENERATED RESOURCE COUNTS -->
The [resource catalog](wiki/pages/reference/supported-resources.mdx) includes
**40 built-in Kubernetes tables** and **10 Gateway API views**.
<!-- END GENERATED RESOURCE COUNTS -->

> Design source of truth: [`design/README.md`](design/README.md) (exact tokens/spacing) and the interactive prototype [`design/K8s Monitor.dc.html`](design/). See [`plan.md`](plan.md) for architecture and [`tasks.md`](tasks.md) for the epic/story breakdown.

## Screenshots

Captured from demo mode, so the data is the stable fixture set rather than a real
cluster. Regenerate with `pnpm dev:shots` (see [`dev/shots.mjs`](dev/shots.mjs)).

![The resource table](docs/screenshots/01-pods-table.png)

*The resource table shows built-in kinds and discovered CRDs with live counts
and backend-driven status colouring.*

![Logs](docs/screenshots/02-logs.png)

*Log streaming with follow/pause, a container cycler, since-windows and
save-to-file. Levels are parsed and toned, so a crash loop reads at a glance.*

![Properties](docs/screenshots/03-properties.png)

*The Properties view — "what is this actually wired to". References are links: the
owner resolves through the ReplicaSet to the Deployment. A reference that doesn't
resolve says so (`heimdall-auth-tls (not found)`) instead of linking to a 404.*

![YAML](docs/screenshots/04-yaml.png)

*YAML view and edit. Applying runs a server-side dry run first and shows the diff
— defaulting and mutating webhooks included — before anything is written.*

![Shell](docs/screenshots/05-shell.png)

*An interactive shell into a container. Nodes get one too, via a privileged debug
pod that `nsenter`s into the host's namespaces.*

![Node metrics](docs/screenshots/06-metrics.png)

*Node metrics from node-exporter, backfilled from Prometheus when the cluster runs
one. Filesystems are sorted fullest-first.*

## Features

- **Cluster switcher** changes the active context while retaining connected cluster sessions and their live streams. **Import kubeconfig** adds contexts from a file chosen in the native picker. **▣** on a context row shows a cycling QR for **mk7s** on a phone (M9).
- **Live resource watches** across Workloads, Network, Config, Storage, Cluster, Helm and Access. CRDs are discovered on connect and watched when opened. The sidebar shows resource counts and the number of active streams.
- **Resource tables** with per-kind columns, namespace filtering, label-selector filtering (`app=web,tier=api`), sorting, and status coloring driven by the backend. Large tables are windowed.
- **Detail panels** for every kind: follow/pause **log streaming** (container cycler, interleaved multi-container, `previous`-container reads for crash loops, since-windows, save-to-file), **YAML** view/edit/apply, **Events**, and a **Properties** view answering "what is this actually wired to".
- **Related-resource navigation** — references are links. A pod's owner resolves *through* its ReplicaSet to the Deployment; a claim opens its volume; an event opens the object it's about. A reference that doesn't resolve says so instead of linking to a 404.
- **Interactive shell** into a container (xterm.js), and **port-forwarding** for pods and Services. Nodes get a **root debug shell** too — a privileged pod pinned to the node that `nsenter`s into the host's namespaces, behind an explicit consent screen and with a server-side deadline so it can't outlive the app.
- **Actions**: scale, restart (pod delete-and-recreate, or a workload rollout restart), cordon/uncordon, drain (eviction-based, so PodDisruptionBudgets are honoured), delete — each with the confirmation its blast radius deserves. Reachable from the detail panel or a **row context menu**, with shift/⌘-click **multi-select** for bulk deletes and cordons; bulk confirmations enumerate exactly what they'll act on.
- **Helm releases** decoded straight from their storage Secrets — overview, full revision history, and values with credential keys redacted in Rust.
- **Node metrics** plotted from node-exporter, backfilled from **Prometheus** when the cluster runs one.
- **Automatic updates** — checks quietly on launch and once a day; Settings shows the running version and offers check/download/restart, and a statusbar badge appears when a newer release exists. Signature-verified against a keypair independent of Apple's Developer ID.
- **Diagnostics & supportability** — a rotating log file under the platform app log dir, a Settings log-level control that applies live, frontend errors (window/rejection/render) forwarded to the same log, and **File → Export Diagnostics…** producing a scrubbed zip (log tail, versions, redacted settings, last error) that's safe to attach to a bug report — no kubeconfig contents, tokens, secret values or server URLs.
- **Opt-in crash reporting** — panics and render errors only, scrubbed, sent to an endpoint you configure; **off by default, no analytics, no usage telemetry, ever**. If it's ever on, you turned it on.
- **Command palette** (⌘K) with fzy-style fuzzy ranking over kinds, objects and actions.
- **Light and dark themes**, following the OS by default. Light mode keeps a bright work area with dark side panels; the terminal and charts resolve their colours from the live design tokens rather than a hardcoded copy.
- **Status bar** with API latency, nodes ready, and cluster CPU/MEM % (via `metrics.k8s.io`, degrading to `—` when metrics-server is absent).

## Prerequisites

- **Node** ≥ 20 and npm
- **Rust** (stable) + the [Tauri v2 prerequisites](https://tauri.app/start/prerequisites/) for your OS
- A working **kubeconfig** to run against a real cluster (optional — see demo mode)
- For the fixture cluster: [`kind`](https://kind.sigs.k8s.io/) + `kubectl`

## Getting started

```bash
npm install

# Demo mode — runs the whole UI in a plain browser with the prototype's mock data,
# no cluster or Rust build needed. Best for UI work / pixel comparison.
VITE_DEMO=1 npm run dev        # → http://localhost:1420

# Same, but with the pods table padded out to 5000 synthetic rows — the fixture
# for checking that large tables still scroll smoothly (B21).
VITE_DEMO=1 VITE_STRESS=5000 npm run dev

# Real app — Rust backend + webview against your current kubeconfig context.
dev/run.sh                     # preferred; see below
npm run tauri:dev              # raw equivalent
```

### `dev/run.sh` — why not just `npm run tauri:dev`?

Because `tauri dev` can silently show you a **stale build**. It serves the webview
from `devUrl` (localhost:1420), but `tauri.conf.json` also declares
`frontendDist: "../dist"`. If vite isn't actually up on 1420 — a previous run left
an orphan holding the port, or vite died — the window can come up rendering
whatever `npm run build` last produced. It looks like the app, with features
mysteriously missing. We lost real time to this twice: it reads as "my code is
broken" when in fact your code was never loaded.

`dev/run.sh` makes that state unreachable. It stops any previous k7s dev
processes (matched to *this* repo — it will never touch another project's vite),
refuses to start if something else owns port 1420 rather than killing a stranger,
deletes `dist/` so there's nothing stale to fall back to, and watches vite for as
long as the app runs — if vite dies, it says so and stops the app instead of
leaving you debugging a ghost.

```bash
dev/run.sh                                   # current kubeconfig context
KUBECONFIG=/path/to/kubeconfig dev/run.sh    # a specific one
```

### Demo mode vs. real mode

The frontend talks to a `DataProvider` interface with two implementations
(`src/providers/`): a **MockProvider** (demo mode, `VITE_DEMO=1`) that replays the
prototype's data, and a **TauriProvider** that invokes the Rust backend. Components
never reference either directly, so the entire UI can be developed and pixel-checked
against the design without a cluster.

## Keyboard shortcuts

| Key | Action |
|---|---|
| `j` / `↓`, `k` / `↑` | Move the row highlight down / up |
| `Enter` | Open the highlighted row's detail |
| `g g` / `G` | Jump to the first / last row |
| `/` | Focus the table filter |
| `Esc` | Close an open menu → else clear a multi-row selection → else clear the filter → else close the detail panel |
| Shift-click / ⌘-click | Extend / toggle the row selection; right-click for the actions menu |
| `[` / `]` | Cycle the detail panel's tabs |

Shortcuts are ignored while typing in a field (filter, log search, YAML editor).

## Fixture cluster

To exercise the real backend end-to-end, bring up a local `kind` cluster seeded with
a realistic spread of workloads (including a CrashLoopBackOff pod, a Pending pod, and
a chatty multi-format logger):

```bash
./dev/cluster/up.sh              # create cluster + apply manifests
./dev/cluster/up.sh --metrics    # ...also install metrics-server (CPU/MEM columns)
npm run tauri:dev                # launch against context kind-k7s-dev
./dev/cluster/down.sh            # tear it all down
```

## Testing

<!-- BEGIN GENERATED FRONTEND TEST COUNTS -->
Vitest covers **516 passing cases in 58 files**.
See the [frontend test inventory](https://s4njee.github.io/k7s/development/test-inventory) for the docs build results.
<!-- END GENERATED FRONTEND TEST COUNTS -->

```bash
npm run typecheck                          # tsc --noEmit
npm test                                   # vitest — unit + RTL component tests (B83)
cargo test --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path crates/k7s-core/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
./dev/verify.sh                            # all of the above in one command (CI's gates)
```

### Live harnesses against the fixture (B83)

The Rust examples under `src-tauri/examples/*_check.rs` are discovery-based live
verification harnesses, run through a manifested runner that records pass/skip/fail:

```bash
./dev/cluster/up.sh --metrics
./dev/cluster/helm-fixture.sh
cargo build --examples --manifest-path src-tauri/Cargo.toml
node dev/run-harnesses.mjs --fixtures kind,helm,metrics,multi
```

CI runs the same job on every PR. A harness with no fixture data records a skip
(no CRDs, no Prometheus, no storage → `crd_check`/`promql_check`/`storage_check`
skip); a broken code path fails the run. Note `helm_write_check` writes — it
rolls the fixture release back and uninstalls it, so re-run `helm-fixture.sh`
before a second run.

## Build

```bash
npm run tauri:build              # produces a native app/installer under src-tauri/target
```

Output: `src-tauri/target/release/bundle/macos/k7s.app` (and a `.dmg`). Fonts are
bundled locally, so the app needs no network at startup, and the palette is chosen
before first paint (from a `localStorage` cache, since prefs load asynchronously)
so there's no flash of the wrong theme. Launching without a kubeconfig lands in a
clean disconnected state.

> The Tauri window's own `backgroundColor` is still the dark `#0d0d0f`, so
> launching *in light mode* shows a brief dark frame before the webview paints.
> That one is static config and can't follow the runtime theme.

> Note: the final `.dmg` styling step (`bundle_dmg.sh`) drives Finder/AppleScript
> and requires a logged-in GUI session — it fails in headless/CI environments even
> though the `.app` bundle itself builds fine. Build on a desktop session (or ship
> the `.app`) to get the `.dmg`.

### Automatic updates (releases)

The app's update endpoint is `…/releases/latest/download/latest.json` on GitHub
Releases. The release workflow only produces signed updater artifacts and
publishes that manifest when the **updater** signing key is a repo secret —
independent of Apple's Developer ID, and a prerequisite for the B70 pass later:

```bash
# generate the keypair (keep the .key safe; CI needs its contents + password)
pnpm tauri signer generate -w ~/.tauri/k7s.key -p '<a strong password>'
```

Then add two GitHub Actions secrets: `TAURI_SIGNING_PRIVATE_KEY` (the contents
of `~/.tauri/k7s.key`) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Until they
exist, releases build and attach the same bundles, just without the updater
artifacts — the app degrades to "no update available". See
[`dev/updater-manifest.mjs`](dev/updater-manifest.mjs) for how `latest.json` is
assembled.

### Native GPUI preview

From `crates/k7s-gpui`, build with `cargo build --release --locked`. Install
Cargo Packager with `cargo install cargo-packager --version 0.11.8 --locked`, then
run `cargo packager --release --formats app` on macOS. Use `appimage` on Linux
and `nsis` on Windows.

The Native GPUI workflow builds all three packages. To stage signed update
assets, run it on a release tag with **Sign update packages** enabled. Configure
`K7S_GPUI_UPDATE_PUBLIC_KEY` as a repository variable and
`K7S_GPUI_UPDATE_PRIVATE_KEY` and `K7S_GPUI_UPDATE_PRIVATE_KEY_PASSWORD` as
secrets. The workflow produces the packages and `gpui-latest.json` for the
tagged release. Upload the signed packages and the manifest to that release
together. [Native GPUI workflow](.github/workflows/gpui.yml)

Build with `--features snapshot` and package that build to run the native
smoke test. The harness creates and removes its own namespace, checks the
initial and updated ConfigMap in the app, and saves a report and screenshot.
On Linux, run it under `xvfb-run` if an X server is unavailable.

```bash
node dev/gpui/e2e.mjs --app /path/to/k7s-gpui.AppImage \
  --kubeconfig /path/to/fixture-config --context kind-k7s-dev
./dev/gpui/verify-updater.sh       # macOS, with Cargo Packager installed
```

## Project layout

```
design/                 # handoff (source of truth) — README + interactive prototype
plan.md · tasks.md      # architecture + epic/story breakdown
src/                    # React frontend
  providers/            #   DataProvider interface + Mock/Tauri implementations
  components/           #   sidebar · topbar · table · detail · statusbar
  store.ts · lib/       #   Zustand store, formatters, kind metadata, tone→color
src-tauri/              # Tauri commands, app preferences and native integration
crates/k7s-core/        # Kubernetes client manager, watchers, mapping and streams
crates/k7s-gpui/        # native GPUI front end in development
dev/cluster/            # kind config + fixture manifests + up/down scripts
docs/                   # logging.md (where logs live, debugging) · verification.md (QA checklists)
```

## Architecture at a glance

The shared Rust `ClientManager` keeps a Kubernetes client, retained rows and
background tasks per cluster context (`cid`). Switching the active cluster
shows its retained state immediately. Disconnecting a cluster stops that
cluster's watchers, pollers, log and shell streams, and port-forwards.

Resource events carry periodic snapshots and row deltas keyed by UID. Cluster
events carry the `cid`, while log and shell streams use session IDs. Tauri
commands handle one-shot operations and its event sink forwards live updates to
React. The GPUI app uses the same backend and consumes its events directly.
Backend DTOs carry status tones that each front end maps to design tokens.
[`ClientManager`](crates/k7s-core/src/kube/manager.rs)

## Verification against a real cluster

Unit tests cover the pure logic, but a Kubernetes client is mostly about what a
real API server actually does. So `src-tauri/examples/*_check.rs` are **read-only
harnesses that run against a live cluster** and assert on it:

```bash
KUBECONFIG=/path/to/kubeconfig cargo run --example related_links_check
```

They're how several bugs were caught that no unit test would have found: a link
pointing at an `optional: true` Secret that didn't exist, a `previous`-container
log read that returns *identical* bytes to the live one while a container sits in
backoff, and an Ingress backend port that's a *name* rather than a number.

> The harnesses are **discovery-based**: they find their own fixtures at runtime
> (the most-restarted pod for crash-loop cases, any pod with declared ports, the
> cluster's Services, whatever CRDs and Helm releases exist) rather than naming
> hosts or namespaces, so they run against any cluster — freya, a kind cluster
> from `dev/cluster/up.sh`, or anything else. A cluster with no suitable fixture
> prints an explicit "no fixture for X, skipping" and exits cleanly rather than
> failing, so a fresh cluster is never a red herring.

## License

MIT — see [LICENSE](LICENSE). Releases are versioned and documented in
[CHANGELOG.md](CHANGELOG.md); the version across `package.json`,
`src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` is kept in sync by
`dev/bump.sh` and verified in CI.

## Security

Security posture, supported versions and how to report a vulnerability: see
[SECURITY.md](SECURITY.md).
