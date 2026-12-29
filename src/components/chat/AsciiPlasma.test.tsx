import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PALETTES, plasmaStopsFor } from "../../lib/palettes";
import { useSettings } from "../../store/settings";
import { makeSettings } from "../../test/fixtures";
import { resetStores } from "../../test/resetStores";
import AsciiPlasma from "./AsciiPlasma";

function stubMatchMedia({
  reduced = false,
  prefersDark = true,
}: { reduced?: boolean; prefersDark?: boolean } = {}) {
  vi.stubGlobal(
    "matchMedia",
    (q: string) => ({
      matches:
        q === "(prefers-reduced-motion: reduce)"
          ? reduced
          : q === "(prefers-color-scheme: dark)"
            ? prefersDark
            : false,
      media: q,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }),
  );
}

function parseRgba(style: string): { r: number; g: number; b: number; a: number } {
  const match = /^rgba\((\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\)$/.exec(style);
  if (!match) throw new Error(`Unexpected fillStyle: ${style}`);
  return {
    r: Number(match[1]),
    g: Number(match[2]),
    b: Number(match[3]),
    a: Number(match[4]),
  };
}

function perceivedLuma({ r, g, b }: { r: number; g: number; b: number }): number {
  return (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
}

function installRecordingCanvas() {
  const styles: string[] = [];
  const fillText = vi.fn();
  const clearRect = vi.fn();
  const setTransform = vi.fn();
  const ctx = {
    fillText,
    clearRect,
    setTransform,
    font: "",
    textBaseline: "",
    set fillStyle(v: string) {
      styles.push(v);
    },
    get fillStyle() {
      return styles[styles.length - 1] ?? "";
    },
  };
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
    ctx as unknown as CanvasRenderingContext2D,
  );
  return { styles, fillText, clearRect, setTransform };
}

describe("AsciiPlasma", () => {
  afterEach(() => {
    cleanup();
    resetStores();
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
    const { fillText, clearRect } = installRecordingCanvas();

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
    const { fillText } = installRecordingCanvas();

    render(<AsciiPlasma setting="animated" paused={true} size={240} />);
    expect(screen.getByTestId("ascii-plasma")).toBeTruthy();
    expect(fillText).toHaveBeenCalled();
    expect(raf).not.toHaveBeenCalled();
  });

  it("batches fillStyle writes into a small color palette instead of mutating per cell", () => {
    stubMatchMedia();
    const { styles, fillText } = installRecordingCanvas();

    render(<AsciiPlasma setting="static" size={240} />);
    expect(fillText.mock.calls.length).toBeGreaterThan(50);
    expect(styles.length).toBeLessThanOrEqual(16);
  });

  it("publishes valid 3-stop hex plasma colors for every registered palette and mode", () => {
    for (const palette of PALETTES) {
      for (const mode of palette.modes) {
        const stops = plasmaStopsFor(palette.id, mode);
        expect(stops).toHaveLength(3);
        for (const hex of stops) {
          expect(hex).toMatch(/^#[0-9a-f]{6}$/i);
        }
      }
    }
  });

  it("incorporates the active palette's colors and repaints live when palette changes", () => {
    stubMatchMedia();
    useSettings.getState().setSettings(makeSettings({ theme: "dark", palette: "default" }));
    const { styles } = installRecordingCanvas();

    render(<AsciiPlasma setting="static" size={240} />);
    const defaultStyles = styles.slice();
    expect(defaultStyles.length).toBeGreaterThan(0);

    // Everforest dark is sage/aqua/amber (green-dominant) vs Default dark's violet/magenta/peach.
    act(() => {
      useSettings.getState().setSettings(makeSettings({ theme: "dark", palette: "everforest" }));
    });
    const everforestStyles = styles.slice(defaultStyles.length);
    expect(everforestStyles.length).toBeGreaterThan(0);
    expect(everforestStyles).not.toEqual(defaultStyles);

    const everforestParsed = everforestStyles.map(parseRgba);
    // Everforest dark's signature sage/aqua stops have strong green relative to red+blue.
    const avgGreen =
      everforestParsed.reduce((sum, c) => sum + c.g, 0) / everforestParsed.length;
    const defaultParsed = defaultStyles.map(parseRgba);
    const defaultAvgGreen =
      defaultParsed.reduce((sum, c) => sum + c.g, 0) / defaultParsed.length;
    expect(avgGreen).toBeGreaterThan(defaultAvgGreen);
  });

  it("uses darker, higher-opacity strokes in light mode so the plasma stays visible on light surfaces", () => {
    stubMatchMedia();
    useSettings.getState().setSettings(makeSettings({ theme: "dark", palette: "default" }));
    const dark = installRecordingCanvas();
    const { unmount } = render(<AsciiPlasma setting="static" size={240} />);
    const darkParsed = dark.styles.map(parseRgba);
    unmount();

    useSettings.getState().setSettings(makeSettings({ theme: "light", palette: "default" }));
    const light = installRecordingCanvas();
    render(<AsciiPlasma setting="static" size={240} />);
    const lightParsed = light.styles.map(parseRgba);

    expect(darkParsed.length).toBeGreaterThan(0);
    expect(lightParsed.length).toBeGreaterThan(0);

    const maxLightLuma = Math.max(...lightParsed.map(perceivedLuma));
    const maxDarkLuma = Math.max(...darkParsed.map(perceivedLuma));
    const maxLightA = Math.max(...lightParsed.map((c) => c.a));
    const maxDarkA = Math.max(...darkParsed.map((c) => c.a));

    expect(maxLightLuma).toBeLessThan(maxDarkLuma);
    expect(maxLightA).toBeGreaterThan(maxDarkA);
  });

  it("repaints with the light palette when settings flip from dark to light while mounted", () => {
    stubMatchMedia();
    useSettings.getState().setSettings(makeSettings({ theme: "dark", palette: "catppuccin" }));
    const { styles } = installRecordingCanvas();

    render(<AsciiPlasma setting="static" size={240} />);
    const beforeCount = styles.length;
    expect(beforeCount).toBeGreaterThan(0);
    const darkMaxA = Math.max(...styles.map((s) => parseRgba(s).a));

    act(() => {
      useSettings.getState().setSettings(makeSettings({ theme: "light", palette: "catppuccin" }));
    });

    const afterStyles = styles.slice(beforeCount).map(parseRgba);
    expect(afterStyles.length).toBeGreaterThan(0);
    expect(Math.max(...afterStyles.map((c) => c.a))).toBeGreaterThan(darkMaxA);
  });

  it("renders light Alucard plasma for Dracula in light mode and respects OS light preference under 'system'", () => {
    stubMatchMedia({ prefersDark: false });
    useSettings.getState().setSettings(makeSettings({ theme: "light", palette: "dracula" }));
    const alucard = installRecordingCanvas();
    const { unmount } = render(<AsciiPlasma setting="static" size={240} />);
    // Alucard is a light palette, so peak alpha exceeds dark mode's 0.25 ceiling.
    expect(Math.max(...alucard.styles.map((s) => parseRgba(s).a))).toBeGreaterThan(0.25);
    unmount();

    useSettings.getState().setSettings(makeSettings({ theme: "system", palette: "default" }));
    const systemLight = installRecordingCanvas();
    render(<AsciiPlasma setting="static" size={240} />);
    // Light mode peak alpha exceeds dark mode's 0.25 ceiling.
    expect(Math.max(...systemLight.styles.map((s) => parseRgba(s).a))).toBeGreaterThan(0.25);
  });
});
