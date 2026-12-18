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
    if (spliced) {
      await useWorkflowGraph
        .getState()
        .deleteEdge(params.spacePath, spliced.id);
    }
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
        outcome: null,
        sessionMode: spliced.sessionMode,
      });
    }
    return { kind: "edge", edge: newEdge };
  }
  return { kind: "stage", slug: created.slug };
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
