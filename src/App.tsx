import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "./api";
import { CyberspaceBg } from "./components/CyberspaceBg";
import { QueriesModal, type BackgroundQuery } from "./components/QueriesModal";
import { ReleaseModal } from "./components/ReleaseModal";
import { Sidebar } from "./components/Sidebar";
import { SplashScreen } from "./components/SplashScreen";
import { TitleBar } from "./components/TitleBar";
import { ToastHost } from "./components/ToastHost";
import { useAgentRuns } from "./hooks/useAgentRuns";
import { useReleaseRuns } from "./hooks/useReleaseRuns";
import { confirmDiscard } from "./hooks/useUnsavedGuard";
import type {
  AgentRunPreset,
  AppConfig,
  AppStateSnapshot,
  CliActionResult,
  CliInfo,
  CliLatest,
  DnaApplyResult,
  DnaProjectInspect,
  DnaProjectSummary,
  GitignoreApplyResult,
  GitignoreTemplate,
  NavTab,
  RepoStatus,
  RuleSummary,
  SkillEntry,
  ToastItem,
} from "./types";
import { repoName } from "./utils";
import { AgentRunsView } from "./views/AgentRunsView";
import { CliManagerView, cliState, type CliJobKind } from "./views/CliManagerView";
import { DashboardView } from "./views/DashboardView";
import { DnaView } from "./views/DnaView";
import { EvolveView } from "./views/EvolveView";
import { GitignoreView } from "./views/GitignoreView";
import { RuleEditorView } from "./views/RuleEditorView";
import { SettingsView } from "./views/SettingsView";
import { SkillManagerView } from "./views/SkillManagerView";

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

