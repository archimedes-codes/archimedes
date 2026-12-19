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
): Promise<WorkflowGraphDto> {
  const graph = await getWorkflowGraph(spacePath);
  set((s) => ({
    graphBySpace: { ...s.graphBySpace, [spacePath]: graph },
    ...(preserveError ? {} : { error: null }),
  }));
  if (alsoBoard && useTasks.getState().boardsBySpace[spacePath] !== undefined) {
    void useTasks.getState().load(spacePath);
  }
  return graph;
}

/**
 * THE PER-SPACE REQUEST COUNTER, and it exists because an older READ can land after a
 * newer WRITE.
 *
 * `load` stores its response unconditionally, and the canvas fires it UN-AWAITED on mount
 * while `upsertEdge` / `replaceGraph` call `refreshSpace`. So an edit made immediately
 * after a mount can have its `refreshSpace` land FIRST and then be overwritten by the
 * older `load` that left before it — the graph the store holds is the one from before the
 * edit, and the picture the person is looking at is the one they just changed back.
 *
 * A token per Space, taken before the read and compared after it, is the whole fix: a
 * response is applied only while it is still the latest request for that Space. It is a
 * module `let` and not store state on purpose — the counter is not something a component
 * renders, and putting it in the slice would re-render every subscriber for a number
 * nobody reads. `reset()` in `src/test/resetStores.ts` cannot reach it, which is the same
 * caveat `tasks.ts`'s `loadEpoch` carries and for the same reason.
 */
const requestTokenBySpace: Record<string, number> = {};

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
    const token = nextTokenFor(spacePath);
    set((s) => ({
      loadingBySpace: { ...s.loadingBySpace, [spacePath]: true },
    }));
    try {
      const graph = await getWorkflowGraph(spacePath);
      // A response that a newer request has superseded is DROPPED, `loadingBySpace`
      // included: clearing the flag for a request this one replaced would let the
      // canvas paint "loaded" over a read that is still current.
      if (!isLatestToken(spacePath, token)) return null;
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
      // The write is the NEWEST fact about this Space, so it takes the token: a `load`
      // that left before it must not be applied after it.
      nextTokenFor(params.spacePath);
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
      nextTokenFor(params.spacePath);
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
      nextTokenFor(spacePath);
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
      // THE ERROR SURVIVES THE RECOVERY READ. Without `preserveError` the read below
      // cleared the sentence this line had just written, so the rollback landed, the
      // promise resolved, and the person was left with a position that did not move and
      // no statement of why.
      await refreshSpace(spacePath, set, false, true);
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
      nextTokenFor(spacePath);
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
