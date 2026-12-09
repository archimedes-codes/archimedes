import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import MessageList, { type MessageListProps } from "./MessageList";
import type { RenderUnit } from "../../lib/toolGroups";
import type { Message } from "../../store/sessions";

const mockScrollToIndex = vi.fn();
let capturedVirtuosoProps: Record<string, any> = {};

vi.mock("react-virtuoso", async () => {
  const React = await import("react");
  return {
    Virtuoso: React.forwardRef(function MockVirtuoso(props: any, ref: any) {
      capturedVirtuosoProps = props;
      React.useImperativeHandle(ref, () => ({
        scrollToIndex: mockScrollToIndex,
      }));
      return React.createElement(
        "div",
        {
          "data-testid": "virtuoso-stand-in",
          ref: props.scrollerRef,
          onScroll: props.onScroll,
        },
        (props.data ?? []).map((item: any, idx: number) =>
          React.createElement(
            "div",
            { key: idx },
            props.itemContent((props.firstItemIndex ?? 0) + idx, item),
          ),
        ),
      );
    }),
  };
});

function makeProps(overrides: Partial<MessageListProps> = {}): MessageListProps {
  return {
    units: [],
    activeSessionId: "s1",
    inTurn: false,
    askRequests: [],
    prompts: [],
    stackedAskRequests: [],
    childGates: [],
    hasPendingRequest: false,
    workingOrInTurn: false,
    agentState: "idle",
    turnDiffs: [],
    stopReason: undefined,
    hasMore: false,
    loadingMore: false,
    generation: 0,
    onStartReached: vi.fn(),
    ...overrides,
  };
}

const textUnit = (text: string): RenderUnit => ({
  kind: "single",
  message: { kind: "agent-text", text, at: 1 } as Message,
});

