import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, within } from "@testing-library/react";

import WorkflowsCanvas from "./WorkflowsCanvas";
import { NODE_HEIGHT, NODE_WIDTH } from "./workflowGraphLayout";
import { useSessions } from "../../store/sessions";
import { useTasks } from "../../store/tasks";
import { resetStores } from "../../test/resetStores";
import { clearSkillCatalogCache } from "../../hooks/useSkillCatalog";
import { getAutoGuards, getBoard, getBoardStrict } from "../../lib/tauri";
import type { StageDto, StageWithTasks, TaskCardView } from "../../lib/tauri";

/**
 * The **Workflows** canvas — the graph view `App`'s `"workflows"` arm renders — as a
 * PICTURE: the nodes, the edges, the store it loads, the box a node must be.
 *
 * The EDITOR half (drag-to-connect, drag-to-position, the anti-snap-back round trip,
 * Tidy up) is `WorkflowsCanvas.editor.test.tsx`, split rather than stacked here for the
 * reason that file states. What stays here is what a static render can answer, plus the
 * two things a click on a node does.
 *
 * THE BARREL MOCK OVERRIDES THE WRAPPER NAMES (`getBoard`, not `get_board`) — the
 * store imports the wrappers, so mocking the Rust command names would leave the real
 * wrapper live and rejecting in jsdom. The Stage-verb set is mocked because every write
 * this view can make goes through `store/tasks` into one of them; an un-mocked one
 * reaches a real `invoke` and lands its sentence in the store's `error` cell that this
 * file's own assertions read.
 *
 * TWO RESETS in `beforeEach`, both load-bearing, copied from `TasksBoard.test.tsx`:
 * `resetStores()` (the store half of isolation — `useTasks` is in `ALL_STORES`) plus
 * the store's own `reset()`, the only thing that reaches the module-scope load epoch.
 *
 * ## THE FILE-LOCAL OBSERVER STUBS — and why they live here
 *
 * `src/test/setup.tsx` installs `matchMedia` / the scroll APIs / the pointer-capture
 * trio and deliberately NOT `ResizeObserver` or `IntersectionObserver`; the only stub
 * in the repo is file-local in `components/chat/EmptyStateFilm.test.tsx`, and this
 * follows that precedent rather than widening the shared setup.
 *
 * A `<ReactFlow>` render NEEDS them, measured rather than assumed:
 *  - `ResizeObserver` is constructed unguarded by `useResizeHandler`, so a render
 *    without it throws `ResizeObserver is not defined` out of a passive effect and
 *    every case in the file dies.
 *  - `offsetWidth` / `offsetHeight` are what `getDimensions` reads, and jsdom reports
 *    0. A node with no measured dimensions stays `visibility: hidden` and never gets
 *    handle bounds, and an edge with no handle bounds renders NOTHING — so the edge
 *    assertions below would be asserting on an empty `<div class="react-flow__edges">`.
 *  - `DOMMatrixReadOnly` is read when recomputing the node internals (the viewport's
 *    zoom), and jsdom does not ship it.
 *  - The callback fires on a `setTimeout`, because xyflow only reveals a node once its
 *    dimensions arrive from a LATER tick; calling back synchronously from `observe()`
 *    leaves every node hidden and every edge unrendered, which was measured here.
 */

const RECT = {
  x: 0,
  y: 0,
  top: 0,
  left: 0,
  right: 240,
  bottom: 104,
  width: 240,
  height: 104,
  toJSON: () => ({}),
};

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
    configurable: true,
    get: () => 240,
  });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
    configurable: true,
    get: () => 104,
  });
  vi.stubGlobal(
    "DOMMatrixReadOnly",
    class {
      m22 = 1;
      constructor(_init?: string) {}
    },
  );
  class StubResizeObserver {
    constructor(private readonly callback: ResizeObserverCallback) {}
    observe(target: Element): void {
      setTimeout(() => {
        this.callback(
          [
            {
              contentRect: RECT as DOMRect,
              target,
            } as unknown as ResizeObserverEntry,
          ],
          this as unknown as ResizeObserver,
        );
      }, 0);
    }
    unobserve(): void {}
    disconnect(): void {}
  }
  vi.stubGlobal("ResizeObserver", StubResizeObserver);
});

afterAll(() => {
  vi.unstubAllGlobals();
});

vi.mock("../../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../../lib/tauri");
  return {
    ...actual,
    getBoard: vi.fn().mockResolvedValue([]),
    // The Stage editor's mount read. Un-mocked it rejects in jsdom and writes its
    // message into the store's `error` cell, which this file's error-line assertions
    // read — the noisy-green case the barrel mock exists to prevent.
    getBoardStrict: vi.fn().mockResolvedValue(false),
    setBoardStrict: vi.fn().mockResolvedValue(false),
    getAutoGuards: vi.fn().mockResolvedValue({ maxSteps: null, ceilingUsd: null }),
    setAutoGuards: vi.fn().mockResolvedValue({ maxSteps: null, ceilingUsd: null }),
    createStage: vi.fn().mockResolvedValue([]),
    renameStage: vi.fn().mockResolvedValue([]),
    setStageSkill: vi.fn().mockResolvedValue([]),
    setStageNext: vi.fn().mockResolvedValue([]),
    setStageAuto: vi.fn().mockResolvedValue([]),
    setStagePromptPrefix: vi.fn().mockResolvedValue([]),
    reorderStages: vi.fn().mockResolvedValue([]),
    deleteStage: vi.fn().mockResolvedValue([]),
    writeArtifact: vi.fn().mockResolvedValue([]),
    getArtifact: vi.fn().mockResolvedValue(null),
    createTask: vi.fn().mockResolvedValue({}),
    getTask: vi.fn().mockResolvedValue(null),
    editTask: vi.fn().mockResolvedValue({}),
    moveTask: vi.fn().mockResolvedValue({ onEnter: "none", boostNote: null }),
    reorderTasks: vi.fn().mockResolvedValue(undefined),
    linkSession: vi.fn().mockResolvedValue(undefined),
    startTaskSession: vi.fn().mockResolvedValue({
      sessionId: "snap1",
      cwd: "/w/alpha",
      capabilities: {},
      archived: false,
    }),
    sendPrompt: vi.fn().mockResolvedValue("end_turn"),
    setSessionConfigOption: vi.fn().mockResolvedValue([]),
    listSkills: vi.fn().mockResolvedValue([]),
    listAgentDefinitionsForSpace: vi.fn().mockResolvedValue([]),
    listSpaceListing: vi.fn().mockResolvedValue({
      entries: [],
      truncated: false,
    }),
    listCompletionEntries: vi.fn().mockResolvedValue({
      entries: [],
      truncated: false,
    }),
  };
});

const SPACE = "/w/alpha";

const stage = (slug: string, over: Partial<StageDto> = {}): StageDto => ({
  spacePath: SPACE,
  slug,
  label: slug[0]!.toUpperCase() + slug.slice(1),
  sortOrder: 0,
  onEnter: "none",
  onEnterSkill: null,
  nextSlugs: null,
  auto: false,
  promptPrefix: null,
  ...over,
});

