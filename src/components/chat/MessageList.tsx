import { memo, useMemo, useRef, useEffect, useState, type ReactNode } from "react";
import { Virtuoso, type VirtuosoHandle } from "react-virtuoso";
import { ChevronDown } from "lucide-react";
import MessageBubble from "../MessageBubble";
import ChangesGroupCard from "../ChangesGroupCard";
import AskQuestionCard, { isAskRowRenderable } from "../AskQuestionCard";
import TranscriptFooter, { transcriptFooterIsEmpty } from "./TranscriptFooter";
import EmptyStateFilm from "./EmptyStateFilm";
import { Spinner } from "../ui/spinner";
import { cn } from "../lib/utils";
import type { RenderUnit } from "../../lib/toolGroups";
import type { PermissionPromptData } from "../../store/permissions";
import { useInteractive } from "../../store/interactive";
import type { InteractiveRequestData } from "../../store/interactive";
import type { ChildGate } from "../../hooks/useChildGates";
import { isInlineChildGate } from "../../hooks/useChildGates";
import type { StopReason } from "../../lib/tauri";
import { unitKeys } from "../../lib/transcript/unitKeys";
import { useFirstItemIndex } from "../../hooks/useFirstItemIndex";
import {
  setAttentionFocusRequest,
  type AttentionFocusRequest,
} from "../../lib/attentionFocusSignal";
import {
  isInsideNestedScrollable,
  isTranscriptShort,
  scrollElementToBottom,
} from "./transcriptScrollHelpers";

/** A unit that reads as a TOOL ROW (a tool call, or a folded `Changes` group). */
function isToolUnit(unit: RenderUnit): boolean {
  return unit.kind === "changes-group" || unit.message.kind === "tool-call";
}

interface VirtuosoContext {
  loadingMore: boolean;
  hasMore: boolean;
  activeSessionId: string;
  prompts: PermissionPromptData[];
  stackedAskRequests: InteractiveRequestData[];
  childGates: ChildGate[];
  turnDiffs: { path: string; patch: string }[];
  stopReason: StopReason | undefined;
  inTurn: boolean;
}

function TranscriptHeader({ context }: { context?: VirtuosoContext }) {
  if (!context) return null;
  return (
    <div className="pt-4">
      <div className="flex h-6 items-center justify-center">
        {context.loadingMore ? (
          <Spinner className="size-4 text-foreground-subtle" />
        ) : !context.hasMore ? (
          <p className="text-ui-sm text-foreground-subtlest">
            Start of session
          </p>
        ) : null}
      </div>
    </div>
  );
}

function VirtuosoFooterWrapper({ context }: { context?: VirtuosoContext }) {
  if (!context) return null;
  const isEmpty = transcriptFooterIsEmpty(context);
  return (
    <div className={isEmpty ? "px-4 pb-4" : "px-4 pb-4 pt-3 flex flex-col gap-3"}>
      <TranscriptFooter
        activeSessionId={context.activeSessionId}
        prompts={context.prompts}
        stackedAskRequests={context.stackedAskRequests}
        childGates={context.childGates}
        turnDiffs={context.turnDiffs}
        stopReason={context.stopReason}
        inTurn={context.inTurn}
      />
    </div>
  );
}

const VIRTUOSO_COMPONENTS = {
  Header: TranscriptHeader,
  Footer: VirtuosoFooterWrapper,
};

export interface MessageListProps {
  units: RenderUnit[];
  messageCount?: number;
  activeSessionId: string;
  inTurn: boolean;
  askRequests: InteractiveRequestData[];
  prompts: PermissionPromptData[];
  stackedAskRequests: InteractiveRequestData[];
  childGates: ChildGate[];
  hasPendingRequest: boolean;
  workingOrInTurn: boolean;
  agentState: "working" | "idle" | "blocked" | undefined;
  turnDiffs: { path: string; patch: string }[];
  stopReason: StopReason | undefined;
  hasMore: boolean;
  loadingMore: boolean;
  /** True while a stored session's initial history page is in flight so the
   *  empty-state WebGL film does not flash before the transcript arrives. */
  isLoadingHistory?: boolean;
  generation: number;
  onStartReached: () => void;
  /**
   * The empty-session film's setting (`AppSettings.emptyStateAnimation`),
   * threaded by `ChatStream` from the settings store.
   *
   * OPTIONAL, defaulting to `"off"` — deliberately, and load-bearing. Every
   * pre-existing render of this component in the suite (and every one that
   * intends no film) omits it, and `"off"` makes `EmptyStateFilm` answer
   * synchronously with the pre-feature text line: no WebGL probe, no dynamic
   * `import()` of the scene chunk, no engine. A REQUIRED prop would have to be
   * added to all of those call sites, and a `null` default would make "the app
   * default, animated" the default of a component nobody asked for it in.
   *
   * Read as a prop and NEVER from the settings store: this component subscribes
   * to nothing today, and a store subscription would construct the real film in
   * every existing jsdom test that renders an empty transcript, pulling a WebGL
   * render loop (and, one careless value import away, `three`) into the graph of
   * tests that never intended to touch it. `ChatStream` already consumes the
   * store for `spinnerStyle`, so the reactive path exists above and a Settings
   * change still lands without a reload.
   */
  emptyStateAnimation?: string | null;
  /**
   * One-shot "scroll this transcript to the bottom" from an Attention alert
   * click (ADR 0038/0039's click-to-navigate), threaded by `ChatStream`.
   *
   * A PROP, never a subscription: this component is props-only by design and
   * MUST NOT read stores, so the module-scoped signal is read by `ChatStream`
   * (which already subscribes to everything else here) and handed down. What
   * this file imports from the signal module is its TYPE plus the DRAIN — the
   * consumer clears the pending value it has acted on; it never subscribes.
   *
   * OPTIONAL with a `null` default, deliberately (the `emptyStateAnimation`
   * precedent): every pre-existing render site in the suite omits it, and a
   * REQUIRED prop would have to be added to all of them.
   *
   * `null` means nothing is pending. A request naming a DIFFERENT session is
   * left pending, not dropped — that session's transcript may mount later, and
   * `openSession` is what makes it mount.
   */
  focusRequest?: AttentionFocusRequest | null;
}

