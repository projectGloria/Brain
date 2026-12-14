/** Returns the trailing directory name from a Windows or POSIX path. */
export function repoName(path: string): string {
  return path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;
}

/** Formats an elapsed duration in seconds (e.g. "42s" or "2m 05s"). */
export function formatElapsed(
  startedAt: number,
  now: number,
  endedAt?: number | null
): string {
  const ms = (endedAt ?? now) - startedAt;
  const sec = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(sec / 60);
  return m > 0 ? `${m}m ${String(sec % 60).padStart(2, "0")}s` : `${sec}s`;
}
