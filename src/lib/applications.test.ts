import { describe, expect, it } from "vitest";
import type { Row } from "../providers/types";
import { applicationRow, applicationTopology, deriveApplications, helmApplications } from "./applications";
import { deriveProblems } from "./problems";

const labels = {
  "app.kubernetes.io/instance": "checkout",
  "app.kubernetes.io/name": "Checkout",
  "app.kubernetes.io/version": "1.2.0",
};

function resource(namespace: string, name: string, extra: Partial<Row> = {}): Row {
  return { uid: `${namespace}/${name}`, name, namespace, labels, cells: [], ...extra };
}

describe("application inventory", () => {
  it("groups labelled resources by namespace and instance, and keeps ownership edges within the group", () => {
    const deployment = resource("prod", "checkout-deploy");
    const pod = resource("prod", "checkout-pod", { owners: [deployment.uid] });
    const rows = {
      deployments: [deployment, resource("staging", "preview")],
      pods: [pod, resource("prod", "unlabelled", { labels: undefined })],
    };
    const apps = deriveApplications(rows, []);
    expect(apps.map((app) => app.id)).toEqual(["prod/checkout", "staging/checkout"]);
    expect(apps.map((app) => app.members.length)).toEqual([2, 1]);
    const graph = applicationTopology(apps[0], []);
    expect(graph.nodes.map((node) => node.name)).not.toContain("preview");
    expect(graph.edges).toContainEqual({
      from: "deployments:prod/checkout-deploy",
      to: "pods:prod/checkout-pod",
      rel: "ownership",
    });
    expect(applicationRow(apps[0]).cells.map((cell) => cell.text)).toEqual([
      "checkout", "prod", "Checkout", "1.2.0", "—", "2", "1", "Healthy",
    ]);
  });

  it("uses current workload problems and clears health after the pod recovers", () => {
    const pods = ["prod", "staging"].map((namespace) => resource(namespace, "checkout-pod", {
      cells: [
        ...Array.from({ length: 7 }, () => ({ text: "", tone: "secondary" as const })),
        namespace === "prod" ? { text: "Running", tone: "ok" } : { text: "CrashLoopBackOff", tone: "err" },
      ],
    }));
    const rows = { pods };
    const apps = deriveApplications({ ...rows, problems: deriveProblems(rows) }, []);
    expect(apps.map((app) => app.health)).toEqual(["ok", "err"]);
    pods[1].cells[7] = { text: "Running", tone: "ok" };
    const recovered = deriveApplications({ ...rows, problems: deriveProblems(rows) }, []);
    expect(recovered.map((app) => app.health)).toEqual(["ok", "ok"]);
  });

  it("links a Helm release to an instance established by the release's ownership", () => {
    const won = resource("prod", "checkout-deploy", {
      annotations: { "meta.helm.sh/release-name": "shop", "meta.helm.sh/release-namespace": "prod" },
    });
    const other = resource("staging", "checkout-deploy", {
      annotations: { "meta.helm.sh/release-name": "shop", "meta.helm.sh/release-namespace": "staging" },
    });
    const apps = deriveApplications({ deployments: [won, other] }, []);
    expect(helmApplications(apps, resource("prod", "shop"))).toEqual([
      { kind: "applications", namespace: "prod", name: "checkout" },
    ]);
  });
});
