import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  Copy,
  ExternalLink,
  GitBranch,
  RefreshCw,
  Rocket,
  RotateCcw,
  Square,
  X,
} from "lucide-react";
import { api } from "../api";
import { useModalFocusTrap } from "../hooks/useModalFocusTrap";
import type { ReleaseRuns } from "../hooks/useReleaseRuns";
import type { ReleasePreflight, ReleaseStepStatus, ToastItem } from "../types";

interface ReleaseModalProps {
  repoPath: string;
  repoName: string;
  runs: ReleaseRuns;
  onClose: () => void;
  onReleaseSucceeded?: (repoPath: string) => void;
  onToast?: (tone: ToastItem["tone"], title: string, detail?: string) => void;
}

const SEMVER_RE = /^(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*))*)?$/;

function normalizeVer(raw: string): string {
  return raw.trim().replace(/^[vV]/, "").trim();
}

function stepIcon(status: ReleaseStepStatus) {
  if (status === "running") return <RefreshCw size={11} className="spin" />;
  if (status === "done") return <Check size={11} />;
  if (status === "failed") return <X size={11} />;
  return <span className="release-step-dot" />;
}

export function ReleaseModal({
  repoPath,
  repoName,
  runs,
  onClose,
  onReleaseSucceeded,
  onToast,
}: ReleaseModalProps) {
  const job = runs.jobsByRepo[repoPath] ?? null;
  const hasJob = Boolean(job);

  const [preflight, setPreflight] = useState<ReleasePreflight | null>(null);
  const [preflightLoading, setPreflightLoading] = useState(false);
  const [preflightError, setPreflightError] = useState<string | null>(null);
  const [versionInput, setVersionInput] = useState("");
  const [noteInput, setNoteInput] = useState("");
  const [runLocalCheck, setRunLocalCheck] = useState(false);
  const [copiedError, setCopiedError] = useState(false);
  const [bootstrapping, setBootstrapping] = useState(false);
  const [submitting, setSubmitting] = useState(false);

  const modalRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const logRef = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const notifiedSuccessRef = useRef<string | null>(null);
  const copiedTimerRef = useRef<number | null>(null);
  const mountedRef = useRef(true);
  const activeRepoRef = useRef(repoPath);
  activeRepoRef.current = repoPath;

  useModalFocusTrap(modalRef, onClose);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    setVersionInput("");
    setNoteInput("");
    setRunLocalCheck(false);
    setPreflight(null);
    setPreflightError(null);
    setCopiedError(false);
    setBootstrapping(false);
    stick.current = true;
  }, [repoPath]);

  useEffect(() => {
    if (hasJob) return;
    let cancelled = false;
    setPreflightLoading(true);
    setPreflightError(null);
    api
      .releasePreflight(repoPath)
      .then((res) => {
        if (cancelled) return;
        setPreflight(res);
      })
      .catch((err) => {
        if (cancelled) return;
        setPreflightError(String(err));
      })
      .finally(() => {
        if (!cancelled) setPreflightLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [repoPath, hasJob]);

  useEffect(() => {
    if (!hasJob && !preflightLoading) {
      inputRef.current?.focus();
    }
  }, [hasJob, preflightLoading]);

  useLayoutEffect(() => {
    const el = logRef.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [job?.lines.length]);

  useEffect(() => {
    if (job && job.status === "done" && notifiedSuccessRef.current !== job.run_id) {
      notifiedSuccessRef.current = job.run_id;
      onReleaseSucceeded?.(repoPath);
    }
  }, [job, repoPath, onReleaseSucceeded]);

  const normalized = normalizeVer(versionInput);
  const duplicateTag = useMemo(() => {
    if (!preflight || !normalized) return false;
    const tag = `v${normalized}`;
    return preflight.existing_tags.some(
      (t) => t.toLowerCase() === tag.toLowerCase() || t.toLowerCase() === normalized.toLowerCase()
    );
  }, [preflight, normalized]);

  const validationError = useMemo(() => {
    if (!versionInput.trim()) return null;
    if (!SEMVER_RE.test(normalized)) {
      return "Use semver like 1.2.0 or 1.2.0-alpha.3";
    }
    if (duplicateTag) {
      return `Release v${normalized} already exists on GitHub.`;
    }
    return null;
  }, [versionInput, normalized, duplicateTag]);

  const canSubmit =
    !preflightLoading &&
    !preflightError &&
    !!preflight &&
    preflight.blockers.length === 0 &&
    !!normalized &&
    !validationError &&
    !submitting;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!canSubmit || !preflight) return;
    setSubmitting(true);
    try {
      await runs.start(repoPath, normalized, preflight.current_version, {
        note: noteInput,
        runLocalCheck,
      });
    } finally {
      setSubmitting(false);
    }
  };

  const handleRetryOrFix = async () => {
    if (!job || job.status !== "failed" || submitting) return;
    setSubmitting(true);
    try {
      const action = job.diagnosis?.fix_action;
      const preFix = action && action !== "retry" ? action : null;
      await runs.start(repoPath, job.new_version, job.old_version, {
        retrySameVersion: true,
        note: job.note ?? undefined,
        runLocalCheck: job.run_local_check,
        preFix,
      });
    } finally {
      if (mountedRef.current) setSubmitting(false);
    }
  };

  const handleBootstrap = async () => {
    if (bootstrapping || submitting) return;
    const targetRepo = repoPath;
    setBootstrapping(true);
    setPreflightError(null);
    try {
      await api.releaseBootstrap(targetRepo);
      if (!mountedRef.current || activeRepoRef.current !== targetRepo) return;
      const next = await api.releasePreflight(targetRepo);
      if (!mountedRef.current || activeRepoRef.current !== targetRepo) return;
      setPreflight(next);
    } catch (err) {
      if (!mountedRef.current || activeRepoRef.current !== targetRepo) return;
      setPreflightError(String(err));
    } finally {
      if (mountedRef.current && activeRepoRef.current === targetRepo) {
        setBootstrapping(false);
      }
    }
  };

  const handleCopyError = () => {
    if (!job) return;
    const text = [
      job.diagnosis?.location ? `Location: ${job.diagnosis.location}` : null,
      job.diagnosis?.summary ?? job.error,
      job.run_url ? `Run: ${job.run_url}` : null,
    ]
      .filter(Boolean)
      .join("\n");
    navigator.clipboard
      .writeText(text)
      .then(() => {
        if (!mountedRef.current) return;
        setCopiedError(true);
        if (copiedTimerRef.current !== null) {
          window.clearTimeout(copiedTimerRef.current);
        }
        copiedTimerRef.current = window.setTimeout(() => setCopiedError(false), 1800);
      })
      .catch(() => {
        onToast?.("warning", "Clipboard unavailable", text);
      });
  };

  const openExternal = (url: string) => {
    api.openUrl(url).catch((err) => {
      onToast?.("error", "Could not open URL", String(err));
    });
  };

  const mismatchedFiles = preflight?.version_files.filter((f) => !f.matches_primary) ?? [];

  return (
    <div className="release-modal-backdrop" onClick={onClose} role="presentation">
      <div
        ref={modalRef}
        className="release-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="release-modal-title"
        tabIndex={-1}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="release-modal-head">
          <div>
            <div className="page-eyebrow">GLORIA-GITHUB-RELEASE // ZERO-TOKEN RUNNER</div>
            <h2 id="release-modal-title" className="release-modal-title">
              <Rocket size={16} />
              <span>Release {repoName}</span>
            </h2>
          </div>
          <button
            type="button"
            className="icon-btn"
            onClick={onClose}
            aria-label="Close release modal"
            title={job?.status === "running" ? "Run in background" : "Close"}
          >
            <X size={15} />
          </button>
        </div>

        {!job ? (
          <form className="release-modal-body" onSubmit={(e) => void handleSubmit(e)}>
            {preflightLoading ? (
              <div className="empty-state" style={{ padding: "28px 0" }}>
                Checking manifests, git branch, and GitHub releases...
              </div>
            ) : preflightError ? (
              <div className="alert-strip warn selectable">
                <AlertTriangle size={14} />
                <span>{preflightError}</span>
              </div>
            ) : preflight ? (
              <>
                <div className="release-preflight-grid">
                  <div className="release-meta-card">
                    <span className="kpi-label">Current Version</span>
                    <span className="release-meta-value selectable">
                      {preflight.current_version ?? "none detected"}
                    </span>
                    <span className="release-meta-sub">
                      {preflight.version_files.length} manifest(s)
                      {mismatchedFiles.length > 0
                        ? ` · ${mismatchedFiles.length} mismatch`
                        : ""}
                    </span>
                  </div>

                  <div className="release-meta-card">
                    <span className="kpi-label">Last Release</span>
                    <span className="release-meta-value selectable">
                      {preflight.last_release ?? "none"}
                    </span>
                    <span className="release-meta-sub">GitHub Releases</span>
                  </div>

                  <div className="release-meta-card">
                    <span className="kpi-label">Git Branch</span>
                    <span className="release-meta-value">
                      <GitBranch size={12} /> {preflight.git_branch ?? "detached"}
                    </span>
                    <span className="release-meta-sub">
                      {preflight.dirty_files.length === 0
                        ? "Working tree clean"
                        : `${preflight.dirty_files.length} pending change(s)`}
                    </span>
                  </div>

                  <div className="release-meta-card">
                    <span className="kpi-label">Workflow</span>
                    <span className="release-meta-value">
                      {preflight.workflow_status === "ready"
                        ? "GloriaSetup Template"
                        : preflight.workflow_status === "custom"
                        ? "Custom release.yml"
                        : "Missing"}
                    </span>
                    <span className="release-meta-sub">
                      {preflight.has_gloria_toml
                        ? "gloria.toml check enabled"
                        : preflight.is_gloria_setup
                        ? "GloriaSetup repo"
                        : "No gloria.toml"}
                    </span>
                  </div>
                </div>

                {mismatchedFiles.length > 0 && (
                  <div className="alert-strip warn">
                    <AlertTriangle size={14} />
                    <span>
                      Version mismatch:{" "}
                      {mismatchedFiles.map((f) => `${f.path} (${f.version})`).join(", ")} — all
                      files will be synced to the new version.
                    </span>
                  </div>
                )}

                {preflight.dev_self_release && (
                  <div className="alert-strip warn">
                    <AlertTriangle size={14} />
                    <span>
                      Running in <code>tauri dev</code> mode: bumping Brain&apos;s own{" "}
                      <code>Cargo.toml</code> / <code>tauri.conf.json</code> will trigger{" "}
                      <code>tauri dev</code> to kill and restart the app mid-release. Use the built
                      app (<code>gloriaTools/run.bat</code>) to release Brain itself.
                    </span>
                  </div>
                )}

                {preflight.needs_bootstrap && (
                  <div className="alert-strip" style={{ justifyContent: "space-between", gap: 10 }}>
                    <span>
                      GloriaSetup will be configured automatically on release:{" "}
                      {preflight.bootstrap_plan.join(" · ")}
                    </span>
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => void handleBootstrap()}
                      disabled={bootstrapping || submitting || preflight.blockers.length > 0}
                    >
                      {bootstrapping ? "Setting up..." : "Set up now"}
                    </button>
                  </div>
                )}

                {preflight.blockers.length > 0 && (
                  <div className="alert-strip warn">
                    <AlertTriangle size={14} />
                    <span>{preflight.blockers.join(" ")}</span>
                  </div>
                )}

                <div className="release-form-row">
                  <div className="release-field-head">
                    <label htmlFor="release-version-input" className="run-label">
                      What should the new version be?
                    </label>
                    <button
                      type="button"
                      className="filter-pill"
                      onClick={() => setVersionInput(preflight.suggested_version)}
                      title="Use suggested next version"
                    >
                      Use {preflight.suggested_version}
                    </button>
                  </div>
                  <input
                    id="release-version-input"
                    ref={inputRef}
                    type="text"
                    className="input release-version-input"
                    placeholder={`e.g. ${preflight.suggested_version}`}
                    value={versionInput}
                    onChange={(e) => setVersionInput(e.target.value)}
                    disabled={preflight.blockers.length > 0 || submitting}
                    autoComplete="off"
                  />
                  {validationError && <div className="run-note warn">{validationError}</div>}
                </div>

                <div className="release-form-row">
                  <label htmlFor="release-note-input" className="run-label">
                    Release note (optional, used in commit message)
                  </label>
                  <input
                    id="release-note-input"
                    type="text"
                    className="input"
                    placeholder="e.g. Add native DNA release runner"
                    value={noteInput}
                    onChange={(e) => setNoteInput(e.target.value)}
                    disabled={preflight.blockers.length > 0 || submitting}
                    autoComplete="off"
                  />
                </div>

                {preflight.has_check_bat && (
                  <label className="release-checkbox">
                    <input
                      type="checkbox"
                      checked={runLocalCheck}
                      onChange={(e) => setRunLocalCheck(e.target.checked)}
                      disabled={preflight.blockers.length > 0 || submitting}
                    />
                    <span>
                      Run <code>gloriaTools/check.bat</code> locally before pushing (catches
                      build/test errors in seconds)
                    </span>
                  </label>
                )}
              </>
            ) : null}

            <div className="release-modal-foot">
              <span className="release-meta-sub">
                Bumps manifests, validates gloria.toml, commits &amp; pushes main, then watches CI.
              </span>
              <div style={{ display: "flex", gap: 8 }}>
                <button type="button" className="btn" onClick={onClose}>
                  Cancel
                </button>
                <button type="submit" className="btn btn-primary" disabled={!canSubmit}>
                  <Rocket size={13} />
                  <span>{submitting ? "Starting..." : "Release"}</span>
                </button>
              </div>
            </div>
          </form>
        ) : (
          <div className="release-modal-body">
            <div className="release-stepper" role="list" aria-label="Release pipeline">
              {job.steps.map((s) => (
                <div
                  key={s.id}
                  role="listitem"
                  className={`release-step-pill ${s.status}`}
                  title={s.detail ?? s.label}
                >
                  {stepIcon(s.status)}
                  <span>{s.label}</span>
                </div>
              ))}
            </div>

            {job.status === "done" && (
              <div className="release-success-banner">
                <div>
                  <strong>
                    {job.old_version ? `${job.old_version} → ${job.new_version}` : `v${job.new_version}`}
                  </strong>
                  <span className="release-meta-sub" style={{ marginLeft: 8 }}>
                    GitHub Release is live. Use Refresh in GloriaLauncher to see it sooner.
                  </span>
                </div>
                {job.assets.length > 0 && (
                  <div className="release-assets">
                    {job.assets.map((a) => (
                      <span key={a} className="mini-tag selectable">
                        {a}
                      </span>
                    ))}
                  </div>
                )}
              </div>
            )}

            {job.status === "failed" && (job.diagnosis || job.error) && (
              <div className="release-diagnosis-card">
                <div className="release-diagnosis-head">
                  <div style={{ display: "flex", alignItems: "center", gap: 6, minWidth: 0 }}>
                    <AlertTriangle size={14} />
                    <strong className="selectable">
                      {job.diagnosis?.summary ?? job.error}
                    </strong>
                  </div>
                  <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
                    {job.diagnosis?.location && (
                      <span className="mini-tag selectable">{job.diagnosis.location}</span>
                    )}
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={handleCopyError}
                      title="Copy failure summary"
                    >
                      {copiedError ? <Check size={11} /> : <Copy size={11} />}
                      <span>{copiedError ? "Copied" : "Copy"}</span>
                    </button>
                  </div>
                </div>
                {job.error && job.diagnosis?.summary && job.diagnosis.summary !== job.error && (
                  <div className="release-meta-sub selectable">{job.error}</div>
                )}
              </div>
            )}

            <div
              ref={logRef}
              className="run-log release-log selectable"
              onScroll={(e) => {
                const el = e.currentTarget;
                stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
              }}
              role="log"
              aria-live="polite"
            >
              {job.dropped > 0 && (
                <div className="run-line info">… {job.dropped} earlier lines hidden</div>
              )}
              {job.lines.map((l) => (
                <div key={l.id} className={`run-line ${l.stream}`}>
                  {l.text}
                </div>
              ))}
              {job.status === "running" && job.lines.length === 0 && (
                <div className="run-line info">Starting release v{job.new_version}…</div>
              )}
            </div>

            <div className="release-modal-foot">
              <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                {job.run_url && (
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => openExternal(job.run_url!)}
                  >
                    <ExternalLink size={12} />
                    <span>Actions Run</span>
                  </button>
                )}
                {job.release_url && (
                  <button
                    type="button"
                    className="btn btn-sm btn-primary"
                    onClick={() => openExternal(job.release_url!)}
                  >
                    <ExternalLink size={12} />
                    <span>GitHub Release</span>
                  </button>
                )}
              </div>

              <div style={{ display: "flex", gap: 8 }}>
                {job.status === "running" ? (
                  <>
                    <button type="button" className="btn" onClick={onClose}>
                      Run in Background
                    </button>
                    <button
                      type="button"
                      className="btn btn-danger"
                      onClick={() => void runs.cancel(repoPath)}
                    >
                      <Square size={12} />
                      <span>Stop</span>
                    </button>
                  </>
                ) : (
                  <>
                    <button
                      type="button"
                      className="btn"
                      onClick={() => runs.clear(repoPath)}
                    >
                      New Release
                    </button>
                    {job.status === "failed" && job.diagnosis?.fix_action && (
                      <button
                        type="button"
                        className="btn btn-primary"
                        disabled={submitting}
                        onClick={() => void handleRetryOrFix()}
                      >
                        <RotateCcw size={12} />
                        <span>
                          {submitting
                            ? "Starting..."
                            : job.diagnosis.fix_label ?? `Retry v${job.new_version}`}
                        </span>
                      </button>
                    )}
                    <button
                      type="button"
                      className={
                        job.status === "failed" && job.diagnosis?.fix_action
                          ? "btn"
                          : "btn btn-primary"
                      }
                      onClick={onClose}
                    >
                      Close
                    </button>
                  </>
                )}
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
