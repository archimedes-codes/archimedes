import { create } from "zustand";

import {
  closeWorkflowLoop,
  createWorkflowAction,
  deleteWorkflowAction,
  deleteWorkflowEdge,
  getWorkflowGraph,
  replaceWorkflowGraph,
  setWorkflowActionPosition,
  updateWorkflowAction,
  updateWorkflowEdge,
  upsertWorkflowEdge,
  type SessionHandoffMode,
  type WorkflowActionDto,
  type WorkflowActionInput,
  type WorkflowActionKind,
  type WorkflowEdgeDto,
  type WorkflowEdgeInput,
  type WorkflowEndpointKind,
  type WorkflowGraphDto,
} from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import { LOOP_STOP_REASON_STOPPED } from "../lib/loopStopReason";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "./targetGeneration";
import { useTasks } from "./tasks";

interface WorkflowGraphState {
  graphBySpace: Record<string, WorkflowGraphDto>;
  loadingBySpace: Record<string, boolean>;
  error: string | null;

  load: (spacePath: string) => Promise<WorkflowGraphDto | null>;
  upsertEdge: (params: {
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
    /** See `upsertWorkflowEdge`: the position of the edge a splice replaces. */
    sortOrder?: number | null;
  }) => Promise<WorkflowEdgeDto>;
  updateEdge: (params: {
    spacePath: string;
    edgeId: string;
    auto?: boolean;
    outcome?: string | null;
    sessionMode?: SessionHandoffMode;
  }) => Promise<WorkflowEdgeDto>;
  deleteEdge: (spacePath: string, edgeId: string) => Promise<void>;
  createAction: (params: {
    spacePath: string;
    kind: WorkflowActionKind;
    label?: string | null;
    configJson: string;
    positionX?: number | null;
    positionY?: number | null;
  }) => Promise<WorkflowActionDto>;
  updateAction: (params: {
    spacePath: string;
    actionId: string;
    label?: string | null;
    configJson?: string;
  }) => Promise<WorkflowActionDto>;
  deleteAction: (spacePath: string, actionId: string) => Promise<void>;
  setActionPosition: (
    spacePath: string,
    actionId: string,
    positionX: number | null,
    positionY: number | null,
  ) => Promise<void>;
  stopLoop: (spacePath: string) => Promise<void>;
  replaceGraph: (
    spacePath: string,
    actions: WorkflowActionInput[],
    edges: WorkflowEdgeInput[],
  ) => Promise<WorkflowGraphDto>;
  clearError: () => void;
}

/**
 * Re-read one Space's graph after a write.
 *
 * `preserveError` is the difference between "the write failed and was recovered from"
 * and "nothing happened". `setWorkflowActionPosition` rolls a rejected position back and
 * then reads the graph to confirm the rollback — and the read used to clear `error`, so
 * the position was restored and the REASON vanished, leaving the action resolved as
 * though it had succeeded. `stopLoop` already had the right shape (set `error`, do NOT
 * call a clearing refresh); this makes the clearing an explicit choice at each call site
 * rather than a default every writer inherits.
 */
async function refreshSpace(
  spacePath: string,
  set: (fn: (s: WorkflowGraphState) => Partial<WorkflowGraphState>) => void,
  alsoBoard = false,
  preserveError = false,
  generation = currentTargetGeneration(),
): Promise<WorkflowGraphDto | null> {
  const graph = await getWorkflowGraph(spacePath);
  if (!isCurrentTargetGeneration(generation)) return null;
  set((s) => ({
    graphBySpace: { ...s.graphBySpace, [spacePath]: graph },
    ...(preserveError ? {} : { error: null }),
  }));
  if (alsoBoard && useTasks.getState().boardsBySpace[spacePath] !== undefined) {
    void useTasks.getState().load(spacePath);
  }
  return graph;
}

let requestTokenBySpace: Record<string, number> = {};

/** Clear per-Space request tokens on target switch so stale graph loads cannot land. */
export function resetWorkflowGraphAsyncState(): void {
  requestTokenBySpace = {};
}

function nextTokenFor(spacePath: string): number {
  const next = (requestTokenBySpace[spacePath] ?? 0) + 1;
  requestTokenBySpace[spacePath] = next;
  return next;
}

function isLatestToken(spacePath: string, token: number): boolean {
  return requestTokenBySpace[spacePath] === token;
}

