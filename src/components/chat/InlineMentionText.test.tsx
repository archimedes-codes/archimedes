import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { InlineMentionText } from "./InlineMentionText";

/** The `[data-mention-chip]` kinds painted, in order. */
const chips = (container: HTMLElement): string[] =>
  [...container.querySelectorAll("[data-mention-chip]")].map(
    (n) => `${n.getAttribute("data-mention-chip")}:${n.textContent}`,
  );

describe("InlineMentionText — the `[image #N]` marker", () => {
  it("chips the marker as its OWN kind in both modes, brackets and all", () => {
    // The marker is a machine-inserted reference to a staged attachment, so it
    // earns the same treatment a `$skill` or `?file` earns: a chip of its own
    // kind, painted by its own theme token. It is NOT a task chip — that was the
    // original defect — and the whole `[image #3]` literal is the chip's text, so
    // no mode-specific bracket stripping is needed any more.
    const input = "look at [image #3] and #t12";

    const bubble = render(<InlineMentionText text={input} mode="bubble" />);
    expect(chips(bubble.container)).toEqual(["image:[image #3]", "task:#t12"]);
    expect(bubble.container.textContent).toBe(input);

    const overlay = render(<InlineMentionText text={input} mode="overlay" />);
    expect(chips(overlay.container)).toEqual(["image:[image #3]", "task:#t12"]);
    // The overlay renders the draft BYTE-FOR-BYTE: its purpose is that glyph
    // advance matches the native `<textarea>` caret, so no character may be added
    // or dropped here.
    expect(overlay.container.textContent).toBe(input);
  });

  it("leaves an unclosed marker unchipped, so its `#3` is still a task", () => {
    // `[image #3` under the caret has no closing bracket, so the tokenizer never
    // masks it and the `#` reads as a card token — the shape
    // `chatAttachments.ts` documents as a real open token.
    const { container } = render(
      <InlineMentionText text="look at [image #3" mode="bubble" />,
    );
    expect(chips(container)).toEqual(["task:#3"]);
    expect(container.textContent).toBe("look at [image #3");
  });
});