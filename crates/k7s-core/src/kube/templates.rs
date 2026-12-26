//! Plain-YAML template parameters and redaction for persisted creation drafts.

use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_yaml::Value;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

const REDACTED: &str = "<redacted>";

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTemplate {
    pub name: String,
    pub yaml: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RecentCreate {
    pub cid: String,
    pub created_ms: i64,
    pub resources: Vec<String>,
    pub yaml: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Workspace {
    pub templates: Vec<ResourceTemplate>,
    pub drafts: BTreeMap<String, String>,
    pub recent: Vec<RecentCreate>,
}

impl Workspace {
    pub fn load(path: &Path) -> AppResult<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|_| AppError::Other("Template workspace data could not be read.".into())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(AppError::Other(
                "Template workspace data could not be opened.".into(),
            )),
        }
    }

    pub fn save(&self, path: &Path) -> AppResult<()> {
        let failure = || AppError::Other("Template workspace data could not be saved.".into());
        let directory = path.parent().ok_or_else(failure)?;
        std::fs::create_dir_all(directory).map_err(|_| failure())?;
        let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|_| failure())?;
        serde_json::to_writer(file.as_file_mut(), self).map_err(|_| failure())?;
        file.flush().map_err(|_| failure())?;
        file.persist(path).map_err(|_| failure())?;
        Ok(())
    }
}

#[derive(Serialize)]
pub struct Parameter {
    pub name: String,
    pub numeric: bool,
}

pub const BUNDLED: &[(&str, &str)] = &[
    (
        "Deployment and Service",
        include_str!("templates/deployment-service.yaml"),
    ),
    ("ConfigMap", include_str!("templates/configmap.yaml")),
    ("CronJob", include_str!("templates/cronjob.yaml")),
];

/// An independent result per YAML document, excluding empty separators.
pub fn parse(yaml: &str) -> impl Iterator<Item = AppResult<Value>> + '_ {
    serde_yaml::Deserializer::from_str(yaml).filter_map(|document| {
        match Value::deserialize(document) {
            Ok(Value::Null) => None,
            Ok(value) => Some(Ok(value)),
            Err(_) => Some(Err(AppError::Yaml(
                "the manifest document is not valid YAML".into(),
            ))),
        }
    })
}

fn tokens(value: &str) -> impl Iterator<Item = (usize, usize, &str, bool)> {
    value.match_indices("${").filter_map(|(start, _)| {
        let inner = &value[start + 2..];
        let end = inner.find('}')?;
        let raw = &inner[..end];
        let (name, numeric) = raw
            .strip_suffix(":int")
            .map_or((raw, false), |name| (name, true));
        (!name.is_empty()
            && name.len() <= 48
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
        .then_some((start, start + end + 3, name, numeric))
    })
}

fn params(value: &Value, output: &mut BTreeMap<String, bool>) {
    match value {
        Value::String(text) => {
            for (_, _, name, numeric) in tokens(text) {
                *output.entry(name.to_owned()).or_default() |= numeric;
            }
        }
        Value::Sequence(values) => values.iter().for_each(|value| params(value, output)),
        Value::Mapping(values) => values.values().for_each(|value| params(value, output)),
        Value::Tagged(tag) => params(&tag.value, output),
        _ => {}
    }
}

pub fn parameters(yaml: &str) -> AppResult<Vec<Parameter>> {
    let mut parameters = BTreeMap::new();
    for document in parse(yaml) {
        params(&document?, &mut parameters);
    }
    Ok(parameters
        .into_iter()
        .map(|(name, numeric)| Parameter { name, numeric })
        .collect())
}

fn render_scalar(text: &str, parameters: &BTreeMap<String, String>) -> AppResult<Option<Value>> {
    let mut offset = 0;
    let mut rendered = String::new();
    for (start, end, name, numeric) in tokens(text) {
        let replacement = parameters
            .get(name)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::Other(format!("Enter a value for {name}.")))?;
        if numeric {
            let number = replacement
                .parse::<i64>()
                .map_err(|_| AppError::Other(format!("{name} requires a whole number.")))?;
            if start == 0 && end == text.len() {
                return Ok(Some(Value::Number(number.into())));
            }
        }
        rendered.push_str(&text[offset..start]);
        rendered.push_str(replacement);
        offset = end;
    }
    if offset == 0 {
        return Ok(None);
    }
    rendered.push_str(&text[offset..]);
    Ok(Some(Value::String(rendered)))
}

fn render(value: &mut Value, parameters: &BTreeMap<String, String>) -> AppResult<()> {
    match value {
        Value::String(text) => {
            if let Some(rendered) = render_scalar(text, parameters)? {
                *value = rendered;
            }
        }
        Value::Sequence(values) => {
            for value in values {
                render(value, parameters)?;
            }
        }
        Value::Mapping(values) => {
            for value in values.values_mut() {
                render(value, parameters)?;
            }
        }
        Value::Tagged(tag) => render(&mut tag.value, parameters)?,
        _ => {}
    }
    Ok(())
}

