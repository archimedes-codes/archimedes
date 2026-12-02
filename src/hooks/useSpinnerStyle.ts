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
 * - For any fixed variant (or `null` / absent → `"typing"`), returns the
 *   normalized variant deterministically.
 * - For `"random"`, holds a randomly selected variant and picks a fresh
 *   (non-repeating) variant on the exact render frame whenever `quip` changes
 *   — keeping the spinner rotation locked to the thinking text rotation.
 */
export function useSpinnerStyle(
  configuredStyle: string | null | undefined,
  quip: string,
  deps?: { rand?: () => number },
): BrailleLoaderVariant {
  const rand = deps?.rand ?? Math.random;
  const [state, setState] = useState<{
    quip: string;
    variant: BrailleLoaderVariant;
  }>(() => ({
    quip,
    variant: pickRandomVariant(undefined, rand),
  }));

  if (state.quip !== quip) {
    const nextVariant =
      configuredStyle === RANDOM_SPINNER_STYLE
        ? pickRandomVariant(state.variant, rand)
        : state.variant;
    setState({ quip, variant: nextVariant });
    if (configuredStyle === RANDOM_SPINNER_STYLE) {
      return nextVariant;
    }
  }

  if (configuredStyle === RANDOM_SPINNER_STYLE) {
    return state.variant;
  }
  return normalizeVariant(configuredStyle ?? "typing");
}
