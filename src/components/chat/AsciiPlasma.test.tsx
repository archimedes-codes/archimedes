import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import AsciiPlasma from "./AsciiPlasma";

function stubMatchMedia(reduced = false) {
  vi.stubGlobal(
    "matchMedia",
    (q: string) => ({
      matches: q === "(prefers-reduced-motion: reduce)" ? reduced : false,
      media: q,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }),
  );
}

describe("AsciiPlasma", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("renders the fallback text line when setting is 'off'", () => {
    stubMatchMedia();
    render(<AsciiPlasma setting="off" />);
    expect(screen.getByText("Send a prompt to start")).toBeTruthy();
    expect(screen.queryByTestId("ascii-plasma")).toBeNull();
  });

  it("renders a circular aria-hidden canvas and draws ASCII glyphs", () => {
    stubMatchMedia();
    const fillText = vi.fn();
    const clearRect = vi.fn();
    const setTransform = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
      fillText,
      clearRect,
      setTransform,
      font: "",
      fillStyle: "",
      textBaseline: "",
    } as unknown as CanvasRenderingContext2D);

    render(<AsciiPlasma setting="static" size={240} />);

    const wrapper = screen.getByTestId("ascii-plasma");
    expect(wrapper.getAttribute("aria-hidden")).toBe("true");
    const canvas = wrapper.querySelector("canvas");
    expect(canvas).not.toBeNull();
    expect(canvas!.className).toContain("block");
    expect(clearRect).toHaveBeenCalled();
    expect(fillText).toHaveBeenCalled();
  });

  it("freezes without scheduling rAF when paused is true", () => {
    stubMatchMedia();
    const raf = vi.fn();
    vi.stubGlobal("requestAnimationFrame", raf);
    const fillText = vi.fn();
    const clearRect = vi.fn();
    const setTransform = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
      fillText,
      clearRect,
      setTransform,
      font: "",
      fillStyle: "",
      textBaseline: "",
    } as unknown as CanvasRenderingContext2D);

    render(<AsciiPlasma setting="animated" paused={true} size={240} />);
    expect(screen.getByTestId("ascii-plasma")).toBeTruthy();
    expect(fillText).toHaveBeenCalled();
    expect(raf).not.toHaveBeenCalled();
  });

  it("batches fillStyle writes into a small color palette instead of mutating per cell", () => {
    stubMatchMedia();
    let fillStyleWrites = 0;
    const fillText = vi.fn();
    const ctx = {
      fillText,
      clearRect: vi.fn(),
      setTransform: vi.fn(),
      font: "",
      textBaseline: "",
      set fillStyle(_v: string) {
        fillStyleWrites += 1;
      },
      get fillStyle() {
        return "";
      },
    };
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
      ctx as unknown as CanvasRenderingContext2D,
    );

    render(<AsciiPlasma setting="static" size={240} />);
    expect(fillText.mock.calls.length).toBeGreaterThan(50);
    expect(fillStyleWrites).toBeLessThanOrEqual(16);
  });
});