pub fn render_yaml(yaml: &str, parameters: &BTreeMap<String, String>) -> AppResult<String> {
    parse(yaml)
        .map(|document| {
            let mut value = document?;
            render(&mut value, parameters)?;
            Ok(serde_yaml::to_string(&value)?)
        })
        .collect::<AppResult<Vec<_>>>()
        .map(|docs| docs.join("---\n"))
}

fn sensitive(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "token",
        "api_key",
        "apikey",
        "clientsecret",
        "client_secret",
        "private_key",
        "privatekey",
        "authorization",
        "credential",
    ]
    .iter()
    .any(|key| name.contains(key))
        && !name.ends_with("reference")
        && !name.ends_with("ref")
        && !name.ends_with("name")
}

fn preserve_parameter(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|text| tokens(text).any(|(start, end, _, _)| start == 0 && end == text.len()))
}

/// Remove Secret values, and sensitive literal values in maps and environment
/// entries. Explicit template parameters stay usable after import and export.
fn redact(value: &mut Value) {
    match value {
        Value::Mapping(fields) => {
            let secret = fields.get("kind").and_then(Value::as_str) == Some("Secret");
            if secret {
                for key in ["data", "stringData"] {
                    if let Some(data) = fields.get_mut(key) {
                        if let Some(values) = data.as_mapping_mut() {
                            for (_, value) in values.iter_mut() {
                                if !preserve_parameter(value) {
                                    *value = Value::String(REDACTED.into());
                                }
                            }
                        } else if !data.is_null() {
                            *data = Value::String(REDACTED.into());
                        }
                    }
                }
            }
            if let Some(annotations) = fields
                .get_mut("metadata")
                .and_then(|meta| meta.get_mut("annotations"))
                .and_then(Value::as_mapping_mut)
            {
                annotations.remove("kubectl.kubernetes.io/last-applied-configuration");
            }
            let sensitive_env = fields
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(sensitive);
            for (key, value) in fields.iter_mut() {
                let key = key.as_str().unwrap_or_default();
                if (sensitive(key) || (key == "value" && sensitive_env))
                    && (value.is_string() || value.is_number())
                    && !preserve_parameter(value)
                {
                    *value = Value::String(REDACTED.into());
                } else {
                    redact(value);
                }
            }
        }
        Value::Sequence(values) => values.iter_mut().for_each(redact),
        Value::Tagged(tag) => redact(&mut tag.value),
        _ => {}
    }
}

pub fn safe_yaml(yaml: &str) -> String {
    parse(yaml)
        .map(|document| {
            let Ok(mut value) = document else {
                return "# Invalid YAML document omitted from the saved draft.\n".into();
            };
            redact(&mut value);
            serde_yaml::to_string(&value)
                .unwrap_or_else(|_| "# Document omitted from the saved draft.\n".into())
        })
        .collect::<Vec<_>>()
        .join("---\n")
}

pub fn has_redacted_values(value: &Value) -> bool {
    match value {
        Value::String(text) => text == REDACTED,
        Value::Sequence(values) => values.iter().any(has_redacted_values),
        Value::Mapping(values) => values.values().any(has_redacted_values),
        Value::Tagged(tag) => has_redacted_values(&tag.value),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_template_values_as_yaml_scalars() {
        let yaml = "apiVersion: v1\nkind: ConfigMap\nmetadata: {name: '${name}'}\ndata: {text: '${value}'}\n---\nreplicas: '${count:int}'";
        let parameters = BTreeMap::from([
            ("name".into(), "fixture".into()),
            ("value".into(), "line\n---\nkind: Secret".into()),
            ("count".into(), "2".into()),
        ]);
        let rendered = render_yaml(yaml, &parameters).unwrap();
        let documents: Vec<_> = parse(&rendered).collect::<AppResult<_>>().unwrap();
        assert_eq!(documents.len(), 2);
        assert_eq!(
            documents[0]["data"]["text"].as_str(),
            Some("line\n---\nkind: Secret")
        );
        assert_eq!(documents[1]["replicas"].as_i64(), Some(2));
    }

    #[test]
    fn history_keeps_template_parameters_and_removes_literal_sensitive_values() {
        let yaml = "kind: Secret\nstringData: {password: hidden-one, token: '${token}'}\nmetadata: {annotations: {kubectl.kubernetes.io/last-applied-configuration: hidden-two}}\n---\nkind: ConfigMap\ndata: {api_key: hidden-three, color: red}";
        let saved = safe_yaml(yaml);
        assert!(saved.contains("${token}"));
        assert!(saved.contains("color: red"));
        assert!(!saved.contains("hidden-"));
    }
}
