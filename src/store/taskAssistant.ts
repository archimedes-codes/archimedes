import { create } from "zustand";
import { describeIpcError } from "../lib/ipcError";
import type { Message } from "../lib/sessionTypes";
import {
  loadHistory,
  sendPrompt,
  taskAssistantListSessions,
  taskAssistantResumeSession,
  taskAssistantStartSession,
  type TaskAssistantSessionRecord,
} from "../lib/tauri";
import type { ImageRef } from "../lib/chatAttachments";
import { rowToMessages } from "../lib/transcript/reducer";
import { mergeTranscript } from "./transcriptMerge";
import { registerLiveTranscriptIdProvider } from "./transcriptPins";
import { useSessions } from "./sessions";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "./targetGeneration";

export const mergeTaskAssistantTranscript = mergeTranscript;

export interface TaskAssistantState {
  sidecarOpen: boolean;
  activeSessionBySpace: Record<string, string | null>;
  sessionsBySpace: Record<string, TaskAssistantSessionRecord[]>;
  resumedHistory: Record<string, Message[]>;
  loadingBySpace: Record<string, boolean>;
  errorBySpace: Record<string, string | null>;

  setSidecarOpen: (open: boolean) => void;
  toggleSidecar: () => void;
  loadSessions: (spacePath: string) => Promise<void>;
  startSession: (spacePath: string) => Promise<string | null>;
  resumeSession: (spacePath: string, sessionId: string) => Promise<void>;
  sendPrompt: (
    spacePath: string,
    text: string,
    options?: { images?: ImageRef[] },
  ) => Promise<void>;
  clearError: (spacePath: string) => void;
}

export const useTaskAssistant = create<TaskAssistantState>((set, get) => {
  const setLoading = (spacePath: string, value: boolean) => {
    set((state) => {
      if (value) {
        return {
          loadingBySpace: { ...state.loadingBySpace, [spacePath]: true },
        };
      }
      const { [spacePath]: _done, ...rest } = state.loadingBySpace;
      return { loadingBySpace: rest };
    });
  };

  const setError = (spacePath: string, error: string | null) => {
    set((state) => ({
      errorBySpace: { ...state.errorBySpace, [spacePath]: error },
    }));
  };

  return {
    sidecarOpen: false,
    activeSessionBySpace: {},
    sessionsBySpace: {},
    resumedHistory: {},
    loadingBySpace: {},
    errorBySpace: {},

    setSidecarOpen: (open) => set({ sidecarOpen: open }),
    toggleSidecar: () => set((state) => ({ sidecarOpen: !state.sidecarOpen })),

    loadSessions: async (spacePath) => {
      const generation = currentTargetGeneration();
      try {
        const list = await taskAssistantListSessions(spacePath);
        if (!isCurrentTargetGeneration(generation)) return;
        set((state) => ({
          sessionsBySpace: { ...state.sessionsBySpace, [spacePath]: list },
          errorBySpace: { ...state.errorBySpace, [spacePath]: null },
        }));
      } catch (err) {
        if (!isCurrentTargetGeneration(generation)) return;
        setError(spacePath, describeIpcError(err));
      }
    },

    startSession: async (spacePath) => {
      const generation = currentTargetGeneration();
      setError(spacePath, null);
      setLoading(spacePath, true);
      try {
        const info = await taskAssistantStartSession(spacePath);
        if (!isCurrentTargetGeneration(generation)) return null;
        set((state) => ({
          activeSessionBySpace: {
            ...state.activeSessionBySpace,
            [spacePath]: info.sessionId,
          },
        }));
        const list = await taskAssistantListSessions(spacePath).catch(
          () => get().sessionsBySpace[spacePath] ?? [],
        );
        if (!isCurrentTargetGeneration(generation)) return info.sessionId;
        set((state) => ({
          sessionsBySpace: { ...state.sessionsBySpace, [spacePath]: list },
        }));
        return info.sessionId;
      } catch (err) {
        if (isCurrentTargetGeneration(generation)) {
          setError(spacePath, describeIpcError(err));
        }
        return null;
      } finally {
        if (isCurrentTargetGeneration(generation)) {
          setLoading(spacePath, false);
        }
      }
    },

    resumeSession: async (spacePath, sessionId) => {
      const generation = currentTargetGeneration();
      setError(spacePath, null);
      setLoading(spacePath, true);
      try {
        await taskAssistantResumeSession(sessionId);
        if (!isCurrentTargetGeneration(generation)) return;
        const page = await loadHistory(sessionId);
        if (!isCurrentTargetGeneration(generation)) return;
        const hydrated = page.rows.flatMap((row) => rowToMessages(row));
        set((state) => ({
          activeSessionBySpace: {
            ...state.activeSessionBySpace,
            [spacePath]: sessionId,
          },
          resumedHistory: {
            ...state.resumedHistory,
            [sessionId]: hydrated,
          },
        }));
      } catch (err) {
        if (isCurrentTargetGeneration(generation)) {
          setError(spacePath, describeIpcError(err));
        }
      } finally {
        if (isCurrentTargetGeneration(generation)) {
          setLoading(spacePath, false);
        }
      }
    },

    sendPrompt: async (spacePath, text, options) => {
      const trimmed = text.trim();
      const images = options?.images;
      if (!trimmed && (!images || images.length === 0)) return;
      const generation = currentTargetGeneration();
      setError(spacePath, null);

      let sessionId = get().activeSessionBySpace[spacePath] ?? null;
      if (!sessionId) {
        sessionId = await get().startSession(spacePath);
        if (!sessionId || !isCurrentTargetGeneration(generation)) return;
      }

      const sessions = useSessions.getState();
      sessions.addUserMessage(sessionId, trimmed, images);
      sessions.beginTurn(sessionId);

      const sendPromise =
        images && images.length > 0
          ? sendPrompt(sessionId, trimmed, images)
          : sendPrompt(sessionId, trimmed);
      void sendPromise
        .then((stopReason) => {
          if (!isCurrentTargetGeneration(generation)) return;
          useSessions.getState().turnCompleted(sessionId, stopReason);
        })
        .catch((err: unknown) => {
          if (!isCurrentTargetGeneration(generation)) return;
          useSessions.getState().turnCompleted(sessionId, "end_turn");
          setError(spacePath, describeIpcError(err));
        });
    },

    clearError: (spacePath) => setError(spacePath, null),
  };
});

// Pin live Task Assistant sessions against `releaseUnseenTranscripts` so
// navigating Spaces or opening a coding session never drops their live messages.
registerLiveTranscriptIdProvider(() => {
  const ids: string[] = [];
  for (const id of Object.values(useTaskAssistant.getState().activeSessionBySpace)) {
    if (id) ids.push(id);
  }
  return ids;
});
