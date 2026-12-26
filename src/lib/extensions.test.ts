import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import frameScript from "../extensions/frame.js?raw";
import paneSource from "../components/detail/ExtensionPane.tsx?raw";
import tauriConfig from "../../src-tauri/tauri.conf.json";
import { customCell } from "./columns";
import { EMPTY_EXTENSION_CATALOG, detailTabs, propertySection, relatedReferences, withExtensionColumns } from "./extensions";
import type { Json, Manifest, ResourceRef } from "../../packages/k7s-extension-api";
import type { Topology } from "../providers/types";

const selection: ResourceRef = { kind: "gateway.networking.k8s.io/httproutes", name: "route", namespace: "staging" };

describe("extension contributions", () => {
  it("uses B87's column evaluator and hides contributions when disabled", () => {
    const manifest: Manifest = {
      apiVersion: 1, id: "team", name: "Team", version: "1.0.0",
      kinds: [{
        kind: selection.kind,
        columns: [{ id: "team", type: "jsonpath", name: "TEAM", path: ".labels.team" }],
        tabs: [{ id: "team", title: "Team Details", script: "team.js" }],
      }],
    };
    const catalog = {
      ...EMPTY_EXTENSION_CATALOG,
      packages: [{ manifest, scripts: [{ file: "team.js", code: "k7s.register(() => {})" }] }],
    };
    const column = withExtensionColumns(catalog, selection.kind).custom[0];
    expect(customCell({ uid: "route", name: "route", cells: [], labels: { team: "platform" } }, column).text).toBe("platform");
    expect(detailTabs(catalog, selection.kind, false, true).map((tab) => tab.id)).toContain("extension:team:team");
    const disabled = { ...catalog, disabled: ["team"] };
    expect(withExtensionColumns(disabled, selection.kind).custom).toEqual([]);
    expect(detailTabs(disabled, selection.kind, false, true).map((tab) => tab.id)).not.toContain("extension:team:team");
  });

  it("extracts a Properties link from the selected namespace", () => {
    const object: Json = { spec: { rules: [{ backendRefs: [{ name: "api" }] }] } };
    const path = ".spec.rules[0].backendRefs[0].name";
    const section = propertySection({
      title: "Backend",
      fields: [{ label: "Service", path, ref: { kind: "services", namePath: path } }],
    }, object, selection);
    expect(section.body.fields[0]).toMatchObject({
      value: { text: "api" },
      nav: { kind: "services", name: "api", namespace: "staging" },
    });
  });

  it("grants only direct related objects of declared kinds in the selected namespace", () => {
    const topology: Topology = {
      nodes: [
        { id: "seed", nav: selection.kind, kind: "HTTPRoute", name: "route", namespace: "staging" },
        { id: "allowed", nav: "services", kind: "Service", name: "api", namespace: "staging" },
        { id: "unrelated", nav: "services", kind: "Service", name: "other", namespace: "staging" },
        { id: "other-ns", nav: "services", kind: "Service", name: "shared", namespace: "prod" },
        { id: "other-kind", nav: "deployments", kind: "Deployment", name: "api", namespace: "staging" },
      ],
      edges: [
        { from: "seed", to: "allowed", rel: "reference" },
        { from: "allowed", to: "unrelated", rel: "reference" },
        { from: "seed", to: "other-ns", rel: "reference" },
        { from: "seed", to: "other-kind", rel: "reference" },
      ],
    };
    expect(relatedReferences(selection, ["services"], topology)).toEqual([
      { kind: "services", name: "api", namespace: "staging" },
    ]);
  });

  it("allows only the trusted frame script hash in both frame and parent policies", () => {
    const source = `sha256-${createHash("sha256").update(frameScript, "utf8").digest("base64")}`;
    expect(paneSource).toContain(`const frameHash = "${source}"`);
    expect(tauriConfig.app.security.csp).toContain(`'${source}'`);
    expect(tauriConfig.app.security.devCsp).toContain(`'${source}'`);
  });
});
