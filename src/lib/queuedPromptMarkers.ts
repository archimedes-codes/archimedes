import { imageMarker } from "./chatAttachments";
import {
  applyMarkerEdits,
  reconcile,
  removeMarker,
  seamAwareRange,
  type MarkerSpan,
} from "./draftMarkerLedger";

/**
 * The QUEUED prompt's thumbnail removal (card #102) — the composer's scoped
 * marker rewrite, reused rather than reinvented.
 *
 * `useChatAttachments.removeAttachment` already answers "an attachment left the
 * list" over the draft's marker LEDGER: `reconcile` validates every span against
 * the live text, `removeMarker` picks the doomed span out by identity, and
 * `applyMarkerEdits` splices right-to-left with the seam repair. What it could not
 * do was reach a QUEUED entry, because the spans were dropped at the fork — the
 * ledger now travels on `QueuedPrompt.markerSpans`, so the same six lines work
 * there.
 *
 * THIS EXISTS AS A FUNCTION BECAUSE THE STORE ACTION CANNOT OWN IT.
 * `useQueuedPrompts.removeAttachment` mutates `text` and `attachments` in ONE
 * `set`, and the queue-row editor holds the rewritten text in its OWN local
 * `useState` — a store write cannot reach that cell, so the rewrite has to be
 * computed by the caller and handed back. `QueueRowEditor` does exactly that;
 * everything else (which spans are trustworthy, which range gets spliced, what
 * the seam repair does) is here, so there is ONE implementation of the rule.
 *
 * THE DEGRADE, AND IT IS "REWRITE NOTHING". A row with no `markerSpans` has no
 * evidence about where its markers are, and the only tool that works without
 * evidence is `renumberImageMarkers` — the whole-draft regex that deletes or
 * decrements every `image-<N>` above the removed position, PROSE INCLUDED. It is
 * deliberately NOT called as a fallback: a fallback that corrupts text is worse
 * than no rewrite, because the user cannot tell which of the two they got. The
 * cost of degrading is a marker the user can restore by hand; the cost of the
 * regex is a silently deleted sentence that then ships verbatim through
 * `usePromptQueueFlusher`.
 *
 * A MALFORMED LIST DEGRADES THE SAME WAY, and not by a special case: every rule
 * below is total over junk, because the ledger's own guarantees are what make the
 * splice safe.
 *  - `reconcile` accepts a span only when the text AT ITS OWN OFFSETS holds a
 *    marker of ITS number; otherwise it re-anchors on a unique bounded hit;
 *    otherwise DROPS it. THE DROP IS NOT "any junk offset" — measured, and the
 *    distinction is load-bearing for anyone reading a red test here. A span is
 *    dropped ONLY when the text holds NO unique bounded marker of its number:
 *    `NaN` and an out-of-range number have no marker to find, so they go. A junk
 *    OFFSET on a number the text really does hold (`{n:1,-5,999}` against a draft
 *    with one real `[image-1]`) RE-ANCHORS onto that marker instead, and the
 *    rewrite then proceeds over it. A reversed range or a range past the end is
 *    therefore a RE-ANCHOR, not a drop, whenever the number resolves.
 *  - `removeMarker` / `applyMarkerEdits` are the ledger's own total functions: an
 *    unknown position rewrites nothing, and an edit overlapping its predecessor is
 *    DROPPED rather than spliced.
 * The SAFETY CONCLUSION IS THE SAME EITHER WAY — every path above lands on a
 * rewrite of the markers that really are there, or on no rewrite at all — but the
 * mechanism is per-span and per-number, not "all three junk shapes are dropped".
 * `imageMarker` is the one thing this file re-derives, and only for the
 * SURVIVORS' replacement text — the offsets stay the ledger's.
 */
export function renumberQueuedPromptText(
  text: string,
  spans: readonly MarkerSpan[] | undefined,
  removedAt: number,
): string {
  // No ledger, no rewrite — see THE DEGRADE above. An empty list is the same
  // answer for the same reason, and `removedAt < 1` (an id no longer in the list)
  // is `removeMarker`'s own no-op, so it needs no guard here.
  if (!spans || spans.length === 0) return text;
  // VALIDATE FIRST, exactly as the composer's `removeAttachment` does: every span
  // is checked against the LIVE text before any of them is trusted with an offset.
  const reconciled = reconcile(spans, text);
  const doomed = reconciled.find((s) => s.n === removedAt);
  if (!doomed) {
    // The removed marker's text is gone from the entry (the user edited it away).
    // Nothing to delete, but the survivors above it still shift — the numbers must
    // keep naming the right picture.
    const shifted = reconciled
      .filter((s) => s.n > removedAt)
      .map((s) => ({
        start: s.start,
        end: s.end,
        replacement: imageMarker(s.n - 1),
      }));
    return applyMarkerEdits(text, shifted);
  }
  const survivors = removeMarker(reconciled, removedAt);
  return applyMarkerEdits(text, [
    // The deleted marker's range, extended over its seam.
    { ...seamAwareRange(text, doomed, survivors), replacement: "" },
    // Every survivor above the removed one, renumbered. Their ranges are the
    // MARKER ALONE: seam-extending them would walk into the separator the doomed
    // span's own extended range claims, the two would overlap, and the overlap
    // rule would drop the renumber.
    ...survivors
      .filter((s) => s.n > removedAt - 1)
      .map((s) => ({
        start: s.start,
        end: s.end,
        replacement: imageMarker(s.n),
      })),
  ]);
}