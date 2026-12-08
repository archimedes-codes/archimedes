import * as React from "react";
import { cn } from "@/components/lib/utils";
import { usePrefersReducedMotionSubscription } from "@/hooks/usePrefersReducedMotion";

export const BRAILLE_SPINNER_FRAMES = [
  "⠋",
  "⠙",
  "⠹",
  "⠸",
  "⠼",
  "⠴",
  "⠦",
  "⠧",
  "⠇",
  "⠏",
] as const;

export const BRAILLE_SPINNER_INTERVAL_MS = 80;

const activeGlyphNodes = new Set<HTMLSpanElement>();
let sharedIntervalId: ReturnType<typeof setInterval> | null = null;
let sharedFrameIndex = 0;

function subscribeGlyphNode(node: HTMLSpanElement): () => void {
  activeGlyphNodes.add(node);
  if (sharedIntervalId === null) {
    sharedIntervalId = setInterval(() => {
      sharedFrameIndex = (sharedFrameIndex + 1) % BRAILLE_SPINNER_FRAMES.length;
      const frame = BRAILLE_SPINNER_FRAMES[sharedFrameIndex];
      for (const el of activeGlyphNodes) {
        el.textContent = frame;
      }
    }, BRAILLE_SPINNER_INTERVAL_MS);
  }
  return () => {
    activeGlyphNodes.delete(node);
    if (activeGlyphNodes.size === 0 && sharedIntervalId !== null) {
      clearInterval(sharedIntervalId);
      sharedIntervalId = null;
      sharedFrameIndex = 0;
    }
  };
}

function getPrefersReducedMotion(): boolean {
  return (
    typeof window !== "undefined" &&
    "matchMedia" in window &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

type BrailleSpinnerProps = React.ComponentProps<"span"> & {
  /** Square box size in px (sets width, height, and scales the glyph font size). */
  size?: number;
  /** Accessible label when rendered with the default `role="status"`. */
  label?: string;
};

/**
 * Compact single-cell spinning braille indicator (`⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏`) for tight
 * inline status slots (sidebar session rows, Space tabs, subagent rows).
 *
 * Updates `textContent` on the ref directly rather than via React state so
 * multiple concurrent running sessions animate with zero React re-renders.
 */
function BrailleSpinner({
  size,
  label = "Loading...",
  className,
  style,
  ...props
}: BrailleSpinnerProps) {
  const glyphRef = React.useRef<HTMLSpanElement>(null);
  const [prefersReducedMotion, setPrefersReducedMotion] = React.useState(
    getPrefersReducedMotion,
  );

  usePrefersReducedMotionSubscription(setPrefersReducedMotion);

  React.useEffect(() => {
    const node = glyphRef.current;
    if (prefersReducedMotion || !node) return;
    return subscribeGlyphNode(node);
  }, [prefersReducedMotion]);

  const sizeStyle: React.CSSProperties | undefined =
    size !== undefined
      ? {
          width: size,
          height: size,
          fontSize: `${Math.max(10, Math.round(size * 0.9))}px`,
        }
      : undefined;

  return (
    <span
      role="status"
      aria-label={label}
      data-braille-spinner=""
      className={cn(
        "inline-flex shrink-0 items-center justify-center font-mono leading-none select-none",
        className,
      )}
      style={{ ...sizeStyle, ...style }}
      {...props}
    >
      <span ref={glyphRef} aria-hidden="true">
        {BRAILLE_SPINNER_FRAMES[0]}
      </span>
    </span>
  );
}

export { BrailleSpinner };
