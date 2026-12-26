import { useEffect, useRef, useState } from "react";
import { useFocusTrap } from "../../hooks/useFocusTrap";
import { errDisplay } from "../../lib/errors";
import type {
  HelmChartVersion, HelmPreview, HelmReleaseRequest, HelmRepository, HelmRepositoryEdit, HelmWorkflow, Row,
} from "../../providers/types";
import { DiffView } from "../detail/DiffView";
import styles from "./HelmWorkspace.module.css";

interface Props {
  workflow: HelmWorkflow;
  cid: string;
  namespace: string;
  release: Row | null;
  executable: string | null;
  onExecutable: (executable: string) => void;
  onClose: () => void;
}

const PROGRESS = {
  repository: "Updating repositories…",
  search: "Searching charts…",
  preview: "Downloading and rendering the chart…",
  apply: "Helm is applying the release…",
} as const;

export function HelmWorkspace({ workflow, cid, namespace, release, executable, onExecutable, onClose }: Props) {
  const [tab, setTab] = useState<"repositories" | "charts">("repositories");
  const [repositories, setRepositories] = useState<HelmRepository[]>([]);
  const [repoName, setRepoName] = useState("");
  const [repoUrl, setRepoUrl] = useState("");
  const [confirmRepo, setConfirmRepo] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<HelmChartVersion[]>([]);
  const [chart, setChart] = useState("");
  const [version, setVersion] = useState("");
  const [information, setInformation] = useState<{ readme: string; values: string } | null>(null);
  const [chartError, setChartError] = useState<string | null>(null);
  const [operation, setOperation] = useState<HelmReleaseRequest["operation"]>(release ? "upgrade" : "install");
  const [releaseName, setReleaseName] = useState(release?.name ?? "");
  const [targetNamespace, setTargetNamespace] = useState(release?.namespace || (namespace === "all" ? "default" : namespace));
  const [values, setValues] = useState("");
  const [preview, setPreview] = useState<HelmPreview | null>(null);
  const [busy, setBusy] = useState<keyof typeof PROGRESS | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<string | null>(null);
  const dialog = useRef<HTMLDivElement>(null);
  const alive = useRef(true);
  const ticket = useRef<number | null>(null);
  useFocusTrap(dialog, true);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      if (ticket.current !== null) void workflow.discard(ticket.current).catch(() => {});
    };
  }, [workflow]);

  useEffect(() => {
    let current = true;
    setError(null);
    void workflow.repositories(executable).then((next) => {
      if (current) setRepositories(next);
    }).catch((err) => {
      if (current) setError(errDisplay(err));
    });
    return () => { current = false; };
  }, [workflow, executable]);

  useEffect(() => {
    if (!chart || !version) return;
    let current = true;
    setInformation(null);
    setChartError(null);
    void workflow.chart(executable, chart, version).then((next) => {
      if (current) setInformation(next);
    }).catch((err) => {
      if (current) setChartError(errDisplay(err));
    });
    return () => { current = false; };
  }, [workflow, executable, chart, version]);

  async function chooseExecutable() {
    try {
      const chosen = await workflow.pickExecutable();
      if (!chosen || !alive.current) return;
      onExecutable(chosen);
      setRepositories([]);
      setResults([]);
      setChart("");
      setVersion("");
      setInformation(null);
    } catch (err) {
      setError(errDisplay(err));
    }
  }

  async function run(stage: keyof typeof PROGRESS, action: () => Promise<void>) {
    setBusy(stage);
    setError(null);
    setResult(null);
    try {
      await action();
    } catch (err) {
      if (alive.current) setError(errDisplay(err));
    } finally {
      if (alive.current) setBusy(null);
    }
  }

  function editRepository(edit: HelmRepositoryEdit) {
    void run("repository", async () => {
      setRepositories(await workflow.editRepository(executable, edit));
      setConfirmRepo(null);
      if (edit.type === "add") {
        setRepoName("");
        setRepoUrl("");
      }
    });
  }

  function search() {
    void run("search", async () => {
      const found = await workflow.search(executable, query.trim());
      setResults(found);
      setChart(found[0]?.name ?? "");
      setVersion(found[0]?.version ?? "");
      if (!found.length) setResult("No charts match the search.");
    });
  }

  function review() {
    void run("preview", async () => {
      const next = await workflow.preview(executable, cid, targetNamespace.trim(), {
        operation, chart, version, values, name: releaseName.trim(),
      });
      if (!alive.current) {
        await workflow.discard(next.id);
        return;
      }
      ticket.current = next.id;
      setPreview(next);
    });
  }

  function discard() {
    if (ticket.current !== null) void workflow.discard(ticket.current).catch(() => {});
    ticket.current = null;
    setPreview(null);
  }

  function apply() {
    if (!preview) return;
    void run("apply", async () => {
      try {
        const revision = await workflow.apply(cid, preview.id);
        setResult(`${releaseName} is at revision ${revision.version}.`);
      } finally {
        ticket.current = null;
        setPreview(null);
      }
    });
  }

  const chartNames = [...new Set(results.map((entry) => entry.name))];
  const versions = results.filter((entry) => entry.name === chart);
  const chosen = versions.find((entry) => entry.version === version);
  const canClose = busy !== "apply" && busy !== "repository";
  const largeDiff = preview && preview.current.split("\n").length * preview.proposed.split("\n").length > 4_000_000;

  return (
    <div className={styles.backdrop} onClick={() => canClose && onClose()}>
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby="helm-workspace-title"
        data-surface="panel"
        className={styles.dialog}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.stopPropagation();
            if (canClose) onClose();
          }
        }}
      >
        <header className={styles.header}>
          <h2 id="helm-workspace-title">Helm</h2>
          <span className={styles.context}>{cid}</span>
          <button type="button" aria-label="Close Helm workspace" disabled={!canClose} onClick={onClose}>×</button>
        </header>
        <div className={styles.navigation}>
          <button type="button" aria-pressed={tab === "repositories"} disabled={!!preview || !!busy} onClick={() => setTab("repositories")}>Repositories</button>
          <button type="button" aria-pressed={tab === "charts"} disabled={!!preview || !!busy} onClick={() => setTab("charts")}>Charts</button>
          <button type="button" className={styles.executable} title={executable ?? "Helm from the login PATH"} disabled={!!busy || !!preview} onClick={chooseExecutable}>
            Choose Helm executable
          </button>
        </div>
        <main className={styles.body}>
          {error && <p role="alert" className={styles.error}>{error}</p>}
          {result && <p role="status">{result}</p>}
          {tab === "repositories" && (
            <>
              <form className={styles.inline} onSubmit={(event) => {
                event.preventDefault();
                editRepository({ type: "add", name: repoName.trim(), url: repoUrl.trim() });
              }}>
                <label>Repository name <input value={repoName} onChange={(event) => setRepoName(event.target.value)} required /></label>
                <label className={styles.grow}>Public repository URL <input type="url" value={repoUrl} onChange={(event) => setRepoUrl(event.target.value)} required /></label>
                <button type="submit" disabled={!!busy}>Add repository</button>
              </form>
              {repositories.length > 0 && (
                <>
                  <ul className={styles.repositories}>
                    {repositories.map((repo) => (
                      <li key={repo.name}>
                        <strong>{repo.name}</strong>
                        <span className={styles.grow}>{repo.url}</span>
                        {confirmRepo === repo.name ? (
                          <>
                            <button type="button" disabled={!!busy} onClick={() => editRepository({ type: "remove", name: repo.name })}>Confirm removal</button>
                            <button type="button" onClick={() => setConfirmRepo(null)}>Cancel</button>
                          </>
                        ) : (
                          <button type="button" aria-label={`Remove ${repo.name}`} disabled={!!busy} onClick={() => setConfirmRepo(repo.name)}>Remove</button>
                        )}
                      </li>
                    ))}
                  </ul>
                  <button type="button" disabled={!!busy} onClick={() => editRepository({ type: "refresh" })}>Refresh repositories</button>
                </>
              )}
            </>
          )}
          {tab === "charts" && (
            <>
              <fieldset className={styles.fields} disabled={!!busy || !!preview}>
                <form className={styles.inline} onSubmit={(event) => { event.preventDefault(); search(); }}>
                  <label className={styles.grow}>Search repositories <input value={query} onChange={(event) => setQuery(event.target.value)} /></label>
                  <button type="submit">Search charts</button>
                </form>
                {results.length > 0 && (
                  <>
                    <div className={styles.inline}>
                      <label className={styles.grow}>Chart
                        <select value={chart} onChange={(event) => {
                          const next = event.target.value;
                          setChart(next);
                          setVersion(results.find((entry) => entry.name === next)?.version ?? "");
                        }}>
                          {chartNames.map((name) => <option key={name}>{name}</option>)}
                        </select>
                      </label>
                      <label>Chart version
                        <select value={version} onChange={(event) => setVersion(event.target.value)}>
                          {versions.map((entry) => <option key={entry.version}>{entry.version}</option>)}
                        </select>
                      </label>
                    </div>
                    {chosen?.description && <p className={styles.context}>{chosen.description}</p>}
                    {chartError && <p role="alert" className={styles.error}>{chartError}</p>}
                    {information && (
                      <div className={styles.docs}>
                        {information.readme && <details><summary>Chart README</summary><pre>{information.readme}</pre></details>}
                        <details><summary>Default values</summary><pre>{information.values}</pre></details>
                      </div>
                    )}
                    <div className={styles.inline}>
                      <label>Operation
                        <select value={operation} onChange={(event) => setOperation(event.target.value as HelmReleaseRequest["operation"])}>
                          <option value="install">Install</option>
                          <option value="upgrade">Upgrade</option>
                        </select>
                      </label>
                      <label className={styles.grow}>Release name <input value={releaseName} onChange={(event) => setReleaseName(event.target.value)} /></label>
                      <label className={styles.grow}>Namespace <input value={targetNamespace} onChange={(event) => setTargetNamespace(event.target.value)} /></label>
                    </div>
                    <label>Values overrides
                      <textarea rows={5} spellCheck={false} value={values} onChange={(event) => setValues(event.target.value)} />
                    </label>
                    {!preview && <button type="button" className={styles.primary} disabled={!releaseName.trim() || !targetNamespace.trim()} onClick={review}>Preview release</button>}
                  </>
                )}
              </fieldset>
              {preview && (
                <section className={styles.preview} aria-label="Release manifest diff">
                  {largeDiff ? (
                    <div className={styles.docs}>
                      <details><summary>Current manifest</summary><pre>{preview.current}</pre></details>
                      <details open><summary>Manifest from server dry run</summary><pre>{preview.proposed}</pre></details>
                    </div>
                  ) : (
                    <DiffView diff={preview} note="Current release vs server dry run" empty="The rendered manifests are identical." />
                  )}
                  <div className={styles.inline}>
                    <button type="button" disabled={!!busy} onClick={discard}>Back to values</button>
                    <button type="button" className={styles.primary} disabled={!!busy} onClick={apply}>
                      {operation === "install" ? "Install release" : "Upgrade release"}
                    </button>
                  </div>
                </section>
              )}
            </>
          )}
        </main>
        {busy && <footer role="status" className={styles.footer}>{PROGRESS[busy]}</footer>}
      </div>
    </div>
  );
}
