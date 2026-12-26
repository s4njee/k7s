# k7s — Backlog

The one backlog. It merges backlogs v4–v7, which are archived unchanged in
[docs/legacy/](docs/legacy/) (`backlog-v4.md` was the old `backlog.md`). Open
work comes first, then work that is built but not yet accepted, then an index
of shipped work. Full specs, implementation reports and verification notes for
shipped items are in the legacy files and the git log. This file indexes them;
it does not repeat them.

Item numbers keep running from the legacy files. The next new item is **B97**.

---

## Conventions

- **Item shape.** Each open item stands on its own, with a *Why*, a **Do** and
  an **Accept**. A checked box means someone saw the acceptance pass. Code
  existing is not enough to check it.
- **Definition of done.** `cargo clippy --all-targets -- -D warnings`,
  `cargo test`, `npm run typecheck`, vitest, plus live or demo verification
  sized to the change. `dev/verify.sh` runs the whole gate. New UI colors come
  from design tokens only.
- **Backend patterns.** Commands handle one-shots and events handle streams.
  Abortable tasks are registered in the cid-keyed
  [ClientManager](crates/k7s-core/src/kube/manager.rs). Lazy per-object work follows
  the CRD-watcher / node-scraper shape: start on open, stop on leave, counted
  in watch-status.
- **References.** A reference to another object is a link. If the reference
  doesn't resolve, the cell says so (`ref_cell`) instead of linking to a 404.
- **Local-first.** Development and acceptance use local Kubernetes only: `kind`
  first (`dev/cluster/up.sh`), k3d or minikube when a second implementation
  helps. Cloud work (B74-C) is deferred and never blocks 1.0.
- **Versioning.** A minor version (0.x) advances once per release-map row
  below. A patch is a bug fix. See [CHANGELOG.md](CHANGELOG.md).

### Test fixtures

- **kind fixture** (`dev/cluster/`) is the acceptance target. Its manifests
  cover HPA, PDB, NetworkPolicy, ResourceQuota, admission policies, legacy
  workloads, scheduling and coordination kinds, and a Helm chart
  (`dev/cluster/charts/fixture-app`, `dev/cluster/helm-fixture.sh`). The live
  harnesses in `src-tauri/examples/*_check.rs` discover their own fixtures and
  skip with a message when one is missing. The manifested runner runs them in
  CI.
- **freya** (the original home cluster) appears in many older acceptance
  notes. As of 2026-07-19 only `freya` was Ready and metrics-server returned
  503. Prometheus worked with 24h retention. Its standing defects (a
  crash-looper, a stuck Terminating pod, a Pending postgres, recurring
  FailedMount warnings) made good fixtures. New acceptance criteria name kind,
  not freya.

---

## Where it stands

**Released:** v0.6.0 (2026-08-18), tagged after everything through B89.
The tag includes multi-cluster, overview and Problems,
delta-driven tables for 10k-object clusters, typed failure states and watcher
health, kubectl terminal, Helm rollback/uninstall, kind CI and packaged e2e,
an accessibility pass, saved views, table controls with CSV export, the
metadata editor with kubectl previews and RBAC-gated actions, and the
port-forward manager. A Nextra docs wiki (`wiki/`, deployed to Pages) exists.

**Release map (from v7, updated):**

