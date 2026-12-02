import { useState } from "react";
import type { Message } from "../lib/sessionTypes";
import type { RenderUnit } from "../lib/toolGroups";
import {
  messageKey,
  prependedUnitCount,
  unitContainsMessage,
} from "../lib/transcript/unitKeys";

export const START_INDEX = 100_000;

function firstMessageOf(units: RenderUnit[]): Message | undefined {
  const first = units[0];
  if (!first) return undefined;
  return first.kind === "changes-group" ? first.messages[0] : first.message;
}

function firstKeyOf(units: RenderUnit[]): string | undefined {
  const msg = firstMessageOf(units);
  return msg ? messageKey(msg) : undefined;
}

/**
 * Derives Virtuoso's `firstItemIndex` to anchor scroll position on prepend.
 *
 * Matches the previous leading unit by exact `Message` reference first (so
 * prepended messages that share a fallback key like `thought:default` can never
 * hijack the anchor), then falls back to `prependedUnitCount` by key.
 *
 * Known rarities:
 * - Unit-shrink: a retraction removes the first unit: the old first key is
 *   gone, `prependedUnitCount` returns 0 and the index is deliberately left unchanged.
 */
export function useFirstItemIndex(
  units: RenderUnit[],
  sessionId: string,
  generation: number,
): number {
  const [state, setState] = useState(() => ({
    sessionId,
    generation,
    firstMessage: firstMessageOf(units),
    firstKey: firstKeyOf(units),
    index: START_INDEX,
  }));

  if (state.sessionId !== sessionId || state.generation !== generation) {
    const nextMessage = firstMessageOf(units);
    const nextKey = nextMessage ? messageKey(nextMessage) : undefined;
    setState({
      sessionId,
      generation,
      firstMessage: nextMessage,
      firstKey: nextKey,
      index: START_INDEX,
    });
    return START_INDEX;
  }

  const currentFirstMessage = firstMessageOf(units);
  const currentFirstKey = currentFirstMessage
    ? messageKey(currentFirstMessage)
    : undefined;
  if (
    currentFirstMessage !== state.firstMessage ||
    currentFirstKey !== state.firstKey
  ) {
    let prepended = 0;
    if (state.firstMessage) {
      const refIdx = units.findIndex((u) =>
        unitContainsMessage(u, state.firstMessage!),
      );
      prepended =
        refIdx >= 0 ? refIdx : prependedUnitCount(state.firstKey, units);
    } else {
      prepended = prependedUnitCount(state.firstKey, units);
    }
    const nextIndex = state.index - prepended;
    setState({
      sessionId,
      generation,
      firstMessage: currentFirstMessage,
      firstKey: currentFirstKey,
      index: nextIndex,
    });
    return nextIndex;
  }

  return state.index;
}
