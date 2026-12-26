/**
 * Store type definitions.
 */

import type {
  ClusterStatus,
  ContextInfo,
  CustomKind,
  DrainProgress,
  ForwardInfo,
  ForwardPreset,
  KindId,
  LogLine,
  NavTarget,
  NodeMetricsMap,
  NodeSample,
  WatcherHealth,
  PodMetricsMap,
  PodSample,
  Row,
} from "../providers/types";
import type { Bookmark } from "../lib/bookmarks";
import type { ColumnPrefs } from "../lib/columns";
import type { Settings } from "../lib/settings";
import type { SavedView } from "../lib/views";
import type { SelectionState } from "../lib/selection";
import type { SinceOption } from "../lib/logview";

/** Detail-panel tab identifiers. */
export type DetailTab =
  | "logs"
  | "properties"
  | "metrics"
  | "shell"
  | "yaml"
  | "events"
  | "diff"
  | "topology"
  | import("../lib/extensions").ExtensionTabId;

/** Which dropdown menu (if any) is currently open — only one at a time. */
export type OpenMenu = "cluster" | "ns" | null;

/** Connection lifecycle for a cluster/context. */
export interface ConnectionState {
  phase: "idle" | "connecting" | "connected" | "error";
  /** kubeconfig context name. */
  context: string | null;
  /** Cluster display name (from connect result). */
  clusterName: string | null;
  /** Error message when phase === "error". */
  error?: string;
}

/**
 * Rows keyed by kind id. Not a `Record<ResourceKind, …>`: custom (CRD-backed)
 * kind ids aren't known at build time.
 */
export type RowMap = Record<string, Row[]>;

/**
 * The store holds per-cluster data (B77). Components read the *active* slice —
 * `rows`, `connection`, `clusterStatus`, `nav`, … — which always reflects
 * `activeCid`; the `*ByCid` maps retain every connected cluster's data so a
 * switch back is instant and background clusters keep their problems/state.
 */
export type Cid = string;

export interface NavigationState {
  nav: KindId;
  /** Per-cluster retained nav, so switching back restores the view. */
  navByCid: Record<Cid, KindId>;
  namespace: string;
  namespaceByCid: Record<Cid, string>;
  tableFilter: string;
  sortCol: number | null;
  sortDir: "asc" | "desc";
  openMenu: OpenMenu;
}

export interface NavigationActions {
  setNav: (kind: KindId) => void;
  setNamespace: (ns: string) => void;
  setTableFilter: (q: string) => void;
  toggleSort: (col: number) => void;
  toggleMenu: (menu: Exclude<OpenMenu, null>) => void;
  closeMenus: () => void;
  jumpTo: (kind: KindId, row?: Row) => void;
  navigateTo: (target: NavTarget) => void;
  viewPods: (namespace: string | undefined, selector: string) => void;
  /** Apply a saved view: nav + namespace + filter + sort + problems scope (B60). */
  applyView: (view: SavedView) => void;
}

export interface ConnectionSliceState {
  /** The cluster the UI is currently showing (B77). */
  activeCid: Cid | null;
  /** Every connected cluster's lifecycle, keyed by cid. */
  connections: Record<Cid, ConnectionState>;
  /** Active slice of [`ConnectionState`] — mirrors `connections[activeCid]`. */
  connection: ConnectionState;
  /** Per-cluster cluster-status (retained for the rail / switching back). */
  clusterStatusByCid: Record<Cid, ClusterStatus | null>;
  /** Active slice of cluster-status. */
  clusterStatus: ClusterStatus | null;
  watchCountByCid: Record<Cid, number>;
  watchCount: number;
  /** Per-{cid, kind} watcher health (B74-L): lifecycle state, last success,
   *  retries, and last safe error. */
  watcherHealthByCid: Record<Cid, Record<string, WatcherHealth>>;
  /** Active slice of watcher health. */
  watcherHealth: Record<string, WatcherHealth>;
  contexts: ContextInfo[];
  importedFiles: string[];
  bookmarksByContext: Record<string, Bookmark[]>;
  /** Per-cluster rail colour (B77), user-set; defaults to a palette pick. */
  clusterColors: Record<string, string>;
  /** Per-cluster default namespace (B77), layered over the global setting. */
  clusterNamespaces: Record<string, string>;
  metricsPreferencesByCid: Record<Cid, import("../lib/settings").MetricsPreferences>;
  /** Saved views per cluster (B60), persisted like bookmarks. */
  savedViewsByCid: Record<Cid, SavedView[]>;
  /** Per-{cid, kind} column config (B87): visibility, order, widths, custom columns. */
  columnPrefsByCid: Record<Cid, Record<KindId, ColumnPrefs>>;
  /** Saved port-forward presets per cluster (B89), persisted like bookmarks. */
  forwardPresetsByCid: Record<Cid, ForwardPreset[]>;
}

