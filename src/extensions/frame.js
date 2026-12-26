// Trusted frame code. Extension scripts run in a worker without a DOM.
function startExtension(event) {
  if (event.source !== parent || event.data?.type !== "k7s-extension-start" || !event.ports[0]) return;
  removeEventListener("message", startExtension);

  const root = document.querySelector("main");
  let worker;
  let timer;
  let workerUrl;
  const stop = () => {
    clearTimeout(timer);
    worker?.terminate();
    if (workerUrl) URL.revokeObjectURL(workerUrl);
  };
  const fail = (message) => {
    stop();
    root.textContent = message;
    parent.postMessage({ type: "k7s-extension-displayed" }, "*");
  };
  const line = (tag, text, limit) => {
    const element = document.createElement(tag);
    element.textContent = typeof text === "string" ? text.slice(0, limit) : "";
    return element;
  };

  addEventListener("pagehide", stop, { once: true });
  try {
    const { bootstrap, code, selection, object } = event.data;
    workerUrl = URL.createObjectURL(new Blob([bootstrap, "\n", code], { type: "text/javascript" }));
    worker = new Worker(workerUrl);
    worker.addEventListener("error", () => fail("The extension script could not run."));
    timer = setTimeout(() => fail("The extension did not render within 15 seconds."), 15000);
    worker.addEventListener("message", ({ data }) => {
      if (data?.type === "error") {
        fail("The extension could not render this object.");
        return;
      }
      if (data?.type !== "render" || !data.view || typeof data.view !== "object") return;
      clearTimeout(timer);
      const { heading, text, rows } = data.view;
      root.replaceChildren();
      if (heading) root.append(line("h1", heading, 160));
      if (text) root.append(line("p", text, 4000));
      if (Array.isArray(rows)) {
        const list = document.createElement("dl");
        for (const row of rows.slice(0, 80)) {
          if (row && typeof row === "object") list.append(line("dt", row.label, 150), line("dd", row.value, 1800));
        }
        root.append(list);
      }
      parent.postMessage({ type: "k7s-extension-displayed" }, "*");
    });
    worker.postMessage({ selection, object }, [event.ports[0]]);
  } catch {
    fail("The extension worker could not start.");
  }
}

addEventListener("message", startExtension);
parent.postMessage({ type: "k7s-extension-ready" }, "*");
