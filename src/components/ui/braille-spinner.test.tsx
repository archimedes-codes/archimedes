import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
import {
  BRAILLE_SPINNER_FRAMES,
  BRAILLE_SPINNER_INTERVAL_MS,
  BrailleSpinner,
} from "./braille-spinner";

describe("BrailleSpinner", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("renders a status-role single-cell braille glyph and cycles through frames", () => {
    render(<BrailleSpinner size={16} />);
    const el = screen.getByRole("status", { name: "Loading..." });
    expect(el.hasAttribute("data-braille-spinner")).toBe(true);
    expect(el.textContent).toBe(BRAILLE_SPINNER_FRAMES[0]);
    expect(el.style.width).toBe("16px");
    expect(el.style.height).toBe("16px");

    act(() => {
      vi.advanceTimersByTime(BRAILLE_SPINNER_INTERVAL_MS);
    });
    expect(el.textContent).toBe(BRAILLE_SPINNER_FRAMES[1]);

    act(() => {
      vi.advanceTimersByTime(
        BRAILLE_SPINNER_INTERVAL_MS * (BRAILLE_SPINNER_FRAMES.length - 1),
      );
    });
    expect(el.textContent).toBe(BRAILLE_SPINNER_FRAMES[0]);
  });

  it("holds the first frame without advancing when prefers-reduced-motion is set", () => {
    const original = window.matchMedia;
    window.matchMedia = vi.fn().mockImplementation((query: string) => ({
      matches: query === "(prefers-reduced-motion: reduce)",
      media: query,
      onchange: null,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }));
    try {
      render(<BrailleSpinner size={14} />);
      const el = screen.getByRole("status");
      expect(el.textContent).toBe(BRAILLE_SPINNER_FRAMES[0]);
      act(() => {
        vi.advanceTimersByTime(BRAILLE_SPINNER_INTERVAL_MS * 5);
      });
      expect(el.textContent).toBe(BRAILLE_SPINNER_FRAMES[0]);
    } finally {
      window.matchMedia = original;
    }
  });

  it("allows callers to silence announcements via role/aria-hidden overrides", () => {
    const { container } = render(
      <BrailleSpinner size={14} role="presentation" aria-hidden />,
    );
    expect(screen.queryByRole("status")).toBeNull();
    const el = container.firstElementChild as HTMLElement;
    expect(el.getAttribute("aria-hidden")).toBe("true");
    expect(el.hasAttribute("data-braille-spinner")).toBe(true);
  });

  it("shares a single interval timer across multiple mounted spinners and clears it on unmount", () => {
    const { unmount } = render(
      <>
        <BrailleSpinner size={14} label="s1" />
        <BrailleSpinner size={14} label="s2" />
        <BrailleSpinner size={14} label="s3" />
        <BrailleSpinner size={14} label="s4" />
        <BrailleSpinner size={14} label="s5" />
      </>,
    );
    expect(vi.getTimerCount()).toBe(1);
    act(() => {
      vi.advanceTimersByTime(BRAILLE_SPINNER_INTERVAL_MS);
    });
    for (const el of screen.getAllByRole("status")) {
      expect(el.textContent).toBe(BRAILLE_SPINNER_FRAMES[1]);
    }
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
});
