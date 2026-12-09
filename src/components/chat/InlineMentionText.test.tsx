import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { InlineMentionText } from "./InlineMentionText";

describe("InlineMentionText — the `[image #N]` marker", () => {
  it("renders the marker's brackets away in a BUBBLE, and keeps them in the OVERLAY", () => {
    // The marker is machine-inserted text (`imageMarker()` in
    // `lib/chatAttachments.ts`), so its square brackets are syntax the reader
    // does not need — a sent bubble shows `image #3`.
    //
    // THE OVERLAY MUST NOT. `InlineMentionText`'s overlay mode exists so its
    // glyph advance matches the native `<textarea>` caret "100% pixel-for-pixel"
    // (its own header says so), and dropping two characters there would slide
    // every following glyph out from under the caret — the composer would render
    // a draft that is not the draft in the box. So this is display-only, and the
    // overlay keeps the literal byte-for-byte.
    //
    // The SENT text is untouched either way: `ChatWorkspace.test.tsx` pins
    // `"update this [image #1]"`, and the send path's `IMAGE_MARKER_RE` matches
    // that exact literal to bind a marker to its picture.
    const bubble = render(
      <InlineMentionText text="look at [image #3] and #t12" mode="bubble" />,
    );
    expect(bubble.container.textContent).toBe("look at image #3 and #t12");
    expect(bubble.container.textContent).not.toContain("[");
    expect(bubble.container.textContent).not.toContain("]");
    // The real card mention still chips, and the marker's `#3` still does not.
    expect(
      [...bubble.container.querySelectorAll("[data-mention-chip]")].map(
        (n) => n.textContent,
      ),
    ).toEqual(["#t12"]);

    const overlay = render(
      <InlineMentionText text="look at [image #3] and #t12" mode="overlay" />,
    );
    expect(overlay.container.textContent).toBe(
      "look at [image #3] and #t12",
    );
  });
});