import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  connectQuickAddStage,
  connectQuickAddStageSplice,
  createQuickAddStage,
  createWorkflowActionNode,
} from "./workflowQuickAddActions";
import { useTasks } from "../../store/tasks";
import { useWorkflowGraph } from "../../store/workflowGraph";
import { resetStores } from "../../test/resetStores";
import type {
  StageWithTasks,
  WorkflowActionDto,
  WorkflowEdgeDto,
  WorkflowGraphDto,
} from "../../lib/tauri";

/**
 * THE QUICK-ADD SPLICE — three choices, one remove-and-reconnect.
 *
 * Quick-add can be opened from an existing connection (**Insert step**), which carries a
 * `spliceEdgeId`. Every one of the three answers — a new Stage, an EXISTING Stage, a new
 * action — has to run the same sequence: write the replacement pair, then delete the
 * original. Two of the three did not, and the third ran it in the wrong order:
 *
 *  - **order.** Deleting the original BEFORE the replacement pair was written means an
 *    interruption between them (a refused upsert, a rejected IPC, a closed window) leaves
 *    the Space with the route GONE and the insert attached to nothing. Reconnecting first
 *    can only fail safe: the worst case is a moment where the source has both edges.
 *  - **the EXISTING-Stage choice ignored `spliceEdgeId` entirely**, so it appended a
 *    second outgoing edge and left the original routing straight past the new node — an
 *    append where the user asked for an insert.
 *  - **the position.** A replacement edge gets a fresh id, so storage cannot match it to
 *    the row it replaces and appends at `MAX(sort_order) + 1`, while `advise.rs` picks
 *    `v2_edges[0]` for an unnamed outcome. Inserting X into `A → B` beside an existing
 *    `A → C` therefore made the advice choose C. The splice now passes the replaced
 *    edge's `sortOrder` through.
 */
const SPACE = "/w/alpha";

const stageWith = (slug: string, sortOrder: number): StageWithTasks => ({
  stage: {
    spacePath: SPACE,
    slug,
    label: slug,
    sortOrder,
    onEnter: "none",
    onEnterSkill: null,
    nextSlugs: null,
    auto: false,
    promptPrefix: null,
    positionX: null,
    positionY: null,
  },
  tasks: [],
});

const edge = (over: Partial<WorkflowEdgeDto> = {}): WorkflowEdgeDto => ({
  id: "edg_original",
  spacePath: SPACE,
  sourceKind: "stage",
  sourceId: "research",
  sourcePort: "out",
  targetKind: "stage",
  targetId: "done",
  auto: true,
  outcome: "approved",
  sessionMode: "compact",
  sortOrder: 0,
  ...over,
});

const graphWith = (edges: WorkflowEdgeDto[]): WorkflowGraphDto => ({
  edges,
  actions: [],
  activeLoop: null,
});

/** Calls recorded against the graph store, in order — the ORDER is half of what these
 *  tests are about, so a spy per method would not do. */
let calls: string[] = [];
let upserts: Array<Record<string, unknown>> = [];

beforeEach(() => {
  resetStores();
  calls = [];
  upserts = [];
  useTasks.setState({
    boardsBySpace: {
      [SPACE]: [stageWith("research", 0), stageWith("done", 1)],
    },
  });
  useWorkflowGraph.setState({
    graphBySpace: { [SPACE]: graphWith([edge({ sortOrder: 4 })]) },
    loadingBySpace: {},
    error: null,
  });
  useTasks.getState().createStage = vi.fn(async () => ({
    spacePath: SPACE,
    slug: "inserted",
    label: "Inserted",
    sortOrder: 0,
    onEnter: "none",
    onEnterSkill: null,
    nextSlugs: null,
    auto: false,
    promptPrefix: null,
    positionX: null,
    positionY: null,
  })) as never;
  useTasks.getState().setStageSkill = vi.fn(async () => undefined) as never;
  useTasks.getState().setStagePosition = vi.fn(async () => undefined) as never;
  useWorkflowGraph.getState().createAction = vi.fn(async () => ({
    id: "act_new",
    spacePath: SPACE,
    kind: "sequence",
    label: "Then",
    configJson: "{}",
    positionX: null,
    positionY: null,
  })) as never;
  useWorkflowGraph.getState().deleteEdge = vi.fn(
    async (_space: string, edgeId: string) => {
      calls.push(`delete:${edgeId}`);
    },
  ) as never;
  useWorkflowGraph.getState().upsertEdge = vi.fn(
    async (params: Record<string, unknown>) => {
      calls.push(
        `upsert:${params.sourceKind}:${params.sourceId}->${params.targetKind}:${params.targetId}`,
      );
      upserts.push(params);
      return edge({ id: `edg_${upserts.length}` });
    },
  ) as never;
});

