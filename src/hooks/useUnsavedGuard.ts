import { useEffect } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

/** Editors that currently hold unsaved drafts, keyed by a stable id. */
const dirtyEditors = new Map<string, string>();

let closeGuardCount = 0;
let closeUnlisten: (() => void) | null = null;
let closeRegisterSeq = 0;

function retainCloseGuard() {
  closeGuardCount++;
  if (closeGuardCount === 1) {
    const seq = ++closeRegisterSeq;
    try {
      void getCurrentWindow()
        .onCloseRequested((event) => {
          if (!confirmDiscard()) {
            event.preventDefault();
          } else {
            dirtyEditors.clear();
          }
        })
        .then((unlisten) => {
          if (closeGuardCount === 0 || seq !== closeRegisterSeq) {
            unlisten();
          } else {
            closeUnlisten = unlisten;
          }
        })
        .catch(() => {
          // Ignore when running outside Tauri runtime.
        });
    } catch {
      // Ignore when running outside Tauri runtime.
    }
  }
}

function releaseCloseGuard() {
  closeGuardCount = Math.max(0, closeGuardCount - 1);
  if (closeGuardCount === 0) {
    closeRegisterSeq++;
    const unlisten = closeUnlisten;
    closeUnlisten = null;
    unlisten?.();
  }
}

/**
 * Registers an editor's dirty state so tab switches, item switches, and
 * window close requests can ask before throwing the draft away.
 */
export function useUnsavedGuard(key: string, dirty: boolean, label: string) {
  useEffect(() => {
    if (!dirty) {
      dirtyEditors.delete(key);
      return;
    }
    dirtyEditors.set(key, label);
    retainCloseGuard();
    return () => {
      dirtyEditors.delete(key);
      releaseCloseGuard();
    };
  }, [key, dirty, label]);
}

/** Clears tracked dirty entries (used after the user confirms closing the window). */
export function clearDirtyEditors() {
  dirtyEditors.clear();
}

/**
 * Returns true when it is safe to continue: nothing is dirty, or the user
 * agreed to discard. Pass `only` to check a single editor.
 */
export function confirmDiscard(only?: string): boolean {
  const labels = only
    ? dirtyEditors.has(only)
      ? [dirtyEditors.get(only)!]
      : []
    : [...dirtyEditors.values()];
  if (labels.length === 0) return true;
  return window.confirm(
    `You have unsaved changes in ${labels.join(", ")}. Discard them?`
  );
}

/** Line-ending-insensitive comparison for "is this draft dirty?" checks. */
export function sameText(a: string, b: string): boolean {
  const norm = (s: string) => s.replace(/\r\n?/g, "\n").replace(/\n+$/, "");
  return norm(a) === norm(b);
}
