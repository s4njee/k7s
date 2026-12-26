# Extension acceptance fixtures

Run `dev/cluster/gateway-fixture.sh` against the development kind cluster. Add the
sample HTTPRoute label with `kubectl -n staging label httproute k7s-fixture-http
team=platform --overwrite`.

Copy `examples/extensions/gateway-catalog`, `examples/extensions/route-summary`,
and the two directories next to this README into the packaged app's extensions
directory. Reload extensions from Settings. Open the HTTPRoute named
`k7s-fixture-http`.

- The table has a TEAM column with the value `platform`. Properties shows
  **Routing references** with a link to the local Service.
- **Backend Summary** shows the local Service and its port. **Capability Check**
  displays the selected route and the granted Service. The Tauri bridge is
  unavailable to the worker. Reading Deployments, the cross-namespace Service,
  and an unrelated Service returns `forbidden`.
- Settings rejects API 2. The exported diagnostic ZIP lists the three API 1
  extensions and their versions in `extensions.json`.
- Move `gateway-catalog` out of the extensions directory, then reload. The
  sidebar group, column, and Properties section disappear.
