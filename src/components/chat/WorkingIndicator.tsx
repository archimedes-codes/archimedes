import { useEffect, useState } from "react";
import { BrailleLoader } from "../ui/braille-loader";
import type { BrailleLoaderVariant } from "../../lib/braille-loader";
import { cn } from "../lib/utils";

/**
 * The working indicator: the braille spinner + the rotating quip, the
 * `Compacting` line while a compaction runs, or the waiting line while
 * `blocked`.
 *
 * It supports two presentation variants:
 *   - `"floating"` (default on the main transcript panes — `ChatStream`,
 *     `ChatWorkspace`, `ScratchpadWorkspace`, `TaskAssistantSidecar`): a
 *     content-sized, semi-transparent pill (`rounded-full bg-popover/85
 *     backdrop-blur-md`) anchored at bottom-center over the transcript so
 *     scrolled messages flow all the way to the bottom edge without a
 *     full-width solid cut line. Animates in and out with the M3 floating
 *     pill motion tokens, freezing its last snapshot during exit so the text
 *     does not vanish mid-fade.
 *   - `"inline"` (used inside `SubagentComposer`'s bottom toolbar row): shares
 *     a flex line with action buttons, so `MIN_INDICATOR_WIDTH_CLASS` +
 *     `min-w-0 truncate` on `<p>` keep the spinner intact while the text gives.
 *
 * Props-only: `quip` comes from `useSpinQuip`, which stays in the parent
 * (called unconditionally alongside the other cue hooks).
 */
/**
 * The narrow-row floor: the widest spinner the settings offer must stay fully
 * visible inside this box. Derived, not guessed — every variant ships a braille
 * grid of at most 6 cells (`gridSize` in `lib/braille/variants/*`;
 * `reflected-ripple` is the widest) drawn at this component's fixed
 * `fontSize={14}` in `--font-mono`, whose advance is conventionally 0.6em:
 * 6 × 14 × 0.6 ≈ 50px, so the floor sits one spacing step above it. The test
 * re-derives the same number from the variant table independently, so the two
 * cannot drift apart silently.
 */
export const MIN_INDICATOR_WIDTH_PX = 56;
/**
 * `MIN_INDICATOR_WIDTH_PX` as a CLASS, spelled as a LITERAL and not
 * interpolated from the number: Tailwind v4 finds utilities by scanning SOURCE
 * TEXT for candidate names, so a class assembled at runtime produces a name
 * the scanner never sees and never emits.
 */
export const MIN_INDICATOR_WIDTH_CLASS = "min-w-14";

/** Duration (ms) kept in sync with `--m3-dur-fast-effects` (150ms) so the
 *  floating pill finishes its exit animation before unmounting. */
export const FLOATING_EXIT_MS = 160;

type IndicatorSnapshot =
  | { kind: "blocked" }
  | { kind: "compacting" }
  | { kind: "working"; spinnerStyle: BrailleLoaderVariant; quip: string };

function buildSnapshot(
  agentState: "working" | "idle" | "blocked" | undefined,
  workingOrInTurn: boolean,
  compacting: string | undefined,
  spinnerStyle: BrailleLoaderVariant,
  quip: string,
): IndicatorSnapshot | null {
  if (agentState === "blocked") return { kind: "blocked" };
  if (compacting !== undefined) return { kind: "compacting" };
  if (workingOrInTurn) return { kind: "working", spinnerStyle, quip };
  return null;
}

