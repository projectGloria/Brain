import { useMemo, useState } from "react";
import {
  FolderOpen,
  GitBranch,
  RefreshCw,
  Search,
  Sparkles,
  CheckCircle2,
  AlertTriangle,
  FileWarning,
  XCircle,
  Copy,
  Play,
  FilePlus2,
} from "lucide-react";
import { HoverTip } from "../components/HoverTip";
import type { GitignoreApplyResult, RepoStatus, RepoSyncStatus, ToastItem } from "../types";

const INIT_COMMAND = "/gloria-init-brain";

const STATUS_EXPLANATIONS: Record<string, string> = {
  "UP TO DATE":
    "AGENTS.md carries the current master brain-sync hash, stays within 120 lines, and matches your local rules.",
  "BRAIN DRIFT":
    "Your master rules in ~/.brain changed since AGENTS.md was last synced. Click Sync (or run `brain sync` in the repo): Brain recompiles Personal Rules and Playbooks and rewrites the marker, no AI needed.",
  "REPO DRIFT":
    "This repo's manifests or workflows changed since the last accepted sync, so the repo-specific parts of AGENTS.md may be stale. Re-run /gloria-init-brain; it ends with `brain sync --accept-repo`.",
  "OVER BUDGET":
    "AGENTS.md exceeds the 120-line budget (aim for about 60). Trim it or re-run /gloria-init-brain so agents load rules reliably.",
  "NO MARKER":
    "AGENTS.md exists but is missing its <!-- brain-sync: ... --> fingerprint. Run /gloria-init-brain to add it.",
  "NO AGENTS.MD":
    "This repository does not have an AGENTS.md file yet. Run /gloria-init-brain if you want Brain rules active here.",
  ERROR: "Brain could not inspect this repository path. Check that the folder exists on disk.",
};

interface DashboardViewProps {
  repos: RepoStatus[];
  loading: boolean;
  syncingRepos: Set<string>;
  syncingAll: boolean;
  /** True once templates/gitignore exists, so "Add .gitignore" can work. */
  gitignoreReady: boolean;
  onRescan: () => void;
  onRecheck: (repoPath: string) => void;
  onSyncRepo: (repoPath: string) => void;
  onSyncAllDrifted: (repoPaths: string[]) => void;
  onAddGitignore: (repoPath: string) => Promise<GitignoreApplyResult[]>;
  onOpenFolder: (path: string) => void;
  /** Opens Agent Runs with this repo and gloria-init-brain preselected. */
  onRunInit: (repoPath: string) => void;
  onToast: (tone: ToastItem["tone"], title: string, detail?: string) => void;
}

type StatusFilter = "all" | "drifted" | "ok" | "missing";

function badgeClass(status: RepoSyncStatus): string {
  if (status === "UP TO DATE") return "ok";
  if (status === "BRAIN DRIFT") return "drift";
  if (status === "REPO DRIFT") return "warn";
  if (status === "OVER BUDGET" || status === "ERROR") return "error";
  return "muted";
}

function StatusIcon({ status }: { status: RepoSyncStatus }) {
  if (status === "UP TO DATE") return <CheckCircle2 size={12} />;
  if (status === "OVER BUDGET" || status === "ERROR") return <XCircle size={12} />;
  if (status === "NO AGENTS.MD" || status === "NO MARKER") return <FileWarning size={12} />;
  return <AlertTriangle size={12} />;
}

