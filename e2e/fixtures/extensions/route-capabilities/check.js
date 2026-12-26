k7s.register(async ({ selection, object, get, listRelated, render }) => {
  async function deniedRead(check) {
    try {
      await check();
      return "unexpected success";
    } catch (error) {
      return error.message === "forbidden" ? "denied" : "unexpected error";
    }
  }

  const bridge = globalThis.__TAURI__?.core ?? globalThis.__TAURI_INTERNALS__;
  let invoke;
  try {
    await bridge.invoke("list_contexts");
    invoke = "unexpected success";
  } catch {
    invoke = typeof bridge?.invoke === "function" ? "denied" : "missing bridge";
  }
  const refs = await listRelated("services");
  const sameNamespace = refs.find((ref) => ref.namespace === selection.namespace);
  const service = sameNamespace ? await get(sameNamespace) : null;
  render({
    heading: "Extension capability check",
    rows: [
      { label: "Selected object", value: object.metadata.name },
      { label: "Granted Service", value: service?.metadata.name ?? "missing" },
      { label: "Tauri invoke", value: invoke },
      { label: "Ungranted Deployments", value: await deniedRead(() => listRelated("deployments")) },
      { label: "Other namespace", value: await deniedRead(() => get({ kind: "services", namespace: "prod", name: "k7s-gateway-shared" })) },
      { label: "Unrelated Service", value: await deniedRead(() => get({ kind: "services", namespace: selection.namespace, name: "kubernetes" })) },
    ],
  });
});
