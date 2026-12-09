import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRef } from "react";
import { fireEvent, render, screen } from "@testing-library/react";
import { useTranscriptPageKeys } from "./useTranscriptPageKeys";

function Harness({ onUnlockBottom }: { onUnlockBottom: () => void }) {
  const scrollerRef = useRef<HTMLDivElement>(null);
  useTranscriptPageKeys({
    getScroller: () => scrollerRef.current,
    onUnlockBottom,
  });
  return (
    <div>
      <div ref={scrollerRef} data-testid="scroller" />
      <textarea aria-label="composer" />
    </div>
  );
}

describe("useTranscriptPageKeys", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("smoothly animates scrollTop up on PageUp and down on PageDown even when composer is focused", () => {
    const onUnlockBottom = vi.fn();
    render(<Harness onUnlockBottom={onUnlockBottom} />);
    const scroller = screen.getByTestId("scroller") as HTMLDivElement;
    Object.defineProperty(scroller, "clientHeight", { value: 600, configurable: true });
    Object.defineProperty(scroller, "scrollHeight", { value: 2400, configurable: true });
    scroller.scrollTop = 1000;

    const composer = screen.getByLabelText("composer");
    composer.focus();

    fireEvent.keyDown(composer, { key: "PageUp" });
    expect(onUnlockBottom).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(250);
    expect(Math.round(scroller.scrollTop)).toBe(490);

    fireEvent.keyDown(composer, { key: "PageDown" });
    expect(onUnlockBottom).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(250);
    expect(Math.round(scroller.scrollTop)).toBe(1000);
  });

  it("accumulates rapid PageUp presses smoothly without dropping steps", () => {
    const onUnlockBottom = vi.fn();
    render(<Harness onUnlockBottom={onUnlockBottom} />);
    const scroller = screen.getByTestId("scroller") as HTMLDivElement;
    Object.defineProperty(scroller, "clientHeight", { value: 600, configurable: true });
    Object.defineProperty(scroller, "scrollHeight", { value: 2400, configurable: true });
    scroller.scrollTop = 1500;

    const composer = screen.getByLabelText("composer");
    fireEvent.keyDown(composer, { key: "PageUp" });
    vi.advanceTimersByTime(30);
    fireEvent.keyDown(composer, { key: "PageUp" });

    vi.advanceTimersByTime(250);
    expect(Math.round(scroller.scrollTop)).toBe(480);
  });

  it("does not scroll when focus is inside a dialog", () => {
    const onUnlockBottom = vi.fn();
    render(
      <>
        <Harness onUnlockBottom={onUnlockBottom} />
        <div role="dialog">Modal</div>
      </>,
    );
    const scroller = screen.getByTestId("scroller") as HTMLDivElement;
    Object.defineProperty(scroller, "clientHeight", { value: 600, configurable: true });
    Object.defineProperty(scroller, "scrollHeight", { value: 2400, configurable: true });
    scroller.scrollTop = 1000;

    const dialog = screen.getByRole("dialog");
    fireEvent.keyDown(dialog, { key: "PageUp" });
    vi.advanceTimersByTime(250);
    expect(onUnlockBottom).not.toHaveBeenCalled();
    expect(scroller.scrollTop).toBe(1000);
  });
});
