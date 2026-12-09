import type { ReactElement } from "react";
import {
  tokenizeInlineMentions,
  type InlineMentionKind,
} from "../../lib/inlineMentions";

/**
 * Styles for each mention kind in the composer's synced `<textarea>` overlay:
 * ZERO horizontal padding/margin/border so glyph advance matches the native
 * `<textarea>` caret 100% pixel-for-pixel; a subtle horizontal `box-shadow`
 * bleed gives the pill look without shifting character positions.
 */
const OVERLAY_STYLES: Record<Exclude<InlineMentionKind, "text">, string> = {
  skill:
    "rounded-[4px] bg-skill-node py-[1px] text-skill-node-foreground [box-shadow:-2px_0_0_var(--color-skill-node),2px_0_0_var(--color-skill-node)] [-webkit-box-decoration-break:clone] [box-decoration-break:clone]",
  agent:
    "rounded-[4px] bg-subagent-node py-[1px] text-subagent-node-foreground [box-shadow:-2px_0_0_var(--color-subagent-node),2px_0_0_var(--color-subagent-node)] [-webkit-box-decoration-break:clone] [box-decoration-break:clone]",
  command:
    "rounded-[4px] bg-command-node py-[1px] text-command-node-foreground [box-shadow:-2px_0_0_var(--color-command-node),2px_0_0_var(--color-command-node)] [-webkit-box-decoration-break:clone] [box-decoration-break:clone]",
  file:
    "rounded-[4px] bg-file-node py-[1px] text-file-node-foreground [box-shadow:-2px_0_0_var(--color-file-node),2px_0_0_var(--color-file-node)] [-webkit-box-decoration-break:clone] [box-decoration-break:clone]",
  // The `#` Task Mention (Task 4). `bg-session-node` is the one role-chip token
  // no other prefix uses, so a card chip is never confusable with a skill, agent,
  // command or path chip — and it is a THEME token, not a literal, so every
  // palette paints it (a `--color-task-node` does not exist in any of the seven).
  task:
    "rounded-[4px] bg-session-node py-[1px] text-session-node-foreground [box-shadow:-2px_0_0_var(--color-session-node),2px_0_0_var(--color-session-node)] [-webkit-box-decoration-break:clone] [box-decoration-break:clone]",
};

/**
 * Styles for each mention kind inside static sent user message bubbles, where
 * real horizontal padding and medium weight are free (no caret alignment needed).
 */
const BUBBLE_STYLES: Record<Exclude<InlineMentionKind, "text">, string> = {
  skill:
    "rounded-md bg-skill-node px-1.5 py-0.5 font-medium text-skill-node-foreground [-webkit-box-decoration-break:clone] [box-decoration-break:clone]",
  agent:
    "rounded-md bg-subagent-node px-1.5 py-0.5 font-medium text-subagent-node-foreground [-webkit-box-decoration-break:clone] [box-decoration-break:clone]",
  command:
    "rounded-md bg-command-node px-1.5 py-0.5 font-medium text-command-node-foreground [-webkit-box-decoration-break:clone] [box-decoration-break:clone]",
  file:
    "rounded-md bg-file-node px-1.5 py-0.5 font-medium text-file-node-foreground [-webkit-box-decoration-break:clone] [box-decoration-break:clone]",
  task:
    "rounded-md bg-session-node px-1.5 py-0.5 font-medium text-session-node-foreground [-webkit-box-decoration-break:clone] [box-decoration-break:clone]",
};

/**
 * Renders prompt text with stylized inline chips for `$skill`, `@agent`,
 * `#task`, `/command`, and file paths using the theme's role-chip palette tokens.
 * Preserves the exact `textContent` verbatim (no added or removed characters).
 */
export function InlineMentionText({
  text,
  mode,
}: {
  text: string;
  mode: "overlay" | "bubble";
}): ReactElement {
  const segments = tokenizeInlineMentions(text);
  const styles = mode === "overlay" ? OVERLAY_STYLES : BUBBLE_STYLES;
  return (
    <>
      {segments.map((segment, index) =>
        segment.kind === "text" ? (
          mode === "bubble" ? (
            stripMarkerBrackets(segment.text)
          ) : (
            segment.text
          )
        ) : (
          <span
            key={index}
            data-mention-chip={segment.kind}
            className={styles[segment.kind]}
          >
            {segment.text}
          </span>
        ),
      )}
    </>
  );
}

/**
 * Drop a complete `[image #N]` marker's square brackets for DISPLAY.
 *
 * DISPLAY ONLY, and the split is deliberate:
 *
 *  - **Bubble.** The marker is machine-inserted text (`imageMarker()` in
 *    `lib/chatAttachments.ts`), so its brackets are syntax a reader does not
 *    need — a sent message reads `image #3`, and the picture it names is beside
 *    it in the attachment strip.
 *  - **Overlay.** The composer's overlay must render the draft BYTE-FOR-BYTE:
 *    its whole purpose is that glyph advance matches the native `<textarea>`
 *    caret "100% pixel-for-pixel" (this file's header). Removing two characters
 *    would slide every following glyph out from under the caret, so the composer
 *    would show a draft that is not the one in the box.
 *  - **The sent text.** Untouched by either. `ChatWorkspace.test.tsx` pins
 *    `"update this [image #1]"`, and the send path's `IMAGE_MARKER_RE` matches
 *    that exact literal to bind a marker to its picture — this function never
 *    runs on anything that is stored or sent.
 *
 * An UNCLOSED marker (`[image #3`, still being typed) has no brackets to close
 * and is left exactly as it is, matching the tokenizer's rule that only a
 * CLOSED span is inert.
 */
function stripMarkerBrackets(value: string): string {
  return value.replace(/\[image (#\d+)\]/g, "image $1");
}
