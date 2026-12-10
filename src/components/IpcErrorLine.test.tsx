import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import {
  MARKER_ONLY_REFUSED_AGENT_CAPABILITY,
  MARKER_ONLY_REFUSED_NOTHING_STAGED,
  IpcErrorLine,
} from "./IpcErrorLine";

/**
 * THE TWO REASONS THE MARKER GUARD REFUSES, and why they are two strings.
 *
 * `!hasImages` is one boolean over two DIFFERENT states of the world, and the
 * refusal has to send the user somewhere different for each:
 *   (a) the session's agent does not advertise `promptCapabilities.image` —
 *       attaching an image CANNOT help, so the only fix is a different agent;
 *   (b) the agent does support images and nothing is staged — attaching an image
 *       IS the fix, and the line that used to be shown here told the user the
 *       opposite ("this session's agent cannot receive images") on the one
 *       surface where that is provably false.
 *
 * MEASURED, because it is the claim these two constants exist to make:
 * `ChatComposer.tsx` and `ScratchpadWorkspace.tsx` both hard-code
 * `const imageCapable = true`, so on those two surfaces `hasImages ===
 * attachments.length > 0` and cause (a) is UNREACHABLE — the old wording named a
 * cause that cannot occur there. `useChatPromptDispatch` reaches both: its
 * `hasImages` arg is capability-derived, and its resume arm re-derives it from
 * the FRESH agent.
 *
 * THE WORDING IS PINNED AS TWO LITERALS HERE AND NOT AS ONE SHARED CONSTANT the
 * four surfaces import, because that sharing is the defect: the constant was
 * identical at all four sites precisely so the guards could be "the same guard",
 * and the guards are the same GUARD while the two of them are not the same REASON.
 * What must stay shared is the shape — every string starts with the same clause
 * (what the draft is) and ends with the same clause (that nothing was sent), and
 * differs only in the middle, which is the cause. That is what the last two tests
 * below assert, and it is stronger than one constant: a cause that was re-labelled
 * cannot hide inside a string the tests already read.
 */
describe("the two marker-refusal reasons", () => {
  it("(a) the agent cannot receive images says so, and blames no missing attachment", () => {
    expect(MARKER_ONLY_REFUSED_AGENT_CAPABILITY).toBe(
      "This prompt is only an image marker, and this session's agent cannot receive images — nothing was sent.",
    );
    // The claim a user would act on: no attachment is being suggested. Matched
    // case-insensitively so "Attach one" could not slip through, and on the VERB
    // rather than the root — "attached" is a past participle and would false-match
    // the other line's "no image is attached".
    expect(MARKER_ONLY_REFUSED_AGENT_CAPABILITY).not.toMatch(/attach/i);
  });

  it("(b) nothing is staged names the missing attachment and does NOT blame the agent", () => {
    expect(MARKER_ONLY_REFUSED_NOTHING_STAGED).toBe(
      "This prompt is only an image marker, and no image is attached — attach one, or type some text. Nothing was sent.",
    );
    // THE POINT OF THE SPLIT: the old line told a user here that their agent
    // could not receive images. Attaching WOULD work, so that sentence had to go.
    expect(MARKER_ONLY_REFUSED_NOTHING_STAGED).not.toContain("cannot receive images");
    // And it has to say what to do about it.
    expect(MARKER_ONLY_REFUSED_NOTHING_STAGED).toContain("attach one");
  });

  it("the two differ ONLY in the cause clause — same opening, same close", () => {
    const OPEN = "This prompt is only an image marker, and ";
    // Case matters here: (a) closes with a lower-case clause after an em dash,
    // (b) starts its own sentence, so the shared claim is matched case-
    // insensitively and NOT anchored to the end of the string — (b)'s last two
    // sentences are the cause and the outcome, and the outcome is what both owe.
    const CLOSE = /nothing was sent\./i;
    for (const line of [
      MARKER_ONLY_REFUSED_AGENT_CAPABILITY,
      MARKER_ONLY_REFUSED_NOTHING_STAGED,
    ]) {
      expect(line.startsWith(OPEN)).toBe(true);
      expect(CLOSE.test(line)).toBe(true);
    }
    // Neither is a hedge over both causes: each names exactly one, so a reader is
    // never left to work out which of the two applies to them.
    expect(MARKER_ONLY_REFUSED_AGENT_CAPABILITY).not.toBe(MARKER_ONLY_REFUSED_NOTHING_STAGED);
  });

  it("renders through IpcErrorLine like any other line", () => {
    render(<IpcErrorLine error={MARKER_ONLY_REFUSED_NOTHING_STAGED} />);
    expect(screen.getByRole("alert").textContent).toBe(
      MARKER_ONLY_REFUSED_NOTHING_STAGED,
    );
  });
});

/**
 * The class STRING via the ATTRIBUTE, not `el.className` — the property is an
 * `SVGAnimatedString` for SVG elements and this component may one day render
 * into a non-`<p>` slot (`SessionStatusMark.test.tsx` has the same note).
 */
function classOf(el: Element): string {
  return el.getAttribute("class") ?? "";
}

