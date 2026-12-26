/** A built-in resource plural or the discovered group/plural id of a CRD. */
export type KindId = string;

export type CustomColumn =
  | { id: string; type: "label" | "annotation"; name: string; key: string }
  | { id: string; type: "jsonpath"; name: string; path: string };

export interface ResourceRef {
  kind: KindId;
  name: string;
  namespace?: string;
}

export interface PropertySection {
  title: string;
  fields: {
    label: string;
    path: string;
    ref?: { kind: KindId; namePath: string; namespacePath?: string };
  }[];
}

export interface Tab {
  id: string;
  title: string;
  /** A classic JavaScript file in the manifest directory. */
  script: string;
  /** Related kinds the tab can read in the selected object's namespace. */
  readKinds?: KindId[];
}

export interface KindContribution {
  kind: KindId;
  columns?: CustomColumn[];
  navigation?: { group?: string; order?: number; icon?: string };
  properties?: PropertySection[];
  tabs?: Tab[];
}

export interface Manifest {
  apiVersion: 1;
  id: string;
  name: string;
  version: string;
  kinds: KindContribution[];
}

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

export interface TabView {
  heading?: string;
  text?: string;
  rows?: { label: string; value: string }[];
}

export interface TabContext {
  apiVersion: 1;
  selection: ResourceRef;
  object: Json;
  get(ref: ResourceRef): Promise<Json>;
  listRelated(kind: KindId): Promise<ResourceRef[]>;
  render(view: TabView): void;
}

/** Register the entry point in the tab's classic script. */
declare global {
  const k7s: { register(run: (context: TabContext) => void | Promise<void>): void };
}

export type TabRequest =
  | { apiVersion: 1; id: number; method: "get"; ref: ResourceRef }
  | { apiVersion: 1; id: number; method: "listRelated"; kind: KindId };

export type TabResponse =
  | { apiVersion: 1; id: number; result: Json | ResourceRef[] }
  | { apiVersion: 1; id: number; error: "forbidden" | "unavailable" };
