import { useSyncExternalStore } from "react";

/**
 * The shared relative-time clock (Greptile #255 P2: message ages stop updating).
 *
 * A relative label such as `5m` or `now` is computed once, at render, from
 * `Date.now()`. A row that renders and then sits still never recomputes it, so a
 * reply marked `now` keeps that label for hours. The fix is to re-render the rows
 * that show a relative time once a minute.
 *
 * It is NOT one timer per message. A long transcript is many rows, and a
 * `setInterval` in each one would be hundreds of timers that all wake together. So
 * there is ONE module-level interval, shared by every reader:
 *
 *  - the interval starts when the subscriber count goes `0 → 1` and is cleared when
 *    it drops `1 → 0`, so an idle app holds no timer at all;
 *  - the snapshot is the current minute tick, which changes once per interval, so a
 *    reader re-renders on the tick and not between ticks;
 *  - the snapshot is a plain number, so `useSyncExternalStore` compares it by value
 *    and an unchanged tick never re-renders anyone.
 *
 * A reader that wants the instant it re-rendered at can read `Date.now()` itself.
 * The hook's return value is only a change-detector, which is why it is the tick
 * count and not a timestamp the caller might mistake for a stable reference.
 */
export const RELATIVE_TIME_TICK_MS = 60_000;

let tick = 0;
let subscriberCount = 0;
let intervalId: ReturnType<typeof setInterval> | null = null;
const listeners = new Set<() => void>();

function emit(): void {
  tick += 1;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  subscriberCount += 1;
  if (subscriberCount === 1) {
    intervalId = setInterval(emit, RELATIVE_TIME_TICK_MS);
  }
  return () => {
    if (!listeners.delete(listener)) return;
    subscriberCount -= 1;
    if (subscriberCount === 0 && intervalId !== null) {
      clearInterval(intervalId);
      intervalId = null;
    }
  };
}

function getSnapshot(): number {
  return tick;
}

/**
 * Re-renders the caller once a minute, from one shared interval. Call it in any
 * component that shows a relative time (`relativeTimeFromInstant`) so that label
 * advances with the wall clock.
 */
export function useRelativeTimeTick(): number {
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}

/**
 * Test seam: return the clock to its pristine state, so a test that asserts on the
 * interval count does not inherit a subscriber left mounted by an earlier test.
 * `cleanup()` unmounts the readers, which runs the unsubscribe path; this clears
 * whatever is left over (a leaked subscriber, a stale interval) so the next test
 * starts from zero.
 */
export function __resetRelativeTimeTickForTests(): void {
  if (intervalId !== null) clearInterval(intervalId);
  intervalId = null;
  subscriberCount = 0;
  listeners.clear();
  tick = 0;
}
