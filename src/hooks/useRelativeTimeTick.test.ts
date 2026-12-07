import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, renderHook } from "@testing-library/react";
import {
  RELATIVE_TIME_TICK_MS,
  __resetRelativeTimeTickForTests,
  useRelativeTimeTick,
} from "./useRelativeTimeTick";

/**
 * `useRelativeTimeTick` — ONE shared 60s clock for every visible relative timestamp
 * (Greptile #255 P2: message ages stop updating). The contract is what keeps it
 * cheap: a transcript of many messages must cost ONE interval, not one per row, and
 * that interval must be released when the last reader leaves.
 */
describe("useRelativeTimeTick", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    __resetRelativeTimeTickForTests();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    __resetRelativeTimeTickForTests();
  });

  it("ticks once a minute, so a relative label can advance to the next bucket", () => {
    const { result } = renderHook(() => useRelativeTimeTick());
    const first = result.current;

    act(() => {
      vi.advanceTimersByTime(RELATIVE_TIME_TICK_MS);
    });
    expect(result.current).not.toBe(first);
    expect(RELATIVE_TIME_TICK_MS).toBe(60_000);
  });

  it("holds ONE interval for any number of subscribers, not one per reader", () => {
    const readers = Array.from({ length: 50 }, () => renderHook(() => useRelativeTimeTick()));
    // Fifty readers, one shared clock: exactly one timer in the fake queue.
    expect(vi.getTimerCount()).toBe(1);
    readers.forEach((r) => r.unmount());
  });

  it("clears the interval when the last subscriber unmounts, so nothing leaks", () => {
    const a = renderHook(() => useRelativeTimeTick());
    const b = renderHook(() => useRelativeTimeTick());
    expect(vi.getTimerCount()).toBe(1);

    a.unmount();
    // One reader is still mounted: the clock must keep running for it.
    expect(vi.getTimerCount()).toBe(1);

    b.unmount();
    // The last reader left: the interval is gone.
    expect(vi.getTimerCount()).toBe(0);
  });

  it("starts no timer until something subscribes", () => {
    expect(vi.getTimerCount()).toBe(0);
  });

  it("does not re-render a reader between ticks", () => {
    let renders = 0;
    renderHook(() => {
      renders += 1;
      return useRelativeTimeTick();
    });
    const afterMount = renders;
    act(() => {
      vi.advanceTimersByTime(RELATIVE_TIME_TICK_MS - 1);
    });
    expect(renders).toBe(afterMount);
  });
});
