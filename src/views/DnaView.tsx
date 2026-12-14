import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  CheckSquare,
  Dna,
  Eye,
  FolderOpen,
  RefreshCw,
  Search,
  Square,
  Wrench,
} from "lucide-react";
import { api } from "../api";
import { HoverTip } from "../components/HoverTip";
import type {
  DnaApplyResult,
  DnaProjectInspect,
  DnaProjectStatus,
  DnaProjectSummary,
  DnaToolStatus,
  ToastItem,
} from "../types";

const DNA_STATUS_HELP: Record<DnaProjectStatus, string> = {
  READY: "All expected gloriaTools/*.bat scripts exist and match Brain's latest templates.",
  OUTDATED: "One or more gloriaTools/*.bat scripts differ from Brain's latest templates.",
  PARTIAL: "Some gloriaTools/*.bat scripts exist, but others are missing.",
  MISSING: "No gloriaTools/ scripts have been generated for this repo yet.",
};

const TOOL_STATUS_HELP: Record<DnaToolStatus, string> = {
  IN_SYNC: "Script on disk matches Brain's generated template.",
  OUTDATED: "Script on disk differs from Brain's updated template.",
  MODIFIED: "Managed script has local modifications on disk — review before overwriting.",
  NEW: "Script does not exist yet and will be created.",
  CUSTOM: "Custom script not managed by Brain — preserved and never overwritten.",
};

export interface DnaCreateOutcome {
  result: DnaApplyResult;
  inspect: DnaProjectInspect | null;
}

interface DnaViewProps {
  projects: DnaProjectSummary[];
  loading: boolean;
  onRescan: () => void;
  onCreateTools: (repoPath: string, toolNames?: string[]) => Promise<DnaCreateOutcome | null>;
  onCreateMissing: (repoPaths: string[]) => Promise<void>;
  onOpenFolder: (path: string) => void;
  onToast: (tone: ToastItem["tone"], title: string, detail?: string) => void;
}

type Filter = "all" | "MISSING" | "OUTDATED" | "READY";

const statusTone = (status: DnaProjectStatus) =>
  status === "READY"
    ? "ok"
    : status === "OUTDATED" || status === "PARTIAL"
    ? "warn"
    : status === "MISSING"
    ? "drift"
    : "muted";

const toolTone = (status: DnaToolStatus) =>
  status === "IN_SYNC"
    ? "ok"
    : status === "OUTDATED" || status === "MODIFIED"
    ? "warn"
    : status === "NEW"
    ? "drift"
    : "muted";

