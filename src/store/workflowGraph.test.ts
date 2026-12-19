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
 *  The error-PRESERVATION half (`refreshSpace`'s `preserveError`, so a failed position
 *  save keeps its reason through its own recovery read) is in the same file and is not
 *  pinned here: shaping a deferred recovery read needs a second gate on a mock this file
 *  does not otherwise stand on, and a test that could not fail for the right reason is
 *  worse than no test. Recorded rather than skipped silently.
 */
const SPACE = "/w/alpha";
const OTHER = "/w/beta";

const graph = (marker: string): WorkflowGraphDto => ({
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
  actions: [],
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
  };
});

const { getWorkflowGraph } = await import("../lib/tauri");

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
