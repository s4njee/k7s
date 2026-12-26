//! Native template storage and Kubernetes multi-document creation.

use crate::kube::{create::DocumentOutcome, objects::require_client, templates, ClientManager};
use crate::{AppError, AppResult};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use tokio::sync::Mutex;

const INPUT_LIMIT: usize = 1024 * 1024;

#[derive(Default)]
pub struct TemplateState(Mutex<()>);

#[derive(Serialize)]
pub struct TemplateLibrary {
    bundled: Vec<templates::ResourceTemplate>,
    saved: Vec<templates::ResourceTemplate>,
    recent: Vec<templates::RecentCreate>,
    draft: Option<String>,
}

fn location(app: &AppHandle) -> AppResult<PathBuf> {
    app.path()
        .app_data_dir()
        .map(|directory| directory.join("resource-templates.json"))
        .map_err(|_| AppError::Other("Template workspace storage is unavailable.".into()))
}

fn limit(yaml: &str) -> AppResult<()> {
    if yaml.len() > INPUT_LIMIT {
        return Err(AppError::Other(
            "The manifest exceeds the template workspace size limit.".into(),
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn template_library(
    cid: String,
    app: AppHandle,
    state: State<'_, TemplateState>,
) -> AppResult<TemplateLibrary> {
    let _guard = state.0.lock().await;
    let workspace = templates::Workspace::load(&location(&app)?)?;
    let bundled = templates::BUNDLED
        .iter()
        .map(|(name, yaml)| templates::ResourceTemplate {
            name: (*name).into(),
            yaml: (*yaml).into(),
        })
        .collect();
    Ok(TemplateLibrary {
        bundled,
        saved: workspace.templates,
        recent: workspace
            .recent
            .into_iter()
            .filter(|entry| entry.cid == cid)
            .collect(),
        draft: workspace.drafts.get(&cid).cloned(),
    })
}

#[tauri::command]
pub async fn template_save(
    name: String,
    yaml: String,
    replace: bool,
    app: AppHandle,
    state: State<'_, TemplateState>,
) -> AppResult<templates::ResourceTemplate> {
    let _guard = state.0.lock().await;
    save_template(&app, name, yaml, replace)
}

fn save_template(
    app: &AppHandle,
    name: String,
    yaml: String,
    replace: bool,
) -> AppResult<templates::ResourceTemplate> {
    limit(&yaml)?;
    let name = name.trim().to_owned();
    if name.is_empty() || name.len() > 120 {
        return Err(AppError::Other(
            "Enter a template name of up to 120 characters.".into(),
        ));
    }
    if templates::parse(&yaml)
        .collect::<AppResult<Vec<_>>>()?
        .is_empty()
    {
        return Err(AppError::Yaml(
            "A template needs at least one YAML document.".into(),
        ));
    }
    let path = location(app)?;
    let mut workspace = templates::Workspace::load(&path)?;
    let template = templates::ResourceTemplate {
        name,
        yaml: templates::safe_yaml(&yaml),
    };
    if let Some(existing) = workspace
        .templates
        .iter_mut()
        .find(|existing| existing.name == template.name)
    {
        if !replace {
            return Err(AppError::Other("A template already uses that name.".into()));
        }
        *existing = template.clone();
    } else {
        workspace.templates.push(template.clone());
    }
    workspace.save(&path)?;
    Ok(template)
}

#[tauri::command]
pub async fn template_import(
    path: String,
    app: AppHandle,
    state: State<'_, TemplateState>,
) -> AppResult<templates::ResourceTemplate> {
    let input = Path::new(&path);
    let name = input
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Imported template")
        .to_owned();
    let metadata = input
        .metadata()
        .map_err(|_| AppError::Other("The selected template could not be opened.".into()))?;
    if !metadata.is_file() || metadata.len() > INPUT_LIMIT as u64 {
        return Err(AppError::Other(
            "Choose a YAML file smaller than 1 MiB.".into(),
        ));
    }
    let yaml = std::fs::read_to_string(input)
        .map_err(|_| AppError::Other("The selected template is not readable YAML text.".into()))?;
    let _guard = state.0.lock().await;
    save_template(&app, name, yaml, false)
}

#[tauri::command]
pub async fn template_export(path: String, yaml: String) -> AppResult<()> {
    limit(&yaml)?;
    std::fs::write(path, templates::safe_yaml(&yaml))
        .map_err(|_| AppError::Other("The YAML template could not be exported.".into()))
}

#[tauri::command]
pub async fn template_parameters(yaml: String) -> AppResult<Vec<templates::Parameter>> {
    limit(&yaml)?;
    templates::parameters(&yaml)
}

#[tauri::command]
pub async fn template_render(
    yaml: String,
    parameters: BTreeMap<String, String>,
) -> AppResult<String> {
    limit(&yaml)?;
    let rendered = templates::render_yaml(&yaml, &parameters)?;
    limit(&rendered)?;
    Ok(rendered)
}

#[tauri::command]
pub async fn template_save_draft(
    cid: String,
    yaml: String,
    app: AppHandle,
    state: State<'_, TemplateState>,
) -> AppResult<()> {
    limit(&yaml)?;
    let _guard = state.0.lock().await;
    let path = location(&app)?;
    let mut workspace = templates::Workspace::load(&path)?;
    workspace.drafts.insert(cid, templates::safe_yaml(&yaml));
    workspace.save(&path)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    documents: Vec<DocumentOutcome>,
    history_saved: bool,
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn template_create_batch(
    cid: String,
    namespace: String,
    yaml: String,
    dry_run: bool,
    completed: Vec<String>,
    app: AppHandle,
    mgr: State<'_, Arc<ClientManager>>,
    state: State<'_, TemplateState>,
) -> AppResult<BatchResult> {
    limit(&yaml)?;
    let client = require_client(&mgr, &cid).await?;
    let documents =
        crate::kube::create::batch(&client, &mgr, &cid, &yaml, &namespace, dry_run, &completed)
            .await;
    let mut history_saved = true;
    if !dry_run {
        let _guard = state.0.lock().await;
        history_saved = record_create(&app, cid, &yaml, &documents).is_ok();
    }
    Ok(BatchResult {
        documents,
        history_saved,
    })
}

fn record_create(
    app: &AppHandle,
    cid: String,
    yaml: &str,
    documents: &[DocumentOutcome],
) -> AppResult<()> {
    let path = location(app)?;
    let mut workspace = templates::Workspace::load(&path)?;
    let resources: Vec<_> = documents
        .iter()
        .filter_map(|document| document.created.as_ref())
        .map(|resource| match &resource.namespace {
            Some(namespace) => format!("{}/{} {}", namespace, resource.name, resource.kind),
            None => format!("{} {}", resource.name, resource.kind),
        })
        .collect();
    let yaml = templates::safe_yaml(yaml);
    if !resources.is_empty() {
        workspace.recent.insert(
            0,
            templates::RecentCreate {
                cid: cid.clone(),
                created_ms: chrono::Utc::now().timestamp_millis(),
                resources,
                yaml: yaml.clone(),
            },
        );
        workspace.recent.truncate(30);
    }
    if documents.iter().any(|document| document.error.is_some()) {
        workspace.drafts.insert(cid, yaml);
    } else {
        workspace.drafts.remove(&cid);
    }
    workspace.save(&path)
}
