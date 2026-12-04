import { useState } from "react";
import {
  normalizeVariant,
  pickRandomVariant,
  RANDOM_SPINNER_STYLE,
  type BrailleLoaderVariant,
} from "../lib/braille-loader";

/**
 * Resolves the active working-indicator braille spinner variant from the
 * persisted `settings.spinnerStyle` and the current rotating thinking `quip`.
 *
 * - UNSET (`null` / absent) means **random** — the app's shipped default. It
 *   takes the same path as the explicit `"random"` sentinel below, so the
 *   default and the picker's Random option cannot drift into two behaviours.
 * - For any fixed variant, returns the normalized variant deterministically. A
 *   value outside the vocabulary (a hand-edited `settings.json`) normalizes to
 *   `breathe` via `normalizeVariant` — the no-clamping-on-read rule: the
 *   backend stores the string verbatim, so the fallback lives HERE, at the use
 *   site.
 * - For `"random"` (or unset), holds a randomly selected variant and picks a
 *   fresh (non-repeating) variant on the exact render frame whenever `quip`
 *   changes — keeping the spinner rotation locked to the thinking text rotation.
 */
export function useSpinnerStyle(
  configuredStyle: string | null | undefined,
  quip: string,
  deps?: { rand?: () => number },
): BrailleLoaderVariant {
  const rand = deps?.rand ?? Math.random;
  // Unset IS random, so one value drives both and they cannot diverge.
  const style = configuredStyle ?? RANDOM_SPINNER_STYLE;
  const [state, setState] = useState<{
    quip: string;
    variant: BrailleLoaderVariant;
  }>(() => ({
    quip,
    variant: pickRandomVariant(undefined, rand),
  }));

  if (state.quip !== quip) {
    const nextVariant =
      style === RANDOM_SPINNER_STYLE
        ? pickRandomVariant(state.variant, rand)
        : state.variant;
    setState({ quip, variant: nextVariant });
    if (style === RANDOM_SPINNER_STYLE) {
      return nextVariant;
    }
  }

  if (style === RANDOM_SPINNER_STYLE) {
    return state.variant;
  }
  return normalizeVariant(style);
}
