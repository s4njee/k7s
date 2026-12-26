import { useEffect, useRef, useState } from "react";
import { useFocusTrap } from "../../hooks/useFocusTrap";
import { errDisplay } from "../../lib/errors";
import type { CreatedDocument, ResourceTemplate, TemplateLibrary, TemplateParameter, TemplateWorkflow } from "../../providers/types";
import { useStore } from "../../store";
import { KubectlPreview } from "../actions/KubectlPreview";
import { CodeEditor } from "../detail/CodeEditor";
import { DiffView } from "../detail/DiffView";
import modal from "./CreateYaml.module.css";
import styles from "./ResourceTemplates.module.css";

interface Props {
  workflow: TemplateWorkflow;
  cid: string;
  namespace: string;
  initial: string;
  onClose: () => void;
}

const EMPTY_LIBRARY: TemplateLibrary = { bundled: [], saved: [], recent: [], draft: null };

export function ResourceTemplates({ workflow, cid, namespace, initial, onClose }: Props) {
  const [library, setLibrary] = useState<TemplateLibrary>(EMPTY_LIBRARY);
  const [chosen, setChosen] = useState<ResourceTemplate | null>(null);
  const [templateId, setTemplateId] = useState("");
  const [name, setName] = useState("");
  const [parameters, setParameters] = useState<TemplateParameter[]>([]);
  const [values, setValues] = useState<Record<string, string>>({});
  const [yaml, setYaml] = useState(initial);
  const [editorVersion, setEditorVersion] = useState(0);
  const [documents, setDocuments] = useState<CreatedDocument[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [completed, setCompleted] = useState<string[]>([]);
  const dialog = useRef<HTMLDivElement>(null);
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const saved = useRef(Promise.resolve());
  const dirty = useRef(false);
  const latest = useRef(initial);
  const navigateTo = useStore((s) => s.navigateTo);
  useFocusTrap(dialog, true);

  function cancelDraftTimer() {
    if (saveTimer.current !== null) clearTimeout(saveTimer.current);
    saveTimer.current = null;
  }

  function saveDraft() {
    cancelDraftTimer();
    if (!dirty.current) return saved.current;
    const snapshot = latest.current;
    saved.current = saved.current.then(() => workflow.draft(cid, snapshot)).catch((err) => {
      setError(errDisplay(err));
    });
    return saved.current;
  }

  useEffect(() => {
    let active = true;
    void workflow.library(cid).then((data) => {
      if (!active) return;
      setLibrary(data);
      if (data.draft !== null && !dirty.current) {
        latest.current = data.draft;
        setYaml(data.draft);
        setEditorVersion((version) => version + 1);
      }
    }).catch((err) => { if (active) setError(errDisplay(err)); });
    return () => {
      active = false;
      void saveDraft();
    };
  }, [workflow, cid]);

  function edit(next: string) {
    latest.current = next;
    dirty.current = true;
    setYaml(next);
    setDocuments(null);
    cancelDraftTimer();
    saveTimer.current = setTimeout(() => void saveDraft(), 550);
  }

  function replaceDraft(next: string) {
    setCompleted([]);
    edit(next);
    setEditorVersion((version) => version + 1);
  }

  async function run(label: string, action: () => Promise<void>) {
    setBusy(label);
    setError(null);
    setMessage(null);
    try {
      await action();
    } catch (err) {
      setError(errDisplay(err));
    } finally {
      setBusy(null);
    }
  }

  const options = [
    ...library.bundled.map((template, index) => ({ id: `bundled-${index}`, template })),
    ...library.saved.map((template, index) => ({ id: `saved-${index}`, template })),
  ];

  async function choose(template: ResourceTemplate) {
    const fields = await workflow.parameters(template.yaml);
    setChosen(template);
    setParameters(fields);
    setValues(Object.fromEntries(fields.map(({ name }) => [name, ({
      name: "my-app", namespace: namespace === "all" ? "default" : namespace,
      replicas: "1", image: "nginx:1.27", port: "80", schedule: "0 * * * *",
    } as Record<string, string>)[name] ?? ""])));
    if (!fields.length) replaceDraft(template.yaml);
  }

  function selectTemplate(id: string) {
    setTemplateId(id);
    const template = options.find((entry) => entry.id === id)?.template;
    if (template) {
      if (id.startsWith("saved-")) setName(template.name);
      void run("Reading template…", () => choose(template));
    }
    else {
      setChosen(null);
      setParameters([]);
    }
  }

  function close() {
    if (busy) return;
    void saveDraft();
    dirty.current = false;
    onClose();
  }

  function create(dryRun: boolean) {
    void run(dryRun ? "Previewing resources…" : "Creating resources…", async () => {
      await saveDraft();
      const result = await workflow.create(cid, namespace === "all" ? "default" : namespace, yaml, dryRun, completed);
      setDocuments(result.documents);
      if (!result.documents.length) {
        setError("Enter at least one YAML document.");
        return;
      }
      if (dryRun) return;
      const created = result.documents.filter((doc) => doc.created);
      setCompleted((ids) => [...new Set([...ids, ...created.flatMap((doc) => doc.id ?? [])])]);
      setLibrary(await workflow.library(cid));
      if (!result.historySaved) {
        setError("The cluster returned results, but local creation history could not be saved.");
        return;
      }
      dirty.current = false;
      if (created.length) setMessage(`Created ${created.length} ${created.length === 1 ? "resource" : "resources"}.`);
    });
  }

  const replacing = templateId.startsWith("saved-") && chosen?.name === name.trim();
  const canCreate = !busy && (!documents || documents.length > 0 && !documents.some((doc) => doc.error) && documents.some((doc) => doc.proposed && !doc.created && !doc.skipped));

  return (
    <div className={modal.backdrop} onClick={close}>
      <div
        ref={dialog}
        className={`${modal.panel} ${styles.panel}`}
        role="dialog"
        aria-modal="true"
        aria-labelledby="template-create-title"
        data-surface="panel"
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => { if (event.key === "Escape") { event.stopPropagation(); close(); } }}
      >
        <header className={modal.header}>
          <span id="template-create-title" className={modal.title}>Create from YAML</span>
          <button type="button" className={modal.close} aria-label="Close create workspace" disabled={!!busy} onClick={close}>×</button>
        </header>
        <div className={styles.library}>
          <label>Template
            <select value={templateId} disabled={!!busy} onChange={(event) => selectTemplate(event.target.value)}>
              <option value="">Choose a template</option>
              <optgroup label="Bundled">
                {options.filter(({ id }) => id.startsWith("bundled-")).map(({ id, template }) => <option key={id} value={id}>{template.name}</option>)}
              </optgroup>
              {!!library.saved.length && <optgroup label="My templates">
                {options.filter(({ id }) => id.startsWith("saved-")).map(({ id, template }) => <option key={id} value={id}>{template.name}</option>)}
              </optgroup>}
            </select>
          </label>
          <button type="button" disabled={!!busy} onClick={() => void run("Importing template…", async () => {
            const template = await workflow.import();
            if (!template) return;
            setLibrary(await workflow.library(cid));
            await choose(template);
            setName(template.name);
          })}>Import YAML</button>
          <button type="button" disabled={!!busy} onClick={() => void run("Exporting template…", async () => {
            if (await workflow.export(chosen?.name ?? (name.trim() || "resource-template"), chosen?.yaml ?? yaml)) setMessage("Exported YAML.");
          })}>Export YAML</button>
          <label title={'Placeholders use ${name} for text or ${count:int} for a number.'}>Template name
            <input value={name} placeholder="Save this draft" onChange={(event) => setName(event.target.value)} />
          </label>
          <button type="button" disabled={!!busy || !name.trim()} onClick={() => void run("Saving template…", async () => {
            await workflow.save(name.trim(), yaml, replacing);
            setLibrary(await workflow.library(cid));
            setMessage("Saved template.");
          })}>{replacing ? "Update template" : "Save template"}</button>
          {library.recent.length > 0 && (
            <label>Recent creates
              <select value="" disabled={!!busy} onChange={(event) => {
                const entry = library.recent[Number(event.target.value)];
                if (event.target.value && entry) replaceDraft(entry.yaml);
              }}>
                <option value="">Restore a recent create</option>
                {library.recent.map((entry, index) => (
                  <option key={`${entry.createdMs}-${index}`} value={index}>
                    {entry.resources.join(", ")} · {new Date(entry.createdMs).toLocaleString()}
                  </option>
                ))}
              </select>
            </label>
          )}
        </div>
        {chosen && parameters.length > 0 && (
          <form className={styles.parameters} onSubmit={(event) => {
            event.preventDefault();
            void run("Filling in template…", async () => replaceDraft(await workflow.render(chosen.yaml, values)));
          }}>
            {parameters.map(({ name, numeric }) => (
              <label key={name}>Parameter {name}
                <input
                  required type={numeric ? "number" : "text"} step={numeric ? 1 : undefined}
                  value={values[name] ?? ""} onChange={(event) => setValues({ ...values, [name]: event.target.value })}
                />
              </label>
            ))}
            <button type="submit" disabled={!!busy}>Use template</button>
          </form>
        )}
        <div className={modal.toolbar}>
          <span className={modal.ns}>{cid} / {namespace === "all" ? "default" : namespace}</span>
          <span className={modal.spacer} />
          {documents && <button type="button" className={modal.previewBtn} disabled={!!busy} onClick={() => setDocuments(null)}>Back to editing</button>}
          <button type="button" className={modal.previewBtn} disabled={!!busy || !yaml.trim()} onClick={() => create(true)}>Preview</button>
          <button type="button" className={modal.createBtn} disabled={!canCreate || !yaml.trim()} onClick={() => create(false)}>Create</button>
        </div>
        {busy && <div className={styles.status} role="status">{busy}</div>}
        {message && <div className={styles.status} role="status">{message}</div>}
        {error && <div role="alert" className={modal.error}>{error}</div>}
        <KubectlPreview commands={["kubectl create -f -"]} note="Preview submits the documents with server-side dry run." />
        {documents ? (
          <div className={styles.documents} aria-label="Document results">
            {documents.map((doc) => (
              <section className={styles.document} key={doc.index}>
                <h3>Document {doc.index + 1} {doc.kind} {doc.name}</h3>
                {doc.error && <p className={modal.error} role="alert">{doc.error.message}</p>}
                {doc.skipped && <p>Already created</p>}
                {doc.created && <p>Created {doc.created.name}</p>}
                {doc.created?.nav && <button type="button" onClick={() => {
                  if (doc.created?.nav) navigateTo(doc.created.nav);
                  close();
                }}>Open {doc.created.name}</button>}
                {!doc.created && doc.proposed && (doc.current.split("\n").length * doc.proposed.split("\n").length > 4_000_000
                  ? <details><summary>Manifest from server dry run</summary><pre>{doc.proposed}</pre></details>
                  : <DiffView diff={{ current: doc.current, proposed: doc.proposed }} note="Submitted YAML vs server dry run" empty="The server kept this document unchanged." />)}
              </section>
            ))}
          </div>
        ) : (
          <div className={modal.editor}>
            <CodeEditor key={editorVersion} value={yaml} editable={!busy} onChange={edit} fontFamily="var(--font-yaml)" />
          </div>
        )}
      </div>
    </div>
  );
}
