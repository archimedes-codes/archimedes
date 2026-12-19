import { invoke } from "@tauri-apps/api/core";

import type { StageDto, TaskRow } from "../types";

export type SessionHandoffMode = "new" | "keep" | "compact";
export type WorkflowEndpointKind = "stage" | "action";
export type WorkflowActionKind = "sequence" | "pull_next";

export interface WorkflowEdgeDto {
  id: string;
  spacePath: string;
  sourceKind: WorkflowEndpointKind;
  sourceId: string;
  sourcePort: string;
  targetKind: WorkflowEndpointKind;
  targetId: string;
  sortOrder: number;
  auto: boolean;
  outcome: string | null;
  sessionMode: SessionHandoffMode;
}

export interface WorkflowActionDto {
  id: string;
  spacePath: string;
  kind: WorkflowActionKind;
  label: string | null;
  configJson: string;
  positionX: number | null;
  positionY: number | null;
}

export interface WorkflowLoopRunDto {
  id: string;
  spacePath: string;
  actionId: string;
  startedAt: number;
  finishedAt: number | null;
  tasksCompleted: number;
  consecutiveFailures: number;
  totalSteps: number;
  totalCostUsd: number | null;
  stopReason: string | null;
}

export interface WorkflowGraphDto {
  edges: WorkflowEdgeDto[];
  actions: WorkflowActionDto[];
  activeLoop: WorkflowLoopRunDto | null;
}

export interface PullNextConfig {
  sourceStageSlug: string;
  targetStageSlug?: string | null;
  tagFilter?: string | null;
  maxTasks?: number | null;
  ceilingUsd?: number | null;
  maxConsecutiveFailures?: number | null;
}

export interface LoopStepVerdict {
  pull: boolean;
  task: TaskRow | null;
  targetStage: StageDto | null;
  stopReason: string | null;
  loopRun: WorkflowLoopRunDto | null;
}

export interface WorkflowActionInput {
  id?: string | null;
  kind: WorkflowActionKind;
  label?: string | null;
  configJson: string;
  positionX?: number | null;
  positionY?: number | null;
}

export interface WorkflowEdgeInput {
  id?: string | null;
  sourceKind: WorkflowEndpointKind;
  sourceId: string;
  sourcePort: string;
  targetKind: WorkflowEndpointKind;
  targetId: string;
  sortOrder: number;
  auto: boolean;
  outcome?: string | null;
  sessionMode: SessionHandoffMode;
}

export async function getWorkflowGraph(
  spacePath: string,
): Promise<WorkflowGraphDto> {
  return invoke<WorkflowGraphDto>("get_workflow_graph", { spacePath });
}

export async function upsertWorkflowEdge(params: {
  spacePath: string;
  id?: string | null;
  sourceKind: WorkflowEndpointKind;
  sourceId: string;
  sourcePort: string;
  targetKind: WorkflowEndpointKind;
  targetId: string;
  auto: boolean;
  outcome?: string | null;
  sessionMode: SessionHandoffMode;
}): Promise<WorkflowEdgeDto> {
  return invoke<WorkflowEdgeDto>("upsert_workflow_edge", {
    spacePath: params.spacePath,
    id: params.id ?? null,
    sourceKind: params.sourceKind,
    sourceId: params.sourceId,
    sourcePort: params.sourcePort,
    targetKind: params.targetKind,
    targetId: params.targetId,
    auto: params.auto,
    outcome: params.outcome ?? null,
    sessionMode: params.sessionMode,
  });
}

export async function updateWorkflowEdge(params: {
  spacePath: string;
  edgeId: string;
  auto?: boolean;
  outcome?: string | null;
  sessionMode?: SessionHandoffMode;
}): Promise<WorkflowEdgeDto> {
  return invoke<WorkflowEdgeDto>("update_workflow_edge", {
    spacePath: params.spacePath,
    edgeId: params.edgeId,
    auto: params.auto,
    outcome: params.outcome,
    sessionMode: params.sessionMode,
  });
}

export async function deleteWorkflowEdge(
  spacePath: string,
  edgeId: string,
): Promise<void> {
  await invoke<void>("delete_workflow_edge", { spacePath, edgeId });
}

