import type {
  StageWithTasks,
  WorkflowActionDto,
  WorkflowEdgeDto,
  WorkflowEndpointKind,
  WorkflowGraphDto,
} from "../../lib/tauri";
import { useTasks } from "../../store/tasks";
import { useWorkflowGraph } from "../../store/workflowGraph";
import { deriveWorkflowStageOrder } from "./workflowGraphLayout";

export interface QuickAddState {
  anchor: { x: number; y: number };
  sourceId: string | null;
  sourceKind: WorkflowEndpointKind | null;
  sourcePort: string;
  spliceEdgeId?: string;
  flowPos?: { x: number; y: number };
}

export function buildDefaultActionConfig(
  kind: "sequence" | "pull_next",
  columns: readonly StageWithTasks[] | undefined,
): string {
  return kind === "sequence"
    ? JSON.stringify({ ports: 2 })
    : JSON.stringify({
        sourceStageSlug: columns?.[0]?.stage.slug ?? "backlog",
        targetStageSlug: columns?.[1]?.stage.slug ?? null,
        maxTasks: 10,
        maxConsecutiveFailures: 2,
      });
}

export async function createWorkflowActionNode(params: {
  spacePath: string;
  kind: "sequence" | "pull_next";
  columns: readonly StageWithTasks[] | undefined;
  pos?: { x: number; y: number };
  connectFrom?: {
    sourceId: string;
    sourceKind: WorkflowEndpointKind;
    sourcePort: string;
  };
  /**
   * The v2 edge the quick-add was opened FROM, when it was opened from an existing
   * connection (`handleSpliceEdge`). Inserting an action on a connection is a
   * remove-and-reconnect: the original edge must be DELETED, the source re-pointed at
   * the new action, and the action re-pointed at the original destination — carrying
   * the original's `auto` / `outcome` / `sessionMode` so the splice does not silently
   * reset a rule the person had configured. Without it the insert merely ADDED an
   * outgoing edge and left the old connection in place.
   *
   * The sequence is the one `createQuickAddStage` already runs for a new stage.
   */
  spliceFrom?: WorkflowEdgeDto;
}): Promise<WorkflowActionDto> {
  const action = await useWorkflowGraph.getState().createAction({
    spacePath: params.spacePath,
    kind: params.kind,
    label: params.kind === "sequence" ? "Then" : "Pull next",
    configJson: buildDefaultActionConfig(params.kind, params.columns),
    positionX: params.pos?.x ?? null,
    positionY: params.pos?.y ?? null,
  });
  if (params.connectFrom) {
    const spliced = params.spliceFrom;
    // WRITE THE REPLACEMENT PAIR FIRST, then delete the original.
    //
    // The old order deleted the connection and only then wrote the two halves that
    // replace it, so an interruption between the two — a refused upsert, a closed
    // window, a rejected IPC — left the Space with the original route GONE and the
    // insert not attached to anything. `createQuickAddStage`'s action path had the same
    // shape; both are reordered here and there for the same reason. Reconnecting
    // before removing is also the only order that can fail safe: the worst case of the
    // new order is a brief moment where the source has both edges, which the next read
    // resolves, whereas the worst case of the old order is a lost route.
    if (spliced) {
      await useWorkflowGraph.getState().upsertEdge({
        spacePath: params.spacePath,
        sourceKind: params.connectFrom.sourceKind,
        sourceId: params.connectFrom.sourceId,
        sourcePort: params.connectFrom.sourcePort,
        targetKind: "action",
        targetId: action.id,
        // A fresh edge is `auto` (the quick-add path's own default); a SPLICE inherits
        // the connection it was inserted into, which is what the person configured it to
        // be. `outcome` and `sessionMode` ride with it for the same reason — the splice
        // replaces a named, conditional connection and a null there would drop the
        // condition.
        auto: spliced ? spliced.auto : true,
        outcome: spliced?.outcome ?? null,
        sessionMode: spliced?.sessionMode ?? "new",
        // THE SORT ORDER OF THE EDGE BEING REPLACED, and this is the half that decides
        // which route the advice takes. A replacement edge gets a fresh id, so storage
        // cannot match it to the one it replaces and appends it at `MAX(sort_order) + 1`
        // — AFTER the source's remaining edges — while `advise.rs` picks `v2_edges[0]`
        // for an unnamed outcome. Inserting X into `A → B` beside an existing `A → C`
        // therefore made advice choose C. Passing the position through keeps the
        // replacement where the person put the connection.
        sortOrder: spliced?.sortOrder,
      });
      await useWorkflowGraph.getState().upsertEdge({
        spacePath: params.spacePath,
        sourceKind: "action",
        sourceId: action.id,
        sourcePort: "out",
        targetKind: spliced.targetKind,
        targetId: spliced.targetId,
        auto: spliced.auto,
        // The original's OWN outcome, and not `null`: `advise.rs` names a Then's output
        // by its `outcome`, so a splice that nulled it dropped the condition the second
        // half of the chain was written under.
        outcome: spliced.outcome,
        sessionMode: spliced.sessionMode,
      });
      await useWorkflowGraph.getState().deleteEdge(params.spacePath, spliced.id);
      return action;
    }
    await useWorkflowGraph.getState().upsertEdge({
      spacePath: params.spacePath,
      sourceKind: params.connectFrom.sourceKind,
      sourceId: params.connectFrom.sourceId,
      sourcePort: params.connectFrom.sourcePort,
      targetKind: "action",
      targetId: action.id,
      auto: true,
      outcome: null,
      sessionMode: "new",
    });
  }
  return action;
}

