//! Live B93 verification with a loopback chart repository and a throwaway kind
//! namespace release. Set K7S_HELM_FIXTURE_URL and isolated Helm repo paths.

use anyhow::{ensure, Context, Result};
use k7s_lib::harness::skip;
use k7s_lib::kube::{client, helm, helm_cli};
use kube::Client;
use serde_json::Value;
use std::process::Command;

fn helm_get(args: &[&str], context: &str) -> Result<String> {
    let output = Command::new("helm")
        .args(args)
        .args(["--kube-context", context, "--namespace", "staging"])
        .output()?;
    ensure!(
        output.status.success(),
        "Helm {} failed for the fixture release",
        args[0]
    );
    Ok(String::from_utf8(output.stdout)?)
}

#[tokio::main]
async fn main() -> Result<()> {
    let Ok(url) = std::env::var("K7S_HELM_FIXTURE_URL") else {
        skip("start the loopback Helm repository fixture first");
        return Ok(());
    };
    ensure!(
        url.starts_with("http://127.0.0.1:"),
        "the fixture repo must run on loopback"
    );
    ensure!(
        std::env::var_os("HELM_REPOSITORY_CONFIG").is_some()
            && std::env::var_os("HELM_REPOSITORY_CACHE").is_some(),
        "set isolated Helm repository config and cache paths"
    );
    let context = client::list_contexts()?
        .into_iter()
        .find(|entry| entry.current)
        .context("the fixture needs a current kubeconfig context")?
        .name;
    ensure!(
        context.starts_with("kind-"),
        "the fixture needs a local kind context"
    );
    let path = client::default_kubeconfig_path();
    let config = client::extract_context_yaml(&std::fs::read_to_string(path)?, &context)?;
    let target = || helm_cli::HelmTarget::new(context.clone(), "staging".into(), &config);
    let cli = helm_cli::HelmCli::new(None, std::env::var("PATH")?)?;
    let repo = format!("k7s-b93-repo-{}", std::process::id());
    let name = format!("k7s-b93-release-{}", std::process::id());
    let chart = format!("{repo}/fixture-app");
    let result = run(&cli, &repo, &chart, &url, &name, &context, target).await;
    let removed = cli.remove_repository(&repo).await;
    if result.is_err() {
        let _ = Command::new("helm")
            .args([
                "uninstall",
                &name,
                "--ignore-not-found",
                "--kube-context",
                &context,
                "-n",
                "staging",
            ])
            .output();
    }
    result?;
    removed?;
    assert!(cli
        .repositories()
        .await?
        .iter()
        .all(|entry| entry.name != repo));
    println!("Repository removed from Helm's configuration");
    Ok(())
}

async fn run(
    cli: &helm_cli::HelmCli,
    repo: &str,
    chart: &str,
    url: &str,
    name: &str,
    context: &str,
    target: impl Fn() -> k7s_lib::AppResult<helm_cli::HelmTarget>,
) -> Result<()> {
    let credential_url = url.replacen("://", "://fixture-user:fixture-credential@", 1);
    let err = cli
        .add_repository("reject-credentials", &credential_url)
        .await
        .unwrap_err();
    let error = serde_json::to_string(&err.envelope())?;
    assert!(!error.contains("fixture-credential"));

    cli.add_repository(repo, url).await?;
    cli.refresh_repositories().await?;
    assert!(cli
        .repositories()
        .await?
        .iter()
        .any(|entry| entry.name == repo && entry.url == url));
    let charts = cli.search(chart).await?;
    for required in ["0.1.0", "0.2.0"] {
        assert!(charts
            .iter()
            .any(|entry| entry.name == chart && entry.version == required));
    }
    let metadata = cli.show(chart, "0.1.0").await?;
    assert!(metadata.readme.contains("Fixture app"));
    assert!(metadata.values.contains("color: red"));
    println!("Repository added and refreshed. Search found both versions, README and defaults");

    let request = |operation, version: &str, color: &str| helm_cli::ReleaseRequest {
        operation,
        name: name.into(),
        chart: chart.into(),
        version: version.into(),
        values: format!("color: {color}\n"),
    };
    let install = cli
        .preview(
            &target()?,
            request(helm_cli::ReleaseOperation::Install, "0.1.0", "green"),
        )
        .await?;
    assert!(install.preview.current.is_empty());
    assert!(install.preview.proposed.contains("color: green"));
    let existing: Value = serde_json::from_str(&helm_get(
        &["list", "--filter", &format!("^{name}$"), "-o", "json"],
        context,
    )?)?;
    assert_eq!(existing, serde_json::json!([]));
    assert_eq!(install.apply(target()?).await?.version, 1);
    check_release(name, context, 1, "0.1.0", "green")?;

    let upgrade = cli
        .preview(
            &target()?,
            request(helm_cli::ReleaseOperation::Upgrade, "0.2.0", "blue"),
        )
        .await?;
    assert!(upgrade.preview.current.contains("color: green"));
    assert!(upgrade.preview.proposed.contains("color: blue"));
    check_release(name, context, 1, "0.1.0", "green")?;
    assert_eq!(upgrade.apply(target()?).await?.version, 2);
    check_release(name, context, 2, "0.2.0", "blue")?;

    // The Helm CLI then takes over the release that k7s managed. The existing
    // native rollback and uninstall must still read that history correctly.
    let stale = cli
        .preview(
            &target()?,
            request(helm_cli::ReleaseOperation::Upgrade, "0.2.0", "red"),
        )
        .await?;
    helm_get(
        &[
            "upgrade",
            name,
            chart,
            "--version",
            "0.2.0",
            "--set",
            "color=yellow",
        ],
        context,
    )?;
    assert_eq!(
        stale
            .apply(target()?)
            .await
            .err()
            .expect("stale preview must fail")
            .code(),
        k7s_lib::ErrorCode::Conflict
    );
    check_release(name, context, 3, "0.2.0", "yellow")?;
    let client = Client::try_default().await?;
    assert_eq!(helm::rollback(client.clone(), "staging", name, 1).await?, 4);
    check_release(name, context, 4, "0.1.0", "green")?;
    helm::uninstall(client, "staging", name).await?;
    let existing: Value = serde_json::from_str(&helm_get(
        &["list", "--filter", &format!("^{name}$"), "-o", "json"],
        context,
    )?)?;
    assert_eq!(existing, serde_json::json!([]));
    println!("Both previews left the cluster unchanged. Install, upgrade, external Helm upgrade, rollback and uninstall agreed");
    Ok(())
}

fn check_release(
    name: &str,
    context: &str,
    revision: u64,
    chart_version: &str,
    color: &str,
) -> Result<()> {
    let listed: Value = serde_json::from_str(&helm_get(
        &["list", "--filter", &format!("^{name}$"), "-o", "json"],
        context,
    )?)?;
    assert_eq!(listed[0]["name"], name);
    let version: Value =
        serde_json::from_str(&helm_get(&["history", name, "-o", "json"], context)?)?;
    let latest = version
        .as_array()
        .and_then(|history| history.last())
        .context("release history is empty")?;
    assert_eq!(latest["revision"], revision);
    assert_eq!(latest["chart"], format!("fixture-app-{chart_version}"));
    let values: Value =
        serde_json::from_str(&helm_get(&["get", "values", name, "-o", "json"], context)?)?;
    assert_eq!(values["color"], color);
    let manifest = helm_get(&["get", "manifest", name], context)?;
    assert!(manifest.contains(&format!("color: {color}")));
    println!("Revision {revision}, chart {chart_version}, values and manifest agree");
    Ok(())
}