export async function createWorkflowAction(params: {
  spacePath: string;
  kind: WorkflowActionKind;
  label?: string | null;
  configJson: string;
  positionX?: number | null;
  positionY?: number | null;
}): Promise<WorkflowActionDto> {
  return invoke<WorkflowActionDto>("create_workflow_action", {
    spacePath: params.spacePath,
    kind: params.kind,
    label: params.label ?? null,
    configJson: params.configJson,
    positionX: params.positionX ?? null,
    positionY: params.positionY ?? null,
  });
}

export async function updateWorkflowAction(params: {
  spacePath: string;
  actionId: string;
  label?: string | null;
  configJson?: string;
}): Promise<WorkflowActionDto> {
  return invoke<WorkflowActionDto>("update_workflow_action", {
    spacePath: params.spacePath,
    actionId: params.actionId,
    label: params.label,
    configJson: params.configJson,
  });
}

export async function deleteWorkflowAction(
  spacePath: string,
  actionId: string,
): Promise<void> {
  await invoke<void>("delete_workflow_action", { spacePath, actionId });
}

export async function setWorkflowActionPosition(
  spacePath: string,
  actionId: string,
  positionX: number | null,
  positionY: number | null,
): Promise<void> {
  await invoke<void>("set_workflow_action_position", {
    spacePath,
    actionId,
    positionX,
    positionY,
  });
}

export async function updateTaskSessionStage(
  taskId: string,
  sessionId: string,
  stageSlug: string,
): Promise<void> {
  await invoke<void>("update_task_session_stage", {
    taskId,
    sessionId,
    stageSlug,
  });
}

export async function stepWorkflowLoop(params: {
  spacePath: string;
  actionId: string;
  /** The card whose Session is stepping, or `null` when the caller has none.
   *
   *  Rust reads that card's OWN accumulated `cost_usd` and folds it into the loop's
   *  ceiling exactly once, which is what makes the ceiling a cumulative bound over the
   *  whole task-run rather than over the one Session that happened to settle. A caller
   *  with no card passes `null`, and the ceiling then sees only `costDeltaUsd`. */
  originTaskId?: string | null;
  costDeltaUsd?: number | null;
  runningSessionIds: string[];
}): Promise<LoopStepVerdict> {
  return invoke<LoopStepVerdict>("step_workflow_loop", {
    spacePath: params.spacePath,
    actionId: params.actionId,
    originTaskId: params.originTaskId ?? null,
    costDeltaUsd: params.costDeltaUsd ?? null,
    runningSessionIds: params.runningSessionIds,
  });
}

export async function recordWorkflowLoopFailure(
  spacePath: string,
  maxConsecutiveFailures?: number | null,
): Promise<WorkflowLoopRunDto | null> {
  return invoke<WorkflowLoopRunDto | null>("record_workflow_loop_failure", {
    spacePath,
    maxConsecutiveFailures: maxConsecutiveFailures ?? null,
  });
}

export async function closeWorkflowLoop(
  spacePath: string,
  stopReason: string,
): Promise<void> {
  await invoke<void>("close_workflow_loop", { spacePath, stopReason });
}

export async function replaceWorkflowGraph(
  spacePath: string,
  actions: WorkflowActionInput[],
  edges: WorkflowEdgeInput[],
): Promise<WorkflowGraphDto> {
  return invoke<WorkflowGraphDto>("replace_workflow_graph", {
    spacePath,
    actions,
    edges,
  });
}

export type WorkflowFileScope = "user" | "project";

export interface WorkflowFileEntryDto {
  slug: string;
  scope: WorkflowFileScope;
  path: string;
  content: string;
}

export async function listWorkflowFiles(
  spacePath?: string | null,
): Promise<WorkflowFileEntryDto[]> {
  return invoke<WorkflowFileEntryDto[]>("list_workflow_files", {
    spacePath: spacePath ?? null,
  });
}

export async function saveWorkflowFile(params: {
  spacePath?: string | null;
  scope: WorkflowFileScope;
  slug: string;
  content: string;
}): Promise<WorkflowFileEntryDto> {
  return invoke<WorkflowFileEntryDto>("save_workflow_file", {
    spacePath: params.spacePath ?? null,
    scope: params.scope,
    slug: params.slug,
    content: params.content,
  });
}

export async function deleteWorkflowFile(params: {
  spacePath?: string | null;
  scope: WorkflowFileScope;
  slug: string;
}): Promise<void> {
  await invoke<void>("delete_workflow_file", {
    spacePath: params.spacePath ?? null,
    scope: params.scope,
    slug: params.slug,
  });
}
