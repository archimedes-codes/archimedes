import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { TRANSCRIPT_ROW } from "./transcriptRow";
import ToolCallCard from "../ToolCallCard";
import ChangesGroupCard from "../ChangesGroupCard";
import WorkingGroupCard from "../WorkingGroupCard";
import { Reasoning, ReasoningTrigger } from "../Reasoning";

/**
 * Every collapsible row of the transcript — `Thought`, the tool rows (`Ran`,
 * `Edited`, …), `Changes` — is ONE row type: the icon + label ride the
 * transcript's content edge, and nothing else. They previously differed in
 * two ways that made the stream read as two mis-indented columns: the tool
 * rows carried a hover BAND (`h-8` + `px-2` + `hover:bg-surface-hover`) that
 * pushed their icons 8px right of the prose, and made them 32px tall against
 * `Thought`'s 21px. The rows now share the `TRANSCRIPT_ROW` shape (the
 * `Thought` row's own classes) — asserted HERE by token, since jsdom has no
 * layout engine.
 */

function tokens(el: HTMLElement): string[] {
  return el.className.split(/\s+/).filter(Boolean);
}

function stubDom() {
  vi.stubGlobal(
    "matchMedia",
    (q: string) => ({
      matches: false,
      media: q,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }),
  );
  Element.prototype.scrollIntoView = vi.fn();
  HTMLElement.prototype.scrollIntoView = vi.fn();
}

/** The row's toggle element, whichever row type rendered. */
function rowOf(container: HTMLElement): HTMLElement {
  const row =
    container.querySelector<HTMLElement>('[data-testid="reasoning-trigger"]') ??
    container.querySelector<HTMLElement>("button");
  if (!row) throw new Error("no transcript row rendered");
  return row;
}

describe.each([
  [
    "the tool row",
    () =>
      render(
        <ToolCallCard
          title="bash"
          status="completed"
          rawInput={{ command: "ls" }}
        />,
      ),
  ],
  [
    "the Changes row",
    () =>
      render(
        <ChangesGroupCard
          messages={[
            {
              kind: "tool-call",
              id: "e1",
              title: "edit",
              status: "completed",
              rawInput: { path: "/a/b.ts", oldText: "x", newText: "y" },
            },
          ] as never}
        />,
      ),
  ],
  [
    "the Working row",
    () =>
      render(
        <WorkingGroupCard
          messages={[
            {
              kind: "tool-call",
              id: "w1",
              title: "bash",
              status: "completed",
              rawInput: { command: "ls" },
            },
            {
              kind: "tool-call",
              id: "w2",
              title: "read",
              status: "completed",
              rawInput: { path: "/a/b.ts" },
            },
          ] as never}
        />,
      ),
  ],
  [
    "the Thought row",
    () =>
      render(
        <Reasoning>
          <ReasoningTrigger />
        </Reasoning>,
      ),
  ],
])("%s is the shared transcript row", (_name, renderRow) => {
  it("carries the shared row shape", () => {
    stubDom();
    const { container } = renderRow();
    const own = tokens(rowOf(container));
    for (const cls of TRANSCRIPT_ROW.split(" ")) {
      expect(own, _name).toContain(cls);
    }
  });

  it("has NO hover band and NO inset (no background, no padding, no bleed, no fixed height)", () => {
    stubDom();
    const { container } = renderRow();
    const own = tokens(rowOf(container));
    expect(own.filter((c) => c.includes("bg-"))).toEqual([]);
    expect(own.filter((c) => /^-?(m|p)[xy]?-/.test(c))).toEqual([]);
    expect(own.filter((c) => /^h-/.test(c))).toEqual([]);
    expect(own.filter((c) => /^w-/.test(c))).toEqual([]);
  });

  it("reveals its chevron on hover of the ROW (the one hover affordance it keeps)", () => {
    stubDom();
    const { container } = renderRow();
    const row = rowOf(container);
    // The LAST svg is the chevron (the row's leading icon comes first). SVG
    // `className` is an `SVGAnimatedString`, so read the attribute.
    const svgs = row.querySelectorAll("svg");
    const chevron = svgs[svgs.length - 1] as SVGSVGElement;
    expect(row.className).toMatch(/group\/[a-z-]+/);
    const chevronClass = chevron.getAttribute("class") ?? "";
    expect(chevronClass, _name).toContain("opacity-0");
    expect(chevronClass, _name).toMatch(/group-hover\/[a-z-]+:opacity-100/);
  });
});

/**
 * The `as never` fixture above — two tool-call rows with NO `at` and no
 * `startedAt` at all — used to render the Working row's elapsed segment as
 * `NaNm NaNs`: the old guard was `if (diffMs < 1000) return undefined`, and
 * `NaN < 1000` is `false`, so `NaN` walked straight through it into the
 * formatter. The fixture was accidental; this test makes it deliberate. A row
 * whose stamps are missing has no MEASURABLE duration, and the group header
 * omits the segment rather than printing a number.
 *
 * Its own `it()` rather than a fifth `describe.each` entry, because this
 * assertion is about the Working row's duration and not about the shared row
 * shape the other four are about — and because a properly typed fixture needs
 * neither the `as never` cast nor a widened one.
 */
describe("the Working row's elapsed segment", () => {
  it("omits the duration entirely when its members carry no usable stamps", () => {
    stubDom();
    const { container } = render(
      <WorkingGroupCard
        messages={[
          {
            kind: "tool-call",
            id: "w1",
            title: "bash",
            status: "completed",
            rawInput: { command: "ls" },
          },
          {
            kind: "tool-call",
            id: "w2",
            title: "read",
            status: "completed",
            rawInput: { path: "/a/b.ts" },
          },
        ] as never}
      />,
    );

    expect(screen.getByText("Worked")).toBeTruthy();
    const header = screen.getByRole("button").textContent ?? "";
    // THE POINT OF THE TEST: the old output was `Worked·2 steps·NaNm NaNs`.
    expect(header).not.toContain("NaN");
    expect(header).not.toMatch(/second|minute/);
    // The count still renders — an unknown duration removes the SEGMENT, not
    // the row, and not the other facts beside it.
    expect(header).toContain("2 steps");
    // Sanity on the container: nothing NaN leaked into any part of the row.
    expect(container.textContent).not.toContain("NaN");
  });
});
