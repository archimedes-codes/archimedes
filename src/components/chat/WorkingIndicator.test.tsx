import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  FLOATING_EXIT_MS,
  MIN_INDICATOR_WIDTH_CLASS,
  WorkingIndicator,
} from "./WorkingIndicator";

function mockReducedMotion(matches: boolean) {
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    configurable: true,
    value: vi.fn().mockImplementation((query: string) => ({
      matches: query === "(prefers-reduced-motion: reduce)" ? matches : false,
      media: query,
      onchange: null,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    })),
  });
}

describe("WorkingIndicator", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    mockReducedMotion(false);
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("renders null when idle and not working", () => {
    render(
      <WorkingIndicator
        agentState="idle"
        workingOrInTurn={false}
        spinnerStyle="braille"
        quip="Thinking…"
        variant="floating"
      />,
    );
    expect(screen.queryByTestId("working-indicator")).toBeNull();
  });

  it("renders the floating variant as a content-sized translucent pill centered at the bottom", () => {
    render(
      <WorkingIndicator
        agentState="working"
        workingOrInTurn={true}
        spinnerStyle="braille"
        quip="Pondering…"
        variant="floating"
      />,
    );

    const pill = screen.getByTestId("working-indicator");
    expect(pill.getAttribute("data-state")).toBe("open");
    expect(pill.className).toContain("w-fit");
    expect(pill.className).toContain("rounded-full");
    expect(pill.className).toContain("bg-popover/85");
    expect(pill.className).toContain("backdrop-blur-md");
    expect(pill.className).toContain("m3-floating-pill-enter");
    expect(pill.textContent).toContain("Pondering…");

    const wrapper = pill.parentElement;
    expect(wrapper?.className).toContain("pointer-events-none");
    expect(wrapper?.className).toContain("absolute");
    expect(wrapper?.className).toContain("justify-center");
    expect(wrapper?.className).toContain("bottom-3");
  });

  it("animates out without unmounting early, freezes the last label, and unmounts after FLOATING_EXIT_MS", () => {
    const { rerender } = render(
      <WorkingIndicator
        agentState="working"
        workingOrInTurn={true}
        spinnerStyle="braille"
        quip="First quip"
        variant="floating"
      />,
    );

    const pillBeforeExit = screen.getByTestId("working-indicator");
    expect(pillBeforeExit.getAttribute("data-state")).toBe("open");

    rerender(
      <WorkingIndicator
        agentState="idle"
        workingOrInTurn={false}
        spinnerStyle="braille"
        quip="Changed while idle"
        variant="floating"
      />,
    );

    const pillDuringExit = screen.getByTestId("working-indicator");
    // Same DOM node stays mounted across open -> exiting (no flash).
    expect(pillDuringExit).toBe(pillBeforeExit);
    expect(pillDuringExit.getAttribute("data-state")).toBe("exiting");
    expect(pillDuringExit.className).toContain("m3-floating-pill-exit");
    expect(pillDuringExit.textContent).toContain("First quip");

    act(() => {
      vi.advanceTimersByTime(FLOATING_EXIT_MS - 1);
    });
    expect(screen.queryByTestId("working-indicator")).not.toBeNull();

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(screen.queryByTestId("working-indicator")).toBeNull();
  });

  it("cancels exit and returns to open if reactivated during the exit window", () => {
    const { rerender } = render(
      <WorkingIndicator
        agentState="working"
        workingOrInTurn={true}
        spinnerStyle="braille"
        quip="Turn 1"
        variant="floating"
      />,
    );

    rerender(
      <WorkingIndicator
        agentState="idle"
        workingOrInTurn={false}
        spinnerStyle="braille"
        quip="Turn 1"
        variant="floating"
      />,
    );
    expect(
      screen.getByTestId("working-indicator").getAttribute("data-state"),
    ).toBe("exiting");

    act(() => {
      vi.advanceTimersByTime(FLOATING_EXIT_MS / 2);
    });

    rerender(
      <WorkingIndicator
        agentState="working"
        workingOrInTurn={true}
        spinnerStyle="braille"
        quip="Turn 2"
        variant="floating"
      />,
    );

    const pill = screen.getByTestId("working-indicator");
    expect(pill.getAttribute("data-state")).toBe("open");
    expect(pill.className).toContain("m3-floating-pill-enter");
    expect(pill.textContent).toContain("Turn 2");

    act(() => {
      vi.advanceTimersByTime(FLOATING_EXIT_MS * 2);
    });
    expect(screen.queryByTestId("working-indicator")).not.toBeNull();
  });

  it("unmounts immediately when prefers-reduced-motion is enabled", () => {
    mockReducedMotion(true);

    const { rerender } = render(
      <WorkingIndicator
        agentState="working"
        workingOrInTurn={true}
        spinnerStyle="braille"
        quip="Thinking…"
        variant="floating"
      />,
    );
    expect(screen.queryByTestId("working-indicator")).not.toBeNull();

    rerender(
      <WorkingIndicator
        agentState="idle"
        workingOrInTurn={false}
        spinnerStyle="braille"
        quip="Thinking…"
        variant="floating"
      />,
    );
    expect(screen.queryByTestId("working-indicator")).toBeNull();
  });

  it("renders the inline variant without floating chrome and unmounts immediately", () => {
    const { rerender } = render(
      <WorkingIndicator
        agentState="working"
        workingOrInTurn={true}
        spinnerStyle="braille"
        quip="Inline work"
        variant="inline"
      />,
    );

    const inline = screen.getByTestId("working-indicator");
    expect(inline.className).toContain("flex-1");
    expect(inline.className).toContain(MIN_INDICATOR_WIDTH_CLASS);
    expect(inline.className).not.toContain("rounded-full");

    rerender(
      <WorkingIndicator
        agentState="idle"
        workingOrInTurn={false}
        spinnerStyle="braille"
        quip="Inline work"
        variant="inline"
      />,
    );
    expect(screen.queryByTestId("working-indicator")).toBeNull();
  });

  it("shows blocked and compacting labels in floating mode", () => {
    const { rerender } = render(
      <WorkingIndicator
        agentState="blocked"
        workingOrInTurn={false}
        spinnerStyle="braille"
        quip="Ignored"
        variant="floating"
      />,
    );
    expect(screen.getByTestId("working-indicator").textContent).toContain(
      "Waiting for your input…",
    );

    rerender(
      <WorkingIndicator
        agentState="idle"
        workingOrInTurn={false}
        compacting="auto"
        spinnerStyle="braille"
        quip="Ignored"
        variant="floating"
      />,
    );
    expect(screen.getByTestId("working-indicator").textContent).toContain(
      "Compacting",
    );
  });
});
