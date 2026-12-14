import { useEffect, useRef, useState } from "react";
import { AlertTriangle, Check, CheckCircle2, Copy, Info, X, XCircle } from "lucide-react";
import type { ToastItem } from "../types";

interface ToastHostProps {
  toasts: ToastItem[];
  onDismiss: (id: number) => void;
}

export function ToastHost({ toasts, onDismiss }: ToastHostProps) {
  const [copiedId, setCopiedId] = useState<number | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  if (toasts.length === 0) return null;

  const handleCopy = (t: ToastItem) => {
    const text = [t.title, t.detail].filter(Boolean).join("\n");
    navigator.clipboard
      .writeText(text)
      .then(() => {
        setCopiedId(t.id);
        if (copyTimerRef.current !== null) {
          window.clearTimeout(copyTimerRef.current);
        }
        copyTimerRef.current = window.setTimeout(() => setCopiedId(null), 1600);
      })
      .catch(() => {
        // Clipboard unavailable; detail text remains selectable for manual copy.
      });
  };

  return (
    <div className="toast-host" aria-live="polite">
      {toasts.map((t) => {
        const Icon =
          t.tone === "success"
            ? CheckCircle2
            : t.tone === "warning"
            ? AlertTriangle
            : t.tone === "error"
            ? XCircle
            : Info;

        const iconColor = t.tone === "warning" ? "#d4d4d8" : "#ffffff";
        const isCopied = copiedId === t.id;

        return (
          <div
            key={t.id}
            className={`toast-card ${t.tone}`}
            role={t.tone === "error" ? "alert" : "status"}
          >
            <Icon size={16} style={{ color: iconColor, flexShrink: 0, marginTop: 1 }} />
            <div className="toast-body">
              <div className="toast-title">{t.title}</div>
              {t.detail && <div className="toast-detail selectable">{t.detail}</div>}
            </div>
            <div className="toast-actions">
              {t.tone === "error" && (
                <button
                  type="button"
                  className="toast-action-btn"
                  aria-label="Copy error notification"
                  title={isCopied ? "Copied" : "Copy error"}
                  onClick={() => handleCopy(t)}
                >
                  {isCopied ? <Check size={12} /> : <Copy size={12} />}
                </button>
              )}
              <button
                type="button"
                className="toast-dismiss"
                aria-label="Dismiss notification"
                title="Dismiss"
                onClick={() => onDismiss(t.id)}
              >
                <X size={13} />
              </button>
            </div>
          </div>
        );
      })}
    </div>
  );
}