beforeEach(() => {
  mockScrollToIndex.mockReset();
  capturedVirtuosoProps = {};
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("MessageList — session loading & scroll stability", () => {
  it("renders a quiet loading spinner instead of the empty-state prompt while initial history is loading", () => {
    render(<MessageList {...makeProps({ units: [], isLoadingHistory: true })} />);
    expect(screen.getByTestId("transcript-loading")).toBeTruthy();
    expect(screen.queryByText(/Send a prompt to start/i)).toBeNull();
  });

  it("fires a trailing settle pin when height grows inside the throttle window", () => {
    render(<MessageList {...makeProps({ units: [textUnit("hello")] })} />);
    // Drain mount's initial gate rAF before measuring settle pins.
    act(() => {
      vi.advanceTimersByTime(20);
    });
    mockScrollToIndex.mockClear();

    act(() => {
      capturedVirtuosoProps.totalListHeightChanged(1000);
    });
    expect(mockScrollToIndex).toHaveBeenCalledTimes(1);

    // Second height increase arrives 10ms later (inside the 50ms window).
    act(() => {
      vi.advanceTimersByTime(10);
      capturedVirtuosoProps.totalListHeightChanged(1600);
    });
    expect(mockScrollToIndex).toHaveBeenCalledTimes(1);

    // After the remaining 40ms elapse, the trailing pin fires so the final
    // height growth is never stranded above the bottom.
    act(() => {
      vi.advanceTimersByTime(45);
    });
    expect(mockScrollToIndex).toHaveBeenCalledTimes(2);
    expect(mockScrollToIndex).toHaveBeenLastCalledWith({
      index: "LAST",
      align: "end",
    });
  });

  it("does not falsely unlock bottom-lock when scrollHeight changes during Virtuoso layout measurement", () => {
    const { container } = render(
      <MessageList {...makeProps({ units: [textUnit("hello")] })} />,
    );
    const scroller = container.querySelector(
      '[data-testid="virtuoso-stand-in"]',
    ) as HTMLElement;

    let scrollHeight = 1000;
    Object.defineProperty(scroller, "clientHeight", {
      value: 500,
      configurable: true,
    });
    Object.defineProperty(scroller, "scrollHeight", {
      get: () => scrollHeight,
      configurable: true,
    });

    fireEvent.scroll(scroller, { target: { scrollTop: 500 } });

    // Virtuoso re-measures rows: scrollHeight changes while scrollTop shifts.
    scrollHeight = 1400;
    fireEvent.scroll(scroller, { target: { scrollTop: 420 } });

    // Should remain locked (no spurious scroll-to-bottom button).
    expect(screen.queryByTestId("scroll-to-bottom-button")).toBeNull();
  });

  it("snaps flush to the bottom if content growth pushes the viewport off-bottom while locked, but stops once the user scrolls up", () => {
    const { container } = render(
      <MessageList {...makeProps({ units: [textUnit("hello")] })} />,
    );
    const scroller = container.querySelector(
      '[data-testid="virtuoso-stand-in"]',
    ) as HTMLElement;
    const scrollTo = vi.fn();
    scroller.scrollTo = scrollTo;

    let scrollHeight = 1000;
    let scrollTop = 500;
    Object.defineProperty(scroller, "clientHeight", {
      value: 500,
      configurable: true,
    });
    Object.defineProperty(scroller, "scrollHeight", {
      get: () => scrollHeight,
      configurable: true,
    });
    Object.defineProperty(scroller, "scrollTop", {
      get: () => scrollTop,
      set: (v: number) => {
        scrollTop = v;
      },
      configurable: true,
    });

    // Initial landing confirms bottom, closing the Virtuoso settle.
    act(() => {
      capturedVirtuosoProps.atBottomStateChange(true);
      vi.advanceTimersByTime(150);
    });
    scrollTo.mockClear();

    // Late async Shiki / Footer growth pushes bottom 400px down while user is still locked.
    scrollHeight = 1400;
    act(() => {
      capturedVirtuosoProps.atBottomStateChange(false);
      vi.advanceTimersByTime(20);
    });
    expect(scrollTo).toHaveBeenCalledWith({ top: 1400 });

    // Once the user scrolls up deliberately, further growth must NOT pull them back down.
    scrollTo.mockClear();
    fireEvent.wheel(container.firstElementChild!, { deltaY: -120 });
    scrollHeight = 1800;
    act(() => {
      capturedVirtuosoProps.atBottomStateChange(false);
      vi.advanceTimersByTime(20);
    });
    expect(scrollTo).not.toHaveBeenCalled();
  });

  it("keeps the arrival bottom-pin active when startReached fires on mount with hasMore=false", () => {
    const { container } = render(
      <MessageList {...makeProps({ units: [textUnit("hello")], hasMore: false })} />,
    );
    const scroller = container.querySelector(
      '[data-testid="virtuoso-stand-in"]',
    ) as HTMLElement;
    const scrollTo = vi.fn();
    scroller.scrollTo = scrollTo;

    let scrollHeight = 1000;
    Object.defineProperty(scroller, "clientHeight", {
      value: 500,
      configurable: true,
    });
    Object.defineProperty(scroller, "scrollHeight", {
      get: () => scrollHeight,
      configurable: true,
    });
    Object.defineProperty(scroller, "scrollTop", {
      value: 500,
      configurable: true,
    });

    // Virtuoso fires startReached immediately when row 0 is within overscan,
    // and confirms initial landing at bottom.
    act(() => {
      capturedVirtuosoProps.startReached();
      capturedVirtuosoProps.atBottomStateChange(true);
      vi.advanceTimersByTime(150);
    });
    scrollTo.mockClear();

    // Late layout growth still snaps flush to the bottom during the arrival window.
    scrollHeight = 1500;
    act(() => {
      capturedVirtuosoProps.totalListHeightChanged(1500);
      vi.advanceTimersByTime(20);
    });
    expect(scrollTo).toHaveBeenCalledWith({ top: 1500 });
  });

  it("throttles chained startReached calls right after a prepend settles and skips when scrollTop moved away from top", () => {
    const onStartReached = vi.fn();
    const initialUnit = textUnit("current");
    const { container, rerender } = render(
      <MessageList
        {...makeProps({ units: [initialUnit], hasMore: true, onStartReached })}
      />,
    );
    const scroller = container.querySelector(
      '[data-testid="virtuoso-stand-in"]',
    ) as HTMLElement;
    Object.defineProperty(scroller, "scrollTop", {
      value: 1200,
      configurable: true,
    });

    // Simulate an older page prepending above `initialUnit`.
    const older1 = textUnit("old 1");
    const older2 = textUnit("old 2");
    rerender(
      <MessageList
        {...makeProps({
          units: [older1, older2, initialUnit],
          hasMore: true,
          onStartReached,
        })}
      />,
    );

    // Immediate chained startReached during cooldown does not fire synchronously.
    act(() => {
      capturedVirtuosoProps.startReached();
    });
    expect(onStartReached).not.toHaveBeenCalled();

    // After cooldown, scrollTop is 1200 (>= 120), so no spurious fetch fires.
    act(() => {
      vi.advanceTimersByTime(650);
    });
    expect(onStartReached).not.toHaveBeenCalled();

    // Once user actually scrolls near the top after cooldown, startReached fires.
    Object.defineProperty(scroller, "scrollTop", {
      value: 40,
      configurable: true,
    });
    act(() => {
      capturedVirtuosoProps.startReached();
    });
    expect(onStartReached).toHaveBeenCalledTimes(1);
  });

  it("ignores spurious mount-time startReached with hasMore=true before initial bottom landing", () => {
    const onStartReached = vi.fn();
    const { container } = render(
      <MessageList
        {...makeProps({
          units: [textUnit("older"), textUnit("latest")],
          hasMore: true,
          onStartReached,
        })}
      />,
    );
    const scroller = container.querySelector(
      '[data-testid="virtuoso-stand-in"]',
    ) as HTMLElement;
    const scrollTo = vi.fn();
    scroller.scrollTo = scrollTo;

    let scrollHeight = 1200;
    Object.defineProperty(scroller, "clientHeight", {
      value: 500,
      configurable: true,
    });
    Object.defineProperty(scroller, "scrollHeight", {
      get: () => scrollHeight,
      configurable: true,
    });
    Object.defineProperty(scroller, "scrollTop", {
      value: 0,
      configurable: true,
    });

    // Virtuoso fires startReached on mount at scrollTop=0 before landing at bottom.
    act(() => {
      capturedVirtuosoProps.startReached();
    });
    expect(onStartReached).not.toHaveBeenCalled();

    // Reveal snaps to the bottom and late layout growth stays pinned.
    act(() => {
      vi.advanceTimersByTime(150);
    });
    expect(scrollTo).toHaveBeenCalledWith({ top: 1200 });

    scrollTo.mockClear();
    scrollHeight = 1800;
    act(() => {
      capturedVirtuosoProps.atBottomStateChange(false);
      vi.advanceTimersByTime(20);
    });
    expect(scrollTo).toHaveBeenCalledWith({ top: 1800 });
  });

  it("does not falsely unlock when Virtuoso adjusts scrollTop downward right after a height change", () => {
    const { container } = render(
      <MessageList {...makeProps({ units: [textUnit("a"), textUnit("b")], hasMore: true })} />,
    );
    const scroller = container.querySelector(
      '[data-testid="virtuoso-stand-in"]',
    ) as HTMLElement;
    const scrollTo = vi.fn();
    scroller.scrollTo = scrollTo;

    let scrollHeight = 2000;
    let scrollTop = 1500;
    Object.defineProperty(scroller, "clientHeight", {
      value: 500,
      configurable: true,
    });
    Object.defineProperty(scroller, "scrollHeight", {
      get: () => scrollHeight,
      configurable: true,
    });
    Object.defineProperty(scroller, "scrollTop", {
      get: () => scrollTop,
      configurable: true,
    });

    // Initial landing at bottom (distance = 0).
    act(() => {
      fireEvent.scroll(scroller);
      capturedVirtuosoProps.totalListHeightChanged(2000);
    });

    // Frame N: Virtuoso measures items and height grows.
    scrollHeight = 2600;
    act(() => {
      capturedVirtuosoProps.totalListHeightChanged(2600);
    });

    // Frame N+1 (16ms later): Virtuoso adjusts scrollTop downward with same scrollHeight.
    scrollTop = 1200;
    act(() => {
      vi.advanceTimersByTime(16);
      fireEvent.scroll(scroller);
      vi.advanceTimersByTime(20);
    });

    // Must NOT unlock (no Scroll to bottom button) and must snap back to bottom.
    expect(screen.queryByRole("button", { name: /scroll to bottom/i })).toBeNull();
    expect(scrollTo).toHaveBeenCalledWith({ top: 2600 });
  });
});