const BOTTOM_THRESHOLD = 80;

/**
 * The arrival settle (§6 of the Lock & Follow Model).
 *
 * `SETTLE_PIN_INTERVAL_MS` throttles rather than counts: the pin is a direct
 * `scrollToIndex` like Effect 2, and a count-only bound would let a burst of
 * measurements inside one frame each yank the viewport.
 */
const SETTLE_PIN_INTERVAL_MS = 50;
/** A transcript that never confirms its bottom is not settling — it is stuck. */
const SETTLE_MAX_PINS = 24;
const SETTLE_MAX_DURATION_MS = 1500;
/** How long the arrival ResizeObserver keeps snapping late content growth
 *  (async Shiki highlights, Footer cards, images, font reflow) to the bottom
 *  unless the user scrolls up first. */
const ARRIVAL_OBSERVER_MS = 2500;
/** Brief settle cooldown after a scrollback prepend lands so Virtuoso's own
 *  scroll-position adjustment does not chain-fire back-to-back DB fetches. */
const PREPEND_COOLDOWN_MS = 250;
/** Distance from the top within which a deferred `startReached` still fires
 *  once the post-prepend settle cooldown elapses. */
const PREPEND_TOP_RETRY_PX = 800;

interface TranscriptScrollerProps {
  units: RenderUnit[];
  activeSessionId: string;
  generation: number;
  inTurn: boolean;
  askRequests: InteractiveRequestData[];
  prompts: PermissionPromptData[];
  stackedAskRequests: InteractiveRequestData[];
  childGates: ChildGate[];
  turnDiffs: { path: string; patch: string }[];
  stopReason: StopReason | undefined;
  hasMore: boolean;
  loadingMore: boolean;
  onStartReached: () => void;
  /** See `MessageListProps.focusRequest` — passed straight through. */
  focusRequest?: AttentionFocusRequest | null;
}

/**
 * The non-empty transcript scroll region rendered using `react-virtuoso`.
 *
 * ## Lock & Follow Model
 *
 * 1. **Geometry At-Bottom vs. User Bottom-Lock Intent**:
 *    - `isAtBottomRef` tracks geometric proximity to the transcript bottom
 *      as reported by Virtuoso's `atBottomStateChange` (using `BOTTOM_THRESHOLD`).
 *    - `isBottomLocked` represents the user's intent to stay pinned to the bottom.
 *
 * 2. **Re-Locking by Geometry**:
 *    - Whenever `atBottomStateChange(true)` fires (user scrolls back to bottom,
 *      or programmatic scroll reaches bottom), `isBottomLocked` is set to `true`
 *      and any floating "Scroll to bottom" button is automatically dismissed.
 *
 * 3. **Unlocking by User Intent Only**:
 *    - Bottom-lock is ONLY released (`isBottomLocked = false`) when deliberate
 *      user scroll-up gestures occur (wheel up `deltaY < 0`, touch drag down,
 *      or upward scroll position decrease).
 *    - Short transcripts (content shorter than the viewport) cannot scroll and
 *      will not falsely unlock.
 *    - Gestures inside nested scrollable elements (e.g. code blocks, diff views)
 *      are ignored so scrolling an inner container does not unlock the transcript.
 *    - Gestures that remain within the bottom threshold do not unlock.
 *
 * 4. **Streaming Tail Follow**:
 *    - While `isBottomLocked` is `true`, Effect 2 follows streaming tail changes
 *      (`tailSig`) by issuing `scrollToIndex({ index: "LAST", align: "end" })`.
 *      Rapid tail updates that momentarily trigger `atBottomStateChange(false)`
 *      before layout lands do NOT disengage `isBottomLocked`.
 *
 * 5. **Accessible Focus Handoff**:
 *    - Clicking the floating button re-locks, scrolls to bottom, and explicitly
 *      focuses the scroller container before unmounting so focus does not drop
 *      to `<body>`.
 *
 * 6. **Arrival Settle (re-pin while the transcript is still measuring)**:
 *    - Opening a Space mounts this component with the lock engaged, and the
 *      transcript's height keeps changing after that first jump: rows are
 *      measured against estimates, a code block re-measures when shiki's async
 *      highlight lands, an image loads. `followOutput` reacts to a changed item
 *      COUNT and not to a size change, and react-virtuoso's own size-change
 *      re-anchor is armed ONCE, 100 ms after mount — so a list that grows after
 *      that window stays stranded above the last row WHILE STILL LOCKED, which
 *      means the floating button never appears and the user has to scroll by
 *      hand. While the settle is open, every total-height change re-asserts the
 *      bottom, throttled to one pin per `SETTLE_PIN_INTERVAL_MS`.
 *    - It closes on a GEOMETRICALLY CONFIRMED landing — `atBottomStateChange(true)`
 *      is not enough, because it fires both at `scrollTop: 0` while the initial
 *      location is pending and on a list that has no height yet — on
 *      `startReached` (an older-history prepend owns the anchor from then on, see
 *      `useFirstItemIndex`), and on a pin count / wall-clock bound so a
 *      permanently off-screen tail cannot pin forever. It pins on height
 *      INCREASES only (a shrink clamps `scrollTop`, which `handleScroll` would
 *      read as the user scrolling up) and never fires while unlocked.
 *    - The floating button re-arms it: clicking the button is a second arrival at
 *      the bottom, and the same late measurement can strand it again — with the
 *      lock re-engaged the button is hidden, so nothing else would recover.
 */