function prefersReducedMotion(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

function renderIndicatorContent(snapshot: IndicatorSnapshot) {
  if (snapshot.kind === "blocked") {
    return (
      <p className="min-w-0 truncate text-ui-sm text-foreground">
        Waiting for your input…
      </p>
    );
  }
  if (snapshot.kind === "compacting") {
    return (
      <>
        <BrailleLoader
          variant="pulse"
          speed="normal"
          fontSize={14}
          label="Compacting"
          className="shrink-0"
        />
        <p className="min-w-0 truncate text-ui-sm text-foreground">
          Compacting
        </p>
      </>
    );
  }
  return (
    <>
      <BrailleLoader
        variant={snapshot.spinnerStyle}
        speed="normal"
        fontSize={14}
        label="Agent working"
        className="shrink-0"
      />
      <p className="min-w-0 truncate text-ui-sm text-foreground">
        {snapshot.quip}
      </p>
    </>
  );
}

export function WorkingIndicator({
  agentState,
  workingOrInTurn,
  compacting,
  spinnerStyle,
  quip,
  variant = "inline",
  className,
}: {
  agentState: "working" | "idle" | "blocked" | undefined;
  workingOrInTurn: boolean;
  /** The active session's in-flight compaction reason (ADR 0045), or `undefined` when none runs. */
  compacting?: string;
  spinnerStyle: BrailleLoaderVariant;
  quip: string;
  /** `"floating"` renders a content-sized translucent pill anchored at bottom-center; `"inline"` renders a flex item for composer rows. */
  variant?: "inline" | "floating";
  className?: string;
}) {
  const activeSnapshot = buildSnapshot(
    agentState,
    workingOrInTurn,
    compacting,
    spinnerStyle,
    quip,
  );
  const isActive = activeSnapshot !== null;

  // Keep the last visible snapshot mounted briefly during exit so the floating
  // pill can animate out cleanly instead of snapping away or flashing out for
  // a frame between active -> inactive and the effect firing.
  const [prevActiveSnapshot, setPrevActiveSnapshot] =
    useState<IndicatorSnapshot | null>(activeSnapshot);
  const [exitingSnapshot, setExitingSnapshot] =
    useState<IndicatorSnapshot | null>(null);

  if (activeSnapshot !== null) {
    if (
      prevActiveSnapshot === null ||
      prevActiveSnapshot.kind !== activeSnapshot.kind ||
      (activeSnapshot.kind === "working" &&
        prevActiveSnapshot.kind === "working" &&
        (prevActiveSnapshot.quip !== activeSnapshot.quip ||
          prevActiveSnapshot.spinnerStyle !== activeSnapshot.spinnerStyle))
    ) {
      setPrevActiveSnapshot(activeSnapshot);
    }
    if (exitingSnapshot !== null) {
      setExitingSnapshot(null);
    }
  } else if (prevActiveSnapshot !== null) {
    if (variant === "floating" && !prefersReducedMotion()) {
      setExitingSnapshot(prevActiveSnapshot);
    }
    setPrevActiveSnapshot(null);
  }

  useEffect(() => {
    if (exitingSnapshot === null) return;
    const timer = window.setTimeout(() => {
      setExitingSnapshot(null);
    }, FLOATING_EXIT_MS);
    return () => window.clearTimeout(timer);
  }, [exitingSnapshot]);

  const renderedSnapshot =
    activeSnapshot ?? (variant === "floating" ? exitingSnapshot : null);
  if (!renderedSnapshot) {
    return null;
  }

  if (variant === "floating") {
    const isExiting = !isActive;
    return (
      <div
        className={cn(
          "pointer-events-none absolute inset-x-0 bottom-3 z-20 flex justify-center px-4",
          className,
        )}
      >
        <div
          data-testid="working-indicator"
          data-state={isExiting ? "exiting" : "open"}
          className={cn(
            "flex w-fit max-w-full items-center gap-2 rounded-full border border-m3-outline-variant/70 bg-popover/85 px-3.5 py-1.5 shadow-sm backdrop-blur-md",
            MIN_INDICATOR_WIDTH_CLASS,
            isExiting ? "m3-floating-pill-exit" : "m3-floating-pill-enter",
          )}
        >
          {renderIndicatorContent(renderedSnapshot)}
        </div>
      </div>
    );
  }

  return (
    <div
      className={cn(
        "flex flex-1 items-center gap-2",
        MIN_INDICATOR_WIDTH_CLASS,
        className,
      )}
      data-testid="working-indicator"
    >
      {renderIndicatorContent(renderedSnapshot)}
    </div>
  );
}
