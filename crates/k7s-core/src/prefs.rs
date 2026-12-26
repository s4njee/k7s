//! Preferences shared by the Tauri and GPUI front ends.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use fs4::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::kube::metrics::{self, PollIntervals};
use crate::{AppError, AppResult};

pub const MIN_POLL_SECONDS: u64 = 5;
pub const MAX_POLL_SECONDS: u64 = 300;
pub const MIN_LOG_LINES: u32 = 50;
pub const MAX_LOG_LINES: u32 = 5000;
pub const DEFAULT_LOG_LINES: u32 = 200;

/// Persisted UI preferences (B11): where the user left off. Written to
/// `<app_config_dir>/prefs.json`.
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    pub context: Option<String>,
    pub nav: Option<String>,
    pub namespace: Option<String>,
    pub show_timestamps: Option<bool>,
    /// Kubeconfig files the user imported, re-imported on boot (B17).
    pub imported_files: Option<Vec<String>>,
    // ---- settings (B23) ----
    /// Seconds between metrics polls; None uses the built-in default.
    pub metrics_interval_secs: Option<u64>,
    /// Seconds between cluster-status polls; None uses the built-in default.
    pub status_interval_secs: Option<u64>,
    /// Shell command override for exec; None/empty uses the bash-or-sh probe.
    pub shell_command: Option<String>,
    /// Maximum number of lines in the live log buffer.
    pub log_buffer_cap: Option<u32>,
    /// Namespace selected on connect. The value "all" selects all namespaces.
    pub default_namespace: Option<String>,
    /// Colour palette ("dark"/"light"/"system"). Frontend-only; carried so it
    /// survives a save (B52).
    pub theme: Option<String>,
    /// UI font ("mono"/"sans"). Frontend-only; carried so it survives a save.
    pub ui_font: Option<String>,
    /// Accent colour ("blue"/"green"/"purple"/"orange"). Frontend-only; carried
    /// so it survives a save.
    pub accent: Option<String>,
    /// Disable the pulsing "live" dot and other motion. Frontend-only.
    pub reduce_motion: Option<bool>,
    /// Native problem notifications (B50). Frontend-only.
    pub notifications: Option<bool>,
    /// Resource bookmarks (B56), keyed by context. Frontend-owned, so it's
    /// carried as an opaque JSON value to round-trip through saves.
    pub bookmarks: Option<serde_json::Value>,
    /// Saved views (B60), keyed by context. Frontend-owned, carried as an opaque
    /// JSON value so it round-trips through saves exactly like bookmarks.
    pub saved_views: Option<serde_json::Value>,
    /// Per-{cluster, kind} column config (B87). Frontend-owned, carried as an
    /// opaque JSON value so it round-trips through saves.
    pub column_prefs: Option<serde_json::Value>,
    /// Prometheus source and metric visibility per cluster.
    pub metrics_preferences_by_cid: Option<serde_json::Value>,
    /// Port-forward presets (B89), keyed by context. Frontend-owned, carried as
    /// an opaque JSON value so it round-trips through saves.
    pub forward_presets: Option<serde_json::Value>,
    /// Container image for the node debug shell; None/empty uses the default (B53).
    pub node_shell_image: Option<String>,
    // ---- diagnostics (B73) ----
    /// Backend log verbosity, one of logging::LEVELS. Applied to the tracing
    /// filter at boot and reloaded on save — no restart to capture a crash-loop.
    pub log_level: Option<String>,
    /// Opt-in crash reporting consent (panics + render errors only; no analytics,
    /// no usage telemetry, ever). Off by default.
    pub crash_reporting: Option<bool>,
    /// Crash-reporting endpoint (Sentry / self-hosted GlitchTip). Empty disables
    /// sending even with consent on.
    pub crash_report_endpoint: Option<String>,
    /// Retained when a newer front end has written settings this build does not use.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Prefs {
    pub fn load(path: &Path) -> Option<Self> {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
    }

    pub fn update(path: &Path, change: impl FnOnce(&mut Self)) -> AppResult<Self> {
        Self::edit(path, |prefs| {
            change(prefs);
            Ok(())
        })
    }

    /// Merge changed fields from the web view. An explicit null clears a field.
    pub fn patch(path: &Path, changes: Map<String, Value>) -> AppResult<Self> {
        Self::edit(path, |prefs| {
            let Value::Object(mut values) = serde_json::to_value(&*prefs).map_err(other_error)?
            else {
                return Err(AppError::Other("Preferences must be a JSON object.".into()));
            };
            values.extend(changes);
            *prefs = serde_json::from_value(Value::Object(values)).map_err(other_error)?;
            Ok(())
        })
    }

    fn edit(path: &Path, change: impl FnOnce(&mut Self) -> AppResult<()>) -> AppResult<Self> {
        let parent = path
            .parent()
            .ok_or_else(|| AppError::Other("No preferences directory.".into()))?;
        std::fs::create_dir_all(parent).map_err(other_error)?;
        // Lock a separate file because the preferences file is atomically replaced.
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))
            .map_err(other_error)?;
        FileExt::lock(&lock).map_err(other_error)?;
        let mut prefs = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(other_error)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(other_error(error)),
        };
        change(&mut prefs)?;
        prefs.save(path, parent)?;
        Ok(prefs)
    }

    fn save(&self, path: &Path, parent: &Path) -> AppResult<()> {
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(other_error)?;
        serde_json::to_writer_pretty(&mut temp, self).map_err(other_error)?;
        temp.write_all(b"\n").map_err(other_error)?;
        temp.persist(path).map_err(other_error)?;
        Ok(())
    }

    pub fn poll_intervals(&self) -> PollIntervals {
        let clamp = |value: Option<u64>, default: Duration| {
            value
                .map(|seconds| {
                    Duration::from_secs(seconds.clamp(MIN_POLL_SECONDS, MAX_POLL_SECONDS))
                })
                .unwrap_or(default)
        };
        PollIntervals {
            metrics: clamp(self.metrics_interval_secs, metrics::METRICS_INTERVAL),
            status: clamp(self.status_interval_secs, metrics::STATUS_INTERVAL),
        }
    }

    pub fn log_lines(&self) -> u32 {
        self.log_buffer_cap
            .unwrap_or(DEFAULT_LOG_LINES)
            .clamp(MIN_LOG_LINES, MAX_LOG_LINES)
    }

    pub fn namespace_on_connect(&self) -> Option<&str> {
        self.default_namespace
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != "all")
    }
}

fn other_error(error: impl std::fmt::Display) -> AppError {
    AppError::Other(format!("Preferences: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_one_setting_keeps_other_front_end_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.json");
        std::fs::write(
            &path,
            r#"{"theme":"light","importedFiles":["/example/config"],"futureSetting":{"a":2}}"#,
        )
        .unwrap();

        Prefs::update(&path, |prefs| prefs.log_buffer_cap = Some(100)).unwrap();
        Prefs::patch(
            &path,
            Map::from_iter([("defaultNamespace".into(), Value::String("all".into()))]),
        )
        .unwrap();
        let prefs = Prefs::load(&path).unwrap();
        assert_eq!(prefs.log_lines(), 100);
        assert_eq!(prefs.namespace_on_connect(), None);
        assert_eq!(prefs.theme.as_deref(), Some("light"));
        assert_eq!(prefs.imported_files.unwrap(), vec!["/example/config"]);
        assert_eq!(prefs.extra["futureSetting"]["a"], 2);
    }
}