export function App() {
  const [showSplash, setShowSplash] = useState(true);
  const [activeTab, setActiveTab] = useState<NavTab>("dashboard");
  const [appState, setAppState] = useState<AppStateSnapshot | null>(null);
  const [stateError, setStateError] = useState<string | null>(null);
  const [repos, setRepos] = useState<RepoStatus[]>([]);
  const [rules, setRules] = useState<RuleSummary[]>([]);
  const [skills, setSkills] = useState<SkillEntry[]>([]);
  const [selectedRuleName, setSelectedRuleName] = useState<string | null>(null);

  const [clis, setClis] = useState<CliInfo[]>([]);
  const [cliLatest, setCliLatest] = useState<Record<string, CliLatest>>({});
  const [loadingClis, setLoadingClis] = useState(false);
  const [checkingLatest, setCheckingLatest] = useState(false);
  const [cliBusy, setCliBusy] = useState<Record<string, CliJobKind | undefined>>({});
  const [cliLogs, setCliLogs] = useState<Record<string, CliActionResult>>({});

  const [gitignoreTemplate, setGitignoreTemplate] = useState<GitignoreTemplate | null>(null);
  const [gitignoreError, setGitignoreError] = useState<string | null>(null);
  const [dnaProjects, setDnaProjects] = useState<DnaProjectSummary[]>([]);
  const [loadingDna, setLoadingDna] = useState(false);

  const [scanningRepos, setScanningRepos] = useState(false);
  const [syncingRepos, setSyncingRepos] = useState<Set<string>>(new Set());
  const [syncingAll, setSyncingAll] = useState(false);
  const [installing, setInstalling] = useState(false);

  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastIdRef = useRef(1);
  const toastTimersRef = useRef<Map<number, number>>(new Map());

  useEffect(() => {
    const timers = toastTimersRef.current;
    return () => {
      timers.forEach((timerId) => window.clearTimeout(timerId));
      timers.clear();
    };
  }, []);

  const pushToast = useCallback(
    (tone: ToastItem["tone"], title: string, detail?: string) => {
      const id = toastIdRef.current++;
      setToasts((prev) => [...prev.slice(-3), { id, tone, title, detail }]);
      // Errors stay until dismissed so they can be read and copied.
      if (tone !== "error") {
        const timerId = window.setTimeout(() => {
          toastTimersRef.current.delete(id);
          setToasts((prev) => prev.filter((t) => t.id !== id));
        }, 4200);
        toastTimersRef.current.set(id, timerId);
      }
    },
    []
  );

  const agentRuns = useAgentRuns(pushToast);
  const releaseRuns = useReleaseRuns(pushToast);
  const [runPreset, setRunPreset] = useState<AgentRunPreset | null>(null);
  const [queriesModalOpen, setQueriesModalOpen] = useState(false);
  const [inspectedReleaseRepo, setInspectedReleaseRepo] = useState<string | null>(null);
  const [queryStarts, setQueryStarts] = useState<Record<string, number>>({});

  // Per-domain request sequence counters prevent stale async responses from overwriting newer state.
  const stateSeqRef = useRef(0);
  const reposSeqRef = useRef(0);
  const dnaSeqRef = useRef(0);
  const rulesSeqRef = useRef(0);
  const skillsSeqRef = useRef(0);
  const gitignoreSeqRef = useRef(0);
  const latestSeqRef = useRef(0);
  const clisSeqRef = useRef(0);
  const didInitRef = useRef(false);

  const activeTabRef = useRef(activeTab);
  activeTabRef.current = activeTab;

  const dismissToast = useCallback((id: number) => {
    const timerId = toastTimersRef.current.get(id);
    if (timerId !== undefined) {
      window.clearTimeout(timerId);
      toastTimersRef.current.delete(id);
    }
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const refreshState = useCallback(async () => {
    const seq = ++stateSeqRef.current;
    try {
      const snap = await api.getAppState();
      if (seq !== stateSeqRef.current) return null;
      setAppState(snap);
      setStateError(null);
      return snap;
    } catch (err) {
      if (seq !== stateSeqRef.current) return null;
      setStateError(String(err));
      return null;
    }
  }, []);

  const refreshRepos = useCallback(async () => {
    const seq = ++reposSeqRef.current;
    setScanningRepos(true);
    try {
      const list = await api.scanRepos();
      if (seq !== reposSeqRef.current) return;
      setRepos(list);
      const validPaths = list.filter((r) => r.status !== "ERROR").map((r) => r.repo_path);
      const dnaSeq = ++dnaSeqRef.current;
      setLoadingDna(true);
      try {
        const scanned = await api.dnaScanRepos(validPaths);
        if (dnaSeq === dnaSeqRef.current) {
          setDnaProjects(scanned);
        }
      } catch {
        // Non-fatal: DNA tab can rescan on demand.
      } finally {
        if (dnaSeq === dnaSeqRef.current) {
          setLoadingDna(false);
        }
      }
    } catch (err) {
      if (seq === reposSeqRef.current) {
        pushToast("error", "Repository scan failed", String(err));
      }
    } finally {
      if (seq === reposSeqRef.current) {
        setScanningRepos(false);
      }
    }
  }, [pushToast]);

  const refreshRules = useCallback(async () => {
    const seq = ++rulesSeqRef.current;
    try {
      const list = await api.listRules();
      if (seq === rulesSeqRef.current) setRules(list);
    } catch {
      if (seq === rulesSeqRef.current) setRules([]);
    }
  }, []);

  const refreshSkills = useCallback(async () => {
    const seq = ++skillsSeqRef.current;
    try {
      const list = await api.listSkills();
      if (seq === skillsSeqRef.current) setSkills(list);
    } catch {
      if (seq === skillsSeqRef.current) setSkills([]);
    }
  }, []);

  const refreshGitignore = useCallback(async () => {
    const seq = ++gitignoreSeqRef.current;
    try {
      const tmpl = await api.readGitignoreTemplate();
      if (seq !== gitignoreSeqRef.current) return;
      setGitignoreTemplate(tmpl);
      setGitignoreError(null);
    } catch (err) {
      if (seq !== gitignoreSeqRef.current) return;
      setGitignoreTemplate(null);
      setGitignoreError(String(err));
    }
  }, []);

  const refreshLatest = useCallback(async (force: boolean) => {
    const seq = ++latestSeqRef.current;
    setCheckingLatest(true);
    try {
      const list = await api.cliLatestVersions(force);
      if (seq === latestSeqRef.current) {
        setCliLatest(Object.fromEntries(list.map((l) => [l.id, l])));
      }
    } catch {
      // Latest versions are optional; the cards just show "unknown".
    } finally {
      if (seq === latestSeqRef.current) {
        setCheckingLatest(false);
      }
    }
  }, []);

  const refreshClis = useCallback(
    async (forceLatest = false) => {
      const seq = ++clisSeqRef.current;
      setLoadingClis(true);
      try {
        const list = await api.listClis();
        if (seq === clisSeqRef.current) {
          setClis(list);
        }
      } catch (err) {
        if (seq === clisSeqRef.current) {
          pushToast("error", "Could not detect CLIs", String(err));
        }
      } finally {
        if (seq === clisSeqRef.current) {
          setLoadingClis(false);
        }
      }
      if (seq === clisSeqRef.current) {
        // winget is slow, so the latest versions fill in after the list shows.
        void refreshLatest(forceLatest);
      }
    },
    [pushToast, refreshLatest]
  );

  const refreshAll = useCallback(async () => {
    await refreshState();
    await Promise.all([
      refreshRepos(),
      refreshRules(),
      refreshSkills(),
      refreshGitignore(),
      refreshClis(false),
    ]);
  }, [refreshState, refreshRepos, refreshRules, refreshSkills, refreshGitignore, refreshClis]);

  useEffect(() => {
    if (didInitRef.current) return;
    didInitRef.current = true;
    void refreshAll();
  }, [refreshAll]);

  useEffect(() => {
    const activeIds = new Set<string>();
    for (const [cliId, kind] of Object.entries(cliBusy)) {
      if (kind) activeIds.add(`cli:${cliId}`);
    }
    if (installing) activeIds.add("brain:install");
    if (syncingAll) activeIds.add("brain:sync-all");

    setQueryStarts((prev) => {
      let changed = false;
      const next: Record<string, number> = {};
      const now = Date.now();
      for (const id of activeIds) {
        if (prev[id] !== undefined) {
          next[id] = prev[id];
        } else {
          next[id] = now;
          changed = true;
        }
      }
      if (!changed && Object.keys(prev).length === activeIds.size) {
        return prev;
      }
      return next;
    });
  }, [cliBusy, installing, syncingAll]);

  const handleSplashComplete = useCallback(() => setShowSplash(false), []);
  const handleReplaySplash = useCallback(() => setShowSplash(true), []);
  const handleOpenQueries = useCallback(() => setQueriesModalOpen(true), []);
  const handleCloseQueries = useCallback(() => setQueriesModalOpen(false), []);
  const handleCloseReleaseModal = useCallback(() => setInspectedReleaseRepo(null), []);

  const selectTab = useCallback((tab: NavTab) => {
    if (tab === activeTabRef.current) return;
    if (!confirmDiscard()) return;
    setActiveTab(tab);
  }, []);

  const handleInstallAll = useCallback(async () => {
    setInstalling(true);
    try {
      const res = await api.installBrain();
      await Promise.all([refreshState(), refreshRepos(), refreshSkills()]);
      const stubNote =
        res.stub_files.length > 0 ? ` (${res.stub_files.length} file(s) contain stubs)` : "";
      pushToast(
        res.stub_files.length > 0 ? "warning" : "success",
        `Compiled & Deployed (${res.fingerprint})`,
        `Master: ${res.master_files_count} files, Skills installed: ${res.installed_skills_count}${stubNote}`
      );
    } catch (err) {
      pushToast("error", "Compile & Deploy failed", String(err));
    } finally {
      setInstalling(false);
    }
  }, [refreshState, refreshRepos, refreshSkills, pushToast]);

  const masterFingerprint = appState?.master_fingerprint ?? null;
  const handleCopyFingerprint = useCallback(async () => {
    if (!masterFingerprint) return;
    const marker = `<!-- brain-sync: ${masterFingerprint} -->`;
    try {
      await navigator.clipboard.writeText(marker);
      pushToast("info", "Copied sync marker", marker);
    } catch {
      pushToast("warning", "Clipboard unavailable", marker);
    }
  }, [masterFingerprint, pushToast]);

  const replaceRepo = (updated: RepoStatus) =>
    setRepos((prev) => prev.map((r) => (r.repo_path === updated.repo_path ? updated : r)));

  const handleRecheckRepo = async (repoPath: string) => {
    try {
      replaceRepo(await api.checkRepo(repoPath));
    } catch (err) {
      pushToast("error", "Recheck failed", String(err));
    }
  };

  const handleSyncRepo = async (repoPath: string) => {
    setSyncingRepos((s) => new Set(s).add(repoPath));
    try {
      const res = await api.syncRepo(repoPath);
      const prunedMsg = res.pruned.length > 0 ? `, pruned ${res.pruned.length}` : "";
      let name = repoPath;
      try {
        const updated = await api.checkRepo(repoPath);
        replaceRepo(updated);
        name = updated.repo;
      } catch (err) {
        pushToast("warning", "Synced, but the recheck failed", String(err));
      }
      pushToast(
        "success",
        `Synced .brain/ in ${name}`,
        `${res.copied.length} rules copied${prunedMsg}. Marker: ${res.fingerprint}`
      );
    } catch (err) {
      pushToast("error", "Sync failed", String(err));
    } finally {
      setSyncingRepos((s) => {
        const next = new Set(s);
        next.delete(repoPath);
        return next;
      });
    }
  };

  const handleSyncAllDrifted = async (repoPaths: string[]) => {
    if (repoPaths.length === 0) return;
    setSyncingAll(true);
    try {
      const results = await api.syncAllRepos(repoPaths);
      const failed = results.filter((r) => !r.ok);
      const okCount = results.length - failed.length;
      if (failed.length === 0) {
        pushToast(
          "success",
          `Synced ${plural(okCount, "repository", "repositories")}`,
          "Mirrored ~/.brain/*.md into .brain/ and updated .git/info/exclude."
        );
      } else {
        pushToast(
          okCount > 0 ? "warning" : "error",
          `Synced ${okCount}, failed ${failed.length}`,
          failed.map((f) => `${f.repo_path}: ${f.error ?? "unknown error"}`).join("\n")
        );
      }
    } catch (err) {
      pushToast("error", "Batch sync failed", String(err));
    } finally {
      await refreshRepos();
      setSyncingAll(false);
    }
  };

  const handleRemoveLegacy = useCallback(async () => {
    try {
      const removed = await api.removeLegacySkill();
      await refreshState();
      pushToast(
        removed ? "success" : "info",
        removed ? "Removed legacy skill" : "Legacy skill not present"
      );
    } catch (err) {
      pushToast("error", "Could not remove legacy skill", String(err));
    }
  }, [refreshState, pushToast]);

  const handleSaveSkill = async (tool: string, skillName: string, content: string) => {
    try {
      await api.saveSkill(tool, skillName, content);
      await Promise.all([refreshSkills(), refreshState()]);
      pushToast(
        "success",
        `Saved ${tool}/${skillName}/SKILL.md`,
        "Run Compile & Deploy to push to your tool folder."
      );
    } catch (err) {
      pushToast("error", "Failed to save skill", String(err));
    }
  };

  const handleSaveConfig = async (cfg: AppConfig) => {
    try {
      const snap = await api.updateConfig(cfg);
      setAppState(snap);
      setStateError(null);
      pushToast("success", "Settings saved");
    } catch (err) {
      pushToast("error", "Invalid settings", String(err));
      return;
    }
    await Promise.all([refreshRepos(), refreshRules(), refreshSkills(), refreshGitignore()]);
  };

  const handleOpenFolder = useCallback(
    (path: string) => {
      api.openInExplorer(path).catch((err) => {
        pushToast("error", "Could not open folder", String(err));
      });
    },
    [pushToast]
  );

  const handleSaveGitignore = async (content: string) => {
    try {
      setGitignoreTemplate(await api.saveGitignoreTemplate(content));
      pushToast("success", "Saved .gitignore draft", "templates/gitignore in the Brain repo.");
      await refreshRepos();
      return true;
    } catch (err) {
      pushToast("error", "Could not save the .gitignore draft", String(err));
      return false;
    }
  };

  const handleApplyGitignore = async (repoPaths: string[]): Promise<GitignoreApplyResult[]> => {
    if (repoPaths.length === 0) return [];
    let results: GitignoreApplyResult[] = [];
    try {
      results = await api.applyGitignoreMany(repoPaths);
      const failed = results.filter((r) => !r.ok);
      const okCount = results.length - failed.length;
      if (failed.length === 0) {
        pushToast("success", `Wrote .gitignore to ${plural(okCount, "repository", "repositories")}`);
      } else {
        pushToast(
          okCount > 0 ? "warning" : "error",
          `.gitignore: wrote ${okCount}, failed ${failed.length}`,
          failed.map((f) => `${f.repo_path}: ${f.error ?? "unknown error"}`).join("\n")
        );
      }
    } catch (err) {
      pushToast("error", "Could not write .gitignore", String(err));
    }
    // Refresh only the touched rows; a full rescan is slower.
    await Promise.all(
      repoPaths.map((p) =>
        api
          .checkRepo(p)
          .then(replaceRepo)
          .catch(() => {})
      )
    );
    return results;
  };

  const handleCliAction = async (cli: CliInfo, kind: CliJobKind) => {
    if (cliBusy[cli.id]) return;
    setCliBusy((b) => ({ ...b, [cli.id]: kind }));
    try {
      const res = kind === "install" ? await api.installCli(cli.id) : await api.updateCli(cli.id);
      setCliLogs((l) => ({ ...l, [cli.id]: res }));
      setClis((prev) => prev.map((c) => (c.id === res.info.id ? res.info : c)));
      if (res.ok) {
        pushToast(
          "success",
          `${cli.name} ${kind === "install" ? "installed" : "updated"}`,
          res.info.version ? `Now at ${res.info.version}` : res.command
        );
      } else {
        pushToast(
          "error",
          `${cli.name} ${kind} failed (exit ${res.exit_code ?? "?"})`,
          "See the log on the CLI's card."
        );
      }
    } catch (err) {
      pushToast("error", `${cli.name} ${kind} failed`, String(err));
    } finally {
      setCliBusy((b) => ({ ...b, [cli.id]: undefined }));
    }
  };

  const handleRunInit = (repoPath: string) => {
    if (!confirmDiscard()) return;
    setRunPreset({ repo_path: repoPath, skill: "gloria-init-brain", nonce: Date.now() });
    setActiveTab("runs");
  };

  /** Same definition as the Dashboard "Needs Attention" filter and KPI. */
  const attentionCount = useMemo(
    () => repos.filter((r) => r.status !== "UP TO DATE" && r.status !== "NO AGENTS.MD").length,
    [repos]
  );

  const cliAttentionCount = useMemo(
    () => clis.filter((c) => cliState(c, cliLatest[c.id]) !== "INSTALLED").length,
    [clis, cliLatest]
  );

  const gitignoreAttentionCount = useMemo(
    () =>
      repos.filter(
        (r) =>
          r.is_git_repo &&
          r.status !== "ERROR" &&
          (r.gitignore_status === "MISSING" || r.gitignore_status === "DIFFERS")
      ).length,
    [repos]
  );

  const dnaAttentionCount = useMemo(
    () => dnaProjects.filter((p) => p.status !== "READY").length,
    [dnaProjects]
  );

  const runningReleases = useMemo(
    () => Object.values(releaseRuns.jobsByRepo).filter((j) => j.status === "running").length,
    [releaseRuns.jobsByRepo]
  );

  const activeQueries = useMemo<BackgroundQuery[]>(() => {
    const list: BackgroundQuery[] = [];

    for (const job of Object.values(releaseRuns.jobsByRepo)) {
      if (job.status !== "running") continue;
      const activeStep = job.steps.find((s) => s.status === "running")?.label ?? "Starting";
      const lastLine = job.lines.length > 0 ? job.lines[job.lines.length - 1].text : null;
      list.push({
        id: `rel:${job.run_id}`,
        kind: "evolve",
        shortLabel: `Evolving ${job.repo_name} to ${job.new_version}`,
        title: `Evolving ${job.repo_name} -> v${job.new_version}`,
        subtitle: `Step: ${activeStep}`,
        lastLine,
        startedAt: job.started_at,
        repoPath: job.repo_path,
        runUrl: job.run_url,
        canStop: true,
        onInspect: () => {
          setQueriesModalOpen(false);
          setInspectedReleaseRepo(job.repo_path);
        },
        onStop: () => {
          void releaseRuns.cancel(job.repo_path);
        },
      });
    }

    for (const s of agentRuns.sessions) {
      if (s.status !== "running") continue;
      const lastLine = s.lines.length > 0 ? s.lines[s.lines.length - 1].text : null;
      list.push({
        id: `agent:${s.key}`,
        kind: "agent",
        shortLabel: `${s.cli_name} in ${s.repo_name}`,
        title: `${s.cli_name} · ${s.repo_name}`,
        subtitle: s.title,
        lastLine,
        startedAt: s.started_at,
        repoPath: s.repo_path,
        canStop: true,
        onInspect: () => {
          setQueriesModalOpen(false);
          selectTab("runs");
        },
        onStop: () => {
          void agentRuns.stop(s.key);
        },
      });
    }

    const fallbackNow = Date.now();

    for (const [cliId, kind] of Object.entries(cliBusy)) {
      if (!kind) continue;
      const qid = `cli:${cliId}`;
      const name = clis.find((c) => c.id === cliId)?.name ?? cliId;
      list.push({
        id: qid,
        kind: "cli",
        shortLabel: `${kind === "install" ? "Installing" : "Updating"} ${name}`,
        title: `${kind === "install" ? "Installing" : "Updating"} ${name}`,
        subtitle: "Package manager running in background",
        lastLine: null,
        startedAt: queryStarts[qid] ?? fallbackNow,
        onInspect: () => {
          setQueriesModalOpen(false);
          selectTab("runs");
        },
      });
    }

    if (installing) {
      list.push({
        id: "brain:install",
        kind: "brain",
        shortLabel: "Deploying Brain skills",
        title: "Compile & Deploy Brain",
        subtitle: "Compiling init.md and syncing ~/.brain",
        lastLine: null,
        startedAt: queryStarts["brain:install"] ?? fallbackNow,
      });
    }

    if (syncingAll) {
      list.push({
        id: "brain:sync-all",
        kind: "brain",
        shortLabel: "Syncing .brain/ across repos",
        title: "Batch Sync .brain/",
        subtitle: "Mirroring ~/.brain/*.md into repositories",
        lastLine: null,
        startedAt: queryStarts["brain:sync-all"] ?? fallbackNow,
      });
    }

    return list;
  }, [releaseRuns, agentRuns, cliBusy, clis, installing, syncingAll, queryStarts, selectTab]);

  const handleCreateDnaTools = async (
    repoPath: string,
    toolNames?: string[]
  ): Promise<{ result: DnaApplyResult; inspect: DnaProjectInspect | null } | null> => {
    try {
      const res = await api.dnaCreateTools(repoPath, toolNames);
      if (res.ok) {
        const inspect = await api.dnaInspectRepo(repoPath);
        setDnaProjects((prev) =>
          prev.map((p) => (p.repo_path === repoPath ? inspect.summary : p))
        );
        pushToast(
          "success",
          `Created tools in ${inspect.summary.repo}`,
          `Wrote ${res.written.length} script(s) to gloriaTools/`
        );
        return { result: res, inspect };
      } else {
        pushToast("error", "Create tools failed", res.error ?? "Unknown error");
        return { result: res, inspect: null };
      }
    } catch (err) {
      pushToast("error", "Create tools failed", String(err));
      return null;
    }
  };

  const handleCreateDnaMissing = async (repoPaths: string[]) => {
    try {
      const results = await api.dnaCreateToolsMany(repoPaths);
      const okCount = results.filter((r) => r.ok).length;
      const failCount = results.length - okCount;
      await refreshRepos();
      pushToast(
        failCount > 0 ? "warning" : "success",
        `DNA batch complete (${okCount}/${results.length})`,
        failCount > 0 ? `${failCount} repository(s) failed` : "gloriaTools/ synced across all pending projects"
      );
    } catch (err) {
      pushToast("error", "Batch tool creation failed", String(err));
    }
  };

  const skillsAttentionCount = useMemo(
    () => skills.filter((s) => s.status !== "SYNCED").length,
    [skills]
  );

  const ruleCount = useMemo(() => rules.filter((r) => !r.is_init).length, [rules]);

  const anyCliBusy = useMemo(() => Object.values(cliBusy).some(Boolean), [cliBusy]);

  return (
    <>
      <CyberspaceBg />

      {showSplash && (
        <SplashScreen
          fingerprint={appState?.master_fingerprint ?? "............"}
          ruleCount={ruleCount}
          repoCount={repos.length}
          onComplete={handleSplashComplete}
        />
      )}

      <div className="app-shell">
        <TitleBar
          fingerprint={appState?.master_fingerprint ?? "............"}
          masterInSync={appState?.master_in_sync_with_repo ?? true}
          installing={installing}
          queries={activeQueries}
          onOpenQueries={handleOpenQueries}
          onInstallAll={handleInstallAll}
          onCopyFingerprint={handleCopyFingerprint}
          onReplaySplash={handleReplaySplash}
        />

        <div className="workspace-body">
          <Sidebar
            activeTab={activeTab}
            onSelectTab={selectTab}
            driftCount={attentionCount}
            ruleCount={ruleCount}
            stubCount={appState?.stub_files.length ?? 0}
            cliAttentionCount={cliAttentionCount}
            cliBusy={anyCliBusy}
            runningAgents={agentRuns.runningCount}
            runningReleases={runningReleases}
            gitignoreAttentionCount={gitignoreAttentionCount}
            dnaAttentionCount={dnaAttentionCount}
            skillsAttentionCount={skillsAttentionCount}
            masterExists={appState?.master_exists ?? false}
            masterFingerprint={appState?.master_fingerprint ?? "............"}
            masterInSync={appState?.master_in_sync_with_repo ?? true}
            installing={installing}
            legacySkillPresent={appState?.legacy_skill_present ?? false}
            onRemoveLegacy={handleRemoveLegacy}
          />

          <main className="main-pane">
            {stateError && (
              <div className="alert-strip warn selectable app-error-banner">
                <span>Could not load the Brain state: {stateError}</span>
                <button type="button" className="btn btn-sm" onClick={() => void refreshAll()}>
                  Retry
                </button>
                {activeTab !== "settings" && (
                  <button type="button" className="btn btn-sm" onClick={() => selectTab("settings")}>
                    Open Settings
                  </button>
                )}
              </div>
            )}

            {activeTab === "dashboard" && (
              <DashboardView
                repos={repos}
                loading={scanningRepos}
                syncingRepos={syncingRepos}
                syncingAll={syncingAll}
                gitignoreReady={!!gitignoreTemplate?.exists}
                onRescan={refreshRepos}
                onRecheck={handleRecheckRepo}
                onSyncRepo={handleSyncRepo}
                onSyncAllDrifted={handleSyncAllDrifted}
                onAddGitignore={(p) => handleApplyGitignore([p])}
                onOpenFolder={handleOpenFolder}
                onRunInit={handleRunInit}
                onToast={pushToast}
              />
            )}

            {activeTab === "rules" && (
              <RuleEditorView
                rules={rules}
                selectedRuleName={selectedRuleName}
                onSelectRule={setSelectedRuleName}
                reloadKey={appState?.brain_dir ?? null}
                onRulesChanged={async () => {
                  await Promise.all([refreshRules(), refreshState()]);
                }}
                onInstallAll={handleInstallAll}
                onToast={pushToast}
              />
            )}

            {activeTab === "skills" && (
              <SkillManagerView
                skills={skills}
                installing={installing}
                legacySkillPresent={appState?.legacy_skill_present ?? false}
                onInstallAll={handleInstallAll}
                onRemoveLegacy={handleRemoveLegacy}
                onSaveSkill={handleSaveSkill}
                onJumpToInitRule={() => {
                  if (!confirmDiscard()) return;
                  setSelectedRuleName("init.md");
                  setActiveTab("rules");
                }}
              />
            )}

            {activeTab === "runs" && (
              <AgentRunsView
                runs={agentRuns}
                clis={clis}
                skills={skills}
                repos={repos}
                preset={runPreset}
                onOpenFolder={handleOpenFolder}
                onToast={pushToast}
                footer={
                  <CliManagerView
                    embedded
                    clis={clis}
                    latest={cliLatest}
                    loading={loadingClis}
                    checkingLatest={checkingLatest}
                    skills={skills}
                    installing={installing}
                    busy={cliBusy}
                    logs={cliLogs}
                    onRunAction={(cli, kind) => void handleCliAction(cli, kind)}
                    onRefresh={(force) => void refreshClis(force)}
                    onInstallAll={handleInstallAll}
                    onOpenFolder={handleOpenFolder}
                    onToast={pushToast}
                  />
                }
              />
            )}

            {activeTab === "gitignore" && (
              <GitignoreView
                template={gitignoreTemplate}
                templateError={gitignoreError}
                repos={repos}
                loadingRepos={scanningRepos}
                onSaveTemplate={handleSaveGitignore}
                onReloadTemplate={() => void refreshGitignore()}
                onApply={handleApplyGitignore}
                onRescan={refreshRepos}
                onOpenFolder={handleOpenFolder}
              />
            )}

            {activeTab === "dna" && (
              <DnaView
                projects={dnaProjects}
                loading={scanningRepos || loadingDna}
                onRescan={refreshRepos}
                onCreateTools={handleCreateDnaTools}
                onCreateMissing={handleCreateDnaMissing}
                onOpenFolder={handleOpenFolder}
                onToast={pushToast}
              />
            )}

            {activeTab === "evolve" && (
              <EvolveView
                projects={dnaProjects}
                loading={scanningRepos || loadingDna}
                releaseRuns={releaseRuns}
                onRescan={refreshRepos}
                onOpenFolder={handleOpenFolder}
                onOpenRelease={setInspectedReleaseRepo}
                onToast={pushToast}
              />
            )}

            {activeTab === "settings" &&
              (appState ? (
                <SettingsView
                  appState={appState}
                  onSaveConfig={handleSaveConfig}
                  onRemoveLegacy={handleRemoveLegacy}
                  onOpenFolder={handleOpenFolder}
                  onToast={pushToast}
                />
              ) : (
                <div className="view-scroll">
                  <div className="empty-state">
                    {stateError
                      ? "Settings could not load. Fix the config file shown above, or Retry."
                      : "Loading settings..."}
                  </div>
                </div>
              ))}
          </main>
        </div>

        <ToastHost toasts={toasts} onDismiss={dismissToast} />

        {queriesModalOpen && (
          <QueriesModal
            queries={activeQueries}
            onClose={handleCloseQueries}
            onToast={pushToast}
          />
        )}

        {inspectedReleaseRepo && (
          <ReleaseModal
            repoPath={inspectedReleaseRepo}
            repoName={
              releaseRuns.jobsByRepo[inspectedReleaseRepo]?.repo_name ??
              repoName(inspectedReleaseRepo)
            }
            runs={releaseRuns}
            onClose={handleCloseReleaseModal}
            onToast={pushToast}
          />
        )}
      </div>
    </>
  );
}

export default App;