function TranscriptScroller({
  units,
  activeSessionId,
  generation,
  inTurn,
  askRequests,
  prompts,
  stackedAskRequests,
  childGates,
  turnDiffs,
  stopReason,
  hasMore,
  loadingMore,
  onStartReached,
  focusRequest = null,
}: TranscriptScrollerProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const scrollerElementRef = useRef<HTMLElement | null>(null);
  const virtuosoRef = useRef<VirtuosoHandle>(null);

  const [isBottomLocked, setIsBottomLocked] = useState(true);
  const isBottomLockedRef = useRef(true);
  isBottomLockedRef.current = isBottomLocked;
  // True once the user deliberately scrolls up or paginates into older history;
  // cleared on Send or clicking the scroll-to-bottom button. While false and
  // bottom-locked, late layout/Shiki/Footer growth snaps flush to the bottom.
  const userDetachedRef = useRef(false);
  const arrivalWindowOpenRef = useRef(false);
  const arrivalObserverRef = useRef<ResizeObserver | null>(null);
  const arrivalTimerRef = useRef<number | null>(null);

  const stopArrivalObserver = () => {
    arrivalWindowOpenRef.current = false;
    if (arrivalObserverRef.current) {
      arrivalObserverRef.current.disconnect();
      arrivalObserverRef.current = null;
    }
    if (arrivalTimerRef.current !== null) {
      window.clearTimeout(arrivalTimerRef.current);
      arrivalTimerRef.current = null;
    }
  };

  const unlockBottom = () => {
    userDetachedRef.current = true;
    stopArrivalObserver();
    setIsBottomLocked(false);
  };

  const startArrivalObserver = () => {
    stopArrivalObserver();
    arrivalWindowOpenRef.current = true;
    arrivalTimerRef.current = window.setTimeout(
      stopArrivalObserver,
      ARRIVAL_OBSERVER_MS,
    );
    if (typeof ResizeObserver === "undefined") return;
    const scroller = getScrollerElement();
    if (!scroller) return;
    const observer = new ResizeObserver(() => {
      if (!isBottomLockedRef.current || userDetachedRef.current) {
        stopArrivalObserver();
        return;
      }
      const el = getScrollerElement();
      scrollElementToBottom(el);
    });
    observer.observe(scroller);
    const viewport = scroller.firstElementChild;
    if (viewport instanceof Element) {
      observer.observe(viewport);
      // In react-virtuoso, `viewport` (`[data-viewport-type="element"]`) is
      // sized to `height: 100%` of the scroller, so its own box never grows;
      // the actual growing elements are its direct children (Header,
      // `[data-testid="virtuoso-item-list"]`, and Footer).
      for (const child of Array.from(viewport.children)) {
        observer.observe(child);
      }
    }
    arrivalObserverRef.current = observer;
  };

  // Hold the scroller at `opacity-0` for Virtuoso's initial 2-frame layout &
  // bottom-jump so the user never sees a flash of unmeasured rows at the wrong
  // scroll offset when switching sessions. Still laid out normally (never
  // `display: none`) so ResizeObserver / scrollToIndex measure accurately.
  const [revealed, setRevealed] = useState(false);
  useEffect(() => {
    startArrivalObserver();
    let raf2: number | null = null;
    const reveal = () => {
      if (isBottomLockedRef.current && !userDetachedRef.current) {
        scrollElementToBottom(getScrollerElement());
      }
      setRevealed(true);
    };
    const raf1 = requestAnimationFrame(() => {
      raf2 = requestAnimationFrame(reveal);
    });
    const fallback = window.setTimeout(reveal, 120);
    return () => {
      stopArrivalObserver();
      cancelAnimationFrame(raf1);
      if (raf2 !== null) cancelAnimationFrame(raf2);
      window.clearTimeout(fallback);
    };
  }, []);

  const isAtBottomRef = useRef(true);

  const getScrollerElement = (): HTMLElement | null => {
    return (
      scrollerElementRef.current ??
      containerRef.current?.querySelector<HTMLElement>(
        '[data-testid="virtuoso-stand-in"], [data-testid="transcript-scroll"]',
      ) ??
      containerRef.current
    );
  };

  const prevLastUserKeyRef = useRef<string | null>(null);
  const keys = useMemo(() => unitKeys(units), [units]);
  const firstItemIndex = useFirstItemIndex(units, activeSessionId, generation);
  const prevFirstItemIndexRef = useRef(firstItemIndex);
  const lastPrependAtRef = useRef(-Infinity);
  const prependRetryTimerRef = useRef<number | null>(null);
  const latestStartReachedPropsRef = useRef({ hasMore, loadingMore, onStartReached });
  latestStartReachedPropsRef.current = { hasMore, loadingMore, onStartReached };

  if (firstItemIndex < prevFirstItemIndexRef.current) {
    lastPrependAtRef.current =
      typeof performance !== "undefined" ? performance.now() : Date.now();
  }
  prevFirstItemIndexRef.current = firstItemIndex;

  // ── The arrival settle (§6) ───────────────────────────────────────────────
  // Open at mount (this component is keyed on `activeSessionId:generation`, so
  // "mounted" IS "the user arrived at a transcript"); closed once landed, on
  // `startReached`, or on the bounds below. A ref, not state: closing must not
  // re-render, and nothing renders from it.
  const settleOpenRef = useRef(true);
  const settlePinsRef = useRef(0);
  const lastSettlePinAtRef = useRef(-Infinity);
  const settleTrailingTimerRef = useRef<number | null>(null);
  const bottomSnapRafRef = useRef<number | null>(null);
  // The last total-list height react-virtuoso reported, `0` until it reports one.
  const lastListHeightRef = useRef(0);
  const settleStartedAtRef = useRef(
    typeof performance !== "undefined" ? performance.now() : 0,
  );

  const clearSettleTimer = () => {
    if (settleTrailingTimerRef.current !== null) {
      window.clearTimeout(settleTrailingTimerRef.current);
      settleTrailingTimerRef.current = null;
    }
  };

  useEffect(() => {
    return () => {
      clearSettleTimer();
      if (bottomSnapRafRef.current !== null) {
        cancelAnimationFrame(bottomSnapRafRef.current);
        bottomSnapRafRef.current = null;
      }
      if (prependRetryTimerRef.current !== null) {
        window.clearTimeout(prependRetryTimerRef.current);
        prependRetryTimerRef.current = null;
      }
    };
  }, []);

  const closeSettle = () => {
    settleOpenRef.current = false;
    clearSettleTimer();
  };

  /**
   * Re-open the settle for a fresh trip to the bottom, resetting the bounds: a
   * re-arm that inherits an exhausted pin count or an expired clock closes on
   * its first height change and does nothing.
   */
  const openSettle = () => {
    clearSettleTimer();
    settleOpenRef.current = true;
    settlePinsRef.current = 0;
    lastSettlePinAtRef.current = -Infinity;
    // Back to "nothing measured yet". The baseline is what distinguishes a growth
    // (can strand) from a shrink (cannot), and a stale one carried across the
    // click makes real growth look like a decrease — so the re-armed settle would
    // never pin. `0` makes the first height after the re-arm count as growth,
    // which costs at most one extra jump to where the user just asked to go.
    lastListHeightRef.current = 0;
    settleStartedAtRef.current =
      typeof performance !== "undefined" ? performance.now() : 0;
  };

  const snapScrollerToAbsoluteBottom = () => {
    if (bottomSnapRafRef.current !== null) {
      cancelAnimationFrame(bottomSnapRafRef.current);
    }
    bottomSnapRafRef.current = requestAnimationFrame(() => {
      bottomSnapRafRef.current = null;
      if (!isBottomLockedRef.current || userDetachedRef.current) return;
      scrollElementToBottom(getScrollerElement());
    });
  };

  /**
   * Close the settle if the scroller can PROVE it has landed. Called only from
   * the `atBottom` branch, and `atBottomStateChange(true)` alone is NOT proof —
   * two measured ways it lies, both observed in a real browser at mount:
   *
   *  1. It publishes `atBottom(true)` at `scrollTop: 0` while the initial
   *     location is still pending (`scrollHeight 48000 / scrollTop 0`).
   *  2. It publishes `atBottom(true)` BEFORE the item list has any height, so
   *     `scrollHeight === clientHeight` and the distance is a VACUOUS 0 — there
   *     is nothing to scroll yet.
   *
   * Trusting either closes the settle before it has pinned anything, which is a
   * guard that passes on the broken thing. So landing requires a box that can
   * actually scroll AND sits within the threshold. The one case allowed through
   * without evidence is an unmeasurable box (`clientHeight <= 0`: pre-layout, or
   * jsdom) — there is no measurement to refuse with.
   */
  const settleConfirmLanding = () => {
    const scroller = getScrollerElement();
    if (!scroller || scroller.clientHeight <= 0) {
      closeSettle();
      return;
    }
    if (scroller.scrollHeight <= scroller.clientHeight) return;
    const distance =
      scroller.scrollHeight - (scroller.scrollTop + scroller.clientHeight);
    if (distance <= BOTTOM_THRESHOLD) closeSettle();
  };

  const executeSettlePin = (now: number) => {
    if (!settleOpenRef.current || !isBottomLockedRef.current) return;
    if (
      settlePinsRef.current >= SETTLE_MAX_PINS ||
      now - settleStartedAtRef.current > SETTLE_MAX_DURATION_MS
    ) {
      closeSettle();
      return;
    }
    lastSettlePinAtRef.current = now;
    settlePinsRef.current += 1;
    virtuosoRef.current?.scrollToIndex({ index: "LAST", align: "end" });
    snapScrollerToAbsoluteBottom();
  };

  const handleTotalListHeightChanged = (height: number) => {
    const previousHeight = lastListHeightRef.current;
    if (!settleOpenRef.current) {
      lastListHeightRef.current = height;
      // Even after the Virtuoso settle closes on the first atBottom(true),
      // keep snapping flush during the post-mount arrival window when late
      // measurements (Shiki highlights, Footer, images) grow the list while
      // the user has never scrolled up.
      if (
        height > previousHeight &&
        isBottomLockedRef.current &&
        !userDetachedRef.current &&
        arrivalWindowOpenRef.current
      ) {
        snapScrollerToAbsoluteBottom();
      }
      return;
    }
    if (!isBottomLockedRef.current) return;
    // INCREASES ONLY, the same restriction react-virtuoso's own size watcher
    // applies (`notAtBottomBecause === "SIZE_INCREASED"`). A shrink cannot strand
    // a locked transcript — the browser clamps `scrollTop` and lands you at the
    // bottom — but a pin issued around one reads back through `handleScroll` as
    // an upward scroll and UNLOCKS, flashing the button the settle exists to
    // make unnecessary. `0` means "nothing measured yet", so the first report of
    // a real height counts as an increase and pins.
    lastListHeightRef.current = height;
    if (height <= previousHeight) return;
    const now =
      typeof performance !== "undefined" ? performance.now() : Date.now();
    if (
      settlePinsRef.current >= SETTLE_MAX_PINS ||
      now - settleStartedAtRef.current > SETTLE_MAX_DURATION_MS
    ) {
      closeSettle();
      return;
    }
    const elapsed = now - lastSettlePinAtRef.current;
    if (elapsed < SETTLE_PIN_INTERVAL_MS) {
      // Schedule a single trailing pin so the final measured height growth
      // inside a throttle window is never silently dropped.
      if (settleTrailingTimerRef.current === null) {
        settleTrailingTimerRef.current = window.setTimeout(() => {
          settleTrailingTimerRef.current = null;
          const t =
            typeof performance !== "undefined" ? performance.now() : Date.now();
          executeSettlePin(t);
        }, SETTLE_PIN_INTERVAL_MS - elapsed);
      }
      return;
    }
    clearSettleTimer();
    executeSettlePin(now);
  };

  const inlineGateCount = childGates.filter(isInlineChildGate).length;
  // Effect 1: Gate cards — scrolls new permission/ask/child gates into view; reacts to gate counts only (not units) so it never fights scroll position.
  useEffect(() => {
    const id = requestAnimationFrame(() => {
      virtuosoRef.current?.scrollToIndex({ index: "LAST", align: "end" });
    });
    return () => cancelAnimationFrame(id);
  }, [prompts.length, stackedAskRequests.length, inlineGateCount]);

  const lastUnit = units[units.length - 1];
  let tailSig = "";
  if (lastUnit) {
    if (lastUnit.kind === "changes-group") {
      tailSig = `changes:${lastUnit.messages.length}`;
    } else {
      const m = lastUnit.message;
      if (m.kind === "agent-text" || m.kind === "agent-thought") {
        tailSig = `${m.kind}:${m.text.length}`;
      } else if (m.kind === "tool-call") {
        tailSig = `tool:${m.id}:${m.status}`;
      } else {
        tailSig = m.kind;
      }
    }
  }

  // Effect 2: Streaming tail growth — follows in-place reply deltas; guarded by isBottomLockedRef so it never pulls a user who scrolled up.
  const prevTailSigRef = useRef<string | null>(null);
  useEffect(() => {
    if (prevTailSigRef.current === null) {
      prevTailSigRef.current = tailSig;
      return;
    }
    if (prevTailSigRef.current !== tailSig) {
      prevTailSigRef.current = tailSig;
      if (isBottomLockedRef.current) {
        virtuosoRef.current?.scrollToIndex({ index: "LAST", align: "end" });
      }
    }
  }, [tailSig]);

  // Effect 3: Send detection — unconditionally jumps to bottom when the user sends a message; fires only on new trailing user units.
  useEffect(() => {
    if (lastUnit && lastUnit.kind === "single" && lastUnit.message.kind === "user") {
      const key = `${lastUnit.message.at}:${lastUnit.message.text}`;
      if (prevLastUserKeyRef.current !== key) {
        prevLastUserKeyRef.current = key;
        userDetachedRef.current = false;
        setIsBottomLocked(true);
        virtuosoRef.current?.scrollToIndex({ index: "LAST", align: "end" });
        snapScrollerToAbsoluteBottom();
      }
    }
  }, [lastUnit]);

  const handleScrollToBottom = () => {
    const scroller = getScrollerElement();
    if (scroller && typeof scroller.focus === "function") {
      if (!scroller.hasAttribute("tabindex")) {
        scroller.setAttribute("tabindex", "-1");
      }
      scroller.focus();
    }
    userDetachedRef.current = false;
    setIsBottomLocked(true);
    openSettle();
    startArrivalObserver();
    virtuosoRef.current?.scrollToIndex({ index: "LAST", align: "end" });
    snapScrollerToAbsoluteBottom();
  };

  // Effect 4: Attention-alert click focus — one-shot, per nonce.
  //
  // NECESSARY, not redundant with Effects 1–3: Effect 1 keys on gate COUNTS
  // (`prompts.length` / `stackedAskRequests.length` / `inlineGateCount`), so a
  // one-gate Session → one-gate Session switch fires NOTHING even though the
  // question moved; and Effect 2 is gated on `isBottomLockedRef`, so a user who
  // had scrolled up lands on the right Session with the question still
  // off-screen. The gate card renders in Virtuoso's `Footer`, so "the question"
  // IS the bottom — which is why this calls the EXISTING `handleScrollToBottom`
  // rather than a second scroll authority (re-lock, re-arm the settle, then the
  // one `scrollToIndex`).
  //
  // `consumedFocusNonceRef` makes consumption idempotent per nonce: the whole
  // workspace re-mounts on a Session switch (and `main.tsx` wraps `App` in
  // StrictMode, which double-mounts), while the signal module is NOT reset by a
  // remount — so without the ref a double mount would scroll twice, and the
  // drain below is what stops a consumed request re-firing on a later,
  // unrelated mount.
  const consumedFocusNonceRef = useRef<number | null>(null);
  useEffect(() => {
    if (!focusRequest) return;
    // Not this transcript. Left PENDING on purpose: `openSession` is what
    // mounts the matching one, and a fresh raise always overwrites.
    if (focusRequest.sessionId !== activeSessionId) return;
    if (consumedFocusNonceRef.current === focusRequest.nonce) return;
    consumedFocusNonceRef.current = focusRequest.nonce;
    // Drain first: the notify this write fires re-renders `ChatStream`, and a
    // request that outlived its scroll would scroll the next mount too.
    setAttentionFocusRequest(null);
    handleScrollToBottom();
    // `handleScrollToBottom` is re-declared every render (as every handler here
    // is — the file uses no `useCallback`), and it reads only refs plus the two
    // stable setters, so calling it from here needs it in no dependency list.
    // `focusRequest`'s OBJECT IDENTITY is the change signal this effect keys on:
    // each raise mints a fresh object, so a new nonce is a new reference.
  }, [focusRequest, activeSessionId]);

  const handleWheel = (e: React.WheelEvent) => {
    if (!isBottomLockedRef.current) return;
    if (e.deltaY < 0) {
      const scroller = getScrollerElement();
      if (isTranscriptShort(scroller)) return;
      if (isInsideNestedScrollable(e.target, scroller, e.deltaY, e.deltaX)) return;

      if (scroller && scroller.clientHeight > 0) {
        const distanceFromBottom =
          scroller.scrollHeight - (scroller.scrollTop + scroller.clientHeight);
        if (
          !isAtBottomRef.current ||
          distanceFromBottom > BOTTOM_THRESHOLD ||
          distanceFromBottom - e.deltaY > BOTTOM_THRESHOLD
        ) {
          unlockBottom();
        }
      } else {
        unlockBottom();
      }
    }
  };

  const touchStartRef = useRef<number | null>(null);
  const handleTouchStart = (e: React.TouchEvent) => {
    touchStartRef.current = e.touches[0]?.clientY ?? null;
  };
  const handleTouchMove = (e: React.TouchEvent) => {
    if (!isBottomLockedRef.current) return;
    if (touchStartRef.current !== null) {
      const currentY = e.touches[0]?.clientY ?? touchStartRef.current;
      const deltaY = currentY - touchStartRef.current;
      if (deltaY > 5) {
        const scroller = getScrollerElement();
        if (isTranscriptShort(scroller)) return;
        if (isInsideNestedScrollable(e.target, scroller, -deltaY)) return;

        if (scroller && scroller.clientHeight > 0) {
          const distanceFromBottom =
            scroller.scrollHeight - (scroller.scrollTop + scroller.clientHeight);
          if (
            !isAtBottomRef.current ||
            distanceFromBottom > BOTTOM_THRESHOLD ||
            distanceFromBottom + deltaY > BOTTOM_THRESHOLD
          ) {
            unlockBottom();
          }
        } else {
          unlockBottom();
        }
      }
    }
  };
  const handleTouchEnd = () => {
    touchStartRef.current = null;
  };

  const prevScrollTopRef = useRef<number | null>(null);
  const prevScrollHeightRef = useRef<number | null>(null);
  const handleScroll = (e: React.UIEvent<HTMLDivElement>) => {
    const scroller = e.currentTarget;
    const currentScrollTop = scroller.scrollTop;
    const currentScrollHeight = scroller.scrollHeight;
    const heightChanged =
      prevScrollHeightRef.current !== null &&
      prevScrollHeightRef.current !== currentScrollHeight;
    if (!isBottomLockedRef.current) {
      prevScrollTopRef.current = currentScrollTop;
      prevScrollHeightRef.current = currentScrollHeight;
      return;
    }
    if (
      !heightChanged &&
      prevScrollTopRef.current !== null &&
      currentScrollTop < prevScrollTopRef.current
    ) {
      if (!isTranscriptShort(scroller)) {
        const distanceFromBottom =
          currentScrollHeight - (currentScrollTop + scroller.clientHeight);
        if (distanceFromBottom > BOTTOM_THRESHOLD) {
          unlockBottom();
        }
      }
    }
    prevScrollTopRef.current = currentScrollTop;
    prevScrollHeightRef.current = currentScrollHeight;
  };

  const virtuosoContext = useMemo<VirtuosoContext>(
    () => ({
      loadingMore,
      hasMore,
      activeSessionId,
      prompts,
      stackedAskRequests,
      childGates,
      turnDiffs,
      stopReason,
      inTurn,
    }),
    [
      loadingMore,
      hasMore,
      activeSessionId,
      prompts,
      stackedAskRequests,
      childGates,
      turnDiffs,
      stopReason,
      inTurn,
    ],
  );

  return (
    <div
      ref={containerRef}
      className="relative flex-1 min-h-0 min-w-0 max-w-full flex flex-col"
      onWheel={handleWheel}
      onTouchStart={handleTouchStart}
      onTouchMove={handleTouchMove}
      onTouchEnd={handleTouchEnd}
    >
      <Virtuoso
        ref={virtuosoRef}
        scrollerRef={(el) => {
          scrollerElementRef.current = el instanceof HTMLElement ? el : null;
        }}
        tabIndex={-1}
        data-testid="transcript-scroll"
        data={units}
        firstItemIndex={firstItemIndex}
        computeItemKey={(index) => `${activeSessionId}:${keys[index - firstItemIndex] ?? index}`}
        initialTopMostItemIndex={{ index: "LAST", align: "end" }}
        alignToBottom
        followOutput={(atBottom) => (isBottomLocked && atBottom ? "auto" : false)}
        atBottomThreshold={BOTTOM_THRESHOLD}
        atBottomStateChange={(atBottom) => {
          isAtBottomRef.current = atBottom;
          if (atBottom) {
            setIsBottomLocked(true);
            settleConfirmLanding();
          } else if (isBottomLockedRef.current && !userDetachedRef.current) {
            // Content growth pushed the bottom below the fold while the user
            // never scrolled up — snap the scroller flush to the bottom.
            snapScrollerToAbsoluteBottom();
          }
        }}
        totalListHeightChanged={handleTotalListHeightChanged}
        onScroll={handleScroll}
        startReached={() => {
          // Only when older history actually exists does a prepend own the
          // scroll anchor (`useFirstItemIndex`). When `hasMore` is false,
          // Virtuoso fires `startReached` on mount whenever row 0 sits inside
          // the overscan window — that must NOT disengage the arrival pin.
          if (hasMore) {
            userDetachedRef.current = true;
            stopArrivalObserver();
            closeSettle();
          }
          const now =
            typeof performance !== "undefined" ? performance.now() : Date.now();
          const elapsed = now - lastPrependAtRef.current;
          if (elapsed < PREPEND_COOLDOWN_MS) {
            if (prependRetryTimerRef.current === null) {
              prependRetryTimerRef.current = window.setTimeout(() => {
                prependRetryTimerRef.current = null;
                const { hasMore: hm, loadingMore: lm, onStartReached: cb } =
                  latestStartReachedPropsRef.current;
                if (!hm || lm) return;
                const scroller = getScrollerElement();
                if (!scroller || scroller.scrollTop < PREPEND_TOP_RETRY_PX) {
                  cb();
                }
              }, PREPEND_COOLDOWN_MS - elapsed);
            }
            return;
          }
          onStartReached();
        }}
        increaseViewportBy={{ top: 800, bottom: 200 }}
        className={cn(
          "flex-1 min-w-0 max-w-full overflow-x-hidden [overflow-anchor:none] focus:outline-none",
          !revealed && "opacity-0",
        )}
        context={virtuosoContext}
        components={VIRTUOSO_COMPONENTS}
        itemContent={(index, unit) => {
          if (!unit) return null;
          const i = index - firstItemIndex;
          const prev = units[i - 1];
          const breathes = i > 0 && prev !== undefined && (isToolUnit(prev) || isToolUnit(unit));
          const paddingClass = i === 0 ? "" : breathes ? "pt-7" : "pt-3";
          // The row wrapper. `paddingClass` is `""` for the FIRST unit, so the old
          // hand-rolled version needed `.trim()` to keep a trailing space out of
          // the attribute. `cn` supplies that for free — `clsx` drops the empty
          // string and `tailwind-merge` emits no gap — which is why the `.trim()`
          // is gone rather than carried over. `MessageList.gap.test.tsx:123` reads
          // this list through `split(/\s+/).filter((c) => /^pt-/)`; a stray leading
          // or trailing space would arrive there as an empty token and the filter
          // would still be right, but the attribute would be dirty for a human
          // reading devtools, so it is asserted below that nothing regressed.
          const wrap = (child: ReactNode) => {
            // DEFENCE-IN-DEPTH, NOT THE FIX. Every call site hands `wrap` a JSX
            // ELEMENT, so this arm never fires today — a child component's own
            // `return null` happens during render, after `wrap` has already built
            // the row (that is exactly why the issue #86 guard lives at the
            // anchored call site, below). This exists only for a FUTURE call site
            // that passes a literal `null`/`undefined` and would otherwise get a
            // padded empty row.
            if (child === null || child === undefined) return null;
            return (
              <div
                data-testid="message-row"
                className={cn("flex min-w-0 max-w-full flex-col px-4", paddingClass)}
              >
                {child}
              </div>
            );
          };
          if (unit.kind === "changes-group") {
            return wrap(<ChangesGroupCard messages={unit.messages} />);
          }
          const message = unit.message;
          if (message.kind === "tool-call") {
            const anchored = askRequests.find(
              (r) => r.source === "main" && r.toolCallId === message.id,
            );
            if (anchored) {
              // THE FIX for issue #86 ("empty/blank instead of hidden"), and it
              // lives HERE at the call site rather than inside `wrap`, because
              // `wrap` receives a JSX ELEMENT: `<AskQuestionCard …/>` is a
              // non-null object and the card's own `return null` happens LATER,
              // during render, where `wrap` cannot observe it. A `child === null`
              // guard in `wrap` alone would compile, pass review, and change
              // nothing. So the row evaluates the SAME predicate the card uses
              // (`isAskRowRenderable` — one rule, two callers; a duplicated
              // condition here is the bug returning) on the request it looks up
              // exactly as the card does (`requests[sessionId]` by `requestId`),
              // and emits NO row when it has nothing to draw: a dismissed request
              // (the anchor's `tool-call` message outlives the answer) or a
              // zero-question one would otherwise stay a padded `px-4` +
              // `pt-3`/`pt-7` div holding nothing.
              //
              // READ ON DEMAND, not subscribed — this component subscribes to
              // nothing today (see the `emptyStateAnimation` doc) and the store
              // read is only ever needed at this moment. It cannot be stale: the
              // `askRequests` prop is derived from THIS SAME store slice by
              // `ChatStream`, so any change to the session's request list
              // re-renders here and re-runs this lookup.
              const request = (
                useInteractive.getState().requests[activeSessionId] ?? []
              ).find((r) => r.requestId === anchored.requestId);
              if (!isAskRowRenderable(request)) return null;
              return wrap(
                <AskQuestionCard
                  sessionId={activeSessionId}
                  requestId={anchored.requestId}
                />,
              );
            }
          }
          return wrap(
            <MessageBubble
              message={message}
              isStreaming={
                message.kind === "agent-thought" && inTurn && i === units.length - 1
              }
              sessionId={activeSessionId}
            />,
          );
        }}
      />
      {!isBottomLocked && (
        <button
          type="button"
          data-testid="scroll-to-bottom-button"
          aria-label="Scroll to bottom"
          onClick={handleScrollToBottom}
          className="absolute bottom-4 left-1/2 -translate-x-1/2 z-10 flex size-9 items-center justify-center rounded-full border border-border bg-card text-foreground shadow-lg transition-transform hover:bg-hover active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary"
        >
          <ChevronDown className="size-5" aria-hidden="true" />
        </button>
      )}
    </div>
  );
}

