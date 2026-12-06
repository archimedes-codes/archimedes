import { create } from "zustand";
import { describeIpcError } from "../lib/ipcError";
import type { Message } from "../lib/sessionTypes";
import {
  chatListSessions,
  chatResumeSession,
  chatStartSession,
  loadHistory,
  sendPrompt,
  type ChatSessionRecord,
} from "../lib/tauri";
import { rowToMessages } from "../lib/transcript/reducer";
import { mergeMailTranscript } from "./mailAi";
import { useSessions } from "./sessions";

/**
 * The Chat Client Mode's store (ADR 0135) — the third narrowed session tenant.
 *
 * Shaped like `store/taskAssistant.ts` with the `spacePath` keying REMOVED: a
 * Chat session owns its own cwd (`<app_data_dir>/chat-workspace/`) and belongs to
 * no Space, so all three of its commands take no path and every slice here is
 * app-wide rather than per-Space. That is also why the state is a single
 * `activeSessionId` / `sessions` / `loading` / `error` instead of four
 * `…BySpace` maps — there is exactly one Chat surface on screen at a time.
 *
 * THE TRANSCRIPT LIVES IN `useSessions`, NOT HERE. `messages`, `inTurn`,
 * `stopReasons`, `history` and `compacting` stay in the session store keyed by
 * session id, because `App`'s view-independent `listenSessionUpdate` fills
 * `messages[sessionId]` for ANY id. Only the resumed-history hydration and the
 * tenant's own session list are Chat's. Those two lists are deliberately NOT
 * `useSessions.sessions` / `historySessions` / `archivedSessions`: Task 7's
 * isolation is exactly that a Chat session appears in none of them, which is what
 * keeps Chat rows out of the Spaces sidebar (and is also why
 * `useChatSessionDerivations` cannot be reused here — its
 * `sessionKindDerivations` input walks those three lists and would report a Chat
 * session as neither live nor known).
 */
export const mergeChatTranscript = mergeMailTranscript;

export interface ChatState {
  activeSessionId: string | null;
  sessions: ChatSessionRecord[];
  resumedHistory: Record<string, Message[]>;
  loading: boolean;
  error: string | null;

  loadSessions: () => Promise<void>;
  startSession: () => Promise<string | null>;
  resumeSession: (sessionId: string) => Promise<void>;
  sendPrompt: (text: string) => Promise<void>;
  clearError: () => void;
}

export const useChat = create<ChatState>((set, get) => {
  const setLoading = (value: boolean) => set({ loading: value });
  const setError = (error: string | null) => set({ error });

  return {
    activeSessionId: null,
    sessions: [],
    resumedHistory: {},
    loading: false,
    error: null,

    loadSessions: async () => {
      try {
        const sessions = await chatListSessions();
        set({ sessions, error: null });
      } catch (err) {
        setError(describeIpcError(err));
      }
    },

    startSession: async () => {
      setError(null);
      setLoading(true);
      try {
        const info = await chatStartSession();
        set({ activeSessionId: info.sessionId });
        // The refresh is best-effort: the session EXISTS once the command
        // resolved, so a failed re-read must not throw the fresh id away.
        const sessions = await chatListSessions().catch(
          () => get().sessions,
        );
        set({ sessions });
        return info.sessionId;
      } catch (err) {
        setError(describeIpcError(err));
        return null;
      } finally {
        setLoading(false);
      }
    },

    resumeSession: async (sessionId) => {
      // REFUSE to resume the session that is already active. The engine's
      // `attach` has no already-attached check — it spawns, `send_start`s and
      // `insert`s over the map entry — so a second resume of the same id puts a
      // SECOND Worker on it and drops the first `WorkerHandle` without
      // `send_close`; when that orphan's stdin closes its exit is read as a crash
      // and fires `session-stalled` on the very session the person is looking at.
      // The coding surface is protected here by "is this id already open?", which
      // tests membership in `useSessions`' three lists — and a Chat session is in
      // NONE of them by design (ADR 0135 D5), so that guard cannot answer for
      // Chat. `ChatSidebar` deliberately has no `active ===` guard of its own
      // (its `aria-pressed` is cosmetic), so the store is the only place that can
      // refuse. A DIFFERENT id still resumes: walking the rail is the only way to
      // reach an older Chat transcript.
      if (get().activeSessionId === sessionId) return;
      setError(null);
      setLoading(true);
      try {
        await chatResumeSession(sessionId);
        const page = await loadHistory(sessionId);
        const hydrated = page.rows.flatMap((row) => rowToMessages(row));
        set((state) => ({
          activeSessionId: sessionId,
          resumedHistory: {
            ...state.resumedHistory,
            [sessionId]: hydrated,
          },
        }));
      } catch (err) {
        setError(describeIpcError(err));
      } finally {
        setLoading(false);
      }
    },

    sendPrompt: async (text) => {
      const trimmed = text.trim();
      if (!trimmed) return;
      setError(null);

      // The first prompt is what mints the session: a person who has never
      // chatted has no `activeSessionId`, and the surface renders an ENABLED
      // composer for exactly that reason.
      let sessionId = get().activeSessionId;
      if (!sessionId) {
        sessionId = await get().startSession();
        if (!sessionId) return;
      }

      const sessions = useSessions.getState();
      sessions.addUserMessage(sessionId, trimmed);
      sessions.beginTurn(sessionId);

      // Unawaited: Rust `send_prompt` resolves only when the turn settles, and
      // does not echo a `user_message_chunk` back to the frontend. Awaiting it
      // here is the bug — the composer would stay locked for the whole turn and
      // the user's own line would arrive late.
      void sendPrompt(sessionId, trimmed)
        .then((stopReason) => {
          useSessions.getState().turnCompleted(sessionId, stopReason);
        })
        .catch((err: unknown) => {
          // Settle the turn anyway: a stuck `inTurn` locks the composer forever.
          useSessions.getState().turnCompleted(sessionId, "end_turn");
          setError(describeIpcError(err));
        });
    },

    clearError: () => setError(null),
  };
});
