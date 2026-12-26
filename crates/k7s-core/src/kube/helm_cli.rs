//! A fixed set of Helm CLI operations. Repository authentication stays in
//! Helm's own configuration and subprocess output is never used as an error
//! message. A confirmed install or upgrade uses the chart archive and values
//! saved during its server-side dry run.

use crate::error::{AppError, AppResult, ErrorCode};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tempfile::{NamedTempFile, TempDir};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

const CLI_TIMEOUT: Duration = Duration::from_secs(210);
const OUTPUT_LIMIT: u64 = 8 * 1024 * 1024;
pub const LOCAL_METRICS_RELEASE: &str = "k7s-local-metrics";
pub const LOCAL_METRICS_VERSION: &str = "0.1.0";

fn failure(code: ErrorCode, message: impl Into<String>) -> AppError {
    AppError::Operation {
        code,
        message: message.into(),
    }
}

fn local_file_error() -> AppError {
    failure(
        ErrorCode::Other,
        "Helm could not prepare private temporary files.",
    )
}

fn invalid(message: &str) -> AppError {
    failure(ErrorCode::Other, message)
}

/// An executable resolved from the login PATH or selected with the native dialog.
#[derive(Clone)]
pub struct HelmCli {
    executable: PathBuf,
    login_path: String,
}

impl HelmCli {
    pub fn new(selected: Option<&Path>, login_path: String) -> AppResult<Self> {
        let candidates: Vec<PathBuf> = match selected {
            Some(executable) if executable.is_absolute() => vec![executable.to_owned()],
            Some(_) => return Err(invalid("Choose an absolute path to the Helm executable.")),
            None => {
                let name = if cfg!(windows) { "helm.exe" } else { "helm" };
                std::env::split_paths(&login_path)
                    .filter(|directory| directory.is_absolute())
                    .map(|directory| directory.join(name))
                    .collect()
            }
        };
        let executable = candidates
            .into_iter()
            .find_map(|path| path.is_file().then(|| path.canonicalize().ok()).flatten())
            .ok_or_else(|| {
                failure(
                    ErrorCode::NotFound,
                    "Helm was not found. Choose the Helm executable.",
                )
            })?;
        Ok(Self {
            executable,
            login_path,
        })
    }

    async fn run(
        &self,
        operation: &'static str,
        args: Vec<OsString>,
        target: Option<&HelmTarget>,
    ) -> AppResult<String> {
        let mut command = Command::new(&self.executable);
        command
            .args(args)
            .env("PATH", &self.login_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(target) = target {
            for name in [
                "HELM_KUBECONTEXT",
                "HELM_KUBEAPISERVER",
                "HELM_KUBEASGROUPS",
                "HELM_KUBEASUSER",
                "HELM_KUBECAFILE",
                "HELM_KUBEINSECURE_SKIP_TLS_VERIFY",
                "HELM_KUBETLS_SERVER_NAME",
                "HELM_KUBETOKEN",
                "HELM_DRIVER",
                "HELM_DRIVER_SQL_CONNECTION_STRING",
            ] {
                command.env_remove(name);
            }
            command
                .env("KUBECONFIG", target.config.path())
                .arg("--kubeconfig")
                .arg(target.config.path())
                .args([
                    "--kube-context",
                    &target.context,
                    "--namespace",
                    &target.namespace,
                ]);
        }
        let mut child = command.spawn().map_err(|_| {
            failure(
                ErrorCode::NotFound,
                "Helm could not start. Check the selected executable.",
            )
        })?;
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(invalid("Helm output could not be opened."));
        };
        let (status, output, errors) = tokio::time::timeout(CLI_TIMEOUT, async {
            let (output, errors) = tokio::try_join!(read_output(stdout), read_output(stderr))?;
            let status = child
                .wait()
                .await
                .map_err(|_| invalid("Helm stopped before returning a result."))?;
            Ok::<_, AppError>((status, output, errors))
        })
        .await
        .map_err(|_| failure(ErrorCode::Timeout, format!("Helm {operation} timed out.")))??;
        if !status.success() {
            return Err(classify(operation, &errors));
        }
        String::from_utf8(output).map_err(|_| invalid("Helm returned unreadable output."))
    }

