//! Local v1 extension catalog. Only package metadata and script text cross IPC.

use crate::{
    kube::{jsonpath, objects, templates, ClientManager},
    AppError, AppResult, ErrorCode,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tauri::{Manager, State};

const API_VERSION: u32 = 1;
const FILE_LIMIT: u64 = 128 * 1024;
const MAX_PACKAGES: usize = 32;
const MAX_OBJECT_SIZE: usize = 512 * 1024;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Header {
    api_version: u32,
    id: String,
    name: String,
    version: String,
    kinds: Vec<Kind>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Kind {
    kind: String,
    #[serde(default)]
    columns: Vec<Column>,
    navigation: Option<Navigation>,
    #[serde(default)]
    properties: Vec<Section>,
    #[serde(default)]
    tabs: Vec<Tab>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Column {
    Label {
        id: String,
        name: String,
        key: String,
    },
    Annotation {
        id: String,
        name: String,
        key: String,
    },
    Jsonpath {
        id: String,
        name: String,
        path: String,
    },
}

impl Column {
    fn id(&self) -> &str {
        match self {
            Self::Label { id, .. } | Self::Annotation { id, .. } | Self::Jsonpath { id, .. } => id,
        }
    }

    fn valid(&self) -> bool {
        safe_id(self.id())
            && match self {
                Self::Label { name, key, .. } | Self::Annotation { name, key, .. } => {
                    label(name, 48) && label(key, 253)
                }
                Self::Jsonpath { name, path, .. } => label(name, 48) && path_is_supported(path),
            }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Navigation {
    group: Option<String>,
    order: Option<i32>,
    icon: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Section {
    title: String,
    fields: Vec<Field>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Field {
    label: String,
    path: String,
    #[serde(rename = "ref")]
    reference: Option<Reference>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Reference {
    kind: String,
    name_path: String,
    namespace_path: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Tab {
    id: String,
    title: String,
    script: String,
    #[serde(default)]
    read_kinds: Vec<String>,
}

#[derive(Serialize)]
struct Script {
    file: String,
    code: String,
}

#[derive(Serialize)]
struct Package {
    manifest: Header,
    scripts: Vec<Script>,
}

#[derive(Serialize)]
struct Rejection {
    directory: String,
    message: String,
}

#[derive(Serialize, Default)]
struct Catalog {
    directory: Option<PathBuf>,
    packages: Vec<Package>,
    rejected: Vec<Rejection>,
    disabled: BTreeSet<String>,
    error: Option<&'static str>,
}

pub struct Extensions(Mutex<Catalog>);

impl Extensions {
    pub fn new(app: &tauri::AppHandle) -> Self {
        let root = app
            .path()
            .app_data_dir()
            .ok()
            .map(|path| path.join("extensions"));
        Self(Mutex::new(scan(root)))
    }

    pub fn inventory(&self) -> Value {
        let catalog = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let entries: Vec<_> = catalog
            .packages
            .iter()
            .map(|package| {
                let manifest = &package.manifest;
                serde_json::json!({
                    "id": manifest.id,
                    "version": manifest.version,
                    "apiVersion": manifest.api_version,
                    "enabled": !catalog.disabled.contains(&manifest.id),
                })
            })
            .collect();
        serde_json::json!(entries)
    }
}

fn safe_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn kind_id(value: &str) -> bool {
    let Some((group, plural)) = value.split_once('/') else {
        return safe_id(value);
    };
    group.len() <= 253 && group.split('.').all(safe_id) && safe_id(plural)
}

fn label(value: &str, limit: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= limit
        && !value.chars().any(char::is_control)
}

fn path_is_supported(path: &str) -> bool {
    label(path, 512)
        && !matches!(
            jsonpath::eval(path, &Value::Null),
            jsonpath::Eval::Unsupported
        )
}

fn section_is_valid(section: &Section) -> bool {
    label(&section.title, 100)
        && !section.fields.is_empty()
        && section.fields.len() <= 24
        && section.fields.iter().all(|field| {
            label(&field.label, 100)
                && path_is_supported(&field.path)
                && field.reference.as_ref().is_none_or(|reference| {
                    kind_id(&reference.kind)
                        && path_is_supported(&reference.name_path)
                        && reference
                            .namespace_path
                            .as_deref()
                            .is_none_or(path_is_supported)
                })
        })
}

fn unique<'a>(ids: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = BTreeSet::new();
    ids.into_iter().all(|id| seen.insert(id))
}

fn bounded_file(path: &Path) -> io::Result<String> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > FILE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a regular package file under 128 KiB",
        ));
    }
    let mut text = String::new();
    fs::File::open(path)?
        .take(FILE_LIMIT + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > FILE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "package file exceeds 128 KiB",
        ));
    }
    Ok(text)
}

fn parse_package(directory: &Path) -> Result<Package, String> {
    let mut files = ["manifest.json", "manifest.yaml", "manifest.yml"]
        .into_iter()
        .map(|name| directory.join(name))
        .filter(|path| fs::symlink_metadata(path).is_ok());
    let Some(path) = files.next() else {
        return Err("Missing manifest.json or manifest.yaml.".into());
    };
    if files.next().is_some() {
        return Err("Keep a single manifest in the extension directory.".into());
    }
    let text = bounded_file(&path)
        .map_err(|_| "The manifest must be a readable regular file under 128 KiB.")?;
    let value: serde_yaml::Value = serde_yaml::from_str(&text)
        .map_err(|_| "The manifest could not be parsed as JSON or YAML.")?;
    let version = value
        .get("apiVersion")
        .and_then(serde_yaml::Value::as_u64)
        .ok_or("The manifest requires a numeric apiVersion.")?;
    if version != u64::from(API_VERSION) {
        return Err(format!(
            "Extension API {version} is unsupported. This app supports API {API_VERSION}."
        ));
    }
    let manifest: Header = serde_yaml::from_value(value)
        .map_err(|_| "The manifest does not match the extension API v1 fields.")?;
    if !safe_id(&manifest.id)
        || !label(&manifest.name, 100)
        || !label(&manifest.version, 48)
        || !manifest
            .version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".+-".contains(&byte))
        || manifest.kinds.is_empty()
        || manifest.kinds.len() > 32
        || !unique(manifest.kinds.iter().map(|kind| kind.kind.as_str()))
    {
        return Err("The manifest needs a valid id, name, version and unique kinds.".into());
    }
    let mut scripts = Vec::<Script>::new();
    for kind in &manifest.kinds {
        if !kind_id(&kind.kind)
            || kind.columns.len() > 16
            || kind.properties.len() > 16
            || kind.tabs.len() > 4
            || !unique(kind.tabs.iter().map(|tab| tab.id.as_str()))
            || !unique(kind.columns.iter().map(Column::id))
            || !kind.columns.iter().all(Column::valid)
            || !kind.properties.iter().all(section_is_valid)
            || kind.navigation.as_ref().is_some_and(|nav| {
                nav.group.as_deref().is_some_and(|group| !label(group, 48))
                    || nav.icon.as_deref().is_some_and(|icon| !label(icon, 4))
            })
        {
            return Err(
                "A kind has an invalid id, duplicate tab, or too many contributions.".into(),
            );
        }
        for tab in &kind.tabs {
            if !safe_id(&tab.id)
                || !label(&tab.title, 80)
                || tab.read_kinds.len() > 16
                || !tab.read_kinds.iter().all(|entry| readable_kind(entry))
                || !readable_kind(&kind.kind)
                || !tab.script.strip_suffix(".js").is_some_and(safe_id)
            {
                return Err(
                    "A tab requires a title, local .js file and allowed read kinds.".into(),
                );
            }
            if !scripts.iter().any(|script| script.file == tab.script) {
                if scripts.len() >= 8 {
                    return Err("An extension can load up to eight scripts.".into());
                }
                let code = bounded_file(&directory.join(&tab.script))
                    .map_err(|_| "A tab's script must be a readable regular file under 128 KiB.")?;
                scripts.push(Script {
                    file: tab.script.clone(),
                    code,
                });
            }
        }
    }
    Ok(Package { manifest, scripts })
}

fn scan(root: Option<PathBuf>) -> Catalog {
    let mut catalog = Catalog {
        directory: root,
        ..Catalog::default()
    };
    let Some(directory) = catalog.directory.as_ref() else {
        catalog.error = Some("The application data directory is unavailable.");
        return catalog;
    };
    if fs::create_dir_all(directory).is_err()
        || !fs::symlink_metadata(directory).is_ok_and(|meta| meta.is_dir())
    {
        catalog.error = Some("The extensions directory is unavailable.");
        return catalog;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        catalog.error = Some("The extensions directory could not be read.");
        return catalog;
    };
    if let Ok(text) = bounded_file(&directory.join(".disabled.json")) {
        catalog.disabled = serde_json::from_str(&text).unwrap_or_default();
    }
    let mut directories: Vec<_> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .collect();
    directories.sort_by_key(fs::DirEntry::file_name);
    if directories.len() > MAX_PACKAGES {
        catalog.error = Some("Only the first 32 extension directories are loaded.");
    }
    for entry in directories.into_iter().take(MAX_PACKAGES) {
        let name = entry.file_name().to_string_lossy().into_owned();
        match parse_package(&entry.path()) {
            Ok(package)
                if !catalog
                    .packages
                    .iter()
                    .any(|saved| saved.manifest.id == package.manifest.id) =>
            {
                catalog.packages.push(package);
            }
            Ok(_) => catalog.rejected.push(Rejection {
                directory: name,
                message: "Another package has this extension id.".into(),
            }),
            Err(message) => catalog.rejected.push(Rejection {
                directory: name,
                message,
            }),
        }
    }
    catalog
}

fn catalog_value(catalog: &Catalog) -> AppResult<Value> {
    serde_json::to_value(catalog)
        .map_err(|_| AppError::Other("Could not read the extension catalog.".into()))
}

#[tauri::command]
pub fn extensions_list(extensions: State<'_, Extensions>, reload: bool) -> AppResult<Value> {
    let mut catalog = extensions
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if reload {
        *catalog = scan(catalog.directory.clone());
    }
    catalog_value(&catalog)
}

#[tauri::command]
pub fn extensions_toggle(
    extensions: State<'_, Extensions>,
    id: String,
    enabled: bool,
) -> AppResult<Value> {
    let mut catalog = extensions
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if !catalog
        .packages
        .iter()
        .any(|package| package.manifest.id == id)
    {
        return Err(AppError::NotFound(
            "The extension is no longer installed.".into(),
        ));
    }
    let directory = catalog
        .directory
        .as_ref()
        .ok_or_else(|| AppError::Other("The extensions directory is unavailable.".into()))?;
    let mut disabled = catalog.disabled.clone();
    if enabled {
        disabled.remove(&id);
    } else {
        disabled.insert(id);
    }
    let write = || -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(&mut file, &disabled)?;
        file.persist(directory.join(".disabled.json"))?;
        Ok(())
    };
    write().map_err(|_| AppError::Other("Could not save extension settings.".into()))?;
    catalog.disabled = disabled;
    catalog_value(&catalog)
}