export interface ConnectionActions {
  setActiveCid: (cid: Cid) => void;
  setConnection: (cid: Cid, c: Partial<ConnectionState>) => void;
  setContexts: (contexts: ContextInfo[]) => void;
  setImportedFiles: (paths: string[]) => void;
  addImportedFile: (path: string) => void;
  addBookmark: (bookmark: Bookmark) => void;
  removeBookmark: (bookmark: Bookmark) => void;
  toggleBookmark: (bookmark: Bookmark) => void;
  setClusterColor: (cid: string, color: string) => void;
  setClusterNamespace: (cid: string, ns: string) => void;
  setMetricsPreferences: (cid: Cid, settings: import("../lib/settings").MetricsPreferences) => void;
  /** Save (or replace, by name) a view for a cluster (B60). */
  addSavedView: (cid: Cid, view: SavedView) => void;
  /** Delete a saved view by id (built-ins are never stored, so never deleted). */
  removeSavedView: (cid: Cid, id: string) => void;
  /** Set a kind's column config for a cluster (B87); pass the pure helper output. */
  setColumnPrefs: (cid: Cid, kind: KindId, prefs: ColumnPrefs) => void;
  /** Drop a kind's column config, restoring the default columns. */
  resetColumnPrefs: (cid: Cid, kind: KindId) => void;
  /** Save (or replace, by name) a port-forward preset for a cluster (B89). */
  addForwardPreset: (cid: Cid, preset: ForwardPreset) => void;
  /** Delete a forward preset by id. */
  removeForwardPreset: (cid: Cid, id: string) => void;
  setClusterStatus: (cid: Cid, s: ClusterStatus) => void;
  setWatchCount: (cid: Cid, n: number) => void;
  setWatcherHealth: (cid: Cid, health: Record<string, WatcherHealth>) => void;
  /** Retry one kind's watcher on the active cluster (B74-L), keeping its rows. */
  retryKind: (kind: KindId) => void;
  /** Re-probe + re-arm the active cluster (B74-L), keeping its rows. */
  retryCluster: () => void;
}

export interface DataSliceState {
  /** Active rows (see [`NavigationState`] for the per-cid pattern). */
  rows: RowMap;
  rowsByCid: Record<Cid, RowMap>;
  customKinds: CustomKind[];
  customKindsByCid: Record<Cid, CustomKind[]>;
  settings: Settings;
  selection: SelectionState;
  selectionByCid: Record<Cid, SelectionState>;
  systemDark: boolean;
  settingsOpen: boolean;
  createOpen: boolean;
  paletteOpen: boolean;
  /** The port-forward management workspace (B89). */
  forwardManagerOpen: boolean;
  /** Problems view scope (B77): the active cluster, or aggregated across all. */
  problemsScope: "active" | "all";
  podMetrics: PodMetricsMap;
  podMetricsByCid: Record<Cid, PodMetricsMap>;
  nodeMetrics: NodeMetricsMap;
  nodeMetricsByCid: Record<Cid, NodeMetricsMap>;
  portForwards: ForwardInfo[];
  portForwardsByCid: Record<Cid, ForwardInfo[]>;
  drains: Record<string, DrainProgress>;
  drainsByCid: Record<Cid, Record<string, DrainProgress>>;
  nodeSamples: Record<string, NodeSample[]>;
  nodeSamplesByCid: Record<Cid, Record<string, NodeSample[]>>;
  nodeStatsErrors: Record<string, string>;
  nodeStatsErrorsByCid: Record<Cid, Record<string, string>>;
  podSamples: Record<string, PodSample[]>;
  podSamplesByCid: Record<Cid, Record<string, PodSample[]>>;
}

