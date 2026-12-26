//! Version-aware multi-document preview and creation.

use crate::error::{AppError, AppResult, ErrorCode, ErrorEnvelope};
use kube::api::{Api, PostParams};
use kube::core::{ApiResource, DynamicObject, GroupVersionKind};
use kube::Client;
use serde::Serialize;
use serde_yaml::Value;
use std::collections::{HashMap, HashSet};

use super::{dto::NavTarget, properties, templates, Cid, ClientManager};

#[derive(Serialize, Clone)]
pub struct CreatedResource {
    pub kind: String,
    pub name: String,
    pub namespace: Option<String>,
    pub nav: Option<NavTarget>,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DocumentOutcome {
    pub index: usize,
    pub id: Option<String>,
    pub kind: String,
    pub name: String,
    pub api_version: String,
    pub namespace: Option<String>,
    pub current: String,
    pub proposed: Option<String>,
    pub created: Option<CreatedResource>,
    pub error: Option<ErrorEnvelope>,
    pub skipped: bool,
}

struct PreparedDocument {
    api: Api<DynamicObject>,
    object: DynamicObject,
    nav: Option<String>,
    identity: Option<(String, String, Option<String>, String)>,
}

type Discovery = HashMap<String, Vec<(String, ApiResource, bool)>>;

/// Verify every remaining document before the first write. The cluster can
/// still change before the POSTs, so return each outcome and let the caller
/// skip the documents that already succeeded when retrying.
pub async fn batch(
    client: &Client,
    manager: &ClientManager,
    cid: &Cid,
    yaml: &str,
    namespace: &str,
    dry_run: bool,
    completed: &[String],
) -> Vec<DocumentOutcome> {
    let mut outcomes = Vec::new();
    let mut prepared = Vec::new();
    let mut definitions = Discovery::new();
    let mut seen = HashSet::new();
    let documents: Vec<_> = templates::parse(yaml).collect();
    for (index, document) in documents.into_iter().enumerate() {
        let mut outcome = DocumentOutcome {
            index,
            ..Default::default()
        };
        let operation = prepare(
            client,
            manager,
            cid,
            document,
            namespace,
            &mut definitions,
            &mut outcome,
        )
        .await;
        match operation {
            Ok(operation) => {
                if outcome.id.as_ref().is_some_and(|id| completed.contains(id)) {
                    outcome.skipped = true;
                } else if operation
                    .identity
                    .as_ref()
                    .is_some_and(|identity| !seen.insert(identity.clone()))
                {
                    outcome.error = Some(error(
                        ErrorCode::Conflict,
                        "This resource appears more than once in the manifest.",
                    ));
                } else {
                    let options = PostParams {
                        dry_run: true,
                        ..Default::default()
                    };
                    match operation.api.create(&options, &operation.object).await {
                        Ok(object) => {
                            outcome.proposed = Some(safe_document(object));
                            prepared.push((index, operation));
                        }
                        Err(failure) => outcome.error = Some(api_error(failure)),
                    }
                }
            }
            Err(failure) => outcome.error = Some(*failure),
        }
        outcomes.push(outcome);
    }
    if dry_run || outcomes.iter().any(|outcome| outcome.error.is_some()) {
        return outcomes;
    }
    for (index, operation) in prepared {
        let outcome = &mut outcomes[index];
        match operation
            .api
            .create(&PostParams::default(), &operation.object)
            .await
        {
            Ok(object) => {
                let name = object.metadata.name.unwrap_or_default();
                let namespace = object
                    .metadata
                    .namespace
                    .or_else(|| outcome.namespace.clone());
                let nav = operation.nav.map(|kind| NavTarget {
                    kind,
                    name: name.clone(),
                    namespace: namespace.clone(),
                });
                outcome.created = Some(CreatedResource {
                    kind: outcome.kind.clone(),
                    name,
                    namespace,
                    nav,
                });
            }
            Err(failure) => outcome.error = Some(api_error(failure)),
        }
    }
    outcomes
}

async fn prepare(
    client: &Client,
    manager: &ClientManager,
    cid: &Cid,
    document: AppResult<Value>,
    default_namespace: &str,
    definitions: &mut Discovery,
    outcome: &mut DocumentOutcome,
) -> Result<PreparedDocument, Box<ErrorEnvelope>> {
    let value =
        document.map_err(|_| error(ErrorCode::InvalidYaml, "This document is not valid YAML."))?;
    if templates::has_redacted_values(&value) {
        return Err(error(
            ErrorCode::InvalidYaml,
            "Replace redacted values in this document before creating it.",
        )
        .into());
    }
    let mut object: DynamicObject = serde_yaml::from_value(value).map_err(|_| {
        error(
            ErrorCode::InvalidYaml,
            "This document must describe a Kubernetes object.",
        )
    })?;
    let types = object
        .types
        .as_ref()
        .filter(|types| !types.kind.is_empty() && !types.api_version.is_empty())
        .ok_or_else(|| {
            error(
                ErrorCode::InvalidYaml,
                "This document needs apiVersion and kind.",
            )
        })?;
    outcome.kind = types.kind.clone();
    outcome.api_version = types.api_version.clone();
    outcome.name = object.metadata.name.clone().unwrap_or_default();
    outcome.current = safe_document(object.clone());
    let (group, version) = types
        .api_version
        .split_once('/')
        .unwrap_or(("", &types.api_version));
    let (resource, namespaced) = discover(client, definitions, group, version, &types.kind).await?;
    let namespace = if namespaced {
        let namespace = object
            .metadata
            .namespace
            .as_deref()
            .filter(|namespace| !namespace.is_empty())
            .unwrap_or(if default_namespace.is_empty() {
                "default"
            } else {
                default_namespace
            });
        if !valid_namespace(namespace) {
            return Err(error(
                ErrorCode::InvalidYaml,
                "Enter a valid Kubernetes namespace.",
            )
            .into());
        }
        Some(namespace.to_owned())
    } else {
        None
    };
    object.metadata.namespace.clone_from(&namespace);
    outcome.namespace.clone_from(&namespace);
    let api = match &namespace {
        Some(namespace) => Api::namespaced_with(client.clone(), namespace, &resource),
        None => Api::all_with(client.clone(), &resource),
    };
    let nav = manager
        .custom_kind_by_name(cid, group, &types.kind)
        .await
        .map(|definition| definition.id)
        .or_else(|| properties::builtin_nav_id(&types.kind).map(str::to_owned));
    let identity = object
        .metadata
        .name
        .clone()
        .map(|name| (resource.group, resource.plural, namespace, name));
    outcome.id = identity
        .as_ref()
        .map(|(group, plural, namespace, name)| {
            format!(
                "{group}/{plural}:{}/{name}",
                namespace.as_deref().unwrap_or_default()
            )
        })
        .or_else(|| {
            object.metadata.generate_name.as_deref().map(|prefix| {
                format!(
                    "generated:{}:{}/{prefix}:{}",
                    outcome.kind,
                    outcome.namespace.as_deref().unwrap_or_default(),
                    outcome.index
                )
            })
        });
    Ok(PreparedDocument {
        api,
        object,
        nav,
        identity,
    })
}

async fn discover(
    client: &Client,
    definitions: &mut Discovery,
    group: &str,
    version: &str,
    kind: &str,
) -> Result<(ApiResource, bool), Box<ErrorEnvelope>> {
    let component = |name: &str| {
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    };
    if !(component(version) && (group.is_empty() || group.split('.').all(component))) {
        return Err(error(
            ErrorCode::InvalidYaml,
            "This document has an invalid apiVersion.",
        )
        .into());
    }
    let api_version = if group.is_empty() {
        version.to_owned()
    } else {
        format!("{group}/{version}")
    };
    let unsupported = || {
        error(
            ErrorCode::NotFound,
            &format!("This cluster does not serve {kind} at {api_version}."),
        )
    };
    let resources = match definitions.entry(api_version.clone()) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => {
            let result = if group.is_empty() {
                client.list_core_api_resources(version).await
            } else {
                client.list_api_group_resources(&api_version).await
            };
            let resources = result.map_err(|failure| match failure {
                kube::Error::Api(ref response) if response.code == 404 => unsupported(),
                _ => api_error(failure),
            })?;
            let entries = resources
                .resources
                .into_iter()
                .filter(|resource| {
                    !resource.name.contains('/')
                        && resource.verbs.iter().any(|verb| verb == "create")
                })
                .map(|resource| {
                    let gvk = GroupVersionKind::gvk(group, version, &resource.kind);
                    (
                        resource.kind,
                        ApiResource::from_gvk_with_plural(&gvk, &resource.name),
                        resource.namespaced,
                    )
                })
                .collect();
            entry.insert(entries)
        }
    };
    resources
        .iter()
        .find(|(name, _, _)| name == kind)
        .map(|(_, resource, namespaced)| (resource.clone(), *namespaced))
        .ok_or_else(|| Box::new(unsupported()))
}

fn valid_namespace(namespace: &str) -> bool {
    let bytes = namespace.as_bytes();
    let alphanumeric = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    bytes.len() <= 63
        && bytes.first().is_some_and(alphanumeric)
        && bytes.last().is_some_and(alphanumeric)
        && bytes.iter().all(|byte| alphanumeric(byte) || *byte == b'-')
}

fn error(code: ErrorCode, message: &str) -> ErrorEnvelope {
    let mut envelope = AppError::envelope_for_code(code, "", None);
    envelope.message = message.into();
    envelope.detail = None;
    envelope
}

fn api_error(failure: kube::Error) -> ErrorEnvelope {
    let mut envelope = AppError::from(failure).envelope();
    // API error details and admission messages can echo submitted values.
    envelope.detail = None;
    if envelope.code == ErrorCode::Other {
        envelope.message = "The API server rejected this document. Check its fields and the cluster's admission policies.".into();
    }
    envelope
}

fn safe_document(mut object: DynamicObject) -> String {
    object.metadata.managed_fields = None;
    serde_yaml::to_string(&object)
        .map_or_else(|_| String::new(), |yaml| templates::safe_yaml(&yaml))
}