export async function createQuickAddStage(params: {
  spacePath: string;
  quickAdd: QuickAddState;
  v2Graph: WorkflowGraphDto | null | undefined;
  label: string;
  skill: string | null;
}): Promise<
  | { kind: "edge"; edge: WorkflowEdgeDto }
  | { kind: "stage"; slug: string }
  | null
> {
  const { createStage, setStageSkill, setStagePosition } = useTasks.getState();
  const created = await createStage(params.spacePath, params.label);
  if (!created) return null;
  if (params.skill) {
    await setStageSkill(params.spacePath, created.slug, params.skill);
  }
  if (params.quickAdd.flowPos) {
    await setStagePosition(
      params.spacePath,
      created.slug,
      params.quickAdd.flowPos.x,
      params.quickAdd.flowPos.y,
    );
  }
  if (params.quickAdd.sourceId && params.quickAdd.sourceKind) {
    const spliced = params.quickAdd.spliceEdgeId
      ? params.v2Graph?.edges.find((e) => e.id === params.quickAdd.spliceEdgeId)
      : undefined;
    // Replacement pair FIRST, original LAST — the same reorder the action path runs, for
    // the same reason: deleting the connection before the two halves that replace it are
    // written means an interruption between them loses the route outright.
    const newEdge = await useWorkflowGraph.getState().upsertEdge({
      spacePath: params.spacePath,
      sourceKind: params.quickAdd.sourceKind,
      sourceId: params.quickAdd.sourceId,
      sourcePort: params.quickAdd.sourcePort,
      targetKind: "stage",
      targetId: created.slug,
      auto: spliced?.auto ?? false,
      outcome: spliced?.outcome ?? null,
      sessionMode: spliced?.sessionMode ?? "new",
      // The REPLACED edge's position, for the reason the action path records: a fresh id
      // cannot be matched to the edge it replaces, so storage appends at
      // `MAX(sort_order) + 1` and `advise.rs` then picks a DIFFERENT edge for an unnamed
      // outcome. Carrying the position through is what keeps the splice in the slot the
      // connection occupied.
      sortOrder: spliced?.sortOrder,
    });
    if (spliced) {
      await useWorkflowGraph.getState().upsertEdge({
        spacePath: params.spacePath,
        sourceKind: "stage",
        sourceId: created.slug,
        sourcePort: "out",
        targetKind: spliced.targetKind,
        targetId: spliced.targetId,
        auto: spliced.auto,
        // The original's own outcome rather than `null`, so a splice does not drop the
        // condition the second half was configured under.
        outcome: spliced.outcome,
        sessionMode: spliced.sessionMode,
      });
      await useWorkflowGraph.getState().deleteEdge(params.spacePath, spliced.id);
    }
    return { kind: "edge", edge: newEdge };
  }
  return { kind: "stage", slug: created.slug };
}

