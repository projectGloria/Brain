import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";

interface HoverTipProps {
  text: string;
  children: ReactNode;
  /** Render a <div> wrapper instead of <span> when wrapping block elements (e.g. cards). */
  block?: boolean;
}

interface TipPos {
  x: number;
  y: number;
  below: boolean;
}

/**
 * Portal-rendered tooltip so explanations never clip inside `overflow: hidden` cards.
 */
export function HoverTip({ text, children, block = false }: HoverTipProps) {
  const anchorRef = useRef<HTMLElement | null>(null);
  const [pos, setPos] = useState<TipPos | null>(null);
  const tipId = useId();

  const setAnchor = useCallback((el: HTMLElement | null) => {
    anchorRef.current = el;
  }, []);

  const show = useCallback(() => {
    const el = anchorRef.current;
    if (!el || !text.trim()) return;
    const rect = el.getBoundingClientRect();
    const below = rect.top < 76;
    const x = Math.min(Math.max(rect.left + rect.width / 2, 150), window.innerWidth - 150);
    const y = below ? rect.bottom + 8 : rect.top - 8;
    setPos({ x, y, below });
  }, [text]);

  const hide = useCallback(() => {
    setPos(null);
  }, []);

  useEffect(() => {
    if (!pos) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("scroll", hide, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("scroll", hide, true);
    };
  }, [pos, hide]);

  const anchorProps = {
    ref: setAnchor,
    className: `hover-tip-anchor${block ? " hover-tip-block" : ""}`,
    "aria-describedby": pos ? tipId : undefined,
    onMouseEnter: show,
    onMouseLeave: hide,
    onFocus: show,
    onBlur: hide,
  };

  return (
    <>
      {block ? <div {...anchorProps}>{children}</div> : <span {...anchorProps}>{children}</span>}
      {pos &&
        createPortal(
          <div
            id={tipId}
            role="tooltip"
            className={`hover-tip-popup ${pos.below ? "below" : "above"}`}
            style={{ left: pos.x, top: pos.y }}
          >
            {text}
          </div>,
          document.body
        )}
    </>
  );
}
