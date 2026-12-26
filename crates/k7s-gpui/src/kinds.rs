//! The built-in kinds: sidebar group, label and the table's column headers.
//!
//! Generated from `src/lib/kinds.ts` (`KIND_META`), the column contract the
//! backend's mappers emit cells against: each row's `cells` line up with
//! `columns`. Overview and Problems are derived views in the Cluster group.

use crate::model::CustomKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Workloads,
    Network,
    Config,
    Storage,
    Cluster,
    Helm,
    Access,
    Custom,
}

impl Group {
    /// Sidebar order.
    pub const ALL: [Group; 8] = [
        Group::Workloads,
        Group::Network,
        Group::Config,
        Group::Storage,
        Group::Access,
        Group::Cluster,
        Group::Helm,
        Group::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::Workloads => "Workloads",
            Group::Network => "Network",
            Group::Config => "Config",
            Group::Storage => "Storage",
            Group::Cluster => "Cluster",
            Group::Helm => "Helm",
            Group::Access => "Access",
            Group::Custom => "Custom",
        }
    }

    /// The line icon drawn beside the group's rows.
    pub fn icon(self) -> &'static str {
        match self {
            Group::Workloads => "grid",
            Group::Network => "globe",
            Group::Config => "sliders",
            Group::Storage => "drive",
            Group::Cluster => "monitor",
            Group::Helm => "archive",
            Group::Access => "users",
            Group::Custom => "tag",
        }
    }
}

pub struct KindMeta {
    pub id: &'static str,
    pub group: Group,
    pub label: &'static str,
    pub columns: &'static [&'static str],
    /// Cluster-scoped kinds ignore the namespace filter.
    pub cluster_scoped: bool,
}