    pub async fn repositories(&self) -> AppResult<Vec<Repository>> {
        let output = match self
            .run(
                "repository list",
                args(&["repo", "list", "-o", "json"]),
                None,
            )
            .await
        {
            Err(error) if error.code() == ErrorCode::NotFound => return Ok(Vec::new()),
            result => result?,
        };
        let mut repositories: Vec<Repository> = decode(&output)?;
        for repository in &mut repositories {
            // List only the origin. Existing repo URLs can embed credentials
            // in userinfo, query strings or path components.
            repository.url = Url::parse(&repository.url)
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https"))
                .map(|url| url.origin().ascii_serialization())
                .unwrap_or_default();
        }
        Ok(repositories)
    }

    pub async fn add_repository(&self, name: &str, url: &str) -> AppResult<()> {
        if !valid_segment(name) {
            return Err(invalid(
                "Enter a repository name containing letters, numbers, dots, dashes or underscores.",
            ));
        }
        let url =
            Url::parse(url).map_err(|_| invalid("Enter a public HTTP or HTTPS repository URL."))?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid("Use a public HTTP or HTTPS URL. Configure authenticated repositories through Helm."));
        }
        self.run(
            "repository add",
            args(&["repo", "add", name, url.as_str()]),
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn remove_repository(&self, name: &str) -> AppResult<()> {
        if !valid_segment(name) {
            return Err(invalid("Choose a valid repository name."));
        }
        self.run("repository remove", args(&["repo", "remove", name]), None)
            .await?;
        Ok(())
    }

    pub async fn refresh_repositories(&self) -> AppResult<()> {
        let output = self
            .run("repository refresh", args(&["repo", "update"]), None)
            .await?;
        if output.contains("Unable to get an update") {
            return Err(classify("repository refresh", output.as_bytes()));
        }
        Ok(())
    }

    pub async fn search(&self, query: &str) -> AppResult<Vec<ChartVersion>> {
        // The delimiter makes even a search beginning with a dash a literal query.
        let output = self
            .run(
                "chart search",
                args(&["search", "repo", "--versions", "-o", "json", "--", query]),
                None,
            )
            .await?;
        let mut charts: Vec<ChartVersion> = decode(&output)?;
        charts.retain(|entry| chart_ref(&entry.name) && valid_version(&entry.version));
        Ok(charts)
    }

    pub async fn show(&self, chart: &str, version: &str) -> AppResult<ChartInformation> {
        validate_chart(chart, version)?;
        let (readme, values) = tokio::try_join!(
            self.run(
                "chart README",
                args(&["show", "readme", chart, "--version", version]),
                None
            ),
            self.run(
                "chart defaults",
                args(&["show", "values", chart, "--version", version]),
                None
            ),
        )?;
        Ok(ChartInformation { readme, values })
    }

    async fn revision(&self, target: &HelmTarget, name: &str) -> AppResult<Option<u32>> {
        let output = match self
            .run(
                "release status",
                args(&["status", name, "-o", "json"]),
                Some(target),
            )
            .await
        {
            Err(error) if error.code() == ErrorCode::NotFound => return Ok(None),
            result => result?,
        };
        Ok(Some(decode::<ReleaseRevision>(&output)?.version))
    }

    pub async fn preview(
        &self,
        target: &HelmTarget,
        request: ReleaseRequest,
    ) -> AppResult<ReleasePlan> {
        validate_chart(&request.chart, &request.version)?;
        if !valid_segment(&request.name) || request.name.len() > 53 {
            return Err(invalid(
                "Enter a valid Helm release name of at most 53 characters.",
            ));
        }
        let revision = self.revision(target, &request.name).await?;
        match (request.operation, revision) {
            (ReleaseOperation::Install, Some(_)) => {
                return Err(failure(
                    ErrorCode::Conflict,
                    "A release with this name already exists.",
                ))
            }
            (ReleaseOperation::Upgrade, None) => {
                return Err(failure(
                    ErrorCode::NotFound,
                    "The Helm release no longer exists.",
                ))
            }
            _ => {}
        }
        let directory = tempfile::Builder::new()
            .prefix("k7s-helm-")
            .tempdir()
            .map_err(|_| local_file_error())?;
        let mut pull = args(&[
            "pull",
            &request.chart,
            "--version",
            &request.version,
            "--destination",
        ]);
        pull.push(directory.path().as_os_str().to_owned());
        self.run("chart download", pull, None).await?;
        let chart = chart_archive(&directory)?;
        self.preview_chart(target, request, directory, chart, revision).await
    }

    /// Preview the bundled, version-pinned kind metrics stack through the
    /// same review and apply path as an ordinary Helm chart.
    pub async fn preview_local_metrics(&self, target: &HelmTarget, scrape_seconds: u16) -> AppResult<ReleasePlan> {
        if !(5..=300).contains(&scrape_seconds) {
            return Err(invalid("Enter a Prometheus scrape interval from 5 to 300 seconds."));
        }
        if self.revision(target, LOCAL_METRICS_RELEASE).await?.is_some() {
            return Err(failure(ErrorCode::Conflict, "The local metrics release already exists in this namespace."));
        }
        let directory = tempfile::Builder::new().prefix("k7s-local-metrics-").tempdir()
            .map_err(|_| local_file_error())?;
        let chart = directory.path().to_owned();
        std::fs::create_dir(chart.join("templates")).map_err(|_| local_file_error())?;
        for (path, content) in [
            ("Chart.yaml", include_str!("local_metrics/Chart.yaml")),
            ("values.yaml", include_str!("local_metrics/values.yaml")),
            ("templates/stack.yaml", include_str!("local_metrics/templates/stack.yaml")),
        ] {
            std::fs::write(chart.join(path), content).map_err(|_| local_file_error())?;
        }
        let request = ReleaseRequest {
            operation: ReleaseOperation::Install,
            name: LOCAL_METRICS_RELEASE.into(),
            chart: LOCAL_METRICS_RELEASE.into(),
            version: LOCAL_METRICS_VERSION.into(),
            values: format!("scrapeSeconds: {scrape_seconds}\n"),
        };
        self.preview_chart(target, request, directory, chart, None).await
    }

    pub async fn remove_local_metrics(&self, target: &HelmTarget) -> AppResult<()> {
        self.run(
            "local metrics uninstall",
            args(&["uninstall", LOCAL_METRICS_RELEASE, "--timeout", "3m"]),
            Some(target),
        ).await?;
        Ok(())
    }

    async fn preview_chart(
        &self,
        target: &HelmTarget,
        mut request: ReleaseRequest,
        directory: TempDir,
        chart: PathBuf,
        revision: Option<u32>,
    ) -> AppResult<ReleasePlan> {
        let values = write_values(&std::mem::take(&mut request.values))?;
        let mut plan = ReleasePlan {
            cli: self.clone(),
            target_context: target.context.clone(),
            target_namespace: target.namespace.clone(),
            target_config: std::fs::read(target.config.path()).map_err(|_| local_file_error())?,
            directory,
            chart,
            values,
            revision,
            request,
            preview: ManifestPreview::default(),
        };
        let current = if revision.is_some() {
            let manifest = self
                .run(
                    "current manifest",
                    args(&["get", "manifest", &plan.request.name]),
                    Some(target),
                )
                .await?;
            super::helm::redact_secret_manifests(&manifest)
        } else {
            String::new()
        };
        let mut command = plan.command_args();
        command.extend(args(&["--dry-run=server", "--hide-secret", "-o", "json"]));
        let result = self.run("release preview", command, Some(target)).await?;
        let rendered: Value = decode(&result)?;
        let mut proposed = rendered["manifest"].as_str().unwrap_or_default().to_owned();
        if let Some(hooks) = rendered["hooks"].as_array() {
            for manifest in hooks.iter().filter_map(|hook| hook["manifest"].as_str()) {
                proposed.push_str("\n---\n");
                proposed.push_str(manifest);
            }
        }
        if plan.request.operation == ReleaseOperation::Install {
            let crds = self
                .run(
                    "chart CRDs",
                    vec![
                        "show".into(),
                        "crds".into(),
                        plan.chart.clone().into_os_string(),
                    ],
                    None,
                )
                .await?;
            if !crds.trim().is_empty() {
                proposed = format!("{crds}\n---\n{proposed}");
            }
        }
        plan.preview = ManifestPreview {
            current,
            proposed: super::helm::redact_secret_manifests(&proposed),
        };
        Ok(plan)
    }
}

