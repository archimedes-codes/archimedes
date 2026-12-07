import { create } from "zustand";
import {
  cancelSession,
  scratchpadClearSession,
  scratchpadPromoteSession,
  scratchpadStartSession,
  sendPrompt as ipcSendPrompt,
  setSessionConfigOption,
  type SessionInfo,
} from "../lib/tauri";
import type { ImageRef } from "../lib/chatAttachments";
import { describeIpcError } from "../lib/ipcError";
import { useSessions } from "./sessions";

export interface ScratchpadStore {
  /** Live in-memory Scratchpad session per Space path (never persisted to session list). */
  sessionsBySpace: Record<string, SessionInfo>;
  /** Per-Space in-flight start flags so overlapping starts never clobber each other. */
  startingBySpace: Record<string, boolean>;
  promoting: boolean;
  clearing: boolean;
  error: string | null;

  /** Return the active Scratchpad session for `spacePath`, starting one lazily if absent. */
  ensureSession: (spacePath: string) => Promise<SessionInfo | null>;
  /** Send a prompt to the Scratchpad for `spacePath`, starting one lazily on the first message. */
  sendPrompt: (
    spacePath: string,
    text: string,
    images?: ImageRef[],
  ) => Promise<void>;
  /** Update a session config option (e.g. model / thinking level) for `spacePath`, starting a session lazily if absent. */
  setConfigOption: (
    spacePath: string,
    optionId: string,
    value: string,
  ) => Promise<void>;
  /** Interrupt the active Scratchpad turn for `spacePath`. */
  cancelTurn: (spacePath: string) => Promise<void>;
  /** Close and delete the Scratchpad session for `spacePath`, leaving it blank. */
  clearSpace: (spacePath: string) => Promise<void>;
  /** Promote the Scratchpad session for `spacePath` into a normal persistent Session. */
  promoteSpace: (spacePath: string) => Promise<string | null>;
  /** Clear any transient error banner. */
  clearError: () => void;
}

export const useScratchpad = create<ScratchpadStore>((set, get) => {
  const inFlightStarts = new Map<string, Promise<SessionInfo | null>>();

  return {
    sessionsBySpace: {},
    startingBySpace: {},
    promoting: false,
    clearing: false,
    error: null,

    ensureSession: async (spacePath) => {
      const existing = get().sessionsBySpace[spacePath];
      if (existing) return existing;
      const pending = inFlightStarts.get(spacePath);
      if (pending) return pending;

      const start = (async () => {
        set((state) => ({
          startingBySpace: { ...state.startingBySpace, [spacePath]: true },
          error: null,
        }));
        try {
          const info = await scratchpadStartSession(spacePath);
          set((state) => {
            const nextStarting = { ...state.startingBySpace };
            delete nextStarting[spacePath];
            return {
              sessionsBySpace: { ...state.sessionsBySpace, [spacePath]: info },
              startingBySpace: nextStarting,
            };
          });
          return info;
        } catch (err) {
          set((state) => {
            const nextStarting = { ...state.startingBySpace };
            delete nextStarting[spacePath];
            return {
              startingBySpace: nextStarting,
              error: describeIpcError(err),
            };
          });
          return null;
        }
      })();

      inFlightStarts.set(spacePath, start);
      try {
        return await start;
      } finally {
        if (inFlightStarts.get(spacePath) === start) {
          inFlightStarts.delete(spacePath);
        }
      }
    },

    sendPrompt: async (spacePath, text, images) => {
      const trimmed = text.trim();
      const hasImages = Boolean(images && images.length > 0);
      if (!trimmed && !hasImages) return;
      set({ error: null });
      const info = await get().ensureSession(spacePath);
      if (!info) return;
      const sessionId = info.sessionId;
      const sessions = useSessions.getState();
      const imageRefs = hasImages ? images : undefined;
      if (imageRefs) {
        sessions.addUserMessage(sessionId, trimmed, imageRefs);
      } else {
        sessions.addUserMessage(sessionId, trimmed);
      }
      sessions.beginTurn(sessionId);
      const call = imageRefs
        ? ipcSendPrompt(sessionId, trimmed, imageRefs)
        : ipcSendPrompt(sessionId, trimmed);
      void call
        .then((stopReason) => {
          useSessions.getState().turnCompleted(sessionId, stopReason);
        })
        .catch((err) => {
          useSessions.getState().turnCompleted(sessionId, "error");
          set({ error: describeIpcError(err) });
        });
    },

    setConfigOption: async (spacePath, optionId, value) => {
      const info = await get().ensureSession(spacePath);
      if (!info) return;
      const options = await setSessionConfigOption(
        info.sessionId,
        optionId,
        value,
      );
      set((state) => {
        const current = state.sessionsBySpace[spacePath];
        if (!current || current.sessionId !== info.sessionId) return {};
        return {
          sessionsBySpace: {
            ...state.sessionsBySpace,
            [spacePath]: { ...current, configOptions: options },
          },
        };
      });
      useSessions.getState().applyConfigOptions(info.sessionId, options);
    },

    cancelTurn: async (spacePath) => {
      const existing = get().sessionsBySpace[spacePath];
      if (!existing) return;
      try {
        await cancelSession(existing.sessionId);
      } catch (err) {
        set({ error: describeIpcError(err) });
      }
    },

    clearSpace: async (spacePath) => {
      const existing = get().sessionsBySpace[spacePath];
      if (!existing) return;
      set({ clearing: true, error: null });
      try {
        await scratchpadClearSession(existing.sessionId);
        set((state) => {
          const next = { ...state.sessionsBySpace };
          delete next[spacePath];
          return { sessionsBySpace: next, clearing: false };
        });
        useSessions.setState((state) => {
          const nextMessages = { ...state.messages };
          delete nextMessages[existing.sessionId];
          const nextInTurn = { ...state.inTurn };
          delete nextInTurn[existing.sessionId];
          return { messages: nextMessages, inTurn: nextInTurn };
        });
      } catch (err) {
        set({ clearing: false, error: describeIpcError(err) });
      }
    },

    promoteSpace: async (spacePath) => {
      const existing = get().sessionsBySpace[spacePath];
      if (!existing) return null;
      set({ promoting: true, error: null });
      try {
        await scratchpadPromoteSession(existing.sessionId);
        set((state) => {
          const next = { ...state.sessionsBySpace };
          delete next[spacePath];
          return { sessionsBySpace: next, promoting: false };
        });
        useSessions.setState((state) => ({
          sessions: [
            existing,
            ...state.sessions.filter((s) => s.sessionId !== existing.sessionId),
          ],
          activeSessionId: existing.sessionId,
        }));
        return existing.sessionId;
      } catch (err) {
        set({ promoting: false, error: describeIpcError(err) });
        return null;
      }
    },

    clearError: () => set({ error: null }),
  };
});
