# k7s-gpui

The native k7s front end, built on [GPUI](https://crates.io/crates/gpui-pre) and styled with the
xxplorer Dark design system. New k7s release tags publish this app. See B96 for remaining feature parity work.
Both front ends use the same backend, [`k7s-core`](../k7s-core).

```bash
cd crates/k7s-gpui
cargo run                 # connects to your kubeconfig's current context
```

Use **Tint background** (the palette icon in the toolbar) to toggle xxplorer's Blue background.
It darkens the workspace surfaces with a barely visible blue cast. The native app remembers the
choice. The UI uses the reference's 85% scale by
default. Set `K7S_UI_SCALE=100` to use the design dimensions at full size.

`rust-toolchain.toml` pins Rust 1.100.1, which gpui-pre requires. The crate has its own lockfile
and target dir, so its native dependencies never mix with Tauri's.

## Without a cluster

`K7S_DEMO` replays a file of recorded backend events instead of connecting. Generate one from the
web app's mock provider:

```bash
node --import ./dev/gpui/ts-resolve.mjs dev/gpui/demo-events.mjs > /tmp/k7s-demo.json
K7S_DEMO=/tmp/k7s-demo.json cargo run --manifest-path crates/k7s-gpui/Cargo.toml
```

For a screenshot without screen-recording rights, build with `--features snapshot` and set
`K7S_SNAPSHOT=out.png`. GPUI renders the window offscreen, writes the PNG and quits. These
variables set up the state first:

| Variable | Effect |
| --- | --- |
| `K7S_KIND` | Kind id to open, for example `deployments` or `argoproj.io/applications` |
| `K7S_NAMESPACE` | Namespace filter |
| `K7S_SELECT` | Index of the row to select, which opens the detail pane |
| `K7S_TAB=yaml` | Open the detail pane on YAML |
| `K7S_MENU` | Open the `contexts` or `namespaces` menu |
| `K7S_TINT=1` | Start the demo with the background tint enabled |
| `K7S_SNAPSHOT_DELAY` | Seconds to wait before capturing (default 2) |

## Packaged smoke test on Linux

Install `xdotool`, ImageMagick and Xvfb. The driver waits for the ConfigMap
watcher update and captures the rendered X11 window.

```bash
xvfb-run -a -s '-screen 0 1440x900x24' node dev/gpui/e2e.mjs \
  --app /path/to/k7s-gpui.AppImage --kubeconfig /path/to/fixture-config \
  --context kind-k7s-dev
```

## Layout

| Path | What |
| --- | --- |
| `src/theme.rs` | The Dark tokens, the mkit theme mapping and the bundled fonts |
| `src/assets.rs` | Embedded line icons |
| `src/kinds.rs` | Built-in kinds, generated from `src/lib/kinds.ts` |
| `src/backend.rs` | The tokio runtime, the event channel and one-shot calls |
| `src/model.rs` | Rows, status and health, rebuilt from backend events |
| `src/ui/` | Workspace, sidebar, table, detail pane and widgets |

Fonts are Xcalibur Inter and Xcalibur OpenMono (SIL OFL; licences in `assets/fonts`).
