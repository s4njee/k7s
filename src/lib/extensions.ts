import type {
  Json, KindContribution, Manifest, PropertySection, ResourceRef, Tab,
} from "../../packages/k7s-extension-api";
import type { ColumnPrefs, Topology } from "../providers/types";
import { customColumnId, EMPTY_COLUMN_PREFS } from "./columns";
import { jsonpathCell, evalJsonPath } from "./jsonpath";
import { DETAIL_TABS, tabsFor } from "./kinds";

export interface ExtensionCatalog {
  directory: string | null;
  packages: { manifest: Manifest; scripts: { file: string; code: string }[] }[];
  rejected: { directory: string; message: string }[];
  disabled: string[];
  error: string | null;
}

export interface ExtensionWorkflow {
  list(reload: boolean): Promise<ExtensionCatalog>;
  toggle(id: string, enabled: boolean): Promise<ExtensionCatalog>;
  object(cid: string, ref: ResourceRef): Promise<Json>;
  topology(cid: string, ref: ResourceRef): Promise<Topology>;
}

export type ExtensionTabId = `extension:${string}:${string}`;
export type ExtensionTab = Tab & { key: ExtensionTabId; code: string };

export const EMPTY_EXTENSION_CATALOG: ExtensionCatalog = {
  directory: null, packages: [], rejected: [], disabled: [], error: null,
};

function contributions(catalog: ExtensionCatalog, kind: string) {
  return catalog.packages
    .filter(({ manifest }) => !catalog.disabled.includes(manifest.id))
    .flatMap((entry) => {
      const matched = entry.manifest.kinds.find((contribution) => contribution.kind === kind);
      return matched ? [{ ...entry, contribution: matched }] : [];
    });
}

export function extensionNavigation(catalog: ExtensionCatalog): Map<string, KindContribution["navigation"]> {
  const navigation = new Map<string, KindContribution["navigation"]>();
  for (const { manifest } of catalog.packages) {
    if (catalog.disabled.includes(manifest.id)) continue;
    for (const entry of manifest.kinds) {
      if (entry.navigation && !navigation.has(entry.kind)) navigation.set(entry.kind, entry.navigation);
    }
  }
  return navigation;
}

export function withExtensionColumns(catalog: ExtensionCatalog, kind: string, prefs?: ColumnPrefs) {
  const base = prefs ?? EMPTY_COLUMN_PREFS;
  const existing = new Set(base.custom.map(customColumnId));
  const custom = contributions(catalog, kind).flatMap(({ contribution, manifest }) =>
    (contribution.columns ?? []).flatMap((column) => {
      const id = customColumnId(column);
      if (existing.has(id)) return [];
      existing.add(id);
      return [{ ...column, id: `${manifest.id}:${column.id}` }];
    }),
  );
  return custom.length ? { ...base, custom: [...base.custom, ...custom] } : base;
}

export function extensionSections(catalog: ExtensionCatalog, kind: string): PropertySection[] {
  return contributions(catalog, kind).flatMap(({ contribution }) => contribution.properties ?? []);
}

export function extensionTabs(catalog: ExtensionCatalog, kind: string): ExtensionTab[] {
  return contributions(catalog, kind).flatMap(({ contribution, manifest, scripts }) =>
    (contribution.tabs ?? []).flatMap((tab) => {
      const script = scripts.find((entry) => entry.file === tab.script);
      if (!script) return [];
      return [{ ...tab, key: `extension:${manifest.id}:${tab.id}` as const, code: script.code }];
    }),
  );
}

export function detailTabs(catalog: ExtensionCatalog, kind: string, isPod: boolean, showMetrics: boolean) {
  const nativeIds = tabsFor(kind, isPod, showMetrics, extensionSections(catalog, kind).length > 0);
  return [
    ...nativeIds.flatMap((id) => DETAIL_TABS.find((tab) => tab.id === id) ?? []),
    ...extensionTabs(catalog, kind).map((extension) => ({ id: extension.key, label: extension.title, extension })),
  ];
}

export function propertySection(section: PropertySection, object: Json, selection: ResourceRef) {
  return {
    title: section.title,
    body: {
      type: "fields" as const,
      fields: section.fields.map(({ label, path, ref }) => {
        const value = jsonpathCell(path, object);
        if (!ref) return { label, value };

        const name = evalJsonPath(ref.namePath, object);
        const namespace = ref.namespacePath ? evalJsonPath(ref.namespacePath, object) : undefined;
        const nav = typeof name === "string" && name
          ? { kind: ref.kind, name, namespace: typeof namespace === "string" ? namespace : selection.namespace }
          : undefined;
        return { label, value, nav };
      }),
    },
  };
}

/** The host grants exact graph neighbors in the selected object's namespace. */
export function relatedReferences(selection: ResourceRef, kinds: string[], topology: Topology): ResourceRef[] {
  if (!selection.namespace) return [];
  const seed = topology.nodes.find((node) =>
    node.nav === selection.kind && node.name === selection.name && node.namespace === selection.namespace,
  );
  if (!seed) return [];

  const adjacent = new Set(topology.edges.flatMap(({ from, to }) => {
    if (from === seed.id) return [to];
    return to === seed.id ? [from] : [];
  }));
  return topology.nodes
    .filter((node) => node.id !== seed.id && adjacent.has(node.id) && kinds.includes(node.nav)
      && node.namespace === selection.namespace)
    .map((node) => ({ kind: node.nav, name: node.name, namespace: node.namespace }));
}
