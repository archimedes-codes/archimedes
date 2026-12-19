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

async function refreshSpace(
  spacePath: string,
  set: (fn: (s: WorkflowGraphState) => Partial<WorkflowGraphState>) => void,
  alsoBoard = false,
): Promise<WorkflowGraphDto> {
  const graph = await getWorkflowGraph(spacePath);
  set((s) => ({
    graphBySpace: { ...s.graphBySpace, [spacePath]: graph },
    error: null,
  }));
  if (alsoBoard && useTasks.getState().boardsBySpace[spacePath] !== undefined) {
    void useTasks.getState().load(spacePath);
  }
  return graph;
}

export const useWorkflowGraph = create<WorkflowGraphState>((set) => ({
  graphBySpace: {},
  loadingBySpace: {},
  error: null,

  load: async (spacePath) => {
    set((s) => ({
      loadingBySpace: { ...s.loadingBySpace, [spacePath]: true },
    }));
    try {
      const graph = await getWorkflowGraph(spacePath);
      set((s) => ({
        graphBySpace: { ...s.graphBySpace, [spacePath]: graph },
        loadingBySpace: { ...s.loadingBySpace, [spacePath]: false },
        error: null,
      }));
      return graph;
    } catch {
      // Initial graph load is best-effort alongside the board read; keep `error`
      // for explicit user write failures so a legacy/unmocked environment stays quiet.
      set((s) => ({
        loadingBySpace: { ...s.loadingBySpace, [spacePath]: false },
      }));
      return null;
    }
  },

  upsertEdge: async (params) => {
    try {
      const edge = await upsertWorkflowEdge(params);
      await refreshSpace(params.spacePath, set, true);
      return edge;
    } catch (err) {
      set({ error: describeIpcError(err) });
      throw err;
    }
  },

  updateEdge: async (params) => {
    try {
      const edge = await updateWorkflowEdge(params);
      await refreshSpace(params.spacePath, set, true);
      return edge;
    } catch (err) {
      set({ error: describeIpcError(err) });
      throw err;
    }
  },

  deleteEdge: async (spacePath, edgeId) => {
    try {
      await deleteWorkflowEdge(spacePath, edgeId);
      await refreshSpace(spacePath, set, true);
    } catch (err) {
      set({ error: describeIpcError(err) });
      throw err;
    }
  },

  createAction: async (params) => {
    try {
      const action = await createWorkflowAction(params);
      await refreshSpace(params.spacePath, set, false);
      return action;
    } catch (err) {
      set({ error: describeIpcError(err) });
      throw err;
    }
  },

  updateAction: async (params) => {
    try {
      const action = await updateWorkflowAction(params);
      await refreshSpace(params.spacePath, set, false);
      return action;
    } catch (err) {
      set({ error: describeIpcError(err) });
      throw err;
    }
  },

  deleteAction: async (spacePath, actionId) => {
    try {
      await deleteWorkflowAction(spacePath, actionId);
      await refreshSpace(spacePath, set, true);
    } catch (err) {
      set({ error: describeIpcError(err) });
      throw err;
    }
  },

  setActionPosition: async (spacePath, actionId, positionX, positionY) => {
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
      set({ error: describeIpcError(err) });
      await refreshSpace(spacePath, set, false);
    }
  },

  stopLoop: async (spacePath) => {
    try {
      await closeWorkflowLoop(spacePath, LOOP_STOP_REASON_STOPPED);
      await refreshSpace(spacePath, set, false);
    } catch (err) {
      set({ error: describeIpcError(err) });
    }
  },

  replaceGraph: async (spacePath, actions, edges) => {
    try {
      const graph = await replaceWorkflowGraph(spacePath, actions, edges);
      set((s) => ({
        graphBySpace: { ...s.graphBySpace, [spacePath]: graph },
        error: null,
      }));
      if (useTasks.getState().boardsBySpace[spacePath] !== undefined) {
        void useTasks.getState().load(spacePath);
      }
      return graph;
    } catch (err) {
      set({ error: describeIpcError(err) });
      throw err;
    }
  },

  clearError: () => set({ error: null }),
}));
