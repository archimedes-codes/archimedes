import type { ReactElement } from "react";
import { cn } from "./lib/utils";

/**
 * The line the marker guard speaks when it drops a NON-EMPTY draft (card #101).
 *
 * FOUR call sites, one constant, because the four guards ARE the same guard —
 * split, and the split is the point (commit `6a07fdf0`). The CURRENT form is TWO
 * `return`s, not the one condition this doc used to quote:
 *
 *   if (!hasImages && rawText === "") return;
 *   if (!hasImages && draftIsMarkerOnly(rawText)) {
 *     addSystemLine(targetSessionId, MARKER_ONLY_REFUSED_LINE);
 *     return;
 *   }
 *
 * in `useChatPromptDispatch` (twice — the send path and the resume arm), in
 * `ChatComposer.submit` (`trimmed` in place of `rawText`, plus the in-composer
 * line) and in `ScratchpadWorkspace.handleSubmit` (which has no transcript
 * channel and renders through `attachmentError`). They were ONE condition until
 * `6a07fdf0` split them at all four sites precisely so the EMPTY half stays a
 * silent no-op: an empty draft has nothing to explain, and merging the two back
 * into `rawText === "" || draftIsMarkerOnly(rawText)` would put the silence back
 * and take the line with it.
 *
 * THE GUARD IS NOT WHAT CHANGED HERE. It is deliberate and fail-closed — shipping
 * the sentence "here is [image-1]" to an agent that receives no image is worse
 * than the empty prompt it blocks — so it is neither widened nor narrowed. What
 * was missing is the SECOND half: the refusal was SILENT, so a marker-only draft
 * on a session whose agent advertises no `promptCapabilities.image` produced no
 * send, no queue entry, no line and no feedback of any kind, and the user's prompt
 * appeared to vanish. The mechanism it now borrows is the `composerLocked` fork's
 * `/compact` case in `send()`: "It gets a VISIBLE line instead of today's dead key
 * — and the draft is left alone."
 *
 * WHY THE WORDING. It names the actual reason — the prompt is only an image
 * marker AND this session's agent cannot receive images — and deliberately avoids
 * "error" / "failed": nothing went wrong, the Client refused on purpose. It is
 * written to read correctly out of BOTH renderers, because the four sites do not
 * share one channel: the three in `useChatPromptDispatch` and `ChatComposer` land
 * a Client-authored line in the session transcript (`useSessions.addSystemLine`,
 * the `/compact` precedent, an `agent_message_chunk` the reducer turns into an
 * `agent-text` row), while `ScratchpadWorkspace` has no transcript of its own and
 * renders refusals through `attachmentError` → `IpcErrorLine` (the component this
 * file owns). "Nothing was sent" is true in both places, which is why the sentence
 * does not name a mechanism.
 *
 * AN EMPTY DRAFT NEVER REACHES IT: the emptiness half of the guard stays a silent
 * no-op, because there is nothing to explain.
 */
export const MARKER_ONLY_REFUSED_LINE =
  "This prompt is only an image marker, and this session's agent cannot receive images — nothing was sent.";

/**
 * The ONE inline IPC-error line: a small destructive-ink sentence that a screen
 * reader actually announces.
 *
 * WHY THIS EXISTS (finding 7). Nine surfaces render the reason an IPC call
 * failed — a permission prompt that would not answer, a sudo modal whose
 * response was rejected, a paste the composer refused, an update check that
 * could not reach the server. All nine rendered it as a bare `<p>` with
 * `text-destructive`, so the error arrived in the visual layer ONLY: no
 * `role="alert"`, no live region, no announcement. A sighted user saw red text
 * appear under their cursor; a screen-reader user did nothing at all and had no
 * way to know the click had failed. This repo already knows that a message the
 * user must react to needs a live region — `SessionStalledBanner.tsx:34` and
 * `NewSessionErrorBanner.tsx:61` are both `role="alert"` strips — so the inline
 * errors were the inconsistency, not a deliberate choice. Migrating onto this
 * component is therefore a BEHAVIOUR CHANGE (nine surfaces gain announcements)
 * and is deliberately committed one site at a time. See ADR 0063 for what the
 * string itself is allowed to say.
 *
 * WHY A COMPONENT AND NOT NINE ATTRIBUTES. The class pair
 * `text-ui-sm text-destructive` was spelled out at every site, and `className`
 * is exactly the thing a hand-written copy gets wrong when it grows a padding
 * (the `cn` merge rules in `lib/utils.ts` are what makes a caller's override
 * behave; a raw template literal has no such rules). One component means the
 * `role` cannot be forgotten at the tenth site.
 *
 * THE `role="alert"` IS NOT FREE, and that is the reason this file is careful
 * about `null`. An `alert` region mounted at page load announces whatever lands
 * in it later; an empty one is noise. So no error → no element at all, which
 * also keeps every site's `{error && …}` guard meaningful rather than doubled.
 * Note `SessionConfigSelect.tsx:261`/`:337` already carry their own
 * `role="alert"` and are NOT migrated here. **No task owns them**: C1 shipped without folding them and
 * C8's change to that file was the `cn()`/edge-constant only, so this duplication is deliberately
 * unowned rather than pending — these are the floating `absolute left-0 top-full` variant, not the
 * inline line this component renders. Do
 * not add a second `IpcErrorLine` to a tree that renders those two spans, or a
 * `getByRole("alert")` in a test starts throwing on multiple matches.
 *
 * `as` EXISTS BECAUSE THE SITES ARE NOT ALL BLOCKS. Every one of the nine is a
 * `<p>` today, so `<p>` is the default and the migrations are element-neutral.
 * The option is here for the site that cannot be a `<p>`: a `<p>` nested in a
 * `<p>` is invalid HTML, React's parser recovery moves the DOM behind the
 * component's back, and the byte-identical-spacing claim would be false. A
 * caller in that position passes `as="span"` rather than restructuring its
 * parent for a11y's sake.
 */
export function IpcErrorLine({
  error,
  className,
  as: Element = "p",
}: {
  /** The message to show — the `describeIpcError(err)` string the caller stored.
   * `null` / `undefined` / `""` render NOTHING (no element, so no empty alert). */
  error: string | null | undefined;
  /** Per-site spacing or size, merged through `cn` so it can override the
   * default font size without dropping the destructive colour. */
  className?: string;
  /** The element to render. `<p>` matches every current site; `"span"` is for a
   * line that has to sit inside a block element. */
  as?: "p" | "span";
}): ReactElement | null {
  if (!error) return null;
  return (
    <Element role="alert" className={cn("text-ui-sm text-destructive", className)}>
      {error}
    </Element>
  );
}