export function DnaView({
  projects,
  loading,
  onRescan,
  onCreateTools,
  onCreateMissing,
  onOpenFolder,
  onToast,
}: DnaViewProps) {
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [busyRepos, setBusyRepos] = useState<Set<string>>(new Set());
  const [batchBusy, setBatchBusy] = useState(false);

  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [inspectData, setInspectData] = useState<DnaProjectInspect | null>(null);
  const [inspectLoading, setInspectLoading] = useState(false);
  const [activeToolName, setActiveToolName] = useState<string | null>(null);
  const [checkedTools, setCheckedTools] = useState<Set<string>>(new Set());

  useEffect(() => {
    if (!selectedPath && projects.length > 0) {
      setSelectedPath(projects[0].repo_path);
    }
  }, [projects, selectedPath]);

  const selectedPathRef = useRef<string | null>(selectedPath);
  selectedPathRef.current = selectedPath;
  const inspectSeqRef = useRef(0);

  const applyInspectData = useCallback((data: DnaProjectInspect) => {
    setInspectData(data);
    const selectable = data.tools.filter((t) => t.status !== "CUSTOM").map((t) => t.file_name);
    setCheckedTools(new Set(selectable));
    setActiveToolName((prev) =>
      prev && data.tools.some((t) => t.file_name === prev)
        ? prev
        : data.tools[0]?.file_name ?? null
    );
  }, []);

  const loadInspect = useCallback(
    async (repoPath: string) => {
      const seq = ++inspectSeqRef.current;
      setInspectLoading(true);
      try {
        const data = await api.dnaInspectRepo(repoPath);
        if (seq !== inspectSeqRef.current) return;
        applyInspectData(data);
      } catch (err) {
        if (seq !== inspectSeqRef.current) return;
        setInspectData(null);
        onToast("error", "Could not inspect repository", String(err));
      } finally {
        if (seq === inspectSeqRef.current) {
          setInspectLoading(false);
        }
      }
    },
    [applyInspectData, onToast]
  );

  useEffect(() => {
    if (selectedPath) {
      void loadInspect(selectedPath);
    } else {
      setInspectData(null);
    }
  }, [selectedPath, loadInspect]);

  const counts = useMemo(() => {
    const c = { MISSING: 0, OUTDATED: 0, READY: 0 };
    for (const p of projects) {
      if (p.status === "MISSING") c.MISSING++;
      else if (p.status === "READY") c.READY++;
      else c.OUTDATED++;
    }
    return c;
  }, [projects]);

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return projects.filter((p) => {
      if (filter === "MISSING" && p.status !== "MISSING") return false;
      if (filter === "READY" && p.status !== "READY") return false;
      if (filter === "OUTDATED" && (p.status === "MISSING" || p.status === "READY")) {
        return false;
      }
      if (
        q &&
        !p.repo.toLowerCase().includes(q) &&
        !p.repo_path.toLowerCase().includes(q) &&
        !p.stacks.some((s) => s.toLowerCase().includes(q))
      ) {
        return false;
      }
      return true;
    });
  }, [projects, filter, query]);

  const pendingPaths = useMemo(
    () => projects.filter((p) => p.status !== "READY").map((p) => p.repo_path),
    [projects]
  );

  const batchButtonLabel = useMemo(() => {
    if (batchBusy) return "Syncing...";
    if (pendingPaths.length === 0) return "Create all (0)";
    if (counts.MISSING === pendingPaths.length) return `Create all (${pendingPaths.length})`;
    if (counts.MISSING === 0) return `Update all (${pendingPaths.length})`;
    return `Create & Update all (${pendingPaths.length})`;
  }, [batchBusy, pendingPaths.length, counts.MISSING]);

  const handleRunCreate = async (repoPath: string, toolNames?: string[]) => {
    setBusyRepos((s) => new Set(s).add(repoPath));
    try {
      const outcome = await onCreateTools(repoPath, toolNames);
      if (outcome?.result.ok && selectedPathRef.current === repoPath) {
        if (outcome.inspect) {
          inspectSeqRef.current++;
          setInspectLoading(false);
          applyInspectData(outcome.inspect);
        } else {
          await loadInspect(repoPath);
        }
      }
    } finally {
      setBusyRepos((s) => {
        const next = new Set(s);
        next.delete(repoPath);
        return next;
      });
    }
  };

  const handleSyncAllPending = async () => {
    if (pendingPaths.length === 0) return;
    setBatchBusy(true);
    try {
      await onCreateMissing(pendingPaths);
      if (selectedPathRef.current) {
        await loadInspect(selectedPathRef.current);
      }
    } finally {
      setBatchBusy(false);
    }
  };

  const toggleToolCheck = (fileName: string) => {
    setCheckedTools((prev) => {
      const next = new Set(prev);
      if (next.has(fileName)) next.delete(fileName);
      else next.add(fileName);
      return next;
    });
  };

  const activeTool =
    inspectData?.tools.find((t) => t.file_name === activeToolName) ??
    inspectData?.tools[0] ??
    null;

  return (
    <div style={{ display: "flex", flexDirection: "column", height: "100%", minHeight: 0 }}>
      <div className="view-header-bar">
        <div>
          <div className="page-eyebrow">PROJECT SCAFFOLD // GLORIATOOLS</div>
          <h1 className="page-title" style={{ fontSize: 16 }}>
            DNA
          </h1>
          <p className="page-subtitle">
            Analyze every repository's stack, ports, and manifests, then generate tailored{" "}
            <code>gloriaTools/*.bat</code> scripts in one click.
          </p>
        </div>
        <div style={{ display: "flex", gap: 8 }}>
          <button type="button" className="btn" onClick={onRescan} disabled={loading || batchBusy}>
            <RefreshCw size={14} className={loading ? "spin" : ""} />
            <span>Rescan</span>
          </button>
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => void handleSyncAllPending()}
            disabled={pendingPaths.length === 0 || batchBusy}
            title="Create or update gloriaTools/ for every project that is missing or outdated (custom scripts are preserved)"
          >
            <Dna size={14} className={batchBusy ? "spin" : ""} />
            <span>{batchButtonLabel}</span>
          </button>
        </div>
      </div>

      <div className="view-split">
        <div className="dna-projects-pane">
          <div className="toolbar" style={{ marginBottom: 10 }}>
            <div className="toolbar-left">
              <div className="search-wrap">
                <Search size={14} />
                <input
                  type="text"
                  className="input search-input"
                  placeholder="Filter projects or stacks..."
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  aria-label="Filter projects"
                />
              </div>
            </div>
          </div>

          <div className="pill-group" role="group" aria-label="DNA status filter" style={{ marginBottom: 10 }}>
            {(
              [
                ["all", `All (${projects.length})`],
                ["MISSING", `Missing (${counts.MISSING})`],
                ["OUTDATED", `Needs Update (${counts.OUTDATED})`],
                ["READY", `Ready (${counts.READY})`],
              ] as const
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                aria-pressed={filter === id}
                className={`filter-pill ${filter === id ? "active" : ""}`}
                onClick={() => setFilter(id)}
              >
                {label}
              </button>
            ))}
          </div>

          {visible.length === 0 ? (
            <div className="empty-state">No repositories match.</div>
          ) : (
            <div className="dna-project-list">
              {visible.map((p) => {
                const busy = busyRepos.has(p.repo_path);
                const isSelected = selectedPath === p.repo_path;
                const actionLabel =
                  p.status === "MISSING"
                    ? "Create tools"
                    : p.status === "READY"
                    ? "Sync tools"
                    : "Update tools";
                return (
                  <div
                    key={p.repo_path}
                    className={`dna-project-row ${isSelected ? "selected" : ""}`}
                  >
                    <div
                      className="dna-row-info"
                      onClick={() => setSelectedPath(p.repo_path)}
                    >
                      <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                        <button
                          type="button"
                          className="dna-row-title-btn"
                          aria-pressed={isSelected}
                          onClick={(e) => {
                            e.stopPropagation();
                            setSelectedPath(p.repo_path);
                          }}
                        >
                          {p.repo}
                        </button>
                        <HoverTip text={DNA_STATUS_HELP[p.status]}>
                          <span className={`status-badge ${statusTone(p.status)}`}>{p.status}</span>
                        </HoverTip>
                        <span className="mini-tag">
                          {p.existing_count}/{p.expected_count} tools
                        </span>
                        {p.default_port && <span className="mini-tag">:{p.default_port}</span>}
                      </div>
                      <div
                        className="repo-path selectable"
                        title={p.repo_path}
                        onClick={(e) => e.stopPropagation()}
                      >
                        {p.repo_path}
                      </div>
                      <div className="dna-stack-row">
                        {p.stacks.map((s) => (
                          <span key={s} className="dna-stack-pill">
                            {s}
                          </span>
                        ))}
                      </div>
                    </div>

                    <div className="dna-row-actions">
                      <button
                        type="button"
                        className={`btn btn-sm ${p.status !== "READY" ? "btn-primary" : ""}`}
                        onClick={() => void handleRunCreate(p.repo_path)}
                        disabled={busy || batchBusy}
                        title="Analyze stack and write tailored gloriaTools/*.bat scripts"
                      >
                        <Wrench size={12} className={busy ? "spin" : ""} />
                        <span>{busy ? "Creating..." : actionLabel}</span>
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => setSelectedPath(p.repo_path)}
                        title="Inspect detected stack and preview scripts"
                        aria-label={`Inspect ${p.repo}`}
                      >
                        <Eye size={12} />
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => onOpenFolder(p.repo_path)}
                        aria-label={`Open ${p.repo} in Explorer`}
                      >
                        <FolderOpen size={12} />
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        <div className="editor-pane dna-inspect-pane">
          {!inspectData ? (
            <div className="empty-state">
              {inspectLoading ? "Analyzing repository..." : "Select a project to inspect its DNA."}
            </div>
          ) : (
            <>
              <div className="editor-header">
                <div style={{ minWidth: 0 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                    <span style={{ fontFamily: "var(--font-mono)", fontWeight: 700 }}>
                      {inspectData.summary.repo}
                    </span>
                    <span className={`status-badge ${statusTone(inspectData.summary.status)}`}>
                      {inspectData.summary.status}
                    </span>
                  </div>
                  <div className="cli-path selectable">
                    Stacks: {inspectData.summary.stacks.join(", ")}
                    {inspectData.summary.default_port ? ` · Port ${inspectData.summary.default_port}` : ""}
                    {inspectData.summary.main_exe ? ` · ${inspectData.summary.main_exe}` : ""}
                  </div>
                </div>
                <button
                  type="button"
                  className="btn btn-sm btn-primary"
                  disabled={checkedTools.size === 0 || busyRepos.has(inspectData.summary.repo_path)}
                  onClick={() =>
                    void handleRunCreate(inspectData.summary.repo_path, [...checkedTools])
                  }
                >
                  <Wrench size={12} />
                  <span>Create selected ({checkedTools.size})</span>
                </button>
              </div>

              <div className="dna-tool-tabs">
                {inspectData.tools.map((t) => {
                  const isActive = activeTool?.file_name === t.file_name;
                  const isCustom = t.status === "CUSTOM";
                  const checked = checkedTools.has(t.file_name);
                  return (
                    <div
                      key={t.file_name}
                      className={`dna-tool-chip ${isActive ? "active" : ""}`}
                    >
                      {!isCustom && (
                        <button
                          type="button"
                          className="dna-check-btn"
                          onClick={() => toggleToolCheck(t.file_name)}
                          aria-label={`Toggle ${t.file_name}`}
                          aria-pressed={checked}
                        >
                          {checked ? <CheckSquare size={13} /> : <Square size={13} />}
                        </button>
                      )}
                      <button
                        type="button"
                        className="dna-chip-select-btn"
                        aria-pressed={isActive}
                        onClick={() => setActiveToolName(t.file_name)}
                      >
                        <span style={{ fontFamily: "var(--font-mono)", fontSize: 12 }}>
                          {t.file_name}
                        </span>
                        <HoverTip text={TOOL_STATUS_HELP[t.status]}>
                          <span
                            className={`status-badge ${toolTone(t.status)}`}
                            style={{ fontSize: 9.5, padding: "1px 5px" }}
                          >
                            {t.status}
                          </span>
                        </HoverTip>
                      </button>
                    </div>
                  );
                })}
              </div>

              {activeTool && (
                <>
                  <div className="dna-tool-desc">
                    <span>{activeTool.description}</span>
                    {activeTool.status === "CUSTOM" && (
                      <span className="mini-tag">Preserved (never overwritten)</span>
                    )}
                    {activeTool.status === "MODIFIED" && (
                      <span className="mini-tag drift-file">Locally modified on disk</span>
                    )}
                  </div>
                  <div className="dna-code-preview selectable">
                    <pre>{activeTool.content}</pre>
                  </div>
                </>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
