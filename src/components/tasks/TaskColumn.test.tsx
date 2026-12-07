import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { TaskColumn } from "./TaskColumn";
import { ARCHIVE_STAGE_SLUG } from "../../lib/archiveStage";
import {
  STAGE_COLUMN_ATTRIBUTE,
  type DragCardHandlers,
  type DropTargetHandlers,
} from "../../hooks/useDragCard";
import type { StageWithTasks, TaskCardView, TaskRow } from "../../lib/tauri";

/**
 * `TaskColumn` — the ONE render site of a board column, and the file that owns the
 * **condensed Archive arm** (ADR 0124).
 *
 * ## Why a new file (and why it is not bolted onto `TasksBoard.test.tsx`)
 *
 * `TasksBoard.test.tsx` sits at 943 code lines against ADR 0112's 1,000-line test
 * gate, and that gate is a RATCHET the ledger may not be regenerated to accommodate a
 * feature. ADR 0113's mirror rule is the sanctioned answer and it applies twice over
 * here: `TaskColumn.tsx` had NO test sibling at all, and the subject of these cases —
 * what one column renders, and which of its two arms is live — is the column's, not
 * the board's. The board's own suite keeps the wiring cases (a drop that arrives
 * through `useDragCard` reaches `moveTask`); this file pins the arm.
 *
 * ## Why NOTHING is mocked
 *
 * `TaskColumn` is presentational: it takes its column and every callback as props,
 * reads no store and calls no IPC, so there is no seam to fake — the same shape
 * `components/tasks/TaskDetailProperties.test.tsx` argues for. That is also why this
 * file is NOT one of the barrel mockers `lib/tauriBarrel.test.ts` counts: adding a
 * `vi.mock("../lib/tauri")` here would be theatre and would move a pinned census for a
 * file that proves nothing about the wire.
 *
 * ## The hazard these cases exist for
 *
 * The collapsed arm replaces a `w-72` column with a `w-14` strip. Two things must
 * survive that swap and neither is visible from the board's suite:
 *
 *  - **the drop contract.** `useDragCard`'s hit test resolves a pointer over
 *    `document.querySelectorAll("[data-stage-slug]")`, so the attribute AND the spread
 *    `columnDrop` have to sit on the collapsed root too. A strip that rendered a plain
 *    button would make the Archive invisible to a drag and un-archiving by drag would
 *    die — with the board's five drag cases still green, because none of them has an
 *    Archive. This file passes a `columnDrop` whose handlers are spies, so a collapsed
 *    arm that dropped the spread reddens HERE rather than in a real drag.
 *  - **`useDragReorder`'s `ids`.** The hook must keep receiving the FULL
 *    `column.tasks` slice in both arms; an arm that handed it the rendered (empty)
 *    slice would renumber cards nobody dragged, because `sort_order` is per-Space. The
 *    reorder case below is the observable proof: the whole slice comes back.
 */

const SPACE = "/w/alpha";

const task = (id: string, number: number, stageSlug: string): TaskRow => ({
  id,
  spacePath: SPACE,
  number,
  title: `Card ${number}`,
  body: null,
  specPath: null,
  stageSlug,
  sortOrder: number - 1,
  createdAt: 1,
  updatedAt: 1,
  // REQUIRED on the wire type since ADR 0124, derived in the read from `stage_slug`.
  archived: stageSlug === ARCHIVE_STAGE_SLUG,
  tags: "",
});

const card = (id: string, number: number, stageSlug: string): TaskCardView => ({
  task: task(id, number, stageSlug),
  sessions: [],
  costUsd: null,
  artifactKeys: [],
  ready: false,
  readySessions: [],
});

const column = (slug: string, cards: TaskCardView[]): StageWithTasks => ({
  stage: {
    spacePath: SPACE,
    slug,
    label: slug[0]!.toUpperCase() + slug.slice(1),
    sortOrder: 5,
    onEnter: "none",
    onEnterSkill: null,
    nextSlugs: null,
    auto: false,
    promptPrefix: null,
  },
  tasks: cards,
});

