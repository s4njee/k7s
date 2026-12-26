"use strict";

{
  let entry;
  Object.defineProperty(globalThis, "k7s", {
    value: Object.freeze({
      register(run) {
        if (entry || typeof run !== "function") throw new Error("Register one extension entry point.");
        entry = run;
      },
    }),
  });

  addEventListener("message", async ({ data, ports }) => {
    const port = ports[0];
    const pending = new Map();
    let next = 0;
    const rpc = (method, args) => new Promise((resolve, reject) => {
      if (next >= 64) {
        reject(new Error("unavailable"));
        return;
      }
      const id = ++next;
      pending.set(id, { resolve, reject });
      port.postMessage({ apiVersion: 1, id, method, ...args });
    });
    port.onmessage = ({ data: message }) => {
      if (message?.apiVersion !== 1) return;
      const reply = pending.get(message.id);
      if (!reply) return;
      pending.delete(message.id);
      if (message.error) reply.reject(new Error(message.error));
      else reply.resolve(message.result);
    };

    try {
      if (!entry) throw new Error("No extension entry point was registered.");
      await entry(Object.freeze({
        apiVersion: 1,
        selection: data.selection,
        object: data.object,
        get: (ref) => rpc("get", { ref }),
        listRelated: (kind) => rpc("listRelated", { kind }),
        render: (view) => postMessage({ type: "render", view }),
      }));
    } catch {
      postMessage({ type: "error" });
    }
  }, { once: true });
}
