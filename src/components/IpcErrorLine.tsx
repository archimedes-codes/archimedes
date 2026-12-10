import type { ReactElement } from "react";
import { cn } from "./lib/utils";

/**
 * THE TWO REASONS THE MARKER GUARD REFUSES — one constant per CAUSE, and the split
 * is the finding.
 *
 * The guard is `!hasImages`, and that ONE boolean is true in two states of the
 * world that need opposite advice:
 *
 *   (a) the session's agent does not advertise `promptCapabilities.image`.
 *       Attaching an image CANNOT help. The only fix is a different agent.
 *   (b) the agent does support images, and nothing is staged. Attaching an image
 *       IS the fix, and it is the only thing the user has to do.
 *
 * THE OLD SINGLE STRING NAMED (a) AT ALL FOUR SITES, and (a) is not reachable at
 * two of them. MEASURED: `ChatComposer.tsx:111` and `ScratchpadWorkspace.tsx:228`
 * both hard-code `const imageCapable = true`, so `hasImages` there reduces to
 * `attachments.length > 0` and the guard can only ever trip on cause (b). On the
 * surface `ScratchpadWorkspace` renders — a cold Space, no session row — the
 * sentence "this session's agent cannot receive images" was a claim about a
 * session that does not exist, and it sent the user to change agents when what
 * would have fixed their prompt was one attachment.
 *
 * WHICH CAUSE EACH SURFACE SHOWS, decided by what each site actually KNOWS rather
 * than by which file it is in:
 *
 *   `useChatPromptDispatch.send` (both arms) — KNOWS BOTH. Its `hasImages` arg
 *     comes from `useChatSessionDerivations.imageCapable` =
 *     `agentSupportsImages(activeCapabilities)`, and its resume arm
 *     RE-DERIVES it from the FRESH agent's capabilities. So it picks the string
 *     from the capability it already holds, and `agentSupportsImages(session)`
 *     says which of (a) and (b) is live.
 *   `ChatComposer.submit` — KNOWS ONLY (b). `imageCapable` is the hard-coded
 *     `true`, so cause (a) cannot occur here and the (b) line is the only true
 *     sentence available. It also has a real capability on hand
 *     (`imageCapable`, as a prop) but NOT for the session's agent — so it does not
 *     pretend to.
 *   `ScratchpadWorkspace.handleSubmit` — KNOWS ONLY (b), for the same hard-coded
 *     `true`, and additionally has no session to inspect (a cold Space has no
 *     row yet, which is why it renders through `attachmentError` at all).
 *
 * THE SITES THAT CANNOT DISTINGUISH SAY SO IN A WAY THAT IS TRUE IN BOTH CASES.
 * The two composer surfaces do not hedge into "images are unavailable" — that is
 * the vagueness this replaces, and it would be false at the scratchpad, where
 * images are available and merely absent. Their line states what is OBSERVABLE at
 * both sites (the draft is only a marker; no image is attached) and what the user
 * can do about it (attach one, or type text), which is correct whichever of (a)
 * and (b) is behind it and never claims a capability it cannot see.
 *
 * WHY THE WORDING. It names the actual reason and deliberately avoids "error" /
 * "failed": nothing went wrong, the Client refused on purpose. Both strings are
 * written to read correctly out of BOTH renderers, because the sites do not share
 * one channel: `useChatPromptDispatch` and `ChatComposer` land a Client-authored
 * line in the session transcript (`useSessions.addSystemLine`, the `/compact`
 * precedent, an `agent_message_chunk` the reducer turns into an `agent-text`
 * row), while `ScratchpadWorkspace` has no transcript of its own and renders
 * refusals through `attachmentError` → `IpcErrorLine` (the component this file
 * owns). "Nothing was sent" is true in both, which is why neither sentence names
 * a mechanism.
 *
 * AN EMPTY DRAFT NEVER REACHES EITHER: the emptiness half of the guard stays a
 * silent no-op, because there is nothing to explain.
 *
 * Pinned as two literals in `IpcErrorLine.test.tsx`, including the shared opening
 * and closing clause — a cause re-labelled at one site cannot hide inside a string
 * the other sites' tests already read.
 */

/** Cause (a): the agent cannot receive images, so no attachment would help. */
export const MARKER_ONLY_REFUSED_AGENT_CAPABILITY =
  "This prompt is only an image marker, and this session's agent cannot receive images — nothing was sent.";

/** Cause (b): the agent can, and nothing is staged — so attaching IS the fix. */
export const MARKER_ONLY_REFUSED_NOTHING_STAGED =
  "This prompt is only an image marker, and no image is attached — attach one, or type some text. Nothing was sent.";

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
