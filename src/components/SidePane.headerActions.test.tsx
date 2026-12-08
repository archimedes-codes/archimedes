import { beforeEach, describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import SidePane from "./SidePane";
import { useInteractive } from "../store/interactive";
import { useSessions } from "../store/sessions";
import { resetStores } from "../test/resetStores";

/**
 * THE BARE `headerActions` SLOT — the side pane's own-controls seam.
 *
 * `SidePane`'s five existing props are all INJECTED DATA (`sessionId`,
 * `storedTitleOverride`, `messagesOverride`, `configOptionsOverride`,
 * `onSetConfigOption`), each one existing so a surface that owns its own session
 * lifecycle can hand the pane the data the pane cannot read for itself.
 * `headerActions` is the same shape with a node instead of data: the pane still
 * decides NOTHING about what the controls are — a caller that wants "Save Session"
 * and "Clear" supplies ready-made nodes, because `canPromote` / `canClear` derive
 * from `useScratchpad` and `useSessions`, neither of which the pane reads.
 *
 * THE SHAPE UNDER TEST IS "BARE". The slot renders `{headerActions}` and nothing
 * around it: no wrapper `<div>`. A wrapper would be an element even when the prop
 * is `undefined`, which reddens `SidePane.test.tsx`'s scroll-column child pins
 * (the #86-class "an empty child still eats a `gap` slot" rule) in EVERY case in
 * that file, not just in the cases that pass the prop. So the second case below
 * asserts the negative half in the same column this file measures: with the prop
 * absent the column is byte-identical to what it always was.
 *
 * THE POSITION IS THE OTHER HALF. The slot sits AFTER `<SessionCostLine>` and
 * BEFORE `<ChecklistPanel>`, so a supplied node is a direct child of the scroll
 * column between those two. `SidePane.test.tsx` pins the cost line to be the
 * column child immediately after the title's, which is what rules out pushing the
 * slot between the title and the cost line; this file's cases carry no cost figure
 * and no board, so what they can pin is the bare-slot halves — the node is a
 * DIRECT child of the column (a wrapper reddens `parentElement` and the child
 * count) and it sits after the title's (nesting the controls inside that div
 * reddens the same two).
 *
 * NO `vi.mock("../lib/tauri", …)` HERE, ON PURPOSE. Two reasons, and the second
 * is the one that binds. (1) `src/lib/tauriBarrel.test.ts` pins the number of
 * files that mock the barrel (`toHaveLength(105)`), and that file is not in this
 * change's owned set, so a new mocker would redden a census this change is not
 * allowed to move. (2) The pane's import graph needs no seam: `SidePane.tsx`
 * imports only a TYPE from `../lib/tauri` (erased at runtime),
 * `SessionCostLine` calls no IPC by design, `ChecklistPanel` returns `null` while
 * no board has an open item, and `SessionConfigBlock` reads stores only. The
 * seeded Session below carries no `model`, so the block renders its Model stub and
 * never reaches `listModels`.
 */

const SESSION = "sp-main1";

describe("SidePane — the bare headerActions slot", () => {
  beforeEach(() => {
    // The whole store slice back to its creation state: a seeded board, cost or
    // session would otherwise leak into the next case in this file.
    resetStores();
    useSessions.setState({
      activeSessionId: SESSION,
      sessions: [
        {
          sessionId: SESSION,
          cwd: "/w/alpha",
          capabilities: {},
          archived: false,
          title: "Scratchpad session",
        },
      ],
      historySessions: [],
      archivedSessions: [],
    });
    // No cost, no board: the pane is down to its title + the injected node, which
    // is the frame the order pins read.
    useInteractive.setState({ cost: {}, todos: {} });
  });

  it("renders a supplied node as a scroll-column child AFTER the title and the cost line's slot", () => {
    // The operator's mockup order, in the pane's terms: title → cost → buttons.
    // The cost line renders nothing for a session with no figure, so its slot is
    // occupied by nothing here; the pins below are about the column's ORDER, which
    // holds either way.
    const { container } = render(
      <SidePane
        headerActions={
          <div data-testid="hdr">
            <button type="button">Save Session</button>
            <button type="button">Clear</button>
          </div>
        }
      />,
    );

    const column = container.querySelector(".overflow-y-auto > div") as HTMLElement;
    expect(column).toBeTruthy();

    const title = screen.getByText("Scratchpad session");
    const hdr = screen.getByTestId("hdr");
    const titleIndex = Array.from(column.children).indexOf(title);
    const hdrIndex = Array.from(column.children).indexOf(hdr);
    expect(titleIndex).toBeGreaterThanOrEqual(0);
    expect(hdrIndex).toBeGreaterThanOrEqual(0);

    // AFTER the title, and LAST in the column — with NO cost figure in this
    // session there is nothing between the two but the slot itself. That last-child
    // pin is the one a wrapper `<div>` reddens (a wrapper is still the last child,
    // but `hdr.parentElement` would no longer be the column, and the column would
    // hold three children).
    expect(hdrIndex).toBeGreaterThan(titleIndex);
    expect(column.children[column.children.length - 1]).toBe(hdr);

    // BARE, not wrapped: the node is a DIRECT child of the column, and it is the
    // very node the caller handed over — the pane adds no element of its own
    // around it (a wrapper would be an element that outlives `undefined`).
    expect(hdr.parentElement).toBe(column);
    // The injected node is a DIRECT child and nothing else is: a wrapper `<div>`
    // around the slot would leave `column.children` at three here.
    expect(column.children).toHaveLength(2);
    expect(hdr.textContent).toBe("Save SessionClear");
    expect(screen.getByRole("button", { name: "Save Session" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Clear" })).toBeTruthy();
  });

  it("adds NO column child when the prop is absent (bare `undefined` costs zero nodes)", () => {
    // The load-bearing half, and the reason the slot renders `{headerActions}`
    // rather than a `<div>{headerActions}</div>`: `undefined` as a JSX child
    // renders no node at all, so the column keeps exactly the children it had.
    const { container } = render(<SidePane />);
    const column = container.querySelector(".overflow-y-auto > div") as HTMLElement;
    // One child — the title's div. No cost line (no figure) and no board.
    expect(column.children).toHaveLength(1);
    expect(column.children[0].textContent).toBe("Scratchpad session");
    // And nothing phantom ANYWHERE in the pane's scroll column: no empty controls
    // row, no wrapper around nothing. Scoped to the column rather than the whole
    // document because the config block below the scroller legitimately renders a
    // `<button>` (the Model picker's trigger) — a document-wide count would be
    // pinning that block, not this slot.
    expect(column.querySelectorAll("button")).toHaveLength(0);
    expect(column.innerHTML).toBe(
      '<div class="min-w-0 text-ui-base font-medium leading-snug text-foreground">Scratchpad session</div>',
    );
  });
});