pub const KINDS: &[KindMeta] = &[
    KindMeta { id: "overview", group: Group::Cluster, label: "Overview", columns: &[], cluster_scoped: true },
    KindMeta {
        id: "problems",
        group: Group::Cluster,
        label: "Problems",
        columns: &["SEVERITY", "KIND", "OBJECT", "REASON", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "pods",
        group: Group::Workloads,
        label: "Pods",
        columns: &["NAME", "NAMESPACE", "READY", "RESTARTS", "CPU", "MEM", "AGE", "STATUS"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "deployments",
        group: Group::Workloads,
        label: "Deployments",
        columns: &["NAME", "NAMESPACE", "READY", "UP-TO-DATE", "AVAILABLE", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "replicasets",
        group: Group::Workloads,
        label: "ReplicaSets",
        columns: &["NAME", "NAMESPACE", "DESIRED", "CURRENT", "READY", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "statefulsets",
        group: Group::Workloads,
        label: "StatefulSets",
        columns: &["NAME", "NAMESPACE", "READY", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "daemonsets",
        group: Group::Workloads,
        label: "DaemonSets",
        columns: &["NAME", "NAMESPACE", "DESIRED", "READY", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "jobs",
        group: Group::Workloads,
        label: "Jobs",
        columns: &["NAME", "NAMESPACE", "COMPLETIONS", "DURATION", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "cronjobs",
        group: Group::Workloads,
        label: "CronJobs",
        columns: &["NAME", "NAMESPACE", "SCHEDULE", "SUSPENDED", "LAST RUN", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "horizontalpodautoscalers",
        group: Group::Workloads,
        label: "HPA",
        columns: &["NAME", "NAMESPACE", "REFERENCE", "TARGETS", "MINPODS", "MAXPODS", "REPLICAS", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "poddisruptionbudgets",
        group: Group::Workloads,
        label: "PDBs",
        columns: &[
            "NAME",
            "NAMESPACE",
            "MIN AVAILABLE",
            "MAX UNAVAILABLE",
            "CURRENT HEALTHY",
            "DISRUPTIONS ALLOWED",
            "AGE",
        ],
        cluster_scoped: false,
    },
    KindMeta {
        id: "services",
        group: Group::Network,
        label: "Services",
        columns: &["NAME", "NAMESPACE", "TYPE", "CLUSTER-IP", "PORTS", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "ingresses",
        group: Group::Network,
        label: "Ingresses",
        columns: &["NAME", "NAMESPACE", "HOSTS", "CLASS", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "networkpolicies",
        group: Group::Network,
        label: "NetworkPolicies",
        columns: &["NAME", "NAMESPACE", "POD-SELECTOR", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "ingressclasses",
        group: Group::Network,
        label: "IngressClasses",
        columns: &["NAME", "CONTROLLER", "PARAMETERS", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "configmaps",
        group: Group::Config,
        label: "ConfigMaps",
        columns: &["NAME", "NAMESPACE", "DATA", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "secrets",
        group: Group::Config,
        label: "Secrets",
        columns: &["NAME", "NAMESPACE", "TYPE", "DATA", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "resourcequotas",
        group: Group::Config,
        label: "ResourceQuotas",
        columns: &["NAME", "NAMESPACE", "REQUEST", "LIMIT", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "limitranges",
        group: Group::Config,
        label: "LimitRanges",
        columns: &["NAME", "NAMESPACE", "TYPES", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "serviceaccounts",
        group: Group::Access,
        label: "ServiceAccounts",
        columns: &["NAME", "NAMESPACE", "SECRETS", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "roles",
        group: Group::Access,
        label: "Roles",
        columns: &["NAME", "NAMESPACE", "RULES", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "clusterroles",
        group: Group::Access,
        label: "ClusterRoles",
        columns: &["NAME", "RULES", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "rolebindings",
        group: Group::Access,
        label: "RoleBindings",
        columns: &["NAME", "NAMESPACE", "ROLE", "SUBJECTS", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "clusterrolebindings",
        group: Group::Access,
        label: "ClusterRoleBindings",
        columns: &["NAME", "ROLE", "SUBJECTS", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "persistentvolumeclaims",
        group: Group::Storage,
        label: "PVCs",
        columns: &["NAME", "NAMESPACE", "STATUS", "VOLUME", "CAPACITY", "ACCESS", "CLASS", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "persistentvolumes",
        group: Group::Storage,
        label: "PersistentVolumes",
        columns: &["NAME", "CAPACITY", "ACCESS", "RECLAIM", "STATUS", "CLAIM", "CLASS", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "storageclasses",
        group: Group::Storage,
        label: "StorageClasses",
        columns: &["NAME", "PROVISIONER", "RECLAIM", "BINDING", "EXPANSION", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "nodes",
        group: Group::Cluster,
        label: "Nodes",
        columns: &["NAME", "STATUS", "ROLES", "CPU", "MEMORY", "VERSION"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "namespaces",
        group: Group::Cluster,
        label: "Namespaces",
        columns: &["NAME", "STATUS", "PODS", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "mutatingwebhookconfigurations",
        group: Group::Cluster,
        label: "MutatingWebhooks",
        columns: &["NAME", "WEBHOOKS", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "validatingwebhookconfigurations",
        group: Group::Cluster,
        label: "ValidatingWebhooks",
        columns: &["NAME", "WEBHOOKS", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "priorityclasses",
        group: Group::Cluster,
        label: "PriorityClasses",
        columns: &["NAME", "VALUE", "GLOBAL-DEFAULT", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "runtimeclasses",
        group: Group::Cluster,
        label: "RuntimeClasses",
        columns: &["NAME", "HANDLER", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "leases",
        group: Group::Config,
        label: "Leases",
        columns: &["NAME", "HOLDER", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "replicationcontrollers",
        group: Group::Workloads,
        label: "ReplicationControllers",
        columns: &["NAME", "DESIRED", "CURRENT", "READY", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "endpoints",
        group: Group::Network,
        label: "Endpoints",
        columns: &["NAME", "ENDPOINTS", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "endpointslices",
        group: Group::Network,
        label: "EndpointSlices",
        columns: &["NAME", "ADDRESSTYPE", "PORTS", "ENDPOINTS", "AGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "validatingadmissionpolicies",
        group: Group::Cluster,
        label: "ValidatingAdmissionPolicies",
        columns: &["NAME", "FAILURE POLICY", "VALIDATIONS", "PARAM KIND", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "validatingadmissionpolicybindings",
        group: Group::Cluster,
        label: "AdmissionPolicyBindings",
        columns: &["NAME", "POLICY NAME", "PARAM REF", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "mutatingadmissionpolicies",
        group: Group::Cluster,
        label: "MutatingAdmissionPolicies",
        columns: &["NAME", "FAILURE POLICY", "MUTATIONS", "PARAM KIND", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "mutatingadmissionpolicybindings",
        group: Group::Cluster,
        label: "AdmissionPolicyBindings",
        columns: &["NAME", "POLICY NAME", "PARAM REF", "AGE"],
        cluster_scoped: true,
    },
    KindMeta {
        id: "events",
        group: Group::Cluster,
        label: "Events",
        columns: &["TYPE", "REASON", "OBJECT", "NAMESPACE", "AGE", "COUNT", "MESSAGE"],
        cluster_scoped: false,
    },
    KindMeta {
        id: "helm",
        group: Group::Helm,
        label: "Releases",
        columns: &["NAME", "NAMESPACE", "CHART", "APP VERSION", "REVISION", "STATUS", "UPDATED"],
        cluster_scoped: false,
    },
];

pub fn builtin(id: &str) -> Option<&'static KindMeta> {
    KINDS.iter().find(|k| k.id == id)
}

/// A discovered CRD kind's columns: NAME, NAMESPACE when namespaced, its
/// printer columns, AGE. Must match the backend's `map_dynamic`.
pub fn custom_columns(ck: &CustomKind) -> Vec<String> {
    let mut cols = vec!["NAME".to_string()];
    if ck.namespaced {
        cols.push("NAMESPACE".into());
    }
    cols.extend(ck.printer_columns.iter().cloned());
    cols.push("AGE".into());
    cols
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_entries_have_expected_columns_and_unique_ids() {
        for (i, k) in KINDS.iter().enumerate() {
            match k.id {
                "overview" => assert!(k.columns.is_empty()),
                "problems" | "events" => assert!(k.columns.contains(&"OBJECT"), "{}", k.id),
                _ => assert!(k.columns.contains(&"NAME"), "{}", k.id),
            }
            assert!(KINDS[i + 1..].iter().all(|o| o.id != k.id), "{}", k.id);
        }
    }
}
