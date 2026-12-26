# Contributing to k7s

Pick a story from [the backlog](backlog.md) and keep the change focused on its acceptance criteria. Open an [issue](https://github.com/s4njee/k7s/issues) for a reproducible defect or a feature request.

## Run the app

Install [Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/) and the toolchain versions declared in the repository. Run `pnpm install --frozen-lockfile`, then `pnpm tauri dev`. Use the [local fixture](dev/cluster/) for changes that need a cluster.

## Definition of done

- The normal app entry point works and tests cover the relevant behavior.
- `./dev/verify.sh` passes. For cluster changes, run the relevant live harness and record the kind and package results.
- Changes to cluster state keep the review and explicit confirmation steps. Errors show the cause and recovery action.
- Check both themes and keyboard navigation for affected UI. Use the [verification checklist](docs/verification.md) to record any manual or platform-specific acceptance still due.
- Update the backlog with implementation and acceptance evidence. Release gates stay open until their own required runs pass.

For docs, regenerate the reference with `node --experimental-strip-types dev/wiki-reference.mjs`. The documentation CI build runs the frontend tests, generates its test inventory, captures the demo screenshots and exports the wiki.