export function DashboardView({
  repos,
  loading,
  syncingRepos,
  syncingAll,
  gitignoreReady,
  onRescan,
  onRecheck,
  onSyncRepo,
  onSyncAllDrifted,
  onAddGitignore,
  onOpenFolder,
  onRunInit,
  onToast,
}: DashboardViewProps) {
  const [addingGitignore, setAddingGitignore] = useState<Set<string>>(new Set());

  const copyInitCommand = async () => {
    try {
      await navigator.clipboard.writeText(INIT_COMMAND);
      onToast("info", `Copied ${INIT_COMMAND}`, "Paste it into your coding agent inside that repo.");
    } catch {
      onToast("warning", "Clipboard unavailable", INIT_COMMAND);
    }
  };
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<StatusFilter>("all");

  const stats = useMemo(() => {
    let upToDate = 0;
    let brainDrift = 0;
    let repoDrift = 0;
    let attention = 0;
    let missing = 0;
    for (const r of repos) {
      if (r.status === "UP TO DATE") upToDate++;
      else if (r.status === "NO AGENTS.MD") missing++;
      else {
        attention++;
        if (r.status === "BRAIN DRIFT") brainDrift++;
        else if (r.status === "REPO DRIFT") repoDrift++;
      }
    }
    return { total: repos.length, upToDate, brainDrift, repoDrift, attention, missing };
  }, [repos]);

  // Repos a deterministic sync fixes: an out-of-date .brain/ copy, or BRAIN DRIFT
  // (sync recompiles the Brain-owned AGENTS.md sections). NO MARKER and REPO DRIFT
  // need /gloria-init-brain, so they are not counted here.
  const syncablePaths = useMemo(
    () =>
      repos
        .filter(
          (r) =>
            r.status !== "NO AGENTS.MD" &&
            r.status !== "ERROR" &&
            r.is_git_repo &&
            !r.is_brain_repo &&
            (!r.project_brain_in_sync || r.status === "BRAIN DRIFT")
        )
        .map((r) => r.repo_path),
    [repos]
  );

  const filteredRepos = useMemo(() => {
    const q = query.trim().toLowerCase();
    return repos.filter((r) => {
      if (q) {
        const matchName = r.repo.toLowerCase().includes(q);
        const matchPath = r.repo_path.toLowerCase().includes(q);
        if (!matchName && !matchPath) return false;
      }
      if (filter === "ok") return r.status === "UP TO DATE";
      if (filter === "missing") return r.status === "NO AGENTS.MD";
      if (filter === "drifted") {
        return r.status !== "UP TO DATE" && r.status !== "NO AGENTS.MD";
      }
      return true;
    });
  }, [repos, query, filter]);

  return (
    <div className="view-scroll">
      <div className="page-header">
        <div>
          <div className="page-eyebrow">NEURAL MATRIX // DRIFT TELEMETRY</div>
          <h1 className="page-title">Repository Drift Monitor</h1>
          <p className="page-subtitle">
            Track SHA-256 brain fingerprints, 120-line AGENTS.md budgets, and
            manifest drift across workspaces.
          </p>
        </div>

        <div style={{ display: "flex", gap: 8 }}>
          <button
            type="button"
            className="btn"
            onClick={onRescan}
            disabled={loading}
          >
            <RefreshCw size={14} className={loading ? "spin" : ""} />
            <span>Rescan</span>
          </button>

          <button
            type="button"
            className="btn btn-primary"
            onClick={() => onSyncAllDrifted(syncablePaths)}
            disabled={syncingAll || syncablePaths.length === 0}
            title="Mirror ~/.brain/*.md and recompile the Brain sections of AGENTS.md in every repo that is out of date"
          >
            <Sparkles size={14} className={syncingAll ? "spin" : ""} />
            <span>
              {syncingAll
                ? "Syncing..."
                : `Sync all (${syncablePaths.length})`}
            </span>
          </button>
        </div>
      </div>

      <div className="kpi-grid">
        <div className="kpi-card">
          <span className="kpi-label">Total Repos</span>
          <span className="kpi-value">{stats.total}</span>
        </div>
        <HoverTip block text="Repos whose AGENTS.md and .brain/ match the current master fingerprint.">
          <div className="kpi-card">
            <span className="kpi-label">Up to Date</span>
            <span className="kpi-value green">{stats.upToDate}</span>
          </div>
        </HoverTip>
        <HoverTip block text={STATUS_EXPLANATIONS["BRAIN DRIFT"]}>
          <div className="kpi-card">
            <span className="kpi-label">Brain Drift</span>
            <span className="kpi-value accent">{stats.brainDrift}</span>
          </div>
        </HoverTip>
        <HoverTip block text={STATUS_EXPLANATIONS["REPO DRIFT"]}>
          <div className="kpi-card">
            <span className="kpi-label">Repo Drift</span>
            <span className="kpi-value amber">{stats.repoDrift}</span>
          </div>
        </HoverTip>
        <HoverTip block text="Every repo that is not up to date, excluding repos without AGENTS.md.">
          <div className="kpi-card">
            <span className="kpi-label">Needs Attention</span>
            <span className="kpi-value red">{stats.attention}</span>
          </div>
        </HoverTip>
      </div>

      <div className="toolbar">
        <div className="toolbar-left">
          <div className="search-wrap">
            <Search size={14} />
            <input
              type="text"
              className="input search-input"
              placeholder="Filter repositories..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              aria-label="Filter repositories"
            />
          </div>

          <div className="pill-group" role="group" aria-label="Status filter">
            {(
              [
                ["all", "All"],
                ["drifted", "Needs Attention"],
                ["ok", "Up to Date"],
                ["missing", `No AGENTS.md (${stats.missing})`],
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
        </div>

        <span style={{ fontSize: 12, color: "var(--text-muted)" }}>
          Showing {filteredRepos.length} of {repos.length}
        </span>
      </div>

      {filteredRepos.length === 0 ? (
        <div className="empty-state">
          <p style={{ margin: 0, fontWeight: 600, color: "var(--text-secondary)" }}>
            No matching repositories found
          </p>
          <p style={{ margin: "6px 0 0", fontSize: 12 }}>
            Adjust your filter or add scan roots in Settings.
          </p>
        </div>
      ) : (
        <div className="repo-list">
          {filteredRepos.map((repo, idx) => {
            const pct =
              repo.lines_count !== null
                ? Math.min(100, Math.round((repo.lines_count / 120) * 100))
                : 0;
            const budgetTone =
              repo.lines_count === null
                ? ""
                : repo.lines_count > 120
                ? "over"
                : repo.lines_count >= 100
                ? "warn"
                : "";
            const markerMismatch =
              repo.sync_marker !== "-" &&
              repo.sync_marker !== "none" &&
              repo.sync_marker !== repo.expected;
            const isSyncing = syncingRepos.has(repo.repo_path);
            const needsInit = repo.status === "REPO DRIFT" || repo.status === "NO MARKER";
            const canSync =
              repo.status !== "NO AGENTS.MD" && repo.status !== "ERROR" && !repo.is_brain_repo;
            const gi = repo.gitignore_status;
            const isAddingGi = addingGitignore.has(repo.repo_path);
            const tone = badgeClass(repo.status);

            return (
              <div
                key={repo.repo_path}
                className={`repo-card status-${tone}`}
                style={{ animationDelay: `${Math.min(idx * 25, 220)}ms` }}
              >
                <div className="repo-identity">
                  <div className="repo-name-row">
                    <span className="repo-name">{repo.repo}</span>
                    {repo.is_brain_repo && (
                      <HoverTip text="Canonical source repository for your master Brain rules and skills.">
                        <span className="mini-tag accent">MASTER REPO</span>
                      </HoverTip>
                    )}
                    {repo.is_git_repo && (
                      <HoverTip text="Git repository detected (.git directory present).">
                        <span className="mini-tag">
                          <GitBranch
                            size={10}
                            style={{ verticalAlign: "middle", marginRight: 3 }}
                          />
                          git
                        </span>
                      </HoverTip>
                    )}
                    {repo.has_project_brain && (
                      <HoverTip text="Local .brain/ playbook folder mirrored from ~/.brain.">
                        <span className="mini-tag">.brain/</span>
                      </HoverTip>
                    )}
                    {repo.has_claude_md && (
                      <HoverTip text="Contains a CLAUDE.md instruction file for Claude Code.">
                        <span className="mini-tag">CLAUDE.md</span>
                      </HoverTip>
                    )}
                    {repo.is_git_repo && (gi === "MISSING" || gi === "DIFFERS") && (
                      <HoverTip
                        text={
                          gi === "MISSING"
                            ? "No .gitignore in this repo. Click + .gitignore to write the shared draft."
                            : ".gitignore differs from your shared template in Brain."
                        }
                      >
                        <span className="mini-tag drift-file">
                          .gitignore {gi === "MISSING" ? "missing" : "differs"}
                        </span>
                      </HoverTip>
                    )}
                  </div>

                  <div className="repo-path selectable" title={repo.repo_path}>
                    {repo.repo_path}
                  </div>

                  {needsInit && (
                    <div className="init-hint">
                      <span>
                        AGENTS.md is stale. Run <code>{INIT_COMMAND}</code> in this repo.
                      </span>
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={copyInitCommand}
                        aria-label={`Copy ${INIT_COMMAND}`}
                        title={`Copy ${INIT_COMMAND}`}
                      >
                        <Copy size={11} />
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm btn-primary"
                        onClick={() => onRunInit(repo.repo_path)}
                        title="Run it from Agent Runs, with a model and effort you pick"
                      >
                        <Play size={11} />
                        <span>Run</span>
                      </button>
                    </div>
                  )}

                  {(repo.drifted_files.length > 0 ||
                    repo.local_playbooks.length > 0) && (
                    <div className="repo-meta-tags">
                      {repo.drifted_files.map((df) => (
                        <span key={df} className="mini-tag drift-file">
                          changed: {df}
                        </span>
                      ))}
                      {repo.local_playbooks.map((lp) => (
                        <span key={lp} className="mini-tag accent">
                          {lp}
                        </span>
                      ))}
                    </div>
                  )}
                </div>

                <div className="repo-status-col">
                  <HoverTip text={STATUS_EXPLANATIONS[repo.status] ?? repo.message}>
                    <span className={`status-badge ${badgeClass(repo.status)}`}>
                      <StatusIcon status={repo.status} />
                      <span>{repo.status}</span>
                    </span>
                  </HoverTip>
                  <span className="repo-status-msg" title={repo.message}>
                    {repo.message}
                  </span>
                </div>

                <div className="repo-metrics-col">
                  <div className="budget-col">
                    <div className="budget-top">
                      <span>AGENTS.md</span>
                      <span>{repo.lines_display}</span>
                    </div>
                    <div className="budget-bar">
                      <div
                        className={`budget-fill ${budgetTone}`}
                        style={{ width: `${pct}%` }}
                      />
                    </div>
                  </div>

                  <div className="hash-col">
                    <div className="hash-row">
                      <span>Marker</span>
                      <code className={`selectable ${markerMismatch ? "mismatch" : ""}`}>
                        {repo.sync_marker}
                      </code>
                    </div>
                    <div className="hash-row">
                      <span>Expected</span>
                      <code className="selectable">{repo.expected}</code>
                    </div>
                  </div>
                </div>

                <div className="repo-actions">
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => onSyncRepo(repo.repo_path)}
                    disabled={isSyncing || syncingAll || !canSync}
                    title="Mirror ~/.brain/*.md into .brain/, recompile Personal Rules and Playbooks in AGENTS.md, rewrite the marker (same as brain sync)"
                  >
                    <RefreshCw size={12} className={isSyncing ? "spin" : ""} />
                    <span>Sync</span>
                  </button>
                  {repo.is_git_repo && gi === "MISSING" && (
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => {
                        const path = repo.repo_path;
                        setAddingGitignore((s) => new Set(s).add(path));
                        void onAddGitignore(path).finally(() =>
                          setAddingGitignore((s) => {
                            const next = new Set(s);
                            next.delete(path);
                            return next;
                          })
                        );
                      }}
                      disabled={!gitignoreReady || isAddingGi}
                      title={
                        gitignoreReady
                          ? "Write the shared .gitignore draft into this repo"
                          : "Save a draft in the .gitignore tab first"
                      }
                    >
                      <FilePlus2 size={12} className={isAddingGi ? "spin" : ""} />
                      <span>.gitignore</span>
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => onRecheck(repo.repo_path)}
                    title="Re-run drift check"
                  >
                    Recheck
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => onOpenFolder(repo.repo_path)}
                    title="Open folder in Explorer"
                    aria-label={`Open ${repo.repo} in Explorer`}
                  >
                    <FolderOpen size={13} />
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