const card = (id: string, stageSlug: string): TaskCardView => ({
  task: {
    id,
    spacePath: SPACE,
    number: 1,
    title: `Card ${id}`,
    body: null,
    specPath: null,
    stageSlug,
    sortOrder: 0,
    createdAt: 1,
    updatedAt: 1,
    // REQUIRED on the wire type since ADR 0124: derived in the read from `stage_slug`,
    // and `false` is every card outside the Archive. `tags` is the parsed cell, `""`
    // for a card with no tags — the storage column is NULL for the empty list and
    // the wire is never null.
    archived: false,
    tags: "",
  },
  sessions: [],
  costUsd: null,
  artifactKeys: [],
  ready: false,
  readySessions: [],
});

const column = (
  slug: string,
  over: Partial<StageDto> = {},
  taskCount = 0,
): StageWithTasks => ({
  stage: stage(slug, {
    sortOrder: ["backlog", "todo", "doing", "done"].indexOf(slug),
    ...over,
  }),
  tasks: Array.from({ length: taskCount }, (_, i) => card(`${slug}-${i}`, slug)),
});

/** Seed the Selected Space, the loaded slice, AND the read that would refill it.
 *
 *  The canvas reads `activeSpacePath` (the SELECTED Space, not a Session's folder) and
 *  `boardsBySpace[path]`, so both halves are needed — the same reason
 *  `App.test.tsx`'s board helper seeds both.
 *
 *  The `getBoard` arm is the third half, and it is not ceremony: this view LOADS on
 *  mount (that is the behaviour the loading cases below pin), so a slice seeded alone
 *  is REPLACED by the mount fetch a tick later — measured, every node case failed on
 *  "This Space has no columns yet" until the mock was aligned with the seed. Seeding the
 *  read to answer the SAME columns makes the mount fetch a no-op for these cases and
 *  leaves the assertions about the graph, not about a race. */
function seedBoardSlice(columns: StageWithTasks[]): void {
  vi.mocked(getBoard).mockResolvedValue(columns);
  act(() => {
    useSessions.setState({ activeSpacePath: SPACE });
    useTasks.setState({ boardsBySpace: { [SPACE]: columns }, loading: false });
  });
}

/** Let the deferred `ResizeObserver` callbacks land.
 *
 *  xyflow reveals a node only once its dimensions arrive from a later tick, and an
 *  edge renders only once BOTH endpoints have handle bounds — so the node and edge
 *  assertions all sit behind this. Without it the nodes are present in the DOM but
 *  `visibility: hidden` and the edges are absent entirely. */
