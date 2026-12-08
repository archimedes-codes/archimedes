import { useEffect, useRef, type ReactElement } from "react";
import { usePrefersReducedMotion } from "../../hooks/usePrefersReducedMotion";
import { cn } from "../lib/utils";

const FRAME_INTERVAL_MS = 1000 / 24;
const STATIC_TIME_SEC = 4.2;
const COLOR_BUCKETS = 16;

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
  /** Freeze the plasma on its current frame (e.g. once a conversation starts). */
  paused?: boolean;
  /** Fallback dimension when container has not been laid out yet. Defaults to 960. */
  size?: number;
  /** Optional fallback text rendered when `setting === "off"`. */
  offText?: string;
}

/**
 * Pure Canvas2D full-frame 2×4 Unicode Braille plasma with 4×4 Bayer ordered
 * dithering. Animates at 24 fps while empty, freezes in place at zero CPU when
 * `paused` is true (or `setting === "static"` / `prefers-reduced-motion`), and
 * renders nothing / fallback text when `setting === "off"`.
 */
export default function AsciiPlasma({
  setting = null,
  paused = false,
  size = 960,
  offText = "Send a prompt to start",
}: AsciiPlasmaProps): ReactElement | null {
  const reducedMotion = usePrefersReducedMotion();
  const wrapperRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const elapsedRef = useRef<number>(STATIC_TIME_SEC);

  const isOff = setting === "off";
  const isStatic = paused || reducedMotion || setting === "static";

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
    let cachedFont = "14px monospace";

    const fontSize = 14;
    const cellH = fontSize * 0.86;
    const cellW = fontSize * 0.56;
    const bucketGlyphs: string[][] = Array.from({ length: COLOR_BUCKETS }, () => []);
    const bucketXs: number[][] = Array.from({ length: COLOR_BUCKETS }, () => []);
    const bucketYs: number[][] = Array.from({ length: COLOR_BUCKETS }, () => []);

    const syncSize = () => {
      const rect = wrapper.getBoundingClientRect();
      width = rect.width > 0 ? Math.floor(rect.width) : size;
      height = rect.height > 0 ? Math.floor(rect.height) : size;
      dpr = Math.min(window.devicePixelRatio || 1, 2);
      canvas.style.width = `${width}px`;
      canvas.style.height = `${height}px`;
      canvas.width = Math.round(width * dpr);
      canvas.height = Math.round(height * dpr);
      const family =
        typeof getComputedStyle === "function"
          ? getComputedStyle(canvas).fontFamily.trim() || "monospace"
          : "monospace";
      cachedFont = `${fontSize}px ${family}`;
    };

    const draw = (t: number) => {
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, width, height);

      const cols = Math.ceil(width / cellW);
      const rows = Math.ceil(height / cellH);
      const scale = Math.min(width, height) * 0.5 || 1;
      const halfW = width / 2;
      const halfH = height / 2;

      ctx.font = cachedFont;
      ctx.textBaseline = "top";

      const hueDrift = Math.sin(t * 0.25) * 28;
      const cxOffset = 0.45 * Math.sin(t * 0.45);
      const cyOffset = 0.45 * Math.cos(t * 0.35);

      for (let b = 0; b < COLOR_BUCKETS; b++) {
        bucketGlyphs[b].length = 0;
        bucketXs[b].length = 0;
        bucketYs[b].length = 0;
      }

      const subStepX = (cellW * 0.5) / scale;
      const subStepY = (cellH * 0.25) / scale;
      const t1 = t * 0.85;
      const t2 = t * 0.65;
      const t3 = t * 0.5;

      for (let row = 0; row < rows; row++) {
        const baseNy = (row * cellH - halfH) / scale;
        const baseSubY = row * 4;
        const y = row * cellH;

        for (let col = 0; col < cols; col++) {
          const baseNx = (col * cellW - halfW) / scale;
          const baseSubX = col * 2;
          let mask = 0;
          let sum = 0;

          for (let i = 0; i < BRAILLE_BITS.length; i++) {
            const [dx, dy, bit] = BRAILLE_BITS[i];
            const nx = baseNx + (dx + 0.5) * subStepX;
            const ny = baseNy + (dy + 0.5) * subStepY;
            const hx = nx + cxOffset;
            const hy = ny + cyOffset;
            const v1 = Math.sin(nx * 2.4 + t1);
            const v2 = Math.sin(ny * 2.2 - t2);
            const v3 = Math.sin((nx + ny) * 1.8 + t3);
            const v4 = Math.sin(Math.sqrt(hx * hx + hy * hy) * 3.2 - t);
            const raw = (v1 + v2 + v3 + v4) * 0.25;
            const stretched = raw <= -0.55 ? 0 : raw >= 0.6 ? 1 : (raw + 0.55) / 1.15;
            const v = stretched * stretched * (3 - 2 * stretched);
            sum += v;
            const threshold = BAYER_4X4[(baseSubY + dy) & 3][(baseSubX + dx) & 3];
            if (v > threshold + 0.04) mask |= bit;
          }

          if (mask === 0) continue;

          const norm = sum / 8;
          const b = Math.min(COLOR_BUCKETS - 1, Math.floor(norm * COLOR_BUCKETS));
          bucketGlyphs[b].push(String.fromCharCode(0x2800 | mask));
          bucketXs[b].push(col * cellW);
          bucketYs[b].push(y);
        }
      }

      for (let b = 0; b < COLOR_BUCKETS; b++) {
        const glyphs = bucketGlyphs[b];
        if (glyphs.length === 0) continue;
        const norm = (b + 0.5) / COLOR_BUCKETS;
        const hue = (250 + norm * 145 + hueDrift) % 360;
        const light = 54 + norm * 24;
        const alpha = 0.04 + norm * 0.16;
        ctx.fillStyle = `hsla(${hue.toFixed(0)}, 82%, ${light.toFixed(0)}%, ${alpha.toFixed(2)})`;
        const xs = bucketXs[b];
        const ys = bucketYs[b];
        for (let i = 0; i < glyphs.length; i++) {
          ctx.fillText(glyphs[i], xs[i], ys[i]);
        }
      }
    };

    syncSize();
    draw(elapsedRef.current);

    let resizeObserver: ResizeObserver | null = null;
    if (typeof ResizeObserver !== "undefined") {
      resizeObserver = new ResizeObserver(() => {
        syncSize();
        draw(elapsedRef.current);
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
      elapsedRef.current += accumulator / 1000;
      accumulator = 0;
      draw(elapsedRef.current);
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
  }, [isOff, isStatic, size]);

  if (isOff) {
    if (!offText) return null;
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
      className={cn(
        "pointer-events-none absolute inset-0 overflow-hidden transition-opacity duration-500",
        paused ? "opacity-0" : "opacity-100",
      )}
      aria-hidden="true"
    >
      <canvas ref={canvasRef} className="block h-full w-full" aria-hidden="true" />
    </div>
  );
}