/**
 * The transcript scroll region: the empty-state hint, the render-unit loop
 * (the `kind`→component dispatch), the stacked permission/`ask` cards, the
 * child gates lifted into this session's transcript, the file summary card,
 * and the stop-reason line.
 *
 * Props-only by design — it MUST NOT read the stores (every value is derived
 * in `ChatStream` and passed down). The one exception is a WRITE, not a read:
 * both branches DRAIN the Attention-alert focus request they have consumed
 * (`setAttentionFocusRequest(null)`), because a consumer that cannot clear the
 * value it acted on leaves the next mount scrolling again. Nothing here ever
 * reads the signal module's state or subscribes to it — `ChatStream` does that
 * and hands the value down as the `focusRequest` prop.
 */
const MessageList = memo(function MessageList({
  units,
  activeSessionId,
  inTurn,
  askRequests,
  prompts,
  stackedAskRequests,
  childGates,
  hasPendingRequest,
  workingOrInTurn,
  agentState,
  turnDiffs,
  stopReason,
  hasMore,
  loadingMore,
  isLoadingHistory = false,
  generation,
  onStartReached,
  emptyStateAnimation = "off",
  focusRequest = null,
}: MessageListProps) {
  const emptyRef = useRef<HTMLDivElement>(null);
  const inlineGateCount = childGates.filter(isInlineChildGate).length;
  // Delay showing the loading spinner by 150ms so fast local SQLite loads
  // never flash a spinner for a single frame before the transcript appears.
  const [showLoadingSpinner, setShowLoadingSpinner] = useState(false);
  useEffect(() => {
    if (!isLoadingHistory) {
      setShowLoadingSpinner(false);
      return;
    }
    const timer = window.setTimeout(() => setShowLoadingSpinner(true), 150);
    return () => window.clearTimeout(timer);
  }, [isLoadingHistory]);

  useEffect(() => {
    if (units.length === 0 && emptyRef.current) {
      emptyRef.current.scrollTop = emptyRef.current.scrollHeight;
    }
    // The EMPTY transcript has no Virtuoso and no `handleScrollToBottom` — and
    // this is the ordinary shape of a click on a STORED session's alert, because
    // the listener runs outside React: `openSession`'s history page has not
    // landed yet, so the first frame this Session renders is the empty branch.
    // Nothing is scrollable there (the gate card is already on screen), so the
    // branch CONSUMES-AND-CLEARS a matching request instead of scrolling: a
    // request that survived this frame would be consumed by a later, unrelated
    // mount and scroll a transcript nobody asked it to.
    if (
      units.length === 0 &&
      focusRequest &&
      focusRequest.sessionId === activeSessionId
    ) {
      setAttentionFocusRequest(null);
    }
  }, [
    units.length,
    prompts.length,
    stackedAskRequests.length,
    inlineGateCount,
    focusRequest,
    activeSessionId,
  ]);

  if (units.length === 0) {
    return (
      <div
        ref={emptyRef}
        data-testid="transcript-scroll"
        className="relative flex-1 flex flex-col gap-3 overflow-y-auto overflow-x-hidden min-w-0 max-w-full p-4"
      >
        {isLoadingHistory ? (
          <div
            data-testid="transcript-loading"
            className="flex flex-1 items-center justify-center"
          >
            {showLoadingSpinner ? (
              <Spinner className="size-4 text-foreground-subtle" />
            ) : null}
          </div>
        ) : (
          !hasPendingRequest &&
          !workingOrInTurn &&
          agentState !== "blocked" && (
            <EmptyStateFilm setting={emptyStateAnimation} />
          )
        )}
        <TranscriptFooter
          activeSessionId={activeSessionId}
          prompts={prompts}
          stackedAskRequests={stackedAskRequests}
          childGates={childGates}
          turnDiffs={turnDiffs}
          stopReason={stopReason}
          inTurn={inTurn}
        />
      </div>
    );
  }

  return (
    <TranscriptScroller
      key={`${activeSessionId}:${generation}`}
      units={units}
      activeSessionId={activeSessionId}
      generation={generation}
      inTurn={inTurn}
      askRequests={askRequests}
      prompts={prompts}
      stackedAskRequests={stackedAskRequests}
      childGates={childGates}
      turnDiffs={turnDiffs}
      stopReason={stopReason}
      hasMore={hasMore}
      loadingMore={loadingMore}
      onStartReached={onStartReached}
      focusRequest={focusRequest}
    />
  );
});

export default MessageList;