export interface DataActions {
  setRows: (cid: Cid, kind: KindId, rows: Row[]) => void;
  setRowsDelta: (cid: Cid, kind: KindId, upserts: Row[], deletes: string[]) => void;
  setCustomKinds: (cid: Cid, kinds: CustomKind[]) => void;
  setPodMetrics: (cid: Cid, m: PodMetricsMap) => void;
  setNodeMetrics: (cid: Cid, m: NodeMetricsMap) => void;
  setPortForwards: (cid: Cid, list: ForwardInfo[]) => void;
  setDrain: (cid: Cid, progress: DrainProgress) => void;
  seedNodeSamples: (cid: Cid, node: string, history: NodeSample[]) => void;
  addNodeSample: (cid: Cid, node: string, sample: NodeSample) => void;
  setNodeStatsError: (cid: Cid, node: string, message: string) => void;
  addPodSample: (cid: Cid, key: string, sample: PodSample) => void;
  setSettings: (patch: Partial<Settings>) => void;
  setSystemDark: (dark: boolean) => void;
  setSelection: (selection: SelectionState) => void;
  clearSelection: () => void;
  setSettingsOpen: (open: boolean) => void;
  setCreateOpen: (open: boolean) => void;
  setPaletteOpen: (open: boolean) => void;
  setForwardManagerOpen: (open: boolean) => void;
  setProblemsScope: (scope: "active" | "all") => void;
  /** Wipe one cluster's retained data (failed connect / rail removal). */
  resetData: (cid: Cid) => void;
}

/** The detail-panel fields for one cluster (the retained value of [`DetailSliceState`]). */
export type DetailState = {
  selectedRow: Row | null;
  activeTab: DetailTab;
  logSearch: string;
  containerIndex: number;
  following: boolean;
  logBuffer: LogLine[];
  logPrevious: boolean;
  logSince: SinceOption;
  yamlEditing: boolean;
  yamlDraft: string;
};

export interface DetailSliceState extends DetailState {
  /** Workspace-wide log display preference. */
  showTimestamps: boolean;
  /** Per-cluster retained detail, swapped on `setActiveCid`. */
  detailByCid: Record<Cid, DetailState>;
}

export interface DetailActions {
  selectRow: (row: Row) => void;
  closeDetail: () => void;
  setActiveTab: (tab: DetailTab) => void;
  setLogSearch: (q: string) => void;
  cycleContainer: () => void;
  toggleTimestamps: () => void;
  toggleFollow: () => void;
  setFollowing: (value: boolean) => void;
  setLogPrevious: (value: boolean) => void;
  setLogSince: (value: SinceOption) => void;
  appendLogs: (lines: LogLine[]) => void;
  clearLogs: () => void;
  startYamlEdit: (initial: string) => void;
  cancelYaml: () => void;
  setYamlDraft: (text: string) => void;
}

/** Automatic-update lifecycle (B72): passive, never nags. */
export type UpdateStatus = "idle" | "checking" | "none" | "available" | "downloading" | "installed";

export interface UpdateState {
  status: UpdateStatus;
  /** Version of the running app (from Tauri; undefined in demo mode). */
  currentVersion?: string;
  /** Version an update offers, when one is available. */
  version?: string;
  /** Release notes from the manifest (kept for the update notice; rendered
   *  as plain text only — manifest content is remote, never HTML). */
  notes?: string;
}

export interface UpdateActions {
  setUpdate: (patch: Partial<UpdateState>) => void;
}

/** One open local kubectl terminal (B82). Terminals are global, not per-active
 *  cluster: a terminal opened on cluster A keeps running while viewing cluster B,
 *  and the tab carries its cluster's badge. */
export interface TerminalInfo {
  /** Frontend tab identity (also the xterm's key). */
  id: string;
  /** The cluster the terminal's KUBECONFIG names. */
  cid: Cid;
}

export interface TerminalSliceState {
  /** Open terminals, in open order. */
  terminals: TerminalInfo[];
  /** Which terminal's xterm is visible (the rest stay mounted, hidden). */
  activeTerminalId: string | null;
}

export interface TerminalActions {
  /** Open a terminal for a connected cluster; no-op when none is connected. */
  openTerminal: (cid: Cid) => void;
  /** Close a terminal's tab (the component stops its session first). */
  closeTerminal: (id: string) => void;
  /** Focus a terminal's xterm. */
  setActiveTerminal: (id: string) => void;
}

export type AppState = { extensions: import("../lib/extensions").ExtensionCatalog } & NavigationState &
  NavigationActions &
  ConnectionSliceState &
  ConnectionActions &
  DataSliceState &
  DataActions &
  DetailSliceState &
  DetailActions &
  TerminalSliceState &
  TerminalActions &
  UpdateState &
  UpdateActions;
