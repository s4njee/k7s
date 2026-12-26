k7s.register(async ({ object, listRelated, get, render }) => {
  const related = await listRelated("services");
  const rows = await Promise.all(related.map(async (ref) => {
    const service = await get(ref);
    const ports = (service.spec?.ports ?? []).map((port) => port.port);
    return { label: ref.name, value: ports.join(", ") || "No service ports" };
  }));
  render({
    heading: `Backends for ${object.metadata.name}`,
    text: rows.length ? "Services in this namespace" : "No related services in this namespace.",
    rows,
  });
});