async fn read_output(reader: impl AsyncRead + Unpin) -> AppResult<Vec<u8>> {
    let mut output = Vec::new();
    reader
        .take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut output)
        .await
        .map_err(|_| invalid("Helm output could not be read."))?;
    if output.len() as u64 > OUTPUT_LIMIT {
        return Err(invalid("Helm output exceeded the preview size limit."));
    }
    Ok(output)
}

fn classify(operation: &str, stderr: &[u8]) -> AppError {
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    let (code, reason) = if text.contains("unauthorized") || text.contains("401 unauthorized") {
        (ErrorCode::Auth, "authentication failed")
    } else if text.contains("forbidden") || text.contains("403 forbidden") {
        (ErrorCode::Forbidden, "permission denied")
    } else if text.contains("no repositories to show")
        || text.contains("release: not found")
        || text.contains("release not found")
        || text.contains("not found in chart")
        || text.contains("no chart version found")
    {
        (ErrorCode::NotFound, "item not found")
    } else if text.contains("already exists")
        || text.contains("cannot re-use a name")
        || text.contains("another operation")
    {
        (ErrorCode::Conflict, "a release or operation already exists")
    } else if text.contains("certificate") || text.contains("x509") {
        (ErrorCode::Tls, "TLS verification failed")
    } else if text.contains("timed out") || text.contains("deadline exceeded") {
        (ErrorCode::Timeout, "the request timed out")
    } else if text.contains("connection refused")
        || text.contains("no such host")
        || text.contains("cluster unreachable")
    {
        (ErrorCode::Unreachable, "the server could not be reached")
    } else if text.contains("yaml") {
        (
            ErrorCode::InvalidYaml,
            "check the chart templates and values YAML",
        )
    } else {
        (
            ErrorCode::Other,
            "check the Helm configuration, chart inputs, and cluster permissions",
        )
    };
    failure(code, format!("Helm {operation} failed ({reason})."))
}

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

