# k7s extension API v1

In the native k7s app, open **Settings → Extensions** to find the extensions
directory. Copy each extension into its own subdirectory. Choose **Reload
extensions** or restart the app to pick up additions, edits, and removals.
Settings shows each version and lets you disable an extension.

Each package has one `manifest.json` or `manifest.yaml`. Define it with the
`Manifest` type from this package. Use a built-in resource plural such as
`services`, or a discovered CRD id such as
`gateway.networking.k8s.io/httproutes`. The repository's
[`gateway-catalog`](../../examples/extensions/gateway-catalog/manifest.yaml)
example adds a column, sidebar group and linked Properties field.

- Columns share k7s's custom column types. JSONPath columns read `.labels`,
  `.annotations`, `.name`, and `.namespace` on the table row.
- Properties fields read the selected object and accept dotted JSONPath with
  numeric indices. A field's optional `ref` links to a resource by kind and
  `namePath`. `namespacePath` can override the selected namespace.
- Navigation accepts a group label, numeric order within the group, and a text
  icon. Unspecified order defaults to zero. The first active extension in
  directory order wins if two packages configure the same kind's navigation.

A JavaScript tab references one classic script in its package directory. Call
`k7s.register` with a function that receives the selected object and read-only
data methods. Call `render` with a heading, text, and optional rows. The worker
runs inside a sandboxed iframe. The host returns related objects only when a
topology edge connects them directly to the selection, they share its namespace,
and their kind appears in `readKinds`. The bridge rejects Secret and Helm reads.
The worker receives the selected Kubernetes object with k7s's redaction rules.
The example [route summary](../../examples/extensions/route-summary/backends.js)
lists Service ports for an HTTPRoute.

The file format and message protocol both use API version 1. An app rejects
manifests that request a different API version. A diagnostics archive contains
extension ids, versions, API versions, and enabled states.
