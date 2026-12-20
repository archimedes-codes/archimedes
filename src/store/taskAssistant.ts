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
      try {
        const list = await taskAssistantListSessions(spacePath);
        set((state) => ({
          sessionsBySpace: { ...state.sessionsBySpace, [spacePath]: list },
          errorBySpace: { ...state.errorBySpace, [spacePath]: null },
        }));
      } catch (err) {
        setError(spacePath, describeIpcError(err));
      }
    },

    startSession: async (spacePath) => {
      setError(spacePath, null);
      setLoading(spacePath, true);
      try {
        const info = await taskAssistantStartSession(spacePath);
        set((state) => ({
          activeSessionBySpace: {
            ...state.activeSessionBySpace,
            [spacePath]: info.sessionId,
          },
        }));
        const list = await taskAssistantListSessions(spacePath).catch(
          () => get().sessionsBySpace[spacePath] ?? [],
        );
        set((state) => ({
          sessionsBySpace: { ...state.sessionsBySpace, [spacePath]: list },
        }));
        return info.sessionId;
      } catch (err) {
        setError(spacePath, describeIpcError(err));
        return null;
      } finally {
        setLoading(spacePath, false);
      }
    },

    resumeSession: async (spacePath, sessionId) => {
      setError(spacePath, null);
      setLoading(spacePath, true);
      try {
        await taskAssistantResumeSession(sessionId);
        const page = await loadHistory(sessionId);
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
        setError(spacePath, describeIpcError(err));
      } finally {
        setLoading(spacePath, false);
      }
    },

    sendPrompt: async (spacePath, text, options) => {
      const trimmed = text.trim();
      const images = options?.images;
      if (!trimmed && (!images || images.length === 0)) return;
      setError(spacePath, null);

      let sessionId = get().activeSessionBySpace[spacePath] ?? null;
      if (!sessionId) {
        sessionId = await get().startSession(spacePath);
        if (!sessionId) return;
      }

      const sessions = useSessions.getState();
      // THE SENT TEXT IS THE MESSAGE'S IDENTITY, and `displayText` is a rendering
      // preference. ADR 0031's dedupe key is CONTENT-based, so a bubble and a wire text
      // that diverge re-import the turn on the next resume and `mergeTranscript` keeps
      // BOTH rows — a duplicated user message every time the Session is reopened. For a
      // recognized Mention the two genuinely differ (the caller hands over the raw text
      // to display and the expanded text to send), and Rust persists the EXPANDED one,
      // so the optimistic row had to hold that too. `taskLaunch.ts`'s
      // `sendLaunchMessage` states the same contract for the launch path.
      sessions.addUserMessage(sessionId, trimmed, images);
      sessions.beginTurn(sessionId);

      // Unawaited: Rust `send_prompt` resolves only when the turn settles, and
      // does not echo a `user_message_chunk` back to the frontend. Settling
      // calls `turnCompleted`, whose falling in-turn-count edge also triggers
      // `useTaskBoardAutoRefresh` so newly created/edited cards paint on the board.
      const sendPromise =
        images && images.length > 0
          ? sendPrompt(sessionId, trimmed, images)
          : sendPrompt(sessionId, trimmed);
      void sendPromise
        .then((stopReason) => {
          useSessions.getState().turnCompleted(sessionId, stopReason);
        })
        .catch((err: unknown) => {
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