export const useWorkflowGraph = create<WorkflowGraphState>((set) => ({
  graphBySpace: {},
  loadingBySpace: {},
  error: null,

  load: async (spacePath) => {
    const generation = currentTargetGeneration();
    const token = nextTokenFor(spacePath);
    set((s) => ({
      loadingBySpace: { ...s.loadingBySpace, [spacePath]: true },
    }));
    try {
      const graph = await getWorkflowGraph(spacePath);
      if (
        !isLatestToken(spacePath, token) ||
        !isCurrentTargetGeneration(generation)
      ) {
        return null;
      }
      set((s) => ({
        graphBySpace: { ...s.graphBySpace, [spacePath]: graph },
        loadingBySpace: { ...s.loadingBySpace, [spacePath]: false },
        error: null,
      }));
      return graph;
    } catch {
      if (!isCurrentTargetGeneration(generation)) return null;
      set((s) => ({
        loadingBySpace: { ...s.loadingBySpace, [spacePath]: false },
      }));
      return null;
    }
  },

  upsertEdge: async (params) => {
    const generation = currentTargetGeneration();
    try {
      const edge = await upsertWorkflowEdge(params);
      if (!isCurrentTargetGeneration(generation)) return edge;
      nextTokenFor(params.spacePath);
      await refreshSpace(params.spacePath, set, true, false, generation);
      return edge;
    } catch (err) {
      if (isCurrentTargetGeneration(generation)) {
        set({ error: describeIpcError(err) });
      }
      throw err;
    }
  },

  updateEdge: async (params) => {
    const generation = currentTargetGeneration();
    try {
      const edge = await updateWorkflowEdge(params);
      if (!isCurrentTargetGeneration(generation)) return edge;
      nextTokenFor(params.spacePath);
      await refreshSpace(params.spacePath, set, true, false, generation);
      return edge;
    } catch (err) {
      if (isCurrentTargetGeneration(generation)) {
        set({ error: describeIpcError(err) });
      }
      throw err;
    }
  },

  deleteEdge: async (spacePath, edgeId) => {
    const generation = currentTargetGeneration();
    try {
      await deleteWorkflowEdge(spacePath, edgeId);
      if (!isCurrentTargetGeneration(generation)) return;
      nextTokenFor(spacePath);
      await refreshSpace(spacePath, set, true, false, generation);
    } catch (err) {
      if (isCurrentTargetGeneration(generation)) {
        set({ error: describeIpcError(err) });
      }
      throw err;
    }
  },

  createAction: async (params) => {
    const generation = currentTargetGeneration();
    try {
      const action = await createWorkflowAction(params);
      if (!isCurrentTargetGeneration(generation)) return action;
      await refreshSpace(params.spacePath, set, false, false, generation);
      return action;
    } catch (err) {
      if (isCurrentTargetGeneration(generation)) {
        set({ error: describeIpcError(err) });
      }
      throw err;
    }
  },

  updateAction: async (params) => {
    const generation = currentTargetGeneration();
    try {
      const action = await updateWorkflowAction(params);
      if (!isCurrentTargetGeneration(generation)) return action;
      await refreshSpace(params.spacePath, set, false, false, generation);
      return action;
    } catch (err) {
      if (isCurrentTargetGeneration(generation)) {
        set({ error: describeIpcError(err) });
      }
      throw err;
    }
  },

  deleteAction: async (spacePath, actionId) => {
    const generation = currentTargetGeneration();
    try {
      await deleteWorkflowAction(spacePath, actionId);
      if (!isCurrentTargetGeneration(generation)) return;
      await refreshSpace(spacePath, set, true, false, generation);
    } catch (err) {
      if (isCurrentTargetGeneration(generation)) {
        set({ error: describeIpcError(err) });
      }
      throw err;
    }
  },

  setActionPosition: async (spacePath, actionId, positionX, positionY) => {
    const generation = currentTargetGeneration();
    set((s) => {
      const current = s.graphBySpace[spacePath];
      if (!current) return {};
      return {
        graphBySpace: {
          ...s.graphBySpace,
          [spacePath]: {
            ...current,
            actions: current.actions.map((a) =>
              a.id === actionId ? { ...a, positionX, positionY } : a,
            ),
          },
        },
      };
    });
    try {
      await setWorkflowActionPosition(spacePath, actionId, positionX, positionY);
    } catch (err) {
      if (!isCurrentTargetGeneration(generation)) return;
      set({ error: describeIpcError(err) });
      await refreshSpace(spacePath, set, false, true, generation);
    }
  },

  stopLoop: async (spacePath) => {
    const generation = currentTargetGeneration();
    try {
      await closeWorkflowLoop(spacePath, LOOP_STOP_REASON_STOPPED);
      if (!isCurrentTargetGeneration(generation)) return;
      await refreshSpace(spacePath, set, false, false, generation);
    } catch (err) {
      if (isCurrentTargetGeneration(generation)) {
        set({ error: describeIpcError(err) });
      }
    }
  },

  replaceGraph: async (spacePath, actions, edges) => {
    const generation = currentTargetGeneration();
    try {
      nextTokenFor(spacePath);
      const graph = await replaceWorkflowGraph(spacePath, actions, edges);
      if (!isCurrentTargetGeneration(generation)) return graph;
      set((s) => ({
        graphBySpace: { ...s.graphBySpace, [spacePath]: graph },
        error: null,
      }));
      if (useTasks.getState().boardsBySpace[spacePath] !== undefined) {
        void useTasks.getState().load(spacePath);
      }
      return graph;
    } catch (err) {
      if (isCurrentTargetGeneration(generation)) {
        set({ error: describeIpcError(err) });
      }
      throw err;
    }
  },

  clearError: () => set({ error: null }),
}));