| Release | Theme | Status |
|---|---|---|
| v0.6 | Honest under failure: B82, B74-L, B83, B84 | In the 0.6.0 tag. Hardware acceptance still open ([P0](#p0--release-acceptance-lane)) |
| v0.7 | Daily operator workflow: B60, B87, B88, B89 | In the 0.6.0 tag. Real-app acceptance passed with follow-up fixes |
| v0.8 | Kubernetes catalog parity: B90, B91, B92 | Verified locally |
| v0.9 | Deploy and customize: B93, B94, B95, B85 | Verified locally |
| v1.0 | Proven launch: B86, support matrix, two green RCs | Docs and CI changes verified locally. Release acceptance open |

**Lens parity gaps that remain:** Signed macOS builds (B70) and
real-host proof on Windows and Linux (B71). Cloud discovery/SSO, Teamwork,
Cluster Connect, hosted clusters and AI are out of scope for 1.0 by choice.

---

## P0 — Release acceptance lane

Run alongside feature work. Never label implementation as acceptance.

- [ ] **B70 — Signed & notarised macOS.** Blocked on an Apple Developer ID.
      Add `APPLE_CERTIFICATE`/`APPLE_ID` secrets. Ship an arm64 + x86_64 (or
      universal, decided by measured size) artifact. Notarisation failures
      fail the build. `spctl -a -vv` reports accepted. Until then, release
      notes say "unsigned". Verified that the v0.6.0 notes disclose this and
      that the repository has no Apple signing secrets (2026-12-26).
- [ ] **B71 — Windows & Linux, real hosts.** Downloaded artifacts pass the
      `docs/verification.md` QA checklist on real Windows 11 and Ubuntu 24.04
      against kind. CI first-paint probes become required once they're stable.
- [ ] **B72 — Auto-update end to end.** A published, signed N→N+1 update
      succeeds on every update-capable package and rejects a modified
      artifact. An airgapped machine degrades to silence. The v0.6.0 release
      has no updater manifest or signatures, and the repository has no updater
      signing secret (2026-12-26).
- [x] **B73 — Diagnostics.** A bundle exported from a kind session passes the
      documented leak scan (no kubeconfig, tokens, secret values or server
      URLs). It carries useful B74-L watcher/error state. With crash reporting
      off, a proxy capture shows zero calls to the reporting endpoint.
      On 2026-12-26 the macOS app exported a clean kind v1.35.0 bundle with 41
      watcher states. A proxy capture from the Ubuntu app saw no crash-report
      requests with consent off and one controlled request with consent on.
- [ ] **B84 hardware half.** VoiceOver (macOS) and NVDA (Windows) complete the
      scripted core flow in `docs/verification.md`. WebKit checked contrast in
      both palettes across five core views in the rebuilt Ubuntu Tauri app on
      2026-12-26. Axe and the computed-color follow-up found zero failures.

## Awaiting acceptance

These entries track live results and remaining acceptance checks. Specs and
implementation reports live in the legacy file named for each row.

| Item | Left to demonstrate | Spec |
|---|---|---|
| B83 e2e/CI | Verified locally on 2026-12-26: 23 kind harnesses passed with two fixture skips, the eight-step Ubuntu 24.04 packaged path passed with outage recovery, and a deliberately broken YAML tab route failed the component test. Hosted CI teardown and seven days below 5% flake remain open. | v7 |
| B30 CRD printer columns | Verified on 2026-12-26: the Tauri Application table matched `kubectl get` on kind for Sync Status and Health Status (OutOfSync/Progressing and Synced/Healthy). Packaged GPUI displayed the OutOfSync/Progressing printer cells. The original freya check is still open. | v4 |
| B31 workload logs | Verified on Tauri and GPUI against kind on 2026-12-26. Scaling from 1 to 2 added a tagged source and scaling back left the surviving Pod streaming. Search and pause/resume worked. Both exports contained the two Pod/container headings and startup lines outside the visible tail. Closing returned the stream count to baseline. | v4 |
| B44 / B58 pod sparklines | Verified on packaged GPUI and Tauri against Prometheus on kind on 2026-12-26. The 500m-limit Pod turned red above 95%, with a solid limit and dashed request. Near-limit usage turned amber, and the unlimited Pod had no reference lines. In Tauri, 442m and 403m matched Prometheus, and a cluster without Prometheus showed the ordinary Pod details. The original freya comparison remains open. | v4, v5 |
| B32 problems | Verified on kind on 2026-12-26: both Tauri and GPUI ranked errors ahead of warnings and opened the failing Pod from its Problems row. | v4 |
| B34b rollout undo | Verified on Tauri and packaged GPUI against kind on 2026-12-26. Restart created revision 2. Undo reused the original ReplicaSet as revision 3. The restored Pod template matched the original, including the absence of the restart annotation. | v4 |
| B36 / B37 / B48 | Verified on Tauri against kind on 2026-12-26. YAML preview and create produced a ConfigMap and a ready Deployment. The clipboard matched kubectl's decoded synthetic Secret. The value and a synthetic TLS private key were absent from 92 events across nine channels, both YAML responses and the inspected webview text. The expired TLS fixture's subject, issuer, SANs and validity matched OpenSSL, and expiry appeared red. Packaged GPUI left the cluster unchanged during dry run, opened the new ConfigMap after create, and rendered the same expired certificate. The GPUI system clipboard still needs an interactive check. | v4 |
| B47 batch verbs | Verified on Tauri against kind on 2026-12-26: a one-minute CronJob produced no further scheduled run while suspended across a full minute, and its action menu offered Resume. Run now produced a successful Job with no owner. Packaged GPUI suspended and resumed the CronJob fixture, launched a successful Job with no owner, and replaced the failed Job through Retry. | v4 |
| B50 notifications | Verified on Tauri against kind on 2026-12-26. The desktop service received zero notifications for the focused Pod and one for the background Pod after two restarts and three additional Warning events. A recurrence after a focused failure stays in cooldown. Tauri opens the latest alert on the next window focus. GPUI handles the notification action directly. The original freya run and physical notification click remain open. | v4 |
| B54 Diff | Verified on Tauri on 2026-12-26. The Deployment diff identified the same label drift as `kubectl diff` and a ConfigMap with no apply baseline showed the empty state. GPUI separately passed live ConfigMap and redacted Secret diff checks. | v5 |
| B55 Topology | Verified on Tauri on 2026-12-26. The kind graph showed Deployment, ReplicaSets, Pod, Service and Ingress in both palettes. Clicking the Service node opened its inspector. Packaged GPUI rendered the same graph and resolved its Service link. | v5 |
| B56 Bookmarks | Verified on Tauri on 2026-12-26. Bookmarking a kind Pod added an entry to the sidebar. The entry reopened its inspector after navigating to Deployments. Packaged GPUI saved a Pod bookmark in the shared preferences and reopened the Pod. | v5 |
| B57 Event timeline | Verified on Tauri on 2026-12-26. A crash-looping kind Pod showed BackOff and Started markers. The tooltip showed the event details, zoom-out returned to the original view after panning, and switching back to cards restored the 310px scroll position. Packaged GPUI rendered 29 live and fixture events and passed injected window input checks for pointer-anchored wheel zoom, drag to pan, and zoom back to the full timeline. | v5 |

---

## In progress — native front end

### B96 — GPUI front end *(cluster views, terminals, logs, row actions, YAML and settings landed)*

Replace the Tauri/React webview with a native GPUI app, styled with the
xxplorer Dark design system. New tags publish GPUI packages. Tauri remains
available for legacy users while the remaining parity checks are completed.

**Landed.** The Kubernetes backend moved out of `src-tauri` into
`crates/k7s-core`, which emits through an `Events` sink instead of a Tauri
`AppHandle`. `connect` and `get_yaml` became `kube::session` and
`kube::objects`. Both front ends use the crate. `crates/k7s-gpui` has:

- the vendored Dark tokens, fonts and icons
- the canvas, sidebar and panel layout
- the cluster switcher
- kind navigation with live counts, watcher-health dots, lazy CRD watchers,
  and unsupported kinds hidden
- the breadcrumb toolbar, namespace menu and filter field
- the virtualised, sortable table
- the detail pane (Overview and YAML)
- the status bar
- `K7S_DEMO` replay of the mock provider (`dev/gpui/demo-events.mjs`) and
  `--features snapshot` PNG capture, for checks without a cluster

**Verified on 2026-12-26:** The native Mac app showed kind's allocatable
capacity, matched kubectl's 4 CPU and 5,910.3 MiB reading, and counted recent
Warning events. Problems sorted errors before warnings and opened the selected
crash-looping Pod. The Pod Logs tab streamed the selected gateway container,
filtered matching and nonmatching text, and retrieved a previous container's
synthetic line. GPUI had 13 passing tests and clean Clippy.

The native Pod shell executed a command in the selected fixture container,
reported the measured PTY dimensions to `stty`, recalled shell history, and
closed with the inspector. The local terminal returned the viewed kind
context and listed the same fixture Pod. Closing with Cmd+T removed the
session's temporary kubeconfig.

The native Deployment Logs tab interleaved both replica sources on kind.
After scale-down, new lines came only from the surviving Pod. Search,
pause/resume and the time window worked, and closing the inspector returned
the stream count to baseline. The native save dialog exported a 717-line
workload file with both Pod/container headings and both startup lines beyond
the live tail. The previous Pod export contained the exact fixture line.
All 14 GPUI tests and Clippy passed.

The native row actions scaled the test Deployment from one to two ready
replicas, created rollout revision 4, and removed the disposable ConfigMap.
The Service forward resolved port 8080 to the fixture's Pod, served the
expected HTTP response on loopback, and closed the listener on Stop. On an
isolated synthetic node, the drain preview counted one Pod, the drain
evicted it, and uncordon cleared the scheduling flag.

Native YAML edit previewed the server-side change from the original ConfigMap
value without persisting it. Apply saved the reviewed value, and Diff compared
it with the last-applied configuration. A concurrent update produced a conflict
and preserved both the saved object and the unsaved draft. The Secret YAML and
Diff views masked a synthetic value stored through client-side apply, including
its copy in the last-applied annotation. The watcher row has a regression test
for the same redaction.

GPUI and Tauri share a preferences file for the log buffer, timestamps, poll
intervals, default namespace and shell command. The native GPUI form rejected
an out-of-range buffer size. Tauri read the size, interval, namespace and shell
saved in GPUI, and the open GPUI app picked up a later Tauri buffer edit when
Settings reopened. The theme and an unknown preference survived both edits.
Store coverage checks that the first Tauri connection preserves restored
navigation, namespace and timestamps. The rebuilt Tauri app reopened on the
saved ConfigMaps view and namespace, and navigation left timestamps disabled.

The native kubeconfig picker rejected a malformed file and imported an isolated
kind context. Both clusters stayed connected while switching restored beta's
ConfigMaps filter and the main cluster's Deployments view independently. A
terminal opened with the imported context, started the configured shell and
returned the expected node. Relaunch reconnected to the saved import. The
shared import test covers collisions with both default and imported contexts.
`dev/verify.sh` passed with 505 frontend, 14 Tauri, 239 core and 14 GPUI tests.

Cmd+K and the colon shortcut open the native command palette. Arrow keys
select results, Enter runs them, and Escape keeps the underlying inspector
open. On kind, the palette switched clusters, found a ConfigMap by a scoped
namespace query and opened its inspector, launched Settings, and showed
feedback for an empty search result. A colon typed in the table filter
remained text. GPUI passed 15 tests and Clippy.

Cargo Packager produced a side-by-side macOS preview. The packaged app opened
a fresh ConfigMap on kind, received its watcher delta, loaded the updated YAML
and rendered a frame. The harness removed the fixture namespace. A separate
macOS fixture rejected a modified updater payload, installed the signed
0.6.1 bundle over 0.6.0, and recognized the installed version as current.

The packaged GPUI app previewed YAML against the API server and opened the
created ConfigMap when its watch row arrived. It displayed CRD printer columns
and the expired TLS certificate's subject, issuer, SANs and validity on kind.
CronJob suspend, resume and run now reached the API server. The manual Job
succeeded with no owner, and Retry replaced a failed Job with a new run.
The Deployment rollback action offered historical revisions. Restoring
revision 1 reused its ReplicaSet as revision 3 with the original Pod template.
The local gate passed 515 frontend, 14 Tauri, 245 core and 17 GPUI tests.

The native CI workflow builds the macOS app, Linux AppImage, and Windows NSIS
installer. It stages a separate GPUI updater manifest for a signed tag and
runs the packaged kind smoke on Linux. The Linux arm64 snapshot target and its
tests compiled in a local Debian container. The full local verification script
passed, and the signed macOS update fixture passed separately. Hosted package
runs, release signing and a published update remain open under B70–B72 and B83.

**Acceptance.** Each phase passes `dev/verify.sh`. Before Tauri retires,
every row of the "Awaiting acceptance" table is checked again on the GPUI
build against the kind fixture.

---

## P1 — v0.8: Kubernetes catalog parity

---

## P2 — v0.9: deploy and customize

All v0.9 implementation stories are verified locally. See Completed below.

---

## P3 — v1.0: launch

### B86 — Documentation and launch gate
*Why: professional products have docs beyond a README, and an adoption path
that isn't "clone the repo". This item wraps everything above and ships last.*

**Implemented and verified locally (2026-12-26):** The Nextra wiki covers
the published preview installers, platform evidence, kind, permissions,
metrics, Helm, extension authoring, privacy, and comparison with Lens.
Keyboard bindings, error messages, recovery hints, the resource catalog, and
test counts generate from source or test output. The docs workflow checks the
references, regenerates 17 screenshots and builds the static export. Issue and
PR templates and the contribution guide are in the repository. RC tags run
packaged e2e, and the live-harness job fails on a nonzero runner exit.

**Remaining:** The docs workflow needs a hosted run. GitHub Discussions is
disabled in the repository and needs a maintainer's decision. The release gates
below still need signed artifacts, clean-host proof, and two accepted RCs.

**1.0 gate:**
- [ ] B83, B84, B87–B94 and B85 are complete, or explicitly removed from 1.0
      scope with release-note rationale.
- [ ] Signed artifacts and updates meet the published OS support matrix,
      except any platform explicitly labelled preview.
- [ ] Kind e2e is green for two consecutive release candidates, with zero
      live-harness failures and zero serious/critical accessibility findings.
- [ ] Docs and screenshots are generated and checked in CI. Test and kind
      counts are generated, not hand-maintained. Every install path is tested
      from its own docs page on a clean machine.

---

## Later — differentiators

Useful and locally testable. None of these should jump ahead of reliability,
e2e, accessibility, core workflows or Helm.

### B59 — Log pattern detection & anomaly highlighting
**Do:** An incremental Rust log-template analyzer. It replaces numbers, UUIDs,
IPs and timestamps with placeholders, counts template frequency, and flags
lines whose template appears ≤3 times in the window. Flagged lines get a
left-border accent and an "Anomalies only" toggle in the log toolbar. Fold in
JSON structured-log pretty-printing with collapsible keys.
**Accept:** in 1000 "health check OK" lines plus 2 stack traces, only the
traces are highlighted. Overhead is under 5ms per 100 lines. An all-unique
stream highlights nothing.

**Verified on Tauri on 2026-12-26:** A kind Pod streamed 1,000 health checks
and two trace lines. Only the traces were highlighted and remained under
Anomalies only. The structured trace opened and expanded its nested keys.
The Rust analyzer processed 100 lines in 0.202ms at the 95th percentile in a
local release benchmark with the pinned dependencies. Unit tests cover
normalization, an all-unique stream and removal of a common template from the
window.

### B66 — GitOps drift detection
**Do:** Read Argo CD Application `.status.resources[]` (and the Flux
equivalent) to add a SYNC column (Synced / OutOfSync / Unknown) on managed
objects, plus a link to the managing Application. Clusters without GitOps get
no column. **Accept:** with Argo CD and Flux fixtures installed in kind, a
`kubectl edit`-drifted Deployment reads OutOfSync and links to its
Application.

**Verified on Tauri on 2026-12-26:** Argo CD applied a Deployment on kind.
After autosync was disabled, scaling it with kubectl produced an OutOfSync
resource status that appeared in the SYNC column. The inspector link opened
its Application. Packaged GPUI displayed the same controller status. A real
Flux Kustomization supplied its inventory and a working manager link. Its
resource status is Unknown because Flux records inventory and reconciliation
health without reporting per-object sync.

### B68 — Container image vulnerability summary
**Do:** When Trivy Operator CRDs (`aquasecurity.github.io`) exist, show each
container's VulnerabilityReport severity counts next to its image
(`2C / 5H / 12M / 3L`), red when Critical > 0, linking to the report. Without
Trivy, nothing changes. **Accept:** verified with Trivy Operator in kind,
including multi-container pods.

**Verified on Tauri on 2026-12-26:** Trivy Operator scanned both images of a
kind Pod. The Containers table matched the two real report summaries and
opened the selected report. A synthetic report showed the critical count in
red. A cluster without Trivy omitted the column. Packaged GPUI matched both
operator reports and opened a report from its initially unwatched CRD.

### B65 — Resource cost estimation *(only if users ask)*
**Do:** Manual per-cluster CPU $/core/hr and memory $/GB/hr. A request-based
COST column on pods, namespace totals in the selector, and a CPU/memory
breakdown tooltip, computed on the frontend only. Unconfigured clusters show
nothing. Cloud price catalogs belong to B74-C.

### Unnumbered candidates
- **Pending-pod scheduling explainer**: why a pod is Pending, from events,
  affinity, taints/tolerations, resources, quota and PDB state.
- **Cross-cluster compare/diff** across already-connected local clusters,
  including ConfigMap/Secret diff across namespaces.
- **Ephemeral debug-container injection** (`kubectl debug`-style), with an
  explicit image/security confirmation.

---

## Deferred — cloud

### B74-C — Cloud authentication and provider discovery
B74-L built the provider-neutral error and exec-plugin contract, so cloud
work can plug into a tested interface. Deferred scope:
- EKS discovery, AWS profiles/roles/SSO and `aws eks get-token`;
- GKE discovery and `gke-gcloud-auth-plugin`;
- AKS discovery, Azure subscriptions and `kubelogin`;
- provider-specific token refresh and real managed-cluster version skew;
- cloud proxy/VPN/private-endpoint guidance;
- cloud instance price catalogs;
- Lens-style hosted clusters, Teamwork/Spaces, Cluster Connect, shared access,
  identity service and organization policy controls.

This starts only when a maintainer has durable test access and budget for at
least one managed-cluster matrix. Until then the docs say: "bring a working
kubeconfig; managed cloud is not in the tested support matrix."

---

## Small hygiene (do in passing)

- [x] Remove the unused `@tauri-apps/plugin-notification` frontend dependency.
      Notifications fire from Rust.
- [x] Generate the README resource counts from the catalog and frontend test
      counts from Vitest output. The docs workflow checks both.
- [x] Rewrite the README architecture section for cid-keyed `ClientManager`
      state.
- [x] Replace the stale automated-suite counts at the top of
      `docs/verification.md` with generated or date-stamped results.
- [x] Add CHANGELOG lines for B60, B79, B83, B84 and B87–B89, which shipped
      in the 0.6.0 tag without entries.
- [x] ~~`dry_run_yaml` registered twice in `generate_handler!`~~. Fixed.
- [x] ~~One script for typecheck + vitest + Rust tests + clippy + optional
      live harnesses~~. Done as `dev/verify.sh`.

## Parking lot

Merged from v4–v7. Ideas since promoted or shipped have been dropped: auto-update
(B72), RBAC-aware actions (B88), staleness badges (B74-L), copy as kubectl
(B88), multi-cluster (B76/B77), NetworkPolicies and quotas (B80), persistent
port-forwards (B89 presets), customizable columns (B87), the plugin system
(B85).

- **Workspaces**: named groups of clusters above the cluster rail. Wants real
  multi-cluster usage feedback first.
- **Terminal multiplexer**: split panes or multiple shells per pod.
- **Audit log viewer**: stream and filter the API server audit log when an
  audit policy exists.
- **Resource dependency validation**: before deleting a ConfigMap/Secret, list
  the workloads that reference it.
- **Metrics stack installer**: Lens offers one-click Prometheus. k7s's
  degrade-gracefully stance may be the better opinion. B95's optional install
  covers the local case.
- **i18n**: defer until a real non-English contributor or customer appears.
  Then it's a large item.

## Suggested order

1. Release-acceptance lane (B70–B73, B84 hardware) in parallel, as credentials
   and hardware allow.
2. Real-app acceptance pass for B60/B87/B88/B89, and get B83's nightly e2e to
   gating.
3. B90 (finish) → B91 → B92: catalog and relationship parity (v0.8).
4. B93 → B94 → B95: install, create and metrics workflows (v0.9).
5. B85, once B87/B90 contracts have settled.
6. B86, two release candidates, then 1.0.

Dependencies: B90's version gating informs B91. B82's PATH and temp-kubeconfig
work powers B93. B93's local repo fixture can back B95's optional stack
install. B87 supplies B85's declarative column engine. B74-L's error taxonomy
feeds B86's troubleshooting docs. B74-C has no edge into 1.0.

---

## Completed

Newest first. Full records are in the git log and the legacy files.

### v0.9 — Deploy and customize

- **B85 — Extension system v1.** Local JSON/YAML manifests share the B87 column
  schema and can group and order kinds, choose icons, and add linked Properties
  fields. JavaScript tabs run in a worker inside an opaque-origin iframe with a
  versioned message port. On 2026-12-26 the packaged Mac app rendered the HTTPRoute
  example and allowed a related Service read. The [capability fixture](e2e/fixtures/extensions/README.md)
  verified a failed Tauri invocation and denied reads of ungranted, unrelated,
  and cross-namespace objects. Removing the declarative directory removed its
  group, column, and field. Settings rejected API 2 and the diagnostic ZIP listed
  the loaded versions. The [API types](packages/k7s-extension-api) passed a local
  package dry run.
- **B95 — Metrics source and local stack settings.** Metrics settings save
  automatic or tested manual Prometheus selection and Pod/Node visibility per
  cluster. The optional kind chart previews the full manifest, target namespace,
  version, and nine resources before Helm changes the cluster. On 2026-12-26
  the [kind check](src-tauri/examples/metrics_sources_check.rs) returned identical
  Pod and Node history for both source modes, verified API metrics with a bad
  source, and confirmed Helm removed cluster-scoped RBAC. The packaged Mac app
  installed and removed the stack from explicit reviews, switched source modes,
  surfaced the bad-source error, and hid table metrics while cluster usage stayed live.
- **B94 — Resource templates and creation history.** The create workspace has
  bundled YAML templates, typed parameters, import and export, and server dry-run
  diffs per document. It checks the served API version before creating and saves
  redacted templates, drafts, and history in the app data directory. On
  2026-12-26 the packaged Mac app parameterized and created a Deployment and
  Service, rejected an unsupported API version before writes, and restored an
  imported template, redacted failed draft, and history after restart. The
  exported YAML retained its parameter and omitted the fixture Secret value.
- **B93 — Helm repositories, install, and upgrade.** The workspace runs the
  selected Helm executable with a single-context temporary kubeconfig and shares
  Helm's repository and release storage. A server dry run previews the chart
  and values. Confirmation reuses the archive and rejects a changed revision
  or kubeconfig. On 2026-12-26 the [loopback fixture](dev/cluster/helm-repo-fixture.sh)
  passed repository add, refresh, search, and removal, install, upgrade, CLI
  readback, rollback, and uninstall against Helm 4.3.3. The packaged app
  previewed and applied two revisions from an authenticated local repository.
  The repository response, command preview, logs, and exported diagnostic ZIP
  contained no fixture credentials.

### v0.8 — Kubernetes catalog parity

- **B92 — Applications.** Groups retained resources by namespace and
  `app.kubernetes.io/instance`, with versions, resource counts, current
  workload health, topology, and combined logs. A Helm release links to
  matching applications through labels and live ownership. On 2026-12-26,
  the packaged Mac app grouped the two instances from the
  [kind fixture](dev/cluster/applications.yaml), cleared the staging failure
  after rollout, and exported logs from both prod pods with no staging
  lines. The Helm detail link opened the matching application graph.
- **B91 — Gateway API.** Network/Gateway follows the live CRD catalog. Tables
  show Accepted, Programmed, and ResolvedRefs. Properties and topology resolve
  classes, gateways, listener attachments, routes, backends, and ReferenceGrants.
  Verified on 2026-12-26 with eight standard and ten experimental kinds in the
  [Gateway fixture](dev/cluster/gateway-fixture.sh). The packaged Mac app showed
  the rejected HTTPRoute, its related grant, and the topology. Removing the CRDs
  returned the app to Overview and removed the saved route view from search.
- **B90 — Built-in resource coverage, wave 2.** Scheduling, coordination,
  network discovery, replication controllers, admission policies and bindings,
  and discovered VPAs. The kind checks compared supported tables with the live
  API on 2026-12-26. Properties checks verified Service endpoint links and
  readiness, Lease holder links, and both VPA container recommendations with
  the target workload link. The packaged Mac app hid unavailable mutating
  admission APIs on the default kind cluster. On a beta-enabled cluster it
  showed the mutating policy and binding tables, highlighted the CEL, and
  exposed links to the policy and its ConfigMap parameter.

### Backlog v7, v0.7 row: daily operator workflow ([v7](docs/legacy/backlog-v7.md))
- **B89 — Port-forward manager.** A searchable modal with open-in-browser,
  stop, edit-port and save-as-preset. Presets are cid-bound with opt-in
  restart on reconnect. Service restarts re-resolve endpoints.
  On 2026-12-26, opened the kind Service in Chrome, changed the port, then
  verified automatic recovery after app restart and a control-plane outage
  with the Service's pod replaced.
- **B88 — Metadata editor + transparent mutations** *(absorbs B62, B64)*.
  JSON Patch label/annotation editing with selector-dependency warnings and a
  Helm-field guard. A kubectl-equivalent preview in every confirm.
  SelfSubjectAccessReview-gated actions. Verified restricted actions, the
  native kubectl preview, and backend refusal of Helm metadata changes against
  kind on 2026-12-26.
- **B87 — Table controls, custom columns, CSV** *(absorbs B67)*. Per-`{cid,
  kind}` hide/reorder/resize, label/annotation/JSONPath columns, and full
  logical-result CSV export. Verified a macOS CSV save, reordered columns after
  restart, and pointer-based resizing with width restored in the Ubuntu app
  on 2026-12-26.
- **B60 — Saved views.** Kind, namespace, filter (now with `col=value|value`),
  sort, scope and columns. Built-ins, a toolbar dropdown, ⌘K `view:` items,
  persisted per cluster. Verified a macOS app restart and ⌘K `view:` restore
  against kind on 2026-12-26.

### Backlog v7, v0.6 row: honest under failure ([v7](docs/legacy/backlog-v7.md))
- **B84 — Accessibility & keyboard.** Real buttons, table/tab/dialog
  semantics, a tokenized focus ring, focus traps, live regions, DOM fallbacks
  for the canvas views, and zero serious/critical axe findings in both themes.
  The hardware half is above.
- **B83 — Component, kind and packaged e2e CI.** RTL interaction tests, a
  manifested live-harness runner on kind, and a nightly WebDriver e2e. Final
  acceptance is above.
- **B74-L — Typed failures & watcher health.** An error envelope (code,
  message, action, detail), per-kind `starting|live|backoff|forbidden|stopped`,
  stale clusters that keep their rows, kind/cluster retry, and exec-plugin
  harnesses.
- **B82 — Integrated kubectl terminal.** A pty shell bound to the viewed
  cluster through a 0600 temp kubeconfig, with cluster-badged tabs and orphan
  sweeps.

### Backlog v6 — the road to a professional Lens alternative ([v6](docs/legacy/backlog-v6.md))
- **B81 — Helm rollback & uninstall** (phase 1). Interop proven against Helm
  4.2.3 with `helm_write_check`.
- **B80 — Kind coverage sweep** *(absorbs B61)*. HPA, PDB, NetworkPolicy,
  ResourceQuota, LimitRange and webhooks. PDB math in the drain confirm.
- **B79 — Cluster overview dashboard** *(absorbs B63)*.
- **B78 — 10k-object scale.** Delta row updates, a resync escape hatch, and
  no IPC from unviewed background clusters.
- **B76/B77 — Multi-cluster backend + UI.** A cid-keyed manager and store, a
  cluster rail, instant switching.
- **B75 — Security hardening.** A real CSP, minimal capabilities, supply-chain
  gates, SECURITY.md.
- **B73 — Diagnostics.** A rotating log file, frontend error forwarding, a
  redacted export bundle, and opt-in crash reporting.
- **B72 — Auto-update plumbing.** E2E acceptance is above.
- **B71 — Windows/Linux builds.** Real-host acceptance is above.
- **B69 — MIT license, CHANGELOG, `dev/bump.sh` version single-sourcing.**
  Also closes v4's B51 publishing hygiene, together with the CI that now
  exists.
- *B70 (signing) is open, see above. B74 was split into B74-L (done) and B74-C
  (deferred).*

### Backlog v5 — feature ideas ([v5](docs/legacy/backlog-v5.md))
- **B54 — Diff tab** (live vs last-applied / managed-fields) · **B55 —
  Topology graph** · **B56 — Bookmarks** · **B57 — Event timeline** ·
  **B58 — Usage vs limits overlay**. Live acceptance is above.
- Absorbed: B61 → B80, B62/B64 → B88, B63 → B79, B67 → B87. B59, B66 and B68
  passed local acceptance (see Later). B65 requires a user request.

### M9 — Kubeconfig QR for mk7s
- **▣** on a cluster-switcher context row exports that context as a
  standalone kubeconfig and cycles an `MK7S1` QR sequence for the phone app.

### Backlog v4 ([v4](docs/legacy/backlog-v4.md))
- **B30 — CRD printer columns** · **B31 — Workload logs** · **B44 — Pod
  sparklines** · **B32 — Problems view** · **B34b — Rollout undo** ·
  **B45 — Discovery-based live harnesses** · **B46 — Remaining reference
  gaps** · **B36 — Create from YAML** · **B37 — Copy secret without
  display** · **B47 — CronJob/Job verbs** · **B48 — TLS cert inspection** ·
  **B49 — RBAC chains** · **B50 — Warning notifications** · **B51 —
  Publishing hygiene** (via B69).
- **B39 — Bulk selection & row context menu** · **B53 — Node debug shell** ·
  **B52 — Light theme**.

### Backlog v3 (B28–B43)
B43 Ingress detail + IngressClasses · B42 ServiceAccounts and missed links ·
B41 cell-level nav, ReplicaSets, StorageClasses · B40 PVs/PVCs · B38
Prometheus node-chart history · B36a dry-run diff before apply · B35 Helm
release detail · B34 restart · B33 related-resource navigation · B29
crash-loop debugging (previous logs, since, save) · B28 command palette ·
B27 node metrics plots.

### Backlog v2 (B14–B26)
Cluster-wide Events (B14) · CRD discovery + lazy watchers (B15) · Service
port-forwards (B16) · persisted kubeconfig imports (B17) · Properties beyond
pods (B18) · shell UX polish (B19) · PDB-aware drain (B20) · table
virtualization (B21) · window-state persistence (B22) · settings panel (B23) ·
`dev/run.sh` (B24) · release pipeline (B25) · Helm releases from storage
Secrets (B26).

### Backlog v1 (B1–B13)
Detail panel (B1) · table filter (B2) · delete/scale/cordon (B3) · exec shell
(B4) · column sorting (B5) · pod port-forwards (B6) · multi-container logs
(B7) · keyboard navigation (B10) · persisted UI state (B11) · namespace pod
counts (B12) · pod properties panel (B13).

### Epics (E1–E8): the original build
Scaffold & design foundation (E1) · Rust Kubernetes core (E2) · app shell
(E3) · resource tables for the 12 original kinds (E4) · pod detail panel (E5)
· context switching & resilience (E6) · verification and packaging (E7) ·
kubeconfig import (E8). Story-level breakdown: [tasks.md](tasks.md).
