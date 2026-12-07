import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MessageActionFooter } from "./MessageActionFooter";
import {
  absoluteTimeFromInstant,
  relativeTimeFromInstant,
} from "../../lib/sessionTime";

afterEach(() => {
  vi.useRealTimers();
});

describe("MessageActionFooter", () => {
  it("left-aligns Copy and relative timestamp with hover date/time", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    const sentAt = Date.now() - 5 * 60_000;

    render(<MessageActionFooter text="raw **markdown**" at={sentAt} />);

    const bar = screen.getByTestId("message-actions");
    const barTokens = bar.className.split(/\s+/);
    expect(barTokens).toContain("self-start");
    expect(barTokens).not.toContain("self-end");

    const copyBtn = screen.getByTestId("copy-response");
    expect(bar.contains(copyBtn)).toBe(true);

    const timestamp = screen.getByTestId("message-timestamp");
    expect(bar.contains(timestamp)).toBe(true);
    expect(timestamp.tagName).toBe("TIME");
    expect(timestamp.textContent).toBe(relativeTimeFromInstant(sentAt));
    expect(timestamp.getAttribute("title")).toBe(absoluteTimeFromInstant(sentAt));
    expect(timestamp.getAttribute("dateTime")).toBe(new Date(sentAt).toISOString());

    // Copy precedes timestamp in left-to-right order
    expect(
      copyBtn.compareDocumentPosition(timestamp) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();

    fireEvent.click(copyBtn);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(writeText).toHaveBeenCalledWith("raw **markdown**");
    expect(screen.getByRole("button", { name: "Copied" })).toBeTruthy();
  });

  it("omits the timestamp when `at` is missing or non-positive", () => {
    const { rerender } = render(<MessageActionFooter text="hello" />);
    expect(screen.getByTestId("copy-response")).toBeTruthy();
    expect(screen.queryByTestId("message-timestamp")).toBeNull();

    rerender(<MessageActionFooter text="hello" at={0} />);
    expect(screen.queryByTestId("message-timestamp")).toBeNull();
  });
});

describe("MessageActionFooter — the timestamp keeps moving (Greptile #255 P2)", () => {
  it("advances the relative label as the wall clock passes, without a remount", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-06-01T12:00:00Z"));
    const sentAt = Date.parse("2026-06-01T12:00:00Z");

    render(<MessageActionFooter text="reply" at={sentAt} />);
    // Just sent: the glance reads `now`.
    expect(screen.getByTestId("message-timestamp").textContent).toBe("now");

    // Four minutes pass with nothing re-rendering the row from outside. Advancing
    // the fake timers moves the wall clock too, so one advance is the whole gap.
    act(() => {
      vi.advanceTimersByTime(4 * 60_000);
    });
    expect(screen.getByTestId("message-timestamp").textContent).toBe("4m");
  });

  it("releases its clock subscription on unmount, so no interval outlives the footer", () => {
    vi.useFakeTimers();
    const sentAt = Date.now() - 5 * 60_000;
    const { unmount } = render(<MessageActionFooter text="reply" at={sentAt} />);
    expect(vi.getTimerCount()).toBeGreaterThanOrEqual(1);
    unmount();
    // The footer was the only reader of the shared clock, so its interval is gone.
    expect(vi.getTimerCount()).toBe(0);
  });

  it("subscribes to no clock at all when there is no timestamp", () => {
    vi.useFakeTimers();
    render(<MessageActionFooter text="hello" />);
    expect(vi.getTimerCount()).toBe(0);
  });
});