fn readable_kind(kind: &str) -> bool {
    kind_id(kind)
        && !matches!(
            kind,
            "secrets" | "helm" | "applications" | "problems" | "overview"
        )
}

#[tauri::command]
pub async fn extension_object(
    cid: String,
    kind: String,
    namespace: Option<String>,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<Value> {
    if !readable_kind(&kind) {
        return Err(AppError::Operation {
            code: ErrorCode::Forbidden,
            message: "Extensions cannot read this kind.".into(),
        });
    }
    let yaml = objects::get_yaml(
        &mgr,
        &cid,
        &kind,
        namespace.as_deref().unwrap_or_default(),
        &name,
    )
    .await?;
    if yaml.len() > MAX_OBJECT_SIZE {
        return Err(AppError::Other(
            "This object exceeds the extension read limit.".into(),
        ));
    }
    Ok(serde_yaml::from_str(&templates::safe_yaml(&yaml))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_json_and_yaml_examples() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/extensions");
        let catalog = scan(Some(root));
        assert!(catalog.rejected.is_empty());
        assert_eq!(catalog.packages.len(), 2);
        let scripts: Vec<_> = catalog
            .packages
            .iter()
            .flat_map(|package| &package.scripts)
            .collect();
        assert_eq!(scripts.len(), 1);
        assert_eq!(scripts[0].file, "backends.js");
        assert!(scripts[0].code.contains("k7s.register"));
        let inventory = Extensions(Mutex::new(catalog)).inventory().to_string();
        assert!(inventory.contains("route-summary"));
        assert!(!inventory.contains(".js"));
    }

    #[test]
    fn rejects_newer_api_with_version_message() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../e2e/fixtures/extensions/future-api");
        let rejection = parse_package(&fixture)
            .err()
            .expect("future API should be rejected");
        assert_eq!(
            rejection,
            "Extension API 2 is unsupported. This app supports API 1."
        );
    }

    #[test]
    fn refuses_nonlocal_scripts_and_protected_resources() {
        let fixture = tempfile::tempdir().unwrap();
        let manifest = include_str!("../../examples/extensions/route-summary/manifest.json");
        let path = fixture.path().join("manifest.json");
        for invalid in [
            manifest.replace("backends.js", "../backends.js"),
            manifest.replace("\"services\"", "\"secrets\""),
        ] {
            fs::write(&path, invalid).unwrap();
            assert!(parse_package(fixture.path()).is_err());
        }
    }
}
