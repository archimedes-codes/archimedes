import { renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import {
  brailleLoaderVariants,
  pickRandomVariant,
  RANDOM_SPINNER_STYLE,
} from "../lib/braille-loader";
import { useSpinnerStyle } from "./useSpinnerStyle";

// rand: () => 0 always lands on index 0 ("breathe"), and on re-roll (when
// "breathe" is excluded) lands on index 0 of the filtered pool ("pulse").
const zeroRand = { rand: () => 0 };
const V0 = brailleLoaderVariants[0]!;
const V1 = brailleLoaderVariants[1]!;

describe("pickRandomVariant", () => {
  it("returns a valid brailleLoaderVariant and never repeats exclude", () => {
    const first = pickRandomVariant(undefined, zeroRand.rand);
    expect(first).toBe(V0);
    const second = pickRandomVariant(first, zeroRand.rand);
    expect(second).toBe(V1);
    expect(second).not.toBe(first);
  });
});

describe("useSpinnerStyle", () => {
  it("resolves fixed styles and falls back to RANDOM when unset", () => {
    // Unset is random now (it used to be the fixed `typing`), so it takes the
    // same path as the `"random"` sentinel: with `rand → 0` the first render
    // lands on index 0 of the gallery, and it re-picks when the quip rotates.
    const { result, rerender } = renderHook(
      ({ style, quip }: { style: string | null | undefined; quip: string }) =>
        useSpinnerStyle(style, quip, zeroRand),
      { initialProps: { style: null as string | null | undefined, quip: "Q1" } },
    );
    expect(result.current).toBe(V0);

    // Unset and the explicit sentinel are the SAME behaviour, not two defaults.
    const explicit = renderHook(
      ({ quip }: { quip: string }) =>
        useSpinnerStyle(RANDOM_SPINNER_STYLE, quip, zeroRand),
      { initialProps: { quip: "Q1" } },
    );
    expect(explicit.result.current).toBe(result.current);

    // A rotating quip re-picks, exactly as the sentinel does.
    rerender({ style: null, quip: "Q2" });
    expect(result.current).toBe(V1);
    expect(result.current).not.toBe(V0);

    rerender({ style: "pendulum", quip: "Q3" });
    expect(result.current).toBe("pendulum");

    // An out-of-vocabulary value still normalizes — the no-clamping-on-read
    // rule lives HERE at the use site, because the backend stores the string
    // verbatim.
    rerender({ style: "unknown-variant", quip: "Q4" });
    expect(result.current).toBe("breathe");
  });

  it("changes to a different random variant every time the thinking text changes", () => {
    const { result, rerender } = renderHook(
      ({ quip }: { quip: string }) =>
        useSpinnerStyle(RANDOM_SPINNER_STYLE, quip, zeroRand),
      { initialProps: { quip: "Working..." } },
    );
    expect(brailleLoaderVariants).toContain(result.current);
    expect(result.current).toBe(V0);

    // Same quip on re-render: spinner stays put.
    rerender({ quip: "Working..." });
    expect(result.current).toBe(V0);

    // Quip rotates: spinner immediately switches to a different variant.
    rerender({ quip: "Reticulating multi-dimensional splines..." });
    expect(result.current).toBe(V1);
    expect(result.current).not.toBe(V0);

    // Quip rotates again: switches again (never repeats V1).
    rerender({ quip: "Blaming a mysterious DNS issue like we always do..." });
    expect(result.current).toBe(V0);
    expect(result.current).not.toBe(V1);
  });
});
