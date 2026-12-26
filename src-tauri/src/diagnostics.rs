//! Diagnostics bundle (B73): bounded logs, configuration, and watcher health.
//! Raw Kubernetes errors and arbitrary preferences are excluded from the
//! structured entries. Free-form log and trace text is scrubbed before export.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use k7s_core::prefs::Prefs;
use crate::error::{AppError, ErrorCode};
use crate::kube::manager::WatcherState;
use crate::kube::{Cid, ClientManager};
use crate::AppResult;
use serde::Serialize;

/// Bytes of the newest log file to include. At debug level the file gets large;
/// the part that explains a crash is always the tail.
const LOG_TAIL_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    cluster: Option<ClusterHealth>,
    watchers: BTreeMap<String, WatchHealth>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClusterHealth {
    connected: bool,
    stale: bool,
    version: Option<String>,
    api_latency_ms: u64,
    last_seen_ms: u64,
    error_code: Option<ErrorCode>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WatchHealth {
    state: WatcherState,
    retries: u32,
    last_success_ms: Option<u64>,
    error_code: Option<ErrorCode>,
}

impl Health {
    pub async fn capture(manager: &ClientManager, cid: &Cid) -> Self {
        let cluster = manager.last_status(cid).await.map(|status| ClusterHealth {
            connected: status.connected,
            stale: status.stale,
            version: (!status.version.is_empty()).then(|| redact(&status.version)),
            api_latency_ms: status.api_latency_ms,
            last_seen_ms: status.last_seen_ms,
            error_code: status.error.map(|error| error.code),
        });
        let watchers = manager
            .watcher_health(cid)
            .await
            .into_iter()
            .map(|(kind, health)| {
                (
                    kind,
                    WatchHealth {
                        state: health.state,
                        retries: health.retries,
                        last_success_ms: health.last_success_ms,
                        error_code: health.error.map(|error| error.code),
                    },
                )
            })
            .collect();
        Self { cluster, watchers }
    }
}

fn url_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    // `r#"…"#` so the double quote inside the character class isn't the raw
    // string terminator.
    RE.get_or_init(|| regex::Regex::new(r#"https?://[^\s"'<>`]+"#).unwrap())
}

fn auth_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"(?i)\bbearer[ \t]+[a-z0-9._~+/=-]+").unwrap())
}

fn credentials_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r#"(?i)(\b(?:token|password|client-key-data|client-certificate-data|certificate-authority-data)["']?[ \t]*[:=][ \t]*)(?:"(?:\\.|[^"\\\r\n])*"|'[^'\r\n]*'|[^,\s}\]]+)"#,
        )
        .unwrap()
    })
}

fn sensitive_manifest_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"(?i)\bkind["']?[ \t]*:[ \t]*["']?(?:secret|config)\b"#)
            .unwrap()
    })
}

fn kubeconfig_path_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r#"(?i)[^\s"']*[\\/]\.kube[\\/][^\s"']+"#).unwrap())
}

fn base64_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"[A-Za-z0-9+/]{40,}={0,2}").unwrap())
}

/// The redaction pass applied to exported log/settings/trace text and to crash
/// reports: URLs (a kubeconfig server, kube error strings), bearer tokens, long
/// base64 blobs (cert data, tokens), and the user's home path.
pub fn redact(text: &str) -> String {
    if sensitive_manifest_re().is_match(text) {
        return "<kubernetes configuration omitted>".into();
    }
    let mut out = kubeconfig_path_re().replace_all(text, "<path>").into_owned();
    if let Some(home) = home_dir() {
        let home = home.to_string_lossy();
        if !home.is_empty() {
            out = out.replace(home.as_ref(), "<home>");
        }
    }
    out = url_re().replace_all(&out, "<url>").into_owned();
    out = auth_re()
        .replace_all(&out, "<credential>")
        .into_owned();
    out = credentials_re().replace_all(&out, "${1}<redacted>").into_owned();
    out = base64_re().replace_all(&out, "<base64>").into_owned();
    out
}

fn home_dir() -> Option<PathBuf> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

/// Write the diagnostics zip to the selected path.
pub fn export(
    app: &tauri::AppHandle,
    dest: &Path,
    health: &Health,
    boundary_trace: Option<&str>,
) -> AppResult<()> {
    use tauri::Manager;

    let log = match app.path().app_log_dir() {
        Ok(dir) => log_tail(&dir)?,
        Err(_) => None,
    };
    let prefs = crate::commands::read_prefs(app);
    let extensions = app.state::<crate::extensions::Extensions>().inventory();
    let file = std::fs::File::create(dest)
        .map_err(|e| AppError::Other(format!("cannot create {dest:?}: {e}")))?;
    write_bundle(file, &prefs, health, &extensions, log.as_deref(), boundary_trace)?;
    Ok(())
}

