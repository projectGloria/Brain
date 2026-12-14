import { memo, useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Copy,
  CopyCheck,
  Hammer,
  Minus,
  Sparkles,
  Square,
  X,
} from "lucide-react";
import gloriaIcon from "../assets/gloria-avatar.png";
import { useAppVersion } from "../hooks/useAppVersion";
import { clearDirtyEditors, confirmDiscard } from "../hooks/useUnsavedGuard";
import type { BackgroundQuery } from "./QueriesModal";

interface TitleBarProps {
  fingerprint: string;
  masterInSync: boolean;
  installing: boolean;
  queries: BackgroundQuery[];
  onOpenQueries: () => void;
  onInstallAll: () => void;
  onCopyFingerprint: () => void;
  onReplaySplash: () => void;
}

export const TitleBar = memo(function TitleBar({
  fingerprint,
  masterInSync,
  installing,
  queries,
  onOpenQueries,
  onInstallAll,
  onCopyFingerprint,
  onReplaySplash,
}: TitleBarProps) {
  const [isMaximized, setIsMaximized] = useState(false);
  const version = useAppVersion();

  useEffect(() => {
    const win = getCurrentWindow();
    let mounted = true;
    let resizeTimer: number | null = null;

    const refresh = async () => {
      try {
        const max = await win.isMaximized();
        if (mounted) setIsMaximized(max);
      } catch {
        // ignore outside Tauri
      }
    };

    void refresh();
    const unlistenPromise = win.onResized(() => {
      if (resizeTimer !== null) {
        window.clearTimeout(resizeTimer);
      }
      resizeTimer = window.setTimeout(() => {
        resizeTimer = null;
        void refresh();
      }, 120);
    });

    return () => {
      mounted = false;
      if (resizeTimer !== null) {
        window.clearTimeout(resizeTimer);
      }
      unlistenPromise.then((u) => u()).catch(() => {});
    };
  }, []);

  const handleToggleMax = async () => {
    try {
      const win = getCurrentWindow();
      await win.toggleMaximize();
      setIsMaximized(await win.isMaximized());
    } catch {
      // ignore outside Tauri
    }
  };

  const handleClose = () => {
    if (!confirmDiscard()) return;
    clearDirtyEditors();
    getCurrentWindow().close().catch(() => {});
  };

  return (
    <header className="titlebar">
      <div
        className="titlebar-left"
        data-tauri-drag-region
      >
        <div className="titlebar-avatar-wrap" data-tauri-drag-region>
          <img src={gloriaIcon} alt="" aria-hidden="true" className="titlebar-icon" />
        </div>
        <div className="titlebar-brand" data-tauri-drag-region>
          <span className="titlebar-title" data-tauri-drag-region>
            GLORIA <span className="titlebar-slash">//</span> BRAIN
          </span>
          <span className="titlebar-version" data-tauri-drag-region>
            {version ? `v${version}` : ""}
          </span>
        </div>
        <div className="telemetry-bars" aria-hidden="true" data-tauri-drag-region>
          <span />
          <span />
          <span />
          <span />
        </div>
      </div>

      <div
        className="titlebar-drag"
        data-tauri-drag-region
      />

      <div className="titlebar-actions">
        {queries.length > 0 && (
          <button
            type="button"
            className="query-pill"
            onClick={onOpenQueries}
            title="View active background queries"
          >
            <span className="query-pill-dot" />
            <span className="query-pill-text">
              {queries.length === 1
                ? `Query: ${queries[0].shortLabel}`
                : `Queries ${queries.length}..`}
            </span>
          </button>
        )}

        <button
          type="button"
          className="fp-pill"
          onClick={onCopyFingerprint}
          title="Copy <!-- brain-sync: ... --> marker"
        >
          <span className={`fp-dot ${masterInSync ? "" : "stale"}`} />
          <span>HASH::{fingerprint}</span>
          {masterInSync ? <CopyCheck size={11} /> : <Copy size={11} />}
        </button>

        <button
          type="button"
          className="btn btn-sm"
          onClick={onReplaySplash}
          title="Replay Gloria Holographic Boot Splash"
          aria-label="Replay Boot Splash"
        >
          <Sparkles size={13} style={{ color: "#ffffff" }} />
        </button>

        <button
          type="button"
          className="btn btn-sm btn-primary"
          onClick={onInstallAll}
          disabled={installing}
          title="Compile init.md, mirror ~/.brain, and install 3 tool skills"
        >
          <Hammer size={13} className={installing ? "spin" : ""} />
          <span>{installing ? "Deploying..." : "Compile & Deploy"}</span>
        </button>

        <div className="win-controls">
          <button
            type="button"
            className="win-btn"
            aria-label="Minimize"
            onClick={() => getCurrentWindow().minimize().catch(() => {})}
          >
            <Minus size={14} />
          </button>
          <button
            type="button"
            className="win-btn"
            aria-label={isMaximized ? "Restore" : "Maximize"}
            onClick={handleToggleMax}
          >
            {isMaximized ? <Copy size={11} /> : <Square size={12} />}
          </button>
          <button
            type="button"
            className="win-btn close"
            aria-label="Close"
            onClick={handleClose}
          >
            <X size={14} />
          </button>
        </div>
      </div>
    </header>
  );
});