describe("createQuickAddStage — the Insert-step splice", () => {
  it("writes the replacement pair BEFORE deleting the original", async () => {
    await createQuickAddStage({
      spacePath: SPACE,
      quickAdd: {
        anchor: { x: 0, y: 0 },
        sourceId: "research",
        sourceKind: "stage",
        sourcePort: "out",
        spliceEdgeId: "edg_original",
      },
      v2Graph: useWorkflowGraph.getState().graphBySpace[SPACE],
      label: "Inserted",
      skill: null,
    });
    const deleteAt = calls.findIndex((c) => c.startsWith("delete:"));
    expect(deleteAt).toBeGreaterThan(-1);
    expect(calls.slice(0, deleteAt)).toHaveLength(2);
    expect(calls[deleteAt]).toBe("delete:edg_original");
  });

  it("carries the replaced edge's position, its rule and its outcome", async () => {
    await createQuickAddStage({
      spacePath: SPACE,
      quickAdd: {
        anchor: { x: 0, y: 0 },
        sourceId: "research",
        sourceKind: "stage",
        sourcePort: "out",
        spliceEdgeId: "edg_original",
      },
      v2Graph: useWorkflowGraph.getState().graphBySpace[SPACE],
      label: "Inserted",
      skill: null,
    });
    expect(upserts[0]).toMatchObject({
      targetId: "inserted",
      auto: true,
      outcome: "approved",
      sessionMode: "compact",
      sortOrder: 4,
    });
    // THE SECOND HALF CARRIES THE ORIGINAL'S OUTCOME TOO. Both splices hardcoded
    // `outcome: null`, which drops the condition the second half of the chain was
    // configured under.
    expect(upserts[1]).toMatchObject({
      sourceId: "inserted",
      targetId: "done",
      outcome: "approved",
      sessionMode: "compact",
    });
  });

  it("appends rather than splices when there is no spliceEdgeId", async () => {
    await createQuickAddStage({
      spacePath: SPACE,
      quickAdd: {
        anchor: { x: 0, y: 0 },
        sourceId: "research",
        sourceKind: "stage",
        sourcePort: "out",
      },
      v2Graph: useWorkflowGraph.getState().graphBySpace[SPACE],
      label: "Inserted",
      skill: null,
    });
    expect(calls).not.toContain("delete:edg_original");
    expect(calls).toHaveLength(1);
    // `undefined`, not ABSENT: the splice path passes `spliced?.sortOrder`, and a plain
    // append therefore passes `undefined` — which the command layer maps to `null` and
    // storage reads as "no position named, append at the tail".
    expect(upserts[0]?.sortOrder).toBeUndefined();
  });
});

describe("connectQuickAddStageSplice — the choice that used to ignore the splice", () => {
  it("splits the connection instead of appending a second edge", async () => {
    const result = await connectQuickAddStageSplice({
      spacePath: SPACE,
      quickAdd: {
        anchor: { x: 0, y: 0 },
        sourceId: "research",
        sourceKind: "stage",
        sourcePort: "out",
        spliceEdgeId: "edg_original",
      },
      v2Graph: useWorkflowGraph.getState().graphBySpace[SPACE],
      targetSlug: "inserted",
    });
    expect(result).not.toBeNull();
    expect(calls).toEqual([
      "upsert:stage:research->stage:inserted",
      "upsert:stage:inserted->stage:done",
      "delete:edg_original",
    ]);
    expect(upserts[0]).toMatchObject({ sortOrder: 4, outcome: "approved" });
  });

  it("falls back to the plain append when there is nothing to splice", async () => {
    await connectQuickAddStageSplice({
      spacePath: SPACE,
      quickAdd: {
        anchor: { x: 0, y: 0 },
        sourceId: "research",
        sourceKind: "stage",
        sourcePort: "out",
      },
      v2Graph: useWorkflowGraph.getState().graphBySpace[SPACE],
      targetSlug: "done",
    });
    expect(calls).toEqual(["upsert:stage:research->stage:done"]);
  });

  it("writes nothing when quick-add has no source — the case the popover now hides", async () => {
    const result = await connectQuickAddStage({
      spacePath: SPACE,
      quickAdd: {
        anchor: { x: 0, y: 0 },
        sourceId: null,
        sourceKind: null,
        sourcePort: "out",
      },
      targetSlug: "done",
    });
    expect(result).toBeNull();
    expect(calls).toHaveLength(0);
  });
});

describe("createWorkflowActionNode — the action path runs the same sequence", () => {
  it("replaces before deleting, and keeps the position", async () => {
    await createWorkflowActionNode({
      spacePath: SPACE,
      kind: "sequence",
      columns: [stageWith("research", 0), stageWith("done", 1)],
      connectFrom: {
        sourceId: "research",
        sourceKind: "stage",
        sourcePort: "out",
      },
      spliceFrom: edge({ sortOrder: 7 }),
    });
    const deleteAt = calls.findIndex((c) => c.startsWith("delete:"));
    expect(deleteAt).toBe(2);
    expect(upserts[0]).toMatchObject({
      targetKind: "action",
      targetId: "act_new",
      sortOrder: 7,
      outcome: "approved",
      sessionMode: "compact",
    });
    expect(upserts[1]).toMatchObject({
      sourceId: "act_new",
      targetId: "done",
      outcome: "approved",
    });
  });

  it("connects without a splice when there is none", async () => {
    const action: WorkflowActionDto = await createWorkflowActionNode({
      spacePath: SPACE,
      kind: "pull_next",
      columns: [stageWith("research", 0)],
      connectFrom: {
        sourceId: "research",
        sourceKind: "stage",
        sourcePort: "out",
      },
    });
    expect(action.id).toBe("act_new");
    expect(calls).toEqual(["upsert:stage:research->action:act_new"]);
    expect(calls).not.toContain("delete:edg_original");
  });
});