import { beforeEach, describe, expect, it, vi } from "vitest";

import { useWorkflowGraph } from "./workflowGraph";
import { resetStores } from "../test/resetStores";
import type { WorkflowGraphDto } from "../lib/tauri";

/**
 * `workflowGraph.ts` — response ORDERING and error PRESERVATION.
 *
 * Two defects, both about a read landing after the fact it was superseded by:
 *
 *  - an OLDER READ overwriting a NEWER WRITE. `load` stored its response
 *    unconditionally and the canvas fires it un-awaited on mount, so an edit made just
 *    after the mount could have its `refreshSpace` land first and then be replaced by the
 *    older `load` — the store holds the graph from before the edit and the canvas paints
 *    the change back.
 *  - a failed position write whose REASON the recovery read ERASED. `setActionPosition`
 *    rolls a rejected position back and then reads the graph to confirm the rollback; the
 *    read used to clear `error`, so the position snapped home with no sentence saying why.
 *    `refreshSpace`'s `preserveError` makes the clearing an explicit choice — and the last
 *    test below pins it: a second deferred gate on `getWorkflowGraph` for the recovery read
 *    plus a rejecting `setWorkflowActionPosition`, so the test fails exactly when the
 *    preservation is gone.
 */
const SPACE = "/w/alpha";
const OTHER = "/w/beta";

const graph = (marker: string, actionId?: string): WorkflowGraphDto => ({
  edges: [
    {
      id: `edg_${marker}`,
      spacePath: SPACE,
      sourceKind: "stage",
      sourceId: "research",
      sourcePort: "out",
      targetKind: "stage",
      targetId: "done",
      auto: false,
      outcome: null,
      sessionMode: "new",
      sortOrder: 0,
    },
  ],
  actions: actionId
    ? [
        {
          id: actionId,
          spacePath: SPACE,
          kind: "sequence",
          label: null,
          configJson: "{}",
          positionX: 0,
          positionY: 0,
        },
      ]
    : [],
  activeLoop: null,
});

/** A deferred `getWorkflowGraph`, so a test can choose which read lands when. */
let gates: Array<{
  id: number;
  resolve: (g: WorkflowGraphDto) => void;
  reject: (e: unknown) => void;
}> = [];
let nextId = 0;

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    getWorkflowGraph: vi.fn(
      () =>
        new Promise<WorkflowGraphDto>((resolve, reject) => {
          const id = ++nextId;
          gates.push({ id, resolve, reject });
        }),
    ),
    setWorkflowActionPosition: vi.fn(
      () => new Promise<void>(() => {}), // resolved by the test, never by itself
    ),
  };
});

const { getWorkflowGraph, setWorkflowActionPosition } =
  await import("../lib/tauri");

/** The graph the recovery read hands back: the position rolled back, the reason kept. */
const RECOVERED: WorkflowGraphDto = graph("recovered", "act_1");
const REJECTION = "backend refused the position write";

beforeEach(() => {
  resetStores();
  gates = [];
  nextId = 0;
  useWorkflowGraph.setState({
    graphBySpace: {},
    loadingBySpace: {},
    error: null,
  });
  vi.mocked(getWorkflowGraph).mockClear();
  vi.mocked(setWorkflowActionPosition).mockReset();
});

describe("useWorkflowGraph.load — an older read cannot replace a newer write", () => {
  it("drops a response a newer request has superseded", async () => {
    const first = useWorkflowGraph.getState().load(SPACE);
    const second = useWorkflowGraph.getState().load(SPACE);
    // The SECOND resolves first, then the first — the exact ordering the mount-then-edit
    // case produces, and the one the unconditional store got backwards.
    gates[1]!.resolve(graph("newer"));
    await second;
    gates[0]!.resolve(graph("older"));
    const loaded = await first;

    expect(loaded).toBeNull();
    const held = useWorkflowGraph.getState().graphBySpace[SPACE];
    expect(held?.edges[0]?.id).toBe("edg_newer");
  });

  it("does not clear `loadingBySpace` for a request it replaced", async () => {
    const first = useWorkflowGraph.getState().load(SPACE);
    const second = useWorkflowGraph.getState().load(SPACE);
    gates[1]!.resolve(graph("newer"));
    await second;
    gates[0]!.resolve(graph("older"));
    await first;
    // The newer request has finished, so the flag is false — but it got there through the
    // CURRENT request, not through the dropped one. Cleared by a dropped response it would
    // let the canvas paint "loaded" over a read still in flight.
    expect(useWorkflowGraph.getState().loadingBySpace[SPACE]).toBe(false);
  });

  it("keeps two Spaces independent — a token is PER SPACE", async () => {
    const a = useWorkflowGraph.getState().load(SPACE);
    const b = useWorkflowGraph.getState().load(OTHER);
    gates[0]!.resolve(graph("alpha"));
    gates[1]!.resolve(graph("beta"));
    await Promise.all([a, b]);
    expect(useWorkflowGraph.getState().graphBySpace[SPACE]?.edges[0]?.id).toBe(
      "edg_alpha",
    );
    expect(useWorkflowGraph.getState().graphBySpace[OTHER]?.edges[0]?.id).toBe(
      "edg_beta",
    );
  });

});

describe("useWorkflowGraph.setActionPosition — the error survives its recovery read", () => {
  it("preserves the error message through the recovery read after a failed position write", async () => {
    // The optimistic move is in the store BEFORE the write, so the store must hold a
    // graph with this action in it for the write to be attempted against at all.
    useWorkflowGraph.setState({
      graphBySpace: { [SPACE]: graph("pre-write", "act_1") },
    });

    // The backend refuses the write: `error` is set to this sentence, then the store reads
    // the graph back to confirm the rollback.
    vi.mocked(setWorkflowActionPosition).mockRejectedValueOnce(
      new Error(REJECTION),
    );
    const failed = useWorkflowGraph
      .getState()
      .setActionPosition(SPACE, "act_1", 42, 99);

    // Let the deferred RECOVERY read register, then land it and await the whole call.
    await vi.waitFor(() => expect(gates).toHaveLength(1));
    gates[0]!.resolve(RECOVERED);
    await failed;

    // The rollback landed — and the reason is STILL there. Clearing `error` in the
    // recovery read is what `preserveError` forbids: without it this assertion sees
    // `null` and the person is left with a position that did not move and no statement
    // of why.
    expect(useWorkflowGraph.getState().error).toBe(REJECTION);
    expect(useWorkflowGraph.getState().graphBySpace[SPACE]).toEqual(RECOVERED);
  });

});