/** The whole-slice reorder callback and the drop-target handlers, both spies: the
 *  first answers "which slice did the hook hold", the second "did the collapsed arm
 *  keep the spread". Returned per render so a case can read its own calls.
 *
 *  `spacePath` is a parameter and not a constant because the per-Space expand case
 *  below has to render the SAME instance against two Spaces, which is exactly what
 *  `TasksBoard` does: it keys columns by `stage.slug` and the slug `archive` is the
 *  same string in every Space, so a Space switch RE-RENDERS this instance rather than
 *  mounting a new one. `rerender` is handed back for the same reason. */
function harness(columnValue: StageWithTasks, spacePath: string = SPACE) {
  const onReorder = vi.fn();
  const columnDrop: DropTargetHandlers = {
    onDragOver: vi.fn(),
    onDrop: vi.fn(),
  };
  const cardDrag = (): DragCardHandlers => ({
    draggable: true,
    onDragStart: vi.fn(),
    onDragOver: vi.fn(),
    onDrop: vi.fn(),
    onDragEnd: vi.fn(),
  });
  const view = render(
    <TaskColumn
      spacePath={spacePath}
      column={columnValue}
      over={false}
      draggingTaskId={null}
      cardDrag={cardDrag}
      columnDrop={columnDrop}
      onOpenSession={() => {}}
      onOpenTask={() => {}}
      sessionStatusFor={() => null}
      readyFor={() => false}
      launchStepFor={() => undefined}
      onReorder={onReorder}
    />,
  );
  const rerenderTo = (next: StageWithTasks, nextSpace: string): void => {
    view.rerender(
      <TaskColumn
        spacePath={nextSpace}
        column={next}
        over={false}
        draggingTaskId={null}
        cardDrag={cardDrag}
        columnDrop={columnDrop}
        onOpenSession={() => {}}
        onOpenTask={() => {}}
        sessionStatusFor={() => null}
        readyFor={() => false}
        launchStepFor={() => undefined}
        onReorder={onReorder}
      />,
    );
  };
  return { onReorder, columnDrop, rerenderTo };
}

const strip = () => screen.getByTestId(`task-column-${ARCHIVE_STAGE_SLUG}`);
/** The expand/collapse control — ONE button that renames itself, so this query
 *  matches either state and a two-control implementation cannot hide from it. */
const control = () =>
  within(strip()).queryByRole("button", { name: /Archive column/ });

/** The class STRING via the ATTRIBUTE, not `el.className` (`MutedCaption.test.tsx`'s
 *  note: the property is an `SVGAnimatedString` on SVG nodes). */
const classTokens = (el: Element): string[] =>
  (el.getAttribute("class") ?? "").split(/\s+/);

/** Real boxes for the nodes `useDragReorder` reads (jsdom lays nothing out, so a
 *  zero-area rect makes every pointer miss). */
const layOut = (el: HTMLElement, top: number, height = 40) => {
  el.getBoundingClientRect = () =>
    ({
      left: 0,
      right: 200,
      width: 200,
      top,
      bottom: top + height,
      height,
      x: 0,
      y: top,
      toJSON: () => ({}),
    }) as DOMRect;
};

/** A `dragover` carrying BOTH coordinates (jsdom swallows the init members). */
const dragOverAt = (el: Element, clientX: number, clientY: number) => {
  const ev = new Event("dragover", { bubbles: true, cancelable: true, composed: true });
  Object.assign(ev, { clientX, clientY });
  fireEvent(el, ev);
};

const dropAt = (clientX: number, clientY: number) => {
  const ev = new Event("drop", { bubbles: true, cancelable: true, composed: true });
  Object.assign(ev, { clientX, clientY });
  return ev;
};

const archiveColumn = (): StageWithTasks =>
  column(ARCHIVE_STAGE_SLUG, [
    card("a1", 7, ARCHIVE_STAGE_SLUG),
    card("a2", 8, ARCHIVE_STAGE_SLUG),
  ]);