fn write_bundle<W: Write + Seek>(
    writer: W,
    prefs: &Prefs,
    health: &Health,
    extensions: &serde_json::Value,
    log: Option<&str>,
    boundary_trace: Option<&str>,
) -> AppResult<W> {
    let mut zip = zip::ZipWriter::new(writer);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    let add = |zip: &mut zip::ZipWriter<W>, name: &str, bytes: &[u8]| -> AppResult<()> {
        zip.start_file(name, opts)
            .map_err(|e| AppError::Other(format!("zip: {e}")))?;
        zip.write_all(bytes)
            .map_err(|e| AppError::Other(format!("zip: {e}")))?;
        Ok(())
    };

    if let Some(tail) = log {
        add(&mut zip, "k7s.log", redact(tail).as_bytes())?;
    }
    add(&mut zip, "versions.json", versions().to_string().as_bytes())?;
    add(&mut zip, "settings.json", settings(prefs).to_string().as_bytes())?;
    add(&mut zip, "extensions.json", extensions.to_string().as_bytes())?;
    let health = serde_json::to_vec_pretty(health)
        .map_err(|e| AppError::Other(format!("watcher health: {e}")))?;
    add(&mut zip, "watcher-health.json", &health)?;
    if let Some(trace) = boundary_trace {
        add(&mut zip, "boundary.txt", redact(trace).as_bytes())?;
    }

    zip.finish().map_err(|e| AppError::Other(format!("zip: {e}")))
}

fn versions() -> serde_json::Value {
    serde_json::json!({
        "app": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "logLevel": crate::logging::current_level(),
    })
}

/// Export only settings with known, non-sensitive value types. Free-form
/// values can hold a kubeconfig path or credential even in a filter or label.
fn settings(prefs: &Prefs) -> serde_json::Value {
    serde_json::json!({
        "metricsIntervalSecs": prefs.metrics_interval_secs,
        "statusIntervalSecs": prefs.status_interval_secs,
        "logBufferCap": prefs.log_buffer_cap,
        "showTimestamps": prefs.show_timestamps,
        "reduceMotion": prefs.reduce_motion,
        "notifications": prefs.notifications,
        "crashReporting": prefs.crash_reporting.unwrap_or_default(),
        "theme": prefs.theme.as_deref().filter(|value| matches!(*value, "dark" | "light" | "system")),
        "uiFont": prefs.ui_font.as_deref().filter(|value| matches!(*value, "mono" | "sans")),
        "accent": prefs.accent.as_deref().filter(|value| matches!(*value, "blue" | "green" | "purple" | "orange")),
    })
}

