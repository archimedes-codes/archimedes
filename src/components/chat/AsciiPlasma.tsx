import { useEffect, useRef, type ReactElement } from "react";
import { usePrefersReducedMotion } from "../../hooks/usePrefersReducedMotion";

const FRAME_INTERVAL_MS = 1000 / 24;
const STATIC_TIME_SEC = 4.2;

// Unicode Braille (U+2800..U+28FF): 2 columns × 4 rows of sub-dots per cell.
const BRAILLE_BITS: ReadonlyArray<readonly [number, number, number]> = [
  [0, 0, 0x01],
  [1, 0, 0x08],
  [0, 1, 0x02],
  [1, 1, 0x10],
  [0, 2, 0x04],
  [1, 2, 0x20],
  [0, 3, 0x40],
  [1, 3, 0x80],
];

// 4×4 Bayer ordered-dither matrix (normalized 0..1) indexed by global sub-dot
// coordinates so transitions flow smoothly across cells with no row banding.
const BAYER_4X4 = [
  [0 / 16, 8 / 16, 2 / 16, 10 / 16],
  [12 / 16, 4 / 16, 14 / 16, 6 / 16],
  [3 / 16, 11 / 16, 1 / 16, 9 / 16],
  [15 / 16, 7 / 16, 13 / 16, 5 / 16],
];

export interface AsciiPlasmaProps {
  /** `AppSettings.emptyStateAnimation`: `"off" | "static" | "animated" | null`. */
  setting?: string | null;
  /** Maximum diameter in CSS pixels. Defaults to 960. */
  size?: number;
  /** Fraction of the wrapper's smaller dimension to fill (0..1). Defaults to 0.52. */
  fillRatio?: number;
  /** Optional fallback text rendered when `setting === "off"`. */
  offText?: string;
}

/**
 * Pure Canvas2D circular ASCII plasma (classic demoscene sine-wave interference
 * mapped to ASCII density characters and soft plasma hues inside a true circle).
 *
 * Zero WebGL/three.js dependencies, 24 fps budget with visibility/focus/screen
 * idle gates, static single-frame fallback for `prefers-reduced-motion` or
 * `setting === "static"`, and clean text fallback when `setting === "off"`.
 */
export default function AsciiPlasma({
  setting = null,
  size = 960,
  fillRatio = 0.52,
  offText = "Send a prompt to start",
}: AsciiPlasmaProps): ReactElement {
  const reducedMotion = usePrefersReducedMotion();
  const wrapperRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  const isOff = setting === "off";
  const isStatic = reducedMotion || setting === "static";
  const isCircle = setting === "circle";

  useEffect(() => {
    if (isOff) return;
    const canvas = canvasRef.current;
    const wrapper = wrapperRef.current;
    if (!canvas || !wrapper) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    let width = size;
    let height = size;
    let dpr = Math.min(window.devicePixelRatio || 1, 2);

    const syncSize = () => {
      const rect = wrapper.getBoundingClientRect();
      width = rect.width > 0 ? Math.floor(rect.width) : size;
      height = rect.height > 0 ? Math.floor(rect.height) : size;
      dpr = Math.min(window.devicePixelRatio || 1, 2);
      canvas.style.width = `${width}px`;
      canvas.style.height = `${height}px`;
      canvas.width = Math.round(width * dpr);
      canvas.height = Math.round(height * dpr);
    };

    const draw = (t: number) => {
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, width, height);

      const fontSize = 14;
      const cellH = fontSize * 0.86;
      const cellW = fontSize * 0.56;
      const cols = Math.ceil(width / cellW);
      const rows = Math.ceil(height / cellH);
      const scale = Math.min(width, height) * 0.5 || 1;
      const halfW = width / 2;
      const halfH = height / 2;

      const family =
        typeof getComputedStyle === "function"
          ? getComputedStyle(canvas).fontFamily.trim() || "monospace"
          : "monospace";
      ctx.font = `${fontSize}px ${family}`;
      ctx.textBaseline = "top";

      const hueDrift = Math.sin(t * 0.25) * 28;
      const cxOffset = 0.45 * Math.sin(t * 0.45);
      const cyOffset = 0.45 * Math.cos(t * 0.35);

      const samplePlasma = (nx: number, ny: number): number => {
        const v1 = Math.sin(nx * 2.4 + t * 0.85);
        const v2 = Math.sin(ny * 2.2 - t * 0.65);
        const v3 = Math.sin((nx + ny) * 1.8 + t * 0.5);
        const v4 = Math.sin(
          Math.hypot(nx + cxOffset, ny + cyOffset) * 3.2 - t * 1.0,
        );
        // Stretch contrast so valleys drop cleanly to empty space (0 dots) and
        // peaks swell into dense glowing braille clusters.
        const raw = (v1 + v2 + v3 + v4) * 0.25; // [-1, 1]
        const stretched = Math.max(0, Math.min(1, (raw + 0.55) / 1.15));
        return stretched * stretched * (3 - 2 * stretched);
      };

      const subStepX = (cellW * 0.5) / scale;
      const subStepY = (cellH * 0.25) / scale;
      // When `setting === "circle"`, mask to a centered 60%-diameter circle
      // (radius = 0.30 * min(width, height) = 0.6 in `scale`-normalized coords).
      const circleRadius = 0.6;

      for (let row = 0; row < rows; row++) {
        const baseNy = (row * cellH - halfH) / scale;
        const baseSubY = row * 4;

        for (let col = 0; col < cols; col++) {
          const baseNx = (col * cellW - halfW) / scale;
          let edgeFade = 1;
          if (isCircle) {
            const centerR = Math.hypot(
              baseNx + subStepX,
              baseNy + 2 * subStepY,
            ) / circleRadius;
            if (centerR > 1) continue;
            edgeFade = centerR > 0.8 ? Math.max(0, (1 - centerR) / 0.2) : 1;
          }

          const baseSubX = col * 2;
          let mask = 0;
          let sum = 0;

          for (let i = 0; i < BRAILLE_BITS.length; i++) {
            const [dx, dy, bit] = BRAILLE_BITS[i];
            const v =
              samplePlasma(
                baseNx + (dx + 0.5) * subStepX,
                baseNy + (dy + 0.5) * subStepY,
              ) * edgeFade;
            sum += v;
            const threshold = BAYER_4X4[(baseSubY + dy) & 3][(baseSubX + dx) & 3];
            if (v > threshold + 0.04) mask |= bit;
          }

          if (mask === 0) continue;

          const norm = sum / 8;
          const hue = (250 + norm * 145 + hueDrift) % 360;
          const light = 54 + norm * 24;
          const alpha =
            (isCircle ? 0.08 + norm * 0.3 : 0.04 + norm * 0.16) * edgeFade;
          ctx.fillStyle = `hsla(${hue.toFixed(0)}, 82%, ${light.toFixed(0)}%, ${alpha.toFixed(2)})`;
          ctx.fillText(String.fromCharCode(0x2800 | mask), col * cellW, row * cellH);
        }
      }
    };

    syncSize();
    draw(STATIC_TIME_SEC);

    let resizeObserver: ResizeObserver | null = null;
    if (typeof ResizeObserver !== "undefined") {
      resizeObserver = new ResizeObserver(() => {
        syncSize();
        draw(STATIC_TIME_SEC);
      });
      resizeObserver.observe(wrapper);
    }

    if (isStatic) {
      return () => {
        resizeObserver?.disconnect();
      };
    }

    let rafId: number | null = null;
    let lastTick: number | null = null;
    let accumulator = 0;
    let elapsed = STATIC_TIME_SEC;
    let visible = !document.hidden;
    let focused = true;
    let onScreen = true;
    let running = false;

    const tick = (now: number) => {
      rafId = null;
      if (!running) return;
      rafId = requestAnimationFrame(tick);
      if (lastTick === null) {
        lastTick = now;
        return;
      }
      accumulator += Math.max(0, now - lastTick);
      lastTick = now;
      if (accumulator < FRAME_INTERVAL_MS - 0.01) return;
      elapsed += accumulator / 1000;
      accumulator = 0;
      draw(elapsed);
    };

    const syncLoop = () => {
      if (visible && focused && onScreen) {
        if (!running) {
          running = true;
          lastTick = null;
          rafId = requestAnimationFrame(tick);
        }
      } else {
        running = false;
        if (rafId !== null) {
          cancelAnimationFrame(rafId);
          rafId = null;
        }
      }
    };

    const onVisibility = () => {
      visible = !document.hidden;
      syncLoop();
    };
    const onBlur = () => {
      focused = false;
      syncLoop();
    };
    const onFocus = () => {
      focused = true;
      syncLoop();
    };

    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("blur", onBlur);
    window.addEventListener("focus", onFocus);

    let intersectionObserver: IntersectionObserver | null = null;
    if (typeof IntersectionObserver !== "undefined") {
      intersectionObserver = new IntersectionObserver((entries) => {
        for (const entry of entries) onScreen = entry.isIntersecting;
        syncLoop();
      });
      intersectionObserver.observe(wrapper);
    }

    syncLoop();

    return () => {
      running = false;
      if (rafId !== null) cancelAnimationFrame(rafId);
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("focus", onFocus);
      intersectionObserver?.disconnect();
      resizeObserver?.disconnect();
    };
  }, [isOff, isStatic, isCircle, size, fillRatio]);

  if (isOff) {
    return (
      <div className="flex h-full items-center justify-center">
        <p className="text-ui-base text-foreground-subtlest">{offText}</p>
      </div>
    );
  }

  return (
    <div
      ref={wrapperRef}
      data-testid="ascii-plasma"
      className="pointer-events-none absolute inset-0 overflow-hidden"
      aria-hidden="true"
    >
      <canvas ref={canvasRef} className="block h-full w-full" aria-hidden="true" />
    </div>
  );
}