describe("TaskColumn — the condensed Archive arm (ADR 0124)", () => {
  it("renders a strip instead of the cards: label, count, control, column's own surface", () => {
    // The cards are NOT in the DOM — an arm that still mapped `column.tasks` renders
    // them and nothing else here would notice. The label and the COUNT survive (the
    // count is the same `column.tasks.length` the full column prints, and a strip that
    // hides its size is a mystery box). `w-14` plus the COLUMN's fill and seam tokens
    // make it a narrow COLUMN on its neighbours' rung rather than a control painted on
    // the island — the owner asked for a condensed column, not a button.
    harness(archiveColumn());
    expect(within(strip()).queryAllByTestId("task-card")).toHaveLength(0);
    expect(within(strip()).queryAllByTestId("task-card-slot")).toHaveLength(0);
    expect(strip().textContent).toContain("Archive");
    expect(within(strip()).getByText("2")).toBeTruthy();
    expect(control()?.getAttribute("aria-expanded")).toBe("false");
    const tokens = classTokens(strip());
    expect(tokens).toContain("w-14");
    expect(tokens).not.toContain("w-72");
    expect(tokens).toContain("bg-panel");
    expect(tokens).toContain("border-card-border");
    expect(tokens).not.toContain("border-border");
  });

  it("keeps the drop contract on the collapsed root: the hit test's attribute AND columnDrop", () => {
    // The non-negotiable half, pinned at the component boundary rather than through
    // the board: `useDragCard` finds columns by `[data-stage-slug]` and the column's
    // handlers come from the spread `columnDrop`, so BOTH must be on the collapsed
    // node or a card can never be dragged out of — or into — a condensed Archive.
    const { columnDrop } = harness(archiveColumn());
    expect(strip().getAttribute(STAGE_COLUMN_ATTRIBUTE)).toBe("archive");
    dragOverAt(strip(), 20, 20);
    expect(columnDrop.onDragOver).toHaveBeenCalledTimes(1);
    fireEvent(strip(), dropAt(20, 20));
    expect(columnDrop.onDrop).toHaveBeenCalledTimes(1);
  });

  it("the control reveals the cards and collapses them again", async () => {
    // Expanding is a RENDER change and nothing else: the same two cards appear, and
    // the reorder callback still sees BOTH ids (see the case below for the write).
    harness(archiveColumn());
    fireEvent.click(control()!);
    expect(within(strip()).getAllByTestId("task-card")).toHaveLength(2);
    expect(within(strip()).getAllByTestId("task-card-slot")).toHaveLength(2);
    expect(control()?.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(control()!);
    await act(async () => {
      await Promise.resolve();
    });
    expect(within(strip()).queryAllByTestId("task-card")).toHaveLength(0);
    expect(control()?.getAttribute("aria-expanded")).toBe("false");
  });

  it("an expanded Archive reorders with the FULL slice (the ids stay the truth)", async () => {
    // THE ONE HAZARD the design names. `useDragReorder`'s `ids` must keep reading the
    // FULL `column.tasks` slice in BOTH arms — an arm that handed the hook the
    // rendered (collapsed, empty) slice would answer a reorder from a list that is not
    // the column, and `reorderTasks` writes the slice INDEX as each card's stored
    // `sort_order`, so a short list renumbers cards nobody touched. `a1` (y 0..40)
    // onto `a2`'s LOWER half (y 40..80, below its midpoint) means AFTER, and the
    // answer has to name both ids in the new order.
    const { onReorder } = harness(archiveColumn());
    fireEvent.click(control()!);
    const [first, second] = within(strip()).getAllByTestId("task-card-slot");
    layOut(first as HTMLElement, 0);
    layOut(second as HTMLElement, 40);
    fireEvent.dragStart(first as HTMLElement, { dataTransfer: { setData: vi.fn() } });
    dragOverAt(second as HTMLElement, 100, 70);
    fireEvent(second as HTMLElement, dropAt(100, 70));
    await act(async () => {
      await Promise.resolve();
    });
    expect(onReorder).toHaveBeenCalledTimes(1);
    expect(onReorder).toHaveBeenCalledWith(["a2", "a1"]);
  });

  it("a column LABELLED Archive under another slug renders the full column", () => {
    // The negative that keeps the branch honest, and the render-side half of what
    // `archiveStage.test.ts` pins for Rust (`!is_archive_slug("Archive")`): a person
    // who renames their own column to "Archive" keeps a full column, because the
    // fixture is the frozen slug and `rename_stage` writes the label alone. Same card
    // count, same sort order, different slug — so a branch keyed on the label, the
    // count or "the last column" reddens here.
    const doing = column("doing", [card("d1", 7, "doing"), card("d2", 8, "doing")]);
    doing.stage.label = "Archive";
    harness(doing);
    const el = screen.getByTestId("task-column-doing");
    expect(within(el).getAllByTestId("task-card")).toHaveLength(2);
    expect(within(el).queryByRole("button", { name: /Archive column/ })).toBeNull();
    expect(el.getAttribute(STAGE_COLUMN_ATTRIBUTE)).toBe("doing");
    expect(classTokens(el)).toContain("w-72");
  });

  it("an EMPTY Archive still renders the strip (the seeded column starts at zero cards)", () => {
    // A fresh Space's Archive is empty, and the strip is the same arm: an empty
    // Archive that fell through to the full column's `EmptyListLine` would render a
    // `w-72` graveyard column on every board that has never archived anything.
    harness(column(ARCHIVE_STAGE_SLUG, []));
    expect(within(strip()).queryAllByTestId("task-card")).toHaveLength(0);
    expect(strip().textContent).not.toContain("No tasks.");
    expect(within(strip()).getByText("0")).toBeTruthy();
    expect(control()?.getAttribute("aria-expanded")).toBe("false");
  });

  it("the expand choice is PER SPACE: a Space switch re-collapses, and A stays open", () => {
    // THE HAZARD this case exists for. `TasksBoard` renders
    // `<TaskColumn key={column.stage.slug} …>` and `App` mounts the board with NO key
    // and no Space prop (the board reads `activeSpacePath` itself). The slug `archive`
    // is the SAME STRING in every Space, so switching Spaces does not remount this
    // component — it re-renders the SAME instance with the SAME `useState`. An expand
    // flag keyed on nothing at all therefore leaked: open the Archive in one Space and
    // every other Space on the machine opened expanded, on a board the person never
    // touched.
    //
    // The fix is a per-Space choice, and the pin has to be the RE-RENDER rather than a
    // second mount: a fresh `render()` gets a fresh `useState` and would pass on the
    // broken code. `rerenderTo` is the same instance, which is the only shape that can
    // observe the leak.
    const { rerenderTo } = harness(archiveColumn(), "/w/alpha");
    fireEvent.click(control()!);
    expect(control()?.getAttribute("aria-expanded")).toBe("true");
    expect(within(strip()).getAllByTestId("task-card")).toHaveLength(2);

    // Space B, same slug, same instance. Collapsed by default — the choice was Space A's.
    rerenderTo(archiveColumn(), "/w/beta");
    expect(control()?.getAttribute("aria-expanded")).toBe("false");
    expect(within(strip()).queryAllByTestId("task-card")).toHaveLength(0);

    // Expanding B is B's choice; A's flag is not consulted and B's does not read as A's.
    fireEvent.click(control()!);
    expect(control()?.getAttribute("aria-expanded")).toBe("true");
    rerenderTo(archiveColumn(), "/w/gamma");
    expect(control()?.getAttribute("aria-expanded")).toBe("false");

    // And BACK to A — the Space a person actually expanded is still expanded, so the
    // fix is per-Space and not merely "collapse on any change".
    rerenderTo(archiveColumn(), "/w/alpha");
    expect(control()?.getAttribute("aria-expanded")).toBe("true");
    expect(within(strip()).getAllByTestId("task-card")).toHaveLength(2);
  });
});