async function settled(): Promise<void> {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

beforeEach(() => {
  resetStores();
  useTasks.getState().reset();
  clearSkillCatalogCache();
  vi.mocked(getBoard).mockClear();
  vi.mocked(getBoard).mockResolvedValue([]);
  vi.mocked(getBoardStrict).mockResolvedValue(false);
  vi.mocked(getAutoGuards).mockResolvedValue({ maxSteps: null, ceilingUsd: null });
});

interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/* `SVGElement.getBBox`, stubbed for THIS FILE ONLY.
 *
 * jsdom implements no SVG geometry, and xyflow's `EdgeText` — the component the builtin
 * `default` edge renders an `Edge.label` through — calls `edgeTextRef.current.getBBox()`
 * in a `useEffect` and throws `C.current.getBBox is not a function` without it. So the
 * stub is what makes "a person can label an edge and the label renders on the canvas"
 * testable AT ALL rather than a claim about the library's types.
 *
 * WHY THE ANSWER IS ALL ZEROS. `EdgeText` uses the box for two things only: the
 * `translate()` on the label group and `visibility={width ? "visible" : "hidden"}`. A
 * zero box therefore leaves the label group RENDERED with its text in the DOM (which is
 * what every assertion here reads) and simply hides the background `<rect>`. Returning a
 * made-up non-zero width would let a test pass that depends on a number no browser
 * produced. `src/test/setup.tsx` deliberately carries only the stubs a majority of files
 * need and says the per-file ones stay, so this belongs here and not there — the canvas
 * files are the only ones that render an xyflow edge label.
 */
beforeAll(() => {
  (Element.prototype as unknown as { getBBox?: () => Rect }).getBBox = () => ({
    x: 0,
    y: 0,
    width: 0,
    height: 0,
  });
});

describe("WorkflowsCanvas — the nodes", () => {
  it("draws one node per column, labelled from the row", async () => {
    seedBoardSlice([column("backlog"), column("todo"), column("doing", {}, 2)]);
    render(<WorkflowsCanvas />);
    await settled();
    for (const slug of ["backlog", "todo", "doing"]) {
      expect(screen.getByTestId(`workflow-node-${slug}`), slug).toBeTruthy();
    }
    expect(screen.getByText("Backlog")).toBeTruthy();
    expect(screen.getByText("Todo")).toBeTruthy();
    // The card count rides the node, so a column with two cards says two.
    expect(screen.getByTestId("workflow-node-doing").textContent).toContain("2");
  });

  it("marks an auto column, shows its Skill, and marks its extra prompt", async () => {
    seedBoardSlice([
      column("doing", {
        auto: true,
        onEnterSkill: "specify",
        promptPrefix: "Read the card first.",
      }),
    ]);
    render(<WorkflowsCanvas />);
    await settled();
    expect(screen.getByTestId("workflow-node-auto-doing").textContent).toContain("Auto");
    expect(screen.getByTestId("workflow-node-skill-doing").textContent).toContain(
      "specify",
    );
    expect(screen.getByTestId("workflow-node-prompt-doing")).toBeTruthy();
  });

  it("marks NOTHING for the plain reading — an absent Skill is not a badge", async () => {
    // The counterpart to the case above, and the half that keeps the badges signal
    // rather than noise: a board that predates the feature has no Skill, no auto and
    // no extra prompt on any column.
    seedBoardSlice([column("doing")]);
    render(<WorkflowsCanvas />);
    await settled();
    expect(screen.queryByTestId("workflow-node-auto-doing")).toBeNull();
    expect(screen.queryByTestId("workflow-node-skill-doing")).toBeNull();
    expect(screen.queryByTestId("workflow-node-prompt-doing")).toBeNull();
  });

  it("marks a column with no outgoing edge as a dead end, and not one with an edge", async () => {
    // The thing a person cannot see on a kanban, and the reason the canvas exists: an
    // auto chain that stops here stops invisibly.
    // `todo` is at `sortOrder 1`, so `backlog`'s UNCONFIGURED fallback has somewhere to
    // land and `backlog` is NOT a dead end; `todo` is configured to stop and IS one.
    // (With `doing` here instead the pair would be two dead ends, because there is no
    // column at `sortOrder 1` for the fallback to find — which is a different case, and
    // the layout file already pins it.)
    seedBoardSlice([column("backlog"), column("todo", { nextSlugs: [] })]);
    render(<WorkflowsCanvas />);
    await settled();
    expect(screen.getByTestId("workflow-node-dead-end-todo")).toBeTruthy();
    expect(screen.queryByTestId("workflow-node-dead-end-backlog")).toBeNull();
  });
});

describe("WorkflowsCanvas — the edges", () => {
  it("draws an edge for every hop the graph reports", async () => {
    seedBoardSlice([
      column("backlog", { nextSlugs: ["doing"] }),
      column("todo", { nextSlugs: ["done"] }),
      column("doing", { nextSlugs: ["done"] }),
      column("done", { nextSlugs: [] }),
    ]);
    render(<WorkflowsCanvas />);
    await settled();
    const drawn = [
      ...document.querySelectorAll(".react-flow__edge"),
    ].map((el) => el.getAttribute("data-id"));
    expect(drawn.sort()).toEqual([
      "backlog->doing",
      "doing->done",
      "todo->done",
    ]);
  });

  it("draws the sortOrder + 1 edge when nextSlugs is null", async () => {
    seedBoardSlice([column("backlog"), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();
    expect(
      document.querySelector('[data-testid="rf__edge-backlog->todo"]'),
    ).toBeTruthy();
  });

  it("draws the INFERRED edge dashed and the STORED edge solid, so the two are tellable", async () => {
    // THE RENDER HALF of the implicit-edge marker, and the reason the layout's own case is
    // not enough. `workflowGraphLayout.test.ts` proves the layout SETS `strokeDasharray`
    // and the class; only a render proves xyflow puts them on the element a person looks
    // at — the same division of labour as the node-box pin below, which exists because a
    // constant a stylesheet ignores is not an invariant.
    //
    // WHY IT MATTERS: the fallback wire and a saved wire used to be pixel-identical, and
    // they are two different Strict-mode contracts (ADR 0099: `NULL` permits any outgoing
    // move, `["x"]` permits only `x`; known-gaps §8: not reversible through the UI). The
    // cheapest defence is that a person can SEE which wires the graph inferred.
    seedBoardSlice([
      column("backlog", { nextSlugs: ["doing"] }),
      column("doing", { nextSlugs: null }),
      column("done", { nextSlugs: null }),
    ]);
    const { container } = render(<WorkflowsCanvas />);
    await settled();

    const read = (id: string): { dashed: string | null; grouped: boolean } => {
      const group = container.querySelector<SVGGraphicsElement>(
        `.react-flow__edge[data-id="${id}"]`,
      );
      expect(group, `the ${id} edge is drawn`).toBeTruthy();
      const path = group!.querySelector<SVGGraphicsElement>(".react-flow__edge-path")!;
      expect(path, `the ${id} edge paints a path`).toBeTruthy();
      return {
        // The inline style xyflow forwards to the path, read off the element.
        dashed: path.style.strokeDasharray || null,
        // And the class, on the wrapper AND on the path (xyflow puts `edge.className` on
        // both) — that pair is the hook `index.css` can theme without touching this file.
        grouped: group!.classList.contains("workflow-edge-implicit"),
      };
    };

    // `doing -> done` is the fallback (`doing.nextSlugs` is `null`): dashed and marked.
    expect(read("doing->done")).toEqual({
      dashed: "6 4",
      grouped: true,
    });
    // `backlog -> doing` is stored: solid and unmarked. Without this arm the case would be
    // satisfied by a canvas that dashed EVERY edge, which is the same blindness renamed.
    expect(read("backlog->doing")).toEqual({ dashed: null, grouped: false });
  });

  it("draws NO edge when nextSlugs is [], which is never the null case", async () => {
    // ADR 0099, on the canvas rather than in the pure module. The two fixtures differ
    // ONLY in `null` versus `[]`; read with `||` instead of `??` they draw the same
    // picture and the canvas shows a chain the person deleted.
    seedBoardSlice([column("backlog", { nextSlugs: [] }), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();
    expect(document.querySelectorAll(".react-flow__edge")).toHaveLength(0);
    // And the column says so, which is the visible half of the same fact.
    expect(screen.getByTestId("workflow-node-dead-end-backlog")).toBeTruthy();
  });

  it("draws TWO edges to one destination when they carry different names", async () => {
    // THE ACCEPTANCE CRITERION, rendered. `["done","done"]` labelled `failed`/`success` is
    // legal data (`set_stage_next` validates each element names a real column, never that
    // the list is a set) and `advise.rs` routes a claim by edge label — so both routes
    // fire. With `edgeIdOf` keyed on the pair alone the layout's dedupe swallowed the
    // second hop: one route in the database, ONE wire on the canvas, and no warning
    // anywhere. A layout test proves the array holds two entries; only this proves xyflow
    // paints both.
    seedBoardSlice([
      column("backlog", {
        nextSlugs: ["done", "done"],
        nextOutcomes: ["failed", "success"],
      }),
      column("done", { nextSlugs: [] }),
    ]);
    render(<WorkflowsCanvas />);
    await settled();
    const drawn = [...document.querySelectorAll(".react-flow__edge")].map((el) =>
      el.getAttribute("data-id"),
    );
    expect(drawn.sort()).toEqual(["backlog->done:failed", "backlog->done:success"]);
    // Both land on the same target node — the picture shows a choice of doors, not two
    // destinations.
    expect(screen.getByTestId("workflow-node-dead-end-done")).toBeTruthy();
  });

  it("renders the edge name as the edge's label on the canvas", async () => {
    // A person can label an edge, and the label is VISIBLE. `label` is a first-class
    // `EdgeLabelOptions` field in `@xyflow/react@13.0.3` and the builtin `default` edge
    // renders it through `BaseEdge` → `EdgeText`, which is why `WorkflowsCanvas.tsx`
    // passes no `edgeTypes` and needs no custom edge component. Reading it off the DOM is
    // what makes that a fact rather than a reading of the library's types: an edge whose
    // name never reaches the picture is a label the person cannot verify they set.
    seedBoardSlice([
      column("backlog", { nextSlugs: ["done"], nextOutcomes: ["handoff"] }),
      column("done", { nextSlugs: [] }),
    ]);
    render(<WorkflowsCanvas />);
    await settled();
    const edge = document.querySelector(
      ".react-flow__edge[data-id='backlog->done:handoff']",
    );
    expect(edge).toBeTruthy();
    expect(edge!.textContent).toContain("handoff");
  });

  it("renders NO label element for an unlabelled edge — the board a person has today", async () => {
    // The byte-identical pin on the render side, beside the literal `data-id` pins
    // elsewhere in this file. `next_outcomes` has no SQL `DEFAULT` and is never
    // backfilled, so EVERY board that exists today is unlabelled; if the layout spread
    // `label: null` onto every edge instead of omitting the key, xyflow would render an
    // empty label group on every wire of every board.
    seedBoardSlice([column("backlog", { nextSlugs: ["done"] }), column("done")]);
    render(<WorkflowsCanvas />);
    await settled();
    const edge = document.querySelector(".react-flow__edge[data-id='backlog->done']");
    expect(edge).toBeTruthy();
    expect(edge!.textContent ?? "").toBe("");
    // `EdgeText` returns `null` when there is no label, so neither its group nor its
    // background rect exists at all — not "an empty label painted on every wire".
    expect(document.querySelector(".react-flow__edge-textwrapper")).toBeNull();
    expect(document.querySelector(".react-flow__edge-textbg")).toBeNull();
  });

  it("keeps an edge to a column the read cannot name, and shows it as missing", async () => {
    // `nextStepSlugs` REPORTS an unresolvable slug (its header argues why). An edge to
    // a node id that does not exist renders nothing at all in xyflow, so dropping it
    // here would make the broken edge invisible.
    seedBoardSlice([column("doing", { nextSlugs: ["archived"] })]);
    render(<WorkflowsCanvas />);
    await settled();
    expect(screen.getByTestId("workflow-node-missing-archived")).toBeTruthy();
    expect(document.querySelector('[data-testid="rf__edge-doing->archived"]')).toBeTruthy();
  });
});

describe("WorkflowsCanvas — it loads its own store", () => {
  it("calls load for the Selected Space when the slice is empty", async () => {
    // THE PIN FOR THE ONE-CALL-SITE PROBLEM. `store/tasks.ts`'s `load` had exactly one
    // production call site (`TasksBoard`) before this view, so a canvas that only read
    // the slice would draw an empty graph on a Space whose board was never mounted —
    // the door works, the click works, and the picture is blank.
    act(() => {
      useSessions.setState({ activeSpacePath: SPACE });
    });
    render(<WorkflowsCanvas />);
    await settled();
    expect(getBoard).toHaveBeenCalledTimes(1);
    expect(getBoard).toHaveBeenCalledWith(SPACE);
  });

  it("draws the columns the load brings back", async () => {
    vi.mocked(getBoard).mockResolvedValue([column("backlog"), column("todo")]);
    act(() => {
      useSessions.setState({ activeSpacePath: SPACE });
    });
    render(<WorkflowsCanvas />);
    await settled();
    expect(screen.getByTestId("workflow-node-backlog")).toBeTruthy();
    expect(screen.getByTestId("workflow-node-todo")).toBeTruthy();
  });

  it("does NOT fetch when no Space is selected, and says so", async () => {
    // `createTask(null, …)` is not a thing and `get_board` needs a Space; the board
    // disables its controls in this state, and the canvas has no button to disable, so
    // it names the state instead of painting a blank rectangle.
    render(<WorkflowsCanvas />);
    await settled();
    expect(getBoard).not.toHaveBeenCalled();
    expect(screen.getByText(/No Space is open/)).toBeTruthy();
  });

  it("says the Space has no columns when the loaded slice is empty", async () => {
    seedBoardSlice([]);
    render(<WorkflowsCanvas />);
    await settled();
    expect(screen.getByText(/no columns yet/)).toBeTruthy();
    // And it did NOT draw a node for nothing.
    expect(document.querySelectorAll(".react-flow__node")).toHaveLength(0);
  });

  it("distinguishes never-loaded from empty, so a failed fetch is not called empty", async () => {
    // `columns === undefined` after a rejection — the same three-way split
    // `TasksBoard` spells out, and the same one the canvas must not collapse.
    // A REJECTED read, not a hand-seeded `error` cell: the mount fetch runs, and a
    // resolving one would paint `[]` over the seeded `undefined` and turn this into the
    // empty case it is meant to distinguish itself from. The store writes whatever
    // `describeIpcError` makes of the rejection into `error`, so the assertion is about
    // WHICH sentence appears, not about the string that was injected.
    vi.mocked(getBoard).mockRejectedValue({
      kind: "db",
      message: "get_board failed",
    });
    act(() => {
      useSessions.setState({ activeSpacePath: SPACE });
    });
    render(<WorkflowsCanvas />);
    await settled();
    expect(screen.getByText(/has not loaded yet/)).toBeTruthy();
    expect(screen.queryByText(/no columns yet/)).toBeNull();
    // The error is the store's cell, rendered once.
    expect(screen.getByRole("alert").textContent).toContain("get_board failed");
  });
});

describe("WorkflowsCanvas — selection is the panel's subject", () => {
  it("starts in WORKFLOW mode, with no dialog and no node selected", async () => {
    // The panel beside the graph is the sole owner of the eight Stage fields; the
    // stage dialog this view used to mount on a node click is gone, so nothing
    // here may raise a dialog at all. Workflow mode is the resting state — the per-Space
    // settings, reached by the absence of a selection.
    seedBoardSlice([column("backlog"), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByTestId("workflow-settings-panel")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Workflow settings" }));
    await settled();
    const panel = screen.getByTestId("workflow-settings-panel");
    expect(panel.getAttribute("aria-label")).toBe("Workflow settings");
    expect(within(panel).getByTestId("workflow-settings-body")).toBeTruthy();
  });

  it("clicking a node selects it and its Cog button opens THAT column in the floating panel", async () => {
    seedBoardSlice([column("backlog"), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();

    fireEvent.click(screen.getByTestId("workflow-node-backlog"));
    await settled();
    expect(screen.queryByTestId("workflow-settings-panel")).toBeNull();
    fireEvent.click(screen.getByTestId("workflow-node-cog-backlog"));
    await settled();

    const panel = screen.getByTestId("workflow-settings-panel");
    expect(panel.getAttribute("aria-label")).toBe("Settings for backlog");
    expect(within(panel).getByTestId("stage-settings-backlog")).toBeTruthy();
    expect(
      within(panel).getByRole("button", { name: "Close settings" }),
    ).toBeTruthy();
    expect(screen.getByTestId("workflow-node-backlog")).toBeTruthy();
  });

  it("Escape inside the viewport closes the floating panel and clears selection", async () => {
    seedBoardSlice([column("backlog"), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-backlog"));
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-cog-backlog"));
    await settled();
    expect(
      within(screen.getByTestId("workflow-settings-panel")).getByTestId(
        "stage-settings-backlog",
      ),
    ).toBeTruthy();

    fireEvent.keyDown(screen.getByTestId("workflow-node-backlog"), {
      key: "Escape",
    });
    await settled();

    expect(screen.queryByTestId("workflow-settings-panel")).toBeNull();
  });

  it("Escape returns focus to the node that opened the panel", async () => {
    seedBoardSlice([column("backlog"), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();

    const nodeButton = screen
      .getByTestId("workflow-node-backlog")
      .querySelector("button");
    expect(nodeButton).toBeTruthy();

    fireEvent.click(screen.getByTestId("workflow-node-backlog"));
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-cog-backlog"));
    await settled();
    expect(
      within(screen.getByTestId("workflow-settings-panel")).getByTestId(
        "stage-settings-backlog",
      ),
    ).toBeTruthy();

    act(() => {
      screen.getByTestId("workflow-node-todo").querySelector("button")!.focus();
    });
    expect(document.activeElement).not.toBe(nodeButton);

    fireEvent.keyDown(screen.getByTestId("workflow-node-todo"), {
      key: "Escape",
    });
    await settled();

    expect(screen.queryByTestId("workflow-settings-panel")).toBeNull();
    expect(document.activeElement).toBe(nodeButton);
  });

  it("the panel's Close returns focus to the node too (one gesture, one destination)", async () => {
    seedBoardSlice([column("backlog"), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-backlog"));
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-cog-backlog"));
    await settled();

    const nodeButton = screen
      .getByTestId("workflow-node-backlog")
      .querySelector("button");
    const panel = screen.getByTestId("workflow-settings-panel");
    const close = within(panel).getByRole("button", { name: "Close settings" });

    act(() => {
      close.focus();
    });
    expect(document.activeElement).toBe(close);

    fireEvent.click(close);
    await settled();

    expect(screen.queryByTestId("workflow-settings-panel")).toBeNull();
    expect(document.activeElement).toBe(nodeButton);
  });

  it("Escape in a PANEL field does not clear the selection (the handler is scoped)", async () => {
    seedBoardSlice([column("backlog"), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-backlog"));
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-cog-backlog"));
    await settled();

    const panel = screen.getByTestId("workflow-settings-panel");
    fireEvent.keyDown(within(panel).getByRole("textbox", { name: "Label for backlog" }), {
      key: "Escape",
    });
    await settled();

    expect(within(panel).getByTestId("stage-settings-backlog")).toBeTruthy();
    expect(
      within(panel).getByRole("button", { name: "Close settings" }),
    ).toBeTruthy();
  });

  it("Escape with no panel open changes nothing (no selection, no-op, no crash)", async () => {
    seedBoardSlice([column("backlog"), column("todo")]);
    const { container } = render(<WorkflowsCanvas />);
    await settled();
    const viewport = screen.getByTestId("workflows-canvas-viewport");

    expect(() => {
      fireEvent.keyDown(viewport, { key: "Escape" });
    }).not.toThrow();
    await settled();

    expect(screen.queryByTestId("workflow-settings-panel")).toBeNull();
    expect(container.querySelectorAll(".react-flow__node")).toHaveLength(2);
  });

  it("the panel's Close dismisses the floating inspector", async () => {
    seedBoardSlice([column("backlog"), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-backlog"));
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-cog-backlog"));
    await settled();
    const panel = screen.getByTestId("workflow-settings-panel");
    expect(within(panel).getByTestId("stage-settings-backlog")).toBeTruthy();

    fireEvent.click(within(panel).getByRole("button", { name: "Close settings" }));
    await settled();

    expect(screen.queryByTestId("workflow-settings-panel")).toBeNull();
  });

  it("keeps the selection and open inspector alive across a board write", async () => {
    seedBoardSlice([column("backlog"), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-backlog"));
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-cog-backlog"));
    await settled();
    expect(
      screen.getByTestId("workflow-settings-panel").getAttribute("aria-label"),
    ).toBe("Settings for backlog");

    // A write of the kind the panel makes: the store paints a new slice, the layout
    // re-derives, the effect hands xyflow a fresh array.
    act(() => {
      useTasks.setState((state) => ({
        boardsBySpace: {
          ...state.boardsBySpace,
          [SPACE]: state.boardsBySpace[SPACE]!.map((c) =>
            c.stage.slug === "backlog"
              ? { ...c, stage: { ...c.stage, label: "In progress" } }
              : c,
          ),
        },
      }));
    });
    await settled();

    expect(
      screen.getByTestId("workflow-settings-panel").getAttribute("aria-label"),
    ).toBe("Settings for backlog");
    // And the panel shows the RENAME, so it is the same live selection and not a stale one.
    expect(screen.getByTestId("workflow-node-backlog").textContent).toContain(
      "In progress",
    );
  });

  it("exposes each node as a native button carrying the column's whole state", async () => {
    // The verb that matters (select a node, which is how its settings are reached) must
    // not need a pointer. The node's body is a NATIVE `<button>`, so Enter and Space
    // activate it through the platform's own button semantics and the click bubbles to
    // xyflow's wrapper, which selects; the `ChecklistPanel` precedent (a non-native
    // control hand-spelling Enter + Space + `preventDefault`) is deliberately NOT
    // copied, because re-implementing a native button is how the guarantee rots.
    //
    // The pin is therefore the ROLE and the NAME, not a simulated keypress: jsdom
    // does not turn a key event into a click, so a `fireEvent.keyDown` here would be
    // asserting that jsdom implements button activation — a claim about jsdom, and one
    // it would fail. What IS testable, and what an assistive technology actually reads,
    // is that the control exists and says everything the picture says.
    seedBoardSlice([
      column("backlog", { auto: true, onEnterSkill: "specify", promptPrefix: "Read it." }, 3),
    ]);
    render(<WorkflowsCanvas />);
    await settled();
    const name = screen
      .getByRole("button", { name: /^Column Backlog/ })
      .getAttribute("aria-label")!;
    // Every fact the badges carry is in the name, in the order a person reads them —
    // otherwise the canvas is a picture with no text equivalent.
    expect(name).toContain("Auto-advance on");
    expect(name).toContain("Skill specify");
    expect(name).toContain("extra prompt");
    expect(name).toContain("3 cards");
    expect(name).toContain("Leads nowhere");
    // And the destinations, for a column that HAS one (the counts are swallowed by an
    // `aria-label`, which is why the sibling span in `ChecklistPanel` exists — here the
    // destinations are in the name instead).
    seedBoardSlice([column("backlog", { nextSlugs: ["doing"] }), column("doing")]);
    render(<WorkflowsCanvas />);
    await settled();
    expect(
      screen
        .getAllByRole("button", { name: /^Column Backlog/ })
        .some((b) => b.getAttribute("aria-label")?.includes("Leads to Doing.")),
    ).toBe(true);
  });
});

describe("WorkflowsCanvas — the node box IS the box the layout was built on", () => {
  it("pins the node body to NODE_WIDTH × NODE_HEIGHT in its own inline style", async () => {
    // THE INVARIANT `workflowGraphLayout.ts` claims and did not have. dagre is told every
    // node occupies `NODE_WIDTH` × `NODE_HEIGHT`, and its rank separation is measured
    // between THOSE boxes — so a node that renders wider than 240 overlaps the next rank
    // and nothing in a browser-less test would notice. The layout file's own
    // `>= NODE_WIDTH` assertions CANNOT catch that: they compare two positions the same
    // constant produced, so they pin the constant and not the render.
    //
    // This one reads the element. It is not self-referential the way those are: the
    // assertion is about what the DOM carries, so restyling the box to `w-full` alone,
    // or changing `NODE_WIDTH` without carrying the box with it, reddens it.
    //
    // INLINE style and not `getComputedStyle`: jsdom implements no layout and no cascade
    // for stylesheet rules, so a computed width here reads `auto` whether or not a
    // Tailwind class exists. The inline declaration is the thing that survives that, and
    // it is the thing the node body must carry — xyflow's node wrapper is
    // `position: absolute` with no width of its own, so a `w-full` child resolves
    // against a shrink-to-fit parent and the label's `truncate` never engages.
    seedBoardSlice([
      column("backlog", { label: "A Stage Label Long Enough To Outgrow 240px" }),
      column("todo", { nextSlugs: [] }),
    ]);
    const { container } = render(<WorkflowsCanvas />);
    await settled();
    // The STAGE node, on its body (the `<button>` the box classes are on).
    const body = container.querySelector<HTMLElement>(
      '[data-testid="workflow-node-backlog"] button',
    );
    expect(body, "the stage node's box").toBeTruthy();
    expect(body!.style.width, "the box must be NODE_WIDTH wide, not max-content").toBe(
      `${NODE_WIDTH}px`,
    );
    expect(body!.style.height).toBe(`${NODE_HEIGHT}px`);
    // The GHOST node too — it is fed to dagre with the same box, so it must hold the
    // same width or a stale destination's node overlaps the rank beside it.
    seedBoardSlice([column("doing", { nextSlugs: ["archived"] })]);
    const second = render(<WorkflowsCanvas />);
    await settled();
    const ghost = second.container.querySelector<HTMLElement>(
      '[data-testid="workflow-node-missing-archived"]',
    );
    expect(ghost, "the ghost node's box").toBeTruthy();
    expect(ghost!.style.width).toBe(`${NODE_WIDTH}px`);
    expect(ghost!.style.height).toBe(`${NODE_HEIGHT}px`);
  });
});

describe("WorkflowsCanvas — the picture's own affordances", () => {
  it("makes every handle a LIVE connection control", async () => {
    // THE MIRROR OF THE PIN THIS CASE USED TO BE. When the canvas was read-only this
    // asserted the four connectability classes were ABSENT; drag-to-connect is now a
    // feature, so it asserts they are PRESENT — and it is the same instrument, which is
    // what makes it worth keeping rather than deleting. Each class is one of `<Handle>`'s
    // three props rendered literally: `connectable` is `isConnectable`, `connectablestart`
    // IS `isConnectableStart` (the value that gates the pointer-down), `connectableend` IS
    // `isConnectableEnd`, and `connectionindicator` reduces, with no connection in
    // flight, to `isConnectable && isConnectableStart`. All three default to `true`
    // independently, so a node component that ignores the prop would keep this case green
    // while a canvas with `nodesConnectable` OFF also kept it green — the failure
    // `WorkflowNodes.tsx` documents. What pins it here is that the canvas flag is on AND
    // the classes are read: turn `nodesConnectable` off without forwarding, or forward
    // only one of the three, and the strings below stop matching. They are not cosmetic
    // either: the sheet `index.css` imports gives `.react-flow__handle`
    // `pointer-events: none` and `.react-flow__handle.connectionindicator`
    // `pointer-events: all; cursor: crosshair`, so these classes ARE the hit target.
    seedBoardSlice([column("backlog"), column("todo", { nextSlugs: [] })]);
    const { container } = render(<WorkflowsCanvas />);
    await settled();
    const handles = [...container.querySelectorAll(".react-flow__handle")];
    // Two columns, two handles each. An assertion over an empty NodeList would pass on a
    // canvas that rendered nothing at all, so the population is pinned first.
    expect(handles).toHaveLength(4);
    for (const handle of handles) {
      const classes = handle.classList;
      expect(classes.contains("connectable"), handle.className).toBe(true);
      expect(classes.contains("connectablestart"), handle.className).toBe(true);
      expect(classes.contains("connectableend"), handle.className).toBe(true);
      expect(classes.contains("connectionindicator"), handle.className).toBe(true);
    }
    // The GHOST node's target handle is connectable too, and that is deliberate: the
    // canvas refuses a connection to it via `isValidConnection` (pinned in
    // `WorkflowsCanvas.editor.test.tsx`) rather than by hiding the affordance, because a
    // handle that is invisible gives no signal about why the drop did nothing.
    expect(container.querySelectorAll(".react-flow__handle")).toHaveLength(4);
    expect(container.querySelector(".react-flow__attribution")).toBeNull();
  });

  it("makes a node exactly ONE tab stop", async () => {
    // `edgesFocusable={false}` was set and `nodesFocusable` was not, and xyflow's own
    // default is `true` — so every node wrapper rendered `tabIndex={0}`. A node that is a
    // wrapper in the tab order AND a `<button>` inside it costs TWO tab stops, and both
    // do the same thing: xyflow routes the wrapper's keys to *select*, which is what the
    // button's click already did. One stop per node, and it is the button's.
    //
    // THE COG AND THE TRASH ARE `tabindex="-1"` AND STAY THAT WAY, which is the other
    // half of this claim: both live INSIDE the node box, so tabbing through a node's
    // controls would spend two more stops per column on chrome a pointer already reaches.
    // The keyboard's route to the settings panel is Enter on the selected node instead
    // (`WorkflowNodes.tsx`'s `handleNodeKeyDown`), pinned by the case below — so the
    // affordance is reachable without buying back the stops.
    //
    // SCOPED TO THE VIEWPORT and not to the whole island, and that is not a dodge: the
    // claim under test is "a NODE costs one stop", so the query is about nodes. (The
    // settings panel used to sit inside the canvas island and the comment said so; it is
    // a sibling island now, which only strengthens the scoping.) What the viewport DOES
    // hold besides the nodes is the canvas's own chrome — **Tidy up** and the attribution
    // link — and both are counted below rather than filtered out, so the list is the
    // viewport's whole tab order and not a curated subset of it.
    seedBoardSlice([column("backlog"), column("todo"), column("doing", { nextSlugs: [] })]);
    const { container } = render(<WorkflowsCanvas />);
    await settled();
    const wrappers = [...container.querySelectorAll(".react-flow__node")];
    expect(wrappers).toHaveLength(3);
    for (const wrapper of wrappers) {
      // The attribute is ABSENT and not `-1`. `-1` would leave the wrapper's own key
      // handler in place — the half that would let arrow keys nudge a node without ever
      // calling `onNodeDragStop`, i.e. a move that cannot persist. `nodesFocusable={false}`
      // is what drops both the stop and that handler.
      expect(wrapper.getAttribute("tabindex"), wrapper.className).toBeNull();
    }
    const viewport = container.querySelector<HTMLElement>(
      "[data-testid=\"workflows-canvas-viewport\"]",
    )!;
    const tabbable = [
      ...viewport.querySelectorAll<HTMLElement>(
        "button, a[href], [tabindex]:not([tabindex=\"-1\"])",
      ),
    ];
    // Focusable edges + 3 node `<button>`s + canvas chrome controls
    // (Save / Export / Import / Tidy up) + zoom/fit `<Controls>` + xyflow attribution link.
    const nodeButtons = viewport.querySelectorAll(
      "[data-testid^='workflow-node-'] button:not([tabindex='-1'])",
    );
    expect(nodeButtons).toHaveLength(3);
    const chromeLabels = tabbable
      .filter((el) => el.tagName === "BUTTON")
      .map((el) => el.getAttribute("aria-label"));
    expect(chromeLabels).toEqual(
      expect.arrayContaining([
        "Save workflow",
        "Export workflow",
        "Import workflow",
        "Tidy up",
      ]),
    );
  });

  it("offers no delete key", async () => {
    // The half of the old case that CAN fail: `deleteKeyCode={null}` is what stops a
    // keyboard Delete on a SELECTED node from removing a column — a write with a
    // card-relocation step the picture cannot show, which the panel's own picker owns.
    // xyflow's own default is `Backspace` and the key listener it installs is live in
    // jsdom, so the two arms differ.
    //
    // The node has to be SELECTED first, or this passes for the wrong reason: the key
    // only ever acts on selected nodes. A click selects it and nothing else (no dialog to
    // close on the way), which is the cheaper fixture the panel made possible.
    seedBoardSlice([column("backlog"), column("todo", { nextSlugs: [] })]);
    const { container } = render(<WorkflowsCanvas />);
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-backlog"));
    await settled();
    fireEvent.click(screen.getByTestId("workflow-node-cog-backlog"));
    await settled();
    expect(
      screen.getByTestId("workflow-settings-panel").getAttribute("aria-label"),
    ).toBe("Settings for backlog");

    fireEvent.keyDown(document, { key: "Backspace", code: "Backspace" });
    fireEvent.keyDown(document, { key: "Delete", code: "Delete" });
    await settled();
    // The column is still drawn: nothing was removed.
    expect(screen.getByTestId("workflow-node-backlog")).toBeTruthy();
    expect(container.querySelectorAll(".react-flow__node")).toHaveLength(2);
  });

  it("opens a node's settings with Enter on a SELECTED node, and not on an unselected one", async () => {
    // THE KEYBOARD ROUTE THE COG DOES NOT PROVIDE. The cog is `tabindex="-1"` (one tab
    // stop per node is pinned above), so before this a keyboard user had no way to reach
    // a column's settings at all: Enter selected, and selection opened nothing.
    //
    // BOTH HALVES ARE ASSERTED, because a handler that opens the panel unconditionally
    // would pass the second half and still be wrong — an Enter landing on a node nobody
    // has chosen would open a panel for it. The unselected arm runs FIRST, so the panel
    // is provably closed by the time the selected arm asserts it opened.
    //
    // The key goes to the node's own `<button>`, the same element the tests above click:
    // the wrapper is NOT focusable (`nodesFocusable={false}`), so a press on it is not
    // the press this handler is for.
    seedBoardSlice([column("backlog"), column("todo", { nextSlugs: [] })]);
    render(<WorkflowsCanvas />);
    await settled();

    const todoButton = screen
      .getByTestId("workflow-node-todo")
      .querySelector("button")!;
    fireEvent.keyDown(todoButton, { key: "Enter" });
    await settled();
    expect(screen.queryByTestId("workflow-settings-panel")).toBeNull();

    fireEvent.click(screen.getByTestId("workflow-node-todo"));
    await settled();
    fireEvent.keyDown(todoButton, { key: "Enter" });
    await settled();
    expect(
      screen.getByTestId("workflow-settings-panel").getAttribute("aria-label"),
    ).toBe("Settings for todo");
  });
});

describe("WorkflowsCanvas — two sibling islands, one themed plane (ADR 0097)", () => {
  it("renders a full-bleed canvas island and opens the floating inspector on demand", async () => {
    seedBoardSlice([column("backlog"), column("todo")]);
    render(<WorkflowsCanvas />);
    await settled();

    const canvas = screen.getByTestId("workflows-canvas");
    expect(canvas.classList.contains("m-1"), canvas.className).toBe(true);
    expect(canvas.classList.contains("rounded-[20px]"), canvas.className).toBe(true);
    expect(canvas.classList.contains("overflow-hidden"), canvas.className).toBe(true);
    expect(canvas.classList.contains("bg-chat")).toBe(true);
    expect(screen.queryByTestId("workflow-settings-panel")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Workflow settings" }));
    await settled();
    const panel = screen.getByTestId("workflow-settings-panel");
    expect(panel.classList.contains("bg-inspector")).toBe(true);
  });

  it("paints the graph plane and its chrome from palette tokens, not xyflow's defaults", async () => {
    // xyflow's sheet ships in `@layer xyflow`, which the compiled stylesheet emits AFTER
    // `@layer utilities`, so a class of the app's own loses to it at equal specificity.
    // What does NOT lose is the custom property its own rules read
    // (`var(--xy-*, var(--xy-*-default))`), so the theme is written as those properties.
    // jsdom cannot resolve a stylesheet, so this asserts the properties the wrapper sets
    // and that every one of them is a palette `var()` — the hex-free claim is the one
    // that keeps the graph following the palette.
    seedBoardSlice([column("backlog"), column("todo")]);
    const { container } = render(<WorkflowsCanvas />);
    await settled();

    const themed = container.querySelector<HTMLElement>(
      "[data-testid=\"workflows-canvas-viewport\"] > .react-flow",
    )!;
    expect(themed, "<ReactFlow> renders no wrapper to theme").toBeTruthy();

    const set = [...themed.classList].filter((c) => c.startsWith("[--xy-"));
    // The surfaces the graph paints: the plane, the stored wire, the selected wire, the
    // wire being dragged, the handle pair and the attribution's plate. Asserted BY NAME,
    // so a dropped utility is a red and not a shorter list nobody compared.
    expect(set.map((c) => c.match(/^\[--xy-[a-z-]+/)?.[0]).sort()).toEqual([
      "[--xy-attribution-background-color",
      "[--xy-background-color",
      "[--xy-connectionline-stroke",
      "[--xy-edge-stroke",
      "[--xy-edge-stroke-selected",
      "[--xy-handle-background-color",
      "[--xy-handle-border-color",
    ]);
    for (const utility of set) {
      expect(utility, `${utility} is not palette-relative`).toContain("var(--color-");
    }
    // THE GRAPH PLANE IS THE ISLAND'S OWN PLANE. Asserted BY NAME because the two
    // alternatives are both real, both were tried, and both must be refused: xyflow's own
    // near-black default (the original defect), and `--color-panel`, which looks like the
    // right recessed rung and is WRONG — it is byte-identical to `--color-frame` in 6 of
    // the 13 readings (Dracula, both Ayu, both Kanagawa, Catppuccin dark), and ADR 0097
    // reserves `bg-frame` for CHROME. A `panel` plane makes the view read as background
    // instead of surface AND dissolves the gutter between the island and the Session list,
    // because both become the same fill. A node's separation is carried by its
    // `border-card-border` instead, which is what ADR 0096 prescribes for a collapsed step.
    expect(themed.classList).toContain(
      "[--xy-background-color:var(--color-chat)]",
    );
    // The INFERRED wire must stay a different mark from a stored one ON THE THAMED
    // PLANE: the wrapper paints every wire at `trace-strong` and the implicit class
    // re-declares the property at the weaker `trace` on the marked edge, so the two are
    // two greys rather than one. Renaming `IMPLICIT_EDGE_CLASS` without this breaks it.
    expect(themed.classList).toContain(
      "[--xy-edge-stroke:var(--color-workflow-trace-strong)]",
    );
    expect(themed.classList).toContain(
      "[&_.workflow-edge-implicit]:[--xy-edge-stroke:var(--color-workflow-trace)]",
    );
    expect(container.querySelector(".react-flow__attribution")).toBeNull();
    // And no theme value is a raw hex: the whole point is that the graph follows the
    // palette the person picked.
    expect(
      [...themed.classList].filter((c) => c.startsWith("[--xy-")).filter((c) => /#[0-9a-f]/i.test(c)),
    ).toEqual([]);
  });

  it("floats Tidy up on the canvas and carries no header at all", async () => {
    // The header's only payload was this button, and the sidebar door already names the
    // view. The button now sits IN the viewport, bottom-left, where the picture's other
    // controls live.
    seedBoardSlice([column("backlog", { positionX: 10, positionY: 20 })]);
    const { container } = render(<WorkflowsCanvas />);
    await settled();

    expect(screen.queryByRole("heading", { level: 1 })).toBeNull();
    // The canvas island itself carries no bar at all. Scoped, because the settings panel
    // has its OWN `<header>` (the subject line) and that one is not going anywhere.
    expect(
      screen.getByTestId("workflows-canvas").querySelector("header"),
    ).toBeNull();

    const tidy = screen.getByRole("button", { name: "Tidy up" });
    // Inside the canvas island AND inside the xyflow surface — a floating control is
    // positioned by the picture it controls, not by a bar above it.
    expect(screen.getByTestId("workflows-canvas").contains(tidy)).toBe(true);
    const panelHost = tidy.closest(".react-flow__panel");
    expect(panelHost, "Tidy up is not a canvas control (no xyflow panel)").toBeTruthy();
    expect(panelHost!.classList.contains("bottom")).toBe(true);
    expect(panelHost!.classList.contains("center")).toBe(true);
    expect(tidy.closest(".react-flow__viewport")).toBeNull();
    expect(tidy.className).toMatch(/hover:bg-surface-hover/);
    expect(container.querySelector("[aria-label=\"Tidy up\"] svg")).toBeTruthy();
  });

  it("still shows the store's error line when no Space is mounted to show it", async () => {
    // The panel owns the error cell wherever it is mounted, and it is NOT mounted here.
    // Losing this line turns a failed write into a silent nothing — the failure both
    // files' headers have argued about since they were written, and the one thing the
    // header's removal could have dropped with it.
    act(() => {
      useTasks.setState({ error: "get_board failed" });
    });
    render(<WorkflowsCanvas />);
    await settled();

    expect(screen.queryByTestId("workflow-settings-panel")).toBeNull();
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("get_board failed");
    // And it is inside the island that survives a Spaceless render, not orphaned.
    expect(screen.getByTestId("workflows-canvas").contains(alert)).toBe(true);
  });

  it("draws a node as a CARD separated by its seam, with legible ink", async () => {
    // A node sits on the island plane, where `bg-card` is only a 1.21 step in Dracula and
    // exactly 1.00 in Catppuccin light and Everforest dark. ADR 0096 says a collapsed step
    // is not fixed in the palette — the fix is the border that is already there. So the
    // separation is the SEAM, and the plane stays the island's own.
    //
    // Three tokens, one finding each, and none of them visible to a palette gate —
    // `paletteCompleteness.test.ts` grades `--color-card` in the `raised` surface set for
    // four DARK readings and one light one, and the default palette names both faint text
    // tokens `textUngradeable`, so the app's faintest ink on its lightest plane is exactly
    // the pair no existing assertion reads. Pinned here as CLASS LITERALS because the
    // failure mode is a silent revert to the louder/darker default, not a crash.
    seedBoardSlice([
      column("doing", { auto: true, onEnterSkill: "specify" }, 2),
      column("done", { nextSlugs: [] }),
    ]);
    const { container } = render(<WorkflowsCanvas />);
    await settled();

    // The test id is on the node's WRAPPER on purpose (its comment: it names the subject,
    // not the widget), and the `<button>` is the element that wears the card's classes.
    const node = screen.getByTestId("workflow-node-doing");
    const box = within(node).getByRole("button", { name: /^Column / });
    // THE SEAM IS THE CARD TOKEN. `border-border` is the app-wide divider (inputs,
    // popovers, tabs) and ADR 0096's issue-#173 amendment reserves `card-border` for a
    // card's resting seam precisely so a card does not wear the loud rule: on Dracula the
    // two measure 2.51 and 1.34 against this surface, and in three light readings the loud
    // one OUTLINES at 3.5–4.2 over a fill step near 1.1 — outline dominating elevation.
    expect(box.className).toContain("border-card-border");
    expect(box.className).not.toMatch(/(^|\s)border-border(\s|$)/);
    expect(box.className).toContain("bg-card");

    // A BADGE IS A TINTED STATE, so the hue goes on the border and the wash and the WORDS
    // keep readable ink — the split `SessionStalledBanner` ships (`border-warning
    // bg-warning/10` over normal text) and `docs/css-theme-tokens.md` states. `text-warning`
    // as 12px text is the worst token in five of six light readings (2.12 Everforest light)
    // and is the live defect the board's own card T20 records.
    const auto = screen.getByTestId("workflow-node-auto-doing");
    expect(auto.className).toContain("bg-warning/10");
    expect(auto.className).toContain("text-foreground");
    expect(auto.className).not.toMatch(/(^|\s)text-warning(\s|$)/);

    // The count is a QUANTITY, not de-emphasised prose, so it is not the faintest ink in
    // the app: `subtlest` on `card` is 2.38 default-light / 2.18 default-dark.
    const count = within(node).getByText("2");
    expect(count.className).toContain("text-foreground-subtle");
    expect(count.className).not.toContain("text-foreground-subtlest");

    // And the plane behind it is the ISLAND, not the chrome colour. Restated here because
    // this is the pairing a future "improve the contrast" change will be tempted to flip to
    // `--color-panel`, which is the same token as `--color-frame` in half the palettes.
    const plane = container.querySelector<HTMLElement>(
      "[data-testid=\"workflows-canvas-viewport\"] > .react-flow",
    )!;
    expect(plane.classList).toContain("[--xy-background-color:var(--color-chat)]");
    expect(plane.className).not.toContain("--color-panel");
  });
});