fn decode<T: serde::de::DeserializeOwned>(text: &str) -> AppResult<T> {
    serde_json::from_str(text).map_err(|_| invalid("Helm returned an unexpected response."))
}

fn valid_segment(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

fn chart_ref(value: &str) -> bool {
    value
        .split_once('/')
        .is_some_and(|(repo, chart)| valid_segment(repo) && valid_segment(chart))
}

fn valid_version(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'))
}

fn validate_chart(chart: &str, version: &str) -> AppResult<()> {
    if !chart_ref(chart) || !valid_version(version) {
        return Err(invalid(
            "Choose a chart and an exact version from a configured repository.",
        ));
    }
    Ok(())
}

fn chart_archive(dir: &TempDir) -> AppResult<PathBuf> {
    let paths: Vec<_> = dir
        .path()
        .read_dir()
        .map_err(|_| local_file_error())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "tgz") && path.is_file())
        .collect();
    match paths.as_slice() {
        [path] => Ok(path.clone()),
        _ => Err(invalid("Helm did not download exactly one chart archive.")),
    }
}

fn write_values(values: &str) -> AppResult<Option<NamedTempFile>> {
    if values.trim().is_empty() {
        return Ok(None);
    }
    let parsed: serde_yaml::Value = serde_yaml::from_str(values).map_err(|_| {
        failure(
            ErrorCode::InvalidYaml,
            "Helm values must be a YAML mapping.",
        )
    })?;
    if !(parsed.is_mapping() || parsed.is_null()) {
        return Err(failure(
            ErrorCode::InvalidYaml,
            "Helm values must be a YAML mapping.",
        ));
    }
    let mut file = NamedTempFile::new().map_err(|_| local_file_error())?;
    file.write_all(values.as_bytes())
        .map_err(|_| local_file_error())?;
    Ok(Some(file))
}