describe("IpcErrorLine (the inline IPC error a screen reader hears)", () => {
  it("renders NOTHING for a null error — no empty alert region in the tree", () => {
    const { container } = render(<IpcErrorLine error={null} />);
    expect(container.firstChild).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("renders NOTHING for an undefined error, and for the empty string", () => {
    // `undefined` reaches a caller whose state field is optional; `""` is the
    // falsy value every one of the nine sites already guards on (`{error && …}`),
    // so the component must agree with that guard and stay silent.
    expect(render(<IpcErrorLine error={undefined} />).container.firstChild).toBeNull();
    expect(render(<IpcErrorLine error={""} />).container.firstChild).toBeNull();
    expect(screen.queryAllByRole("alert")).toHaveLength(0);
  });

  it("renders the message inside a role=\"alert\" — the whole point of the component", () => {
    render(<IpcErrorLine error={"permission denied"} />);
    // `getByRole` (not `getByText`): if the attribute is missing this throws for
    // the right reason, and it is the query the migrated sites' tests will use.
    expect(screen.getByRole("alert").textContent).toBe("permission denied");
  });

  it("carries the destructive ink and the small size by default", () => {
    render(<IpcErrorLine error={"boom"} />);
    const cls = classOf(screen.getByRole("alert"));
    expect(cls).toContain("text-destructive");
    expect(cls).toContain("text-ui-sm");
  });

  it("is a <p> by default (the element 9 of 9 migrated sites use today)", () => {
    render(<IpcErrorLine error={"boom"} />);
    expect(screen.getByRole("alert").tagName).toBe("P");
  });

  it("merges a caller's padding WITHOUT dropping text-destructive", () => {
    // The per-site padding (`px-3 pb-2` at PermissionPrompt / AskQuestionCard,
    // `mb-2 px-3` at ChatStream) passes through `className` so rendered spacing
    // is byte-identical to the hand-written line it replaces.
    render(<IpcErrorLine error={"boom"} className="px-3 pb-2" />);
    const cls = classOf(screen.getByRole("alert"));
    expect(cls).toContain("px-3");
    expect(cls).toContain("pb-2");
    expect(cls).toContain("text-destructive");
    expect(cls).toContain("text-ui-sm");
  });

  it("renders EXACTLY the class string the migrated sites hand-wrote", () => {
    // The byte-identical-rendering proof. `cn` is `tailwind-merge`, which can
    // reorder and drop classes, so "contains" is not enough — the three shapes
    // below are the literal strings that sit in the source today, and the
    // merged output must equal them.
    expect(
      renderClass({ className: "px-3 pb-2" }),
    ).toBe("text-ui-sm text-destructive px-3 pb-2");
    expect(
      renderClass({ className: "mb-2 px-3" }),
    ).toBe("text-ui-sm text-destructive mb-2 px-3");
    expect(renderClass({})).toBe("text-ui-sm text-destructive");
  });

  it("lets a caller OVERRIDE the font size (UpdateSection's text-ui-base sites)", () => {
    // UpdateSection.tsx:281 + :291 are `text-ui-base text-destructive`, not
    // `text-ui-sm`. `cn` registers `text-ui-*` as a font-size group
    // (`lib/utils.ts:8-18`) so the caller's `text-ui-base` wins, and
    // `text-destructive` survives because it is a colour, not a size. Asserted
    // on the MERGED STRING: a naive `clsx` concat would leave two sizes in the
    // class list and let CSS specificity decide, and a plain `tailwind-merge`
    // without the extension would let `text-ui-base` eat the colour.
    const cls = renderClass({ className: "text-ui-base" });
    expect(cls).toContain("text-ui-base");
    expect(cls).not.toContain("text-ui-sm");
    expect(cls).toContain("text-destructive");
    // And the exact byte-for-byte output, which is what UpdateSection renders.
    expect(cls).toBe("text-destructive text-ui-base");
  });

  it("keeps the colour when a caller repeats it alongside the size override", () => {
    // The other way UpdateSection could be written (passing its whole current
    // class string). `text-destructive` must not be dropped as a duplicate.
    const cls = renderClass({ className: "text-ui-base text-destructive" });
    expect(cls).toBe("text-ui-base text-destructive");
  });

  it("renders as a <span> when asked, for a site that lives inside a <p>", () => {
    // Element type is a caller choice, not a component decision: a `<p>` inside
    // a `<p>` is invalid HTML and React's parser-recovery would move nodes.
    render(<IpcErrorLine error={"boom"} as="span" />);
    const alert = screen.getByRole("alert");
    expect(alert.tagName).toBe("SPAN");
    expect(alert.textContent).toBe("boom");
    // Same classes either way — the element is orthogonal to the styling.
    expect(classOf(alert)).toBe("text-ui-sm text-destructive");
  });

  /** Renders one line, reads its merged class string, un-mounts it — so the
   * three shapes in a single `it` do not stack up and make `getByRole("alert")`
   * throw on multiple matches. */
  function renderClass(props: { className?: string }): string {
    const { unmount } = render(<IpcErrorLine error={"boom"} {...props} />);
    const cls = classOf(screen.getByRole("alert"));
    unmount();
    return cls;
  }
});
