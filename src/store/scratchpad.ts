import { create } from "zustand";
import {
  cancelSession,
  loadHistory,
  scratchpadClearSession,
  scratchpadPromoteSession,
  scratchpadEnsureSession,
  sendPrompt as ipcSendPrompt,
  setSessionConfigOption,
  type SessionInfo,
} from "../lib/tauri";
import type { ImageRef } from "../lib/chatAttachments";
import { describeIpcError } from "../lib/ipcError";
import { rowToMessages } from "../lib/transcript/reducer";
import type { Message } from "../lib/sessionTypes";
import { mergeMailTranscript } from "./mailAi";
import { useSessions } from "./sessions";

/** The Scratchpad's own name for the tenant-wide transcript merge (ADR 0138).
 *
 *  EVERY tenant re-exports `mergeMailTranscript` under its own name and its
 *  COMPONENT imports the alias — `chat.ts:44` → `mergeChatTranscript`,
 *  `taskAssistant.ts:16` → `mergeTaskAssistantTranscript` — and neither
 *  `ChatWorkspace.tsx:141` nor `TaskAssistantSidecar.tsx:99` calls the Mail
 *  spelling itself. Mirrored here exactly: the helper is kind-agnostic over
 *  `Message` (keyed on `tool-call` by `id`, on `agent-text`/`agent-thought` by
 *  `messageId`, with a dedupe-key fallback and an `at` monotonicity guard), so a
 *  Scratchpad transcript fits it unchanged. The edge is acyclic — `mailAi.ts`
 *  imports nothing from this file. */
export const mergeScratchpadTranscript = mergeMailTranscript;

export interface ScratchpadStore {
  /** Live in-memory Scratchpad session per Space path (never persisted to session list). */
  sessionsBySpace: Record<string, SessionInfo>;
  /** Per-Space in-flight start flags so overlapping starts never clobber each other. */
  startingBySpace: Record<string, boolean>;
  /** A re-attached session's stored transcript, keyed by SESSION id (not Space
   *  path — the same keying `useTaskAssistant` and `useChat` use). This is what
   *  makes persistence visible: the Rust half resumes the session and refreshes
   *  its seq-0 row, but nothing here re-READ its rows until this map existed. */
  resumedHistory: Record<string, Message[]>;
  /** True while a re-attach's `loadHistory` is in flight. SETTER-BACKED and
   *  cleared in a `finally` — see `loadResumedHistory`. */
  loadingHistory: boolean;
  promoting: boolean;
  clearing: boolean;
  error: string | null;

  /** Return the active Scratchpad session for `spacePath`, starting one lazily if absent. */
  ensureSession: (spacePath: string) => Promise<SessionInfo | null>;
  /** Re-read a resumed session's stored transcript into `resumedHistory`. */
  loadResumedHistory: (sessionId: string) => Promise<void>;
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
    resumedHistory: {},
    loadingHistory: false,
    promoting: false,
    clearing: false,
    error: null,

    /** Re-read one session's stored transcript.
     *
     *  `loadingHistory` gets a real setter and a `try/finally` because a flag
     *  that is only ever SET to `true` ships permanently `true` after the first
     *  rejection — and the component threads it into `MessageList`'s
     *  `isLoadingHistory`, where a stuck flag renders a spinner in place of a
     *  transcript forever. `taskAssistant.ts:104-124` is the shape mirrored here,
     *  minus its per-Space keying: the Scratchpad has at most ONE live session
     *  per Space and the map is keyed on the session id, so one app-wide flag is
     *  the same flag.
     *
     *  A rejection lands in `error` and leaves the pane blank rather than
     *  spinning — the same posture as a failed start. */
    loadResumedHistory: async (sessionId) => {
      set({ loadingHistory: true });
      try {
        const page = await loadHistory(sessionId);
        const hydrated = page.rows.flatMap((row) => rowToMessages(row));
        set((state) => ({
          resumedHistory: { ...state.resumedHistory, [sessionId]: hydrated },
        }));
      } catch (err) {
        set({ error: describeIpcError(err) });
      } finally {
        set({ loadingHistory: false });
      }
    },

    ensureSession: async (spacePath) => {
      const existing = get().sessionsBySpace[spacePath];
      if (existing) {
        // THE RE-ATTACH. `scratchpadEnsureSession` RESUMES a stored session
        // (ADR 0138), so `sessionsBySpace` holding an entry for this Space means
        // the Rust side already has a session — and its transcript rows are in
        // SQLite. Read them back, or the pane renders a blank transcript over a
        // live session and persistence stays invisible to the user.
        await get().loadResumedHistory(existing.sessionId);
        return existing;
      }
      const pending = inFlightStarts.get(spacePath);
      if (pending) return pending;

      const start = (async () => {
        set((state) => ({
          startingBySpace: { ...state.startingBySpace, [spacePath]: true },
          error: null,
        }));
        try {
          const info = await scratchpadEnsureSession(spacePath);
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
          // THE MERGE IS KEYED ON THE SESSION ID, and the id is gone after Clear —
          // so the entry is unreachable by construction. Delete it anyway:
          // "correct by coincidence" is not correct, a reused id would resurrect
          // a destroyed transcript, and a stale `loadingHistory` would render a
          // later blank pane as a spinner. This is the one place a destructive
          // verb can be silently undone by a persistence feature.
          const nextHistory = { ...state.resumedHistory };
          delete nextHistory[existing.sessionId];
          return {
            sessionsBySpace: next,
            resumedHistory: nextHistory,
            loadingHistory: false,
            clearing: false,
          };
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
          // Same rule as `clearSpace`: promoted, the transcript now lives in
          // `useSessions` (the id joins `sessions` just below) and is read from
          // there, so the scratchpad-side copy must not linger.
          const nextHistory = { ...state.resumedHistory };
          delete nextHistory[existing.sessionId];
          return {
            sessionsBySpace: next,
            resumedHistory: nextHistory,
            loadingHistory: false,
            promoting: false,
          };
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
