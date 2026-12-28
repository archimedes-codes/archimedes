import { create } from "zustand";
import {
  dispatchTaskToRemote,
  type RemoteTaskDispatchError,
  type RemoteTaskSession,
  type RemoteTargetSummary,
} from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import type { RemoteDispatchFailure } from "../lib/remoteTaskSessions";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "./targetGeneration";
import { useTasks } from "./tasks";

/** Remote Task dispatch state. The links themselves live in `useTasks`, beside the
 *  board read that loads them; this store owns only the in-flight operation and its
 *  visible failure. */
export interface RemoteTasksState {
  dispatchingTaskId: string | null;
  error: RemoteDispatchFailure | null;
  dispatch: (
    spacePath: string,
    taskId: string,
    device: RemoteTargetSummary | string,
    stageSlug: string,
    prompt: string,
  ) => Promise<RemoteTaskSession>;
}

let dispatchEpoch = 0;
let dispatchOperation = 0;

export const useRemoteTasks = create<RemoteTasksState>((set) => ({
  dispatchingTaskId: null,
  error: null,

  dispatch: async (spacePath, taskId, device, stageSlug, prompt) => {
    const generation = currentTargetGeneration();
    const epoch = ++dispatchEpoch;
    const operation = ++dispatchOperation;
    const selected =
      typeof device === "string"
        ? { deviceId: device, deviceName: device }
        : { deviceId: device.deviceId, deviceName: device.name };
    set({ dispatchingTaskId: taskId, error: null });
    try {
      const row = await dispatchTaskToRemote(
        taskId,
        selected.deviceId,
        stageSlug,
        prompt,
      );
      if (
        operation === dispatchOperation &&
        isCurrentTargetGeneration(generation)
      ) {
        useTasks.setState((state) => {
          const current = state.remoteSessionsBySpace[spacePath] ?? [];
          const overrides = state.remoteSessionOverridesBySpace[spacePath] ?? [];
          const keyOf = (session: RemoteTaskSession): string =>
            `${session.taskId}\u0000${session.deviceId}\u0000${session.sessionId}`;
          const upsert = (rows: RemoteTaskSession[]): RemoteTaskSession[] => {
            const index = rows.findIndex((session) => keyOf(session) === keyOf(row));
            if (index < 0) return [row, ...rows];
            const existing = rows[index]!;
            if (existing.updatedAt >= row.updatedAt) return rows;
            return rows.map((session, position) =>
              position === index ? row : session,
            );
          };
          return {
            remoteSessionsBySpace: {
              ...state.remoteSessionsBySpace,
              [spacePath]: upsert(current),
            },
            remoteSessionOverridesBySpace: {
              ...state.remoteSessionOverridesBySpace,
              [spacePath]: upsert(overrides),
            },
          };
        });
      }
      if (epoch === dispatchEpoch && isCurrentTargetGeneration(generation)) {
        set({ dispatchingTaskId: null, error: null });
      }
      return row;
    } catch (error) {
      const dispatchError = error as Partial<RemoteTaskDispatchError> | null;
      const rejection = new Error(describeIpcError(error)) as RemoteDispatchFailure;
      Object.assign(rejection, {
        kind:
          typeof dispatchError?.kind === "string"
            ? dispatchError.kind
            : "remote_dispatch_error",
        deviceId: selected.deviceId,
        deviceName: selected.deviceName,
        taskId,
        spacePath,
      });
      if (epoch === dispatchEpoch && isCurrentTargetGeneration(generation)) {
        set({ dispatchingTaskId: null, error: rejection });
      }
      throw rejection;
    }
  },
}));

/** Clear the request epoch and operation counter when a target switch or test reset replaces this data. */
export function resetRemoteTasks(): void {
  dispatchEpoch += 1;
  dispatchOperation += 1;
  useRemoteTasks.setState(useRemoteTasks.getInitialState(), true);
}