/** Insert a Stage onto an EXISTING connection: the same remove-and-reconnect the other
 *  two quick-add paths run, so choosing an existing Stage from an Insert-step quick-add
 *  SPLICES rather than appending a second outgoing edge.
 *
 *  WHY IT EXISTS. `connectQuickAddStage` ignored `spliceEdgeId` entirely, so an
 *  Insert-step quick-add that answered "connect to an existing Stage" left the original
 *  `A → B` in place and added `A → new`, which is an append and not an insert: the
 *  connection the user asked to split still routes straight past the new node. The
 *  canvas now routes that choice here, and the popover no longer offers the choice at
 *  all when there is no source to splice from (`connectQuickAddStage` returns `null`
 *  for a source-less quick-add and the callback closed as if it had succeeded). */
export async function connectQuickAddStageSplice(params: {
  spacePath: string;
  quickAdd: QuickAddState;
  v2Graph: WorkflowGraphDto | null | undefined;
  targetSlug: string;
}): Promise<WorkflowEdgeDto | null> {
  if (!params.quickAdd.sourceId || !params.quickAdd.sourceKind) return null;
  const spliced = params.quickAdd.spliceEdgeId
    ? params.v2Graph?.edges.find((e) => e.id === params.quickAdd.spliceEdgeId)
    : undefined;
  if (spliced) {
    const first = await useWorkflowGraph.getState().upsertEdge({
      spacePath: params.spacePath,
      sourceKind: params.quickAdd.sourceKind,
      sourceId: params.quickAdd.sourceId,
      sourcePort: params.quickAdd.sourcePort,
      targetKind: "stage",
      targetId: params.targetSlug,
      auto: spliced.auto,
      outcome: spliced.outcome,
      sessionMode: spliced.sessionMode,
      sortOrder: spliced.sortOrder,
    });
    await useWorkflowGraph.getState().upsertEdge({
      spacePath: params.spacePath,
      sourceKind: "stage",
      sourceId: params.targetSlug,
      sourcePort: "out",
      targetKind: spliced.targetKind,
      targetId: spliced.targetId,
      auto: spliced.auto,
      outcome: spliced.outcome,
      sessionMode: spliced.sessionMode,
    });
    await useWorkflowGraph.getState().deleteEdge(params.spacePath, spliced.id);
    void syncStageOrderFromWorkflow(params.spacePath);
    return first;
  }
  return connectQuickAddStage(params);
}

export async function connectQuickAddStage(params: {
  spacePath: string;
  quickAdd: QuickAddState;
  targetSlug: string;
}): Promise<WorkflowEdgeDto | null> {
  if (!params.quickAdd.sourceId || !params.quickAdd.sourceKind) return null;
  const edge = await useWorkflowGraph.getState().upsertEdge({
    spacePath: params.spacePath,
    sourceKind: params.quickAdd.sourceKind,
    sourceId: params.quickAdd.sourceId,
    sourcePort: params.quickAdd.sourcePort,
    targetKind: "stage",
    targetId: params.targetSlug,
    auto: params.quickAdd.sourceKind === "action",
    outcome: null,
    sessionMode: "new",
  });
  void syncStageOrderFromWorkflow(params.spacePath);
  return edge;
}

/**
 * Sync the Tasks board's `sort_order` to match the workflow graph's
 * left-to-right topological order (only writes when the order differs).
 */
export async function syncStageOrderFromWorkflow(spacePath: string): Promise<void> {
  const columns = useTasks.getState().boardsBySpace[spacePath];
  if (!columns || columns.length <= 1) return;
  const v2Graph = useWorkflowGraph.getState().graphBySpace[spacePath] ?? null;
  const current = [...columns]
    .sort((a, b) => a.stage.sortOrder - b.stage.sortOrder)
    .map((c) => c.stage.slug);
  const desired = deriveWorkflowStageOrder(columns, v2Graph);
  if (
    desired.length !== current.length ||
    desired.some((slug, i) => slug !== current[i])
  ) {
    await useTasks.getState().reorderStages(spacePath, desired).catch(() => {});
  }
}
