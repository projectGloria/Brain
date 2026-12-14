import { memo, useEffect, useRef } from "react";
import gloriaImg from "../assets/gloria.png";

interface GloriaInteractiveProps {
  className?: string;
  variant?: "sidebar" | "splash";
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

export const GloriaInteractive = memo(function GloriaInteractive({
  className = "",
  variant = "sidebar",
}: GloriaInteractiveProps) {
  const rigRef = useRef<HTMLDivElement | null>(null);
  const figureRef = useRef<HTMLImageElement | null>(null);

  useEffect(() => {
    const rigEl = rigRef.current;
    const figureEl = figureRef.current;
    if (!rigEl || !figureEl) return;

    const motionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
    let prefersReducedMotion = motionQuery.matches;

    const target = { nx: 0, ny: 0 };
    const current = { nx: 0, ny: 0 };
    let rafId = 0;
    let cachedRect = rigEl.getBoundingClientRect();

    const updateRect = () => {
      cachedRect = rigEl.getBoundingClientRect();
    };

    const tick = () => {
      rafId = 0;
      if (prefersReducedMotion) return;

      const dx = target.nx - current.nx;
      const dy = target.ny - current.ny;

      if (Math.abs(dx) < 0.001 && Math.abs(dy) < 0.001) {
        current.nx = target.nx;
        current.ny = target.ny;
      } else {
        current.nx += dx * 0.12;
        current.ny += dy * 0.12;
        rafId = window.requestAnimationFrame(tick);
      }

      const nx = current.nx;
      const ny = current.ny;

      const tx = nx * 2.5;
      const ty = ny * 1.8;
      const rotY = nx * 10;
      const rotX = -ny * 6;
      const rotZ = nx * 2.5;

      figureEl.style.transform = `perspective(700px) translate3d(${tx.toFixed(2)}px, ${ty.toFixed(2)}px, 0) rotateY(${rotY.toFixed(2)}deg) rotateX(${rotX.toFixed(2)}deg) rotateZ(${rotZ.toFixed(2)}deg)`;
    };

    const scheduleTick = () => {
      if (!prefersReducedMotion && !rafId) {
        rafId = window.requestAnimationFrame(tick);
      }
    };

    const handleMouseMove = (e: MouseEvent) => {
      if (prefersReducedMotion) return;
      if (cachedRect.width === 0 || cachedRect.height === 0) {
        updateRect();
      }
      if (cachedRect.width === 0 || cachedRect.height === 0) return;

      const centerX = cachedRect.left + cachedRect.width * 0.5;
      const centerY = cachedRect.top + cachedRect.height * 0.42;

      const scaleX = Math.max(window.innerWidth * 0.42, 260);
      const scaleY = Math.max(window.innerHeight * 0.42, 220);

      target.nx = clamp((e.clientX - centerX) / scaleX, -1, 1);
      target.ny = clamp((e.clientY - centerY) / scaleY, -1, 1);
      scheduleTick();
    };

    const resetGaze = () => {
      if (prefersReducedMotion) return;
      target.nx = 0;
      target.ny = 0;
      scheduleTick();
    };

    const handleMotionChange = (e: MediaQueryListEvent) => {
      prefersReducedMotion = e.matches;
      if (prefersReducedMotion) {
        if (rafId) {
          window.cancelAnimationFrame(rafId);
          rafId = 0;
        }
        target.nx = 0;
        target.ny = 0;
        current.nx = 0;
        current.ny = 0;
        figureEl.style.transform = "";
      } else {
        updateRect();
      }
    };

    const resizeObserver =
      typeof ResizeObserver !== "undefined" ? new ResizeObserver(updateRect) : null;
    resizeObserver?.observe(rigEl);

    motionQuery.addEventListener("change", handleMotionChange);
    window.addEventListener("resize", updateRect);
    window.addEventListener("pointerenter", updateRect);
    window.addEventListener("mousemove", handleMouseMove);
    window.addEventListener("mouseleave", resetGaze);
    window.addEventListener("blur", resetGaze);

    return () => {
      if (rafId) window.cancelAnimationFrame(rafId);
      resizeObserver?.disconnect();
      motionQuery.removeEventListener("change", handleMotionChange);
      window.removeEventListener("resize", updateRect);
      window.removeEventListener("pointerenter", updateRect);
      window.removeEventListener("mousemove", handleMouseMove);
      window.removeEventListener("mouseleave", resetGaze);
      window.removeEventListener("blur", resetGaze);
    };
  }, []);

  return (
    <div
      ref={rigRef}
      className={`gloria-rig ${variant === "splash" ? "splash-rig" : "sidebar-rig"} ${className}`}
    >
      <img
        ref={figureRef}
        src={gloriaImg}
        alt=""
        aria-hidden="true"
        className="gloria-layer gloria-figure-layer"
        draggable={false}
      />
    </div>
  );
});