/// The tail of the newest `k7s.YYYY-MM-DD.log` under the app log dir.
fn log_tail(dir: &Path) -> AppResult<Option<String>> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(None) };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("k7s.") && n.ends_with(".log"))
                .unwrap_or(false)
        })
        .collect();
    files.sort_by_key(|p| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
    });
    let Some(newest) = files.last() else { return Ok(None) };

    let Ok(meta) = std::fs::metadata(newest) else { return Ok(None) };
    let skip = meta.len().saturating_sub(LOG_TAIL_BYTES);
    let mut f = std::fs::File::open(newest)
        .map_err(|e| AppError::Other(format!("cannot read log: {e}")))?;
    f.seek(SeekFrom::Start(skip))
        .map_err(|e| AppError::Other(format!("cannot read log: {e}")))?;
    let mut bytes = Vec::new();
    f.take(LOG_TAIL_BYTES).read_to_end(&mut bytes)
        .map_err(|e| AppError::Other(format!("cannot read log: {e}")))?;
    if skip > 0 {
        // A clipped line may have lost the prefix that identifies a credential.
        let start = bytes.iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| i + 1);
        return Ok(Some(String::from_utf8_lossy(&bytes[start..]).into_owned()));
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The B73 acceptance's leak surface: URLs, bearer tokens, long base64
    /// blobs and the user's home path all come out redacted.
    #[test]
    fn redacts_urls_tokens_base64_and_home() {
        let home = home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
        let long_b64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let input = format!(
            "connect to https://k8s.example.com:6443 with authorization: Bearer abc123; \
             kubeconfig at {home}/.kube/config; cert {long_b64}"
        );
        let out = redact(&input);
        assert!(!out.contains("https://"), "url leaked: {out}");
        assert!(!out.contains("Bearer abc123"), "token leaked: {out}");
        assert!(!out.contains(long_b64), "base64 blob leaked");
        if !home.is_empty() {
            assert!(!out.contains(&home), "home path leaked: {out}");
        }
    }

    /// Ordinary prose (short words, no URLs) passes through untouched.
    #[test]
    fn redact_leaves_plain_text_alone() {
        let out = redact("watch error: resource kind 'pods' is not served on the API server");
        assert!(out.contains("pods"));
        assert!(out.contains("API server"));
        assert!(!out.contains("<url>"));
    }

    #[tokio::test]
    async fn bundle_keeps_only_safe_watcher_and_settings_fields() {
        use crate::kube::metrics::ClusterStatusPayload;
        use std::io::Cursor;

        let mgr = ClientManager::new(k7s_core::Events::noop());
        let cid = "private-context".to_owned();
        let other = "other-context".to_owned();
        let server = "http://127.0.0.1:1";
        let client = kube::Client::try_from(kube::Config::new(server.parse().unwrap())).unwrap();
        mgr.set_connected(
            cid.clone(),
            client,
            crate::kube::client::ClusterInfo {
                context: cid.clone(),
                cluster_name: cid.clone(),
                server: server.into(),
                version: "v1.35.0".into(),
            },
            1,
        )
        .await;
        let error = AppError::envelope_for_code(
            ErrorCode::Unreachable,
            "raw error: probe-credential https://cluster.invalid",
            None,
        );
        mgr.emit_status(
            &cid,
            ClusterStatusPayload {
                stale: true,
                version: "v1.35.0".into(),
                error: Some(error.clone()),
                ..Default::default()
            },
        )
        .await;
        mgr.report_watcher(&cid, "pods", WatcherState::Backoff, Some(error)).await;
        mgr.report_watcher(&other, "nodes", WatcherState::Live, None).await;
        let health = Health::capture(&mgr, &cid).await;
        let prefs = Prefs {
            shell_command: Some("value-from-shell".into()),
            saved_views: Some(serde_json::json!({ "test": "value-from-saved-view" })),
            crash_report_endpoint: Some("https://report.invalid".into()),
            log_buffer_cap: Some(1024),
            ..Default::default()
        };
        let log = r#"request to https://cluster.invalid failed with Bearer short.token
loaded /tmp/test/.kube/config
error returned "token": "abc token with spaces""#;
        let archive = write_bundle(
            Cursor::new(Vec::new()),
            &prefs,
            &health,
            &serde_json::json!([{ "id": "route-summary", "version": "1.0.0", "apiVersion": 1, "enabled": true }]),
            Some(log),
            Some("password=trace-secret"),
        )
        .unwrap();
        let mut archive = zip::ZipArchive::new(archive).unwrap();
        let mut entries = BTreeMap::new();
        for name in ["k7s.log", "settings.json", "versions.json", "watcher-health.json", "boundary.txt", "extensions.json"] {
            let mut contents = String::new();
            archive.by_name(name).unwrap().read_to_string(&mut contents).unwrap();
            for value in [
                "https://", "short.token", ".kube/config", "abc token with spaces",
                "trace-secret", "value-from-shell", "value-from-saved-view",
                "probe-credential", "private-context",
            ] {
                assert!(!contents.contains(value), "{name} leaked {value}");
            }
            entries.insert(name, contents);
        }
        let extensions: serde_json::Value = serde_json::from_str(&entries["extensions.json"]).unwrap();
        assert_eq!(extensions[0]["version"], "1.0.0");
        let health: serde_json::Value = serde_json::from_str(&entries["watcher-health.json"]).unwrap();
        assert_eq!(health["cluster"]["errorCode"], "unreachable");
        assert_eq!(health["cluster"]["version"], "v1.35.0");
        assert_eq!(health["watchers"]["pods"]["state"], "backoff");
        assert_eq!(health["watchers"]["pods"]["retries"], 1);
        assert!(health["watchers"]["nodes"].is_null());
        let settings: serde_json::Value = serde_json::from_str(&entries["settings.json"]).unwrap();
        assert_eq!(settings["logBufferCap"], 1024);
    }

    #[test]
    fn redact_omits_secret_and_kubeconfig_documents() {
        assert!(!redact("apiVersion: v1\nkind: Secret\nstringData:\n  custom: short").contains("short"));
        assert!(!redact(r#"{"kind":"Config","clusters":[{"name":"private"}]}"#).contains("private"));
    }
}