#[derive(Serialize, Deserialize)]
pub struct Repository {
    pub name: String,
    pub url: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartVersion {
    pub name: String,
    pub version: String,
    #[serde(alias = "app_version")]
    pub app_version: String,
    pub description: String,
}

#[derive(Serialize)]
pub struct ChartInformation {
    pub readme: String,
    pub values: String,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseOperation {
    Install,
    Upgrade,
}

impl ReleaseOperation {
    fn command(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Upgrade => "upgrade",
        }
    }
}

#[derive(Deserialize)]
pub struct ReleaseRequest {
    pub operation: ReleaseOperation,
    pub name: String,
    pub chart: String,
    pub version: String,
    pub values: String,
}

#[derive(Serialize, Default, Clone)]
pub struct ManifestPreview {
    pub current: String,
    pub proposed: String,
}

#[derive(Serialize, Deserialize)]
pub struct ReleaseRevision {
    pub version: u32,
}

/// The selected context from B82, kept in a private file for just this action.
pub struct HelmTarget {
    config: NamedTempFile,
    context: String,
    namespace: String,
}

impl HelmTarget {
    pub fn new(context: String, namespace: String, kubeconfig: &str) -> AppResult<Self> {
        if !valid_segment(&namespace) {
            return Err(invalid("Choose a namespace for the release."));
        }
        let mut config = NamedTempFile::new().map_err(|_| local_file_error())?;
        config
            .write_all(kubeconfig.as_bytes())
            .map_err(|_| local_file_error())?;
        Ok(Self {
            config,
            context,
            namespace,
        })
    }
}

pub struct ReleasePlan {
    cli: HelmCli,
    target_context: String,
    target_namespace: String,
    target_config: Vec<u8>,
    directory: TempDir,
    chart: PathBuf,
    values: Option<NamedTempFile>,
    revision: Option<u32>,
    pub request: ReleaseRequest,
    pub preview: ManifestPreview,
}

impl ReleasePlan {
    fn command_args(&self) -> Vec<OsString> {
        let mut command = args(&[self.request.operation.command(), &self.request.name]);
        command.push(self.chart.clone().into_os_string());
        if let Some(values) = &self.values {
            command.push("--values".into());
            command.push(values.path().as_os_str().to_owned());
        }
        command
    }

    pub async fn apply(self, target: HelmTarget) -> AppResult<ReleaseRevision> {
        if self.target_context != target.context || self.target_namespace != target.namespace {
            return Err(failure(
                ErrorCode::Conflict,
                "This preview belongs to another cluster or namespace.",
            ));
        }
        if std::fs::read(target.config.path()).map_err(|_| local_file_error())?
            != self.target_config
        {
            return Err(failure(
                ErrorCode::Conflict,
                "The kubeconfig changed after the preview. Preview again.",
            ));
        }
        if self.cli.revision(&target, &self.request.name).await? != self.revision {
            return Err(failure(
                ErrorCode::Conflict,
                "The Helm release changed after the preview. Preview again.",
            ));
        }
        let mut command = self.command_args();
        command.extend(args(&["-o", "json", "--timeout", "3m"]));
        let output = self
            .cli
            .run(self.request.operation.command(), command, Some(&target))
            .await?;
        let revision = decode(&output);
        drop(self.directory);
        revision
    }
}
