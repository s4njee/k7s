import { useMemo } from "react";
import { rowsFor, useStore } from "../store";
import type { CustomKind, NavTarget, Row, SyncStatus } from "../providers/types";

export const ARGO_APPLICATIONS = "argoproj.io/applications";
export const FLUX_KUSTOMIZATIONS = "kustomize.toolkit.fluxcd.io/kustomizations";
export const FLUX_HELM_RELEASES = "helm.toolkit.fluxcd.io/helmreleases";

const CONTROLLERS = [
  [ARGO_APPLICATIONS, "Argo CD Application"],
  [FLUX_KUSTOMIZATIONS, "Flux Kustomization"],
  [FLUX_HELM_RELEASES, "Flux HelmRelease"],
] as const;

const PRIORITY: Record<SyncStatus, number> = { OutOfSync: 2, Synced: 1, Unknown: 0 };

export interface GitOpsLink {
  status: SyncStatus;
  title: string;
  target: NavTarget;
}

export function resourceKey(name: string, namespace?: string): string {
  return JSON.stringify([namespace ?? "", name]);
}

export function gitOpsForKind(
  kind: string,
  catalog: CustomKind[],
  controllers: readonly (readonly Row[])[],
): Map<string, GitOpsLink> {
  const targetKind = catalog.find((entry) => entry.id === kind);
  const links = new Map<string, GitOpsLink>();
  for (const [index, [id, label]] of CONTROLLERS.entries()) {
    if (!catalog.some((entry) => entry.id === id)) continue;
    for (const controller of controllers[index] ?? []) {
      for (const managed of controller.managedResources ?? []) {
        const match = targetKind
          ? managed.group === targetKind.group && managed.kind === targetKind.kind
          : managed.nav === kind;
        if (!match) continue;
        const key = resourceKey(managed.name, managed.namespace);
        const current = links.get(key);
        const qualified = controller.namespace ? `${controller.namespace}/${controller.name}` : controller.name;
        const title = `${label} ${qualified}`;
        if (current && (PRIORITY[current.status] > PRIORITY[managed.status] ||
          (PRIORITY[current.status] === PRIORITY[managed.status] && current.title <= title))) continue;
        links.set(key, {
          status: managed.status, title,
          target: { kind: id, namespace: controller.namespace, name: controller.name },
        });
      }
    }
  }
  return links;
}

export function useGitOps(kind: string): Map<string, GitOpsLink> {
  const catalog = useStore((state) => state.customKinds);
  const applications = useStore((state) => rowsFor(state.rows, ARGO_APPLICATIONS));
  const kustomizations = useStore((state) => rowsFor(state.rows, FLUX_KUSTOMIZATIONS));
  const helm = useStore((state) => rowsFor(state.rows, FLUX_HELM_RELEASES));
  return useMemo(() => gitOpsForKind(kind, catalog, [applications, kustomizations, helm]),
    [kind, catalog, applications, kustomizations, helm]);
}
