import { create } from "zustand";
import type { ImageRef } from "../lib/chatAttachments";
import { describeIpcError } from "../lib/ipcError";
import type { Message } from "../lib/sessionTypes";
import {
  cancelSession,
  chatEnsureScratchpadSession,
  chatListSessions,
  chatPromoteScratchpadSession,
  chatResumeSession,
  chatStartSession,
  closeSession,
  deleteSession as deleteSessionCommand,
  loadHistory,
  scratchpadClearSession,
  sendPrompt,
  setSessionArchived,
  setSessionConfigOption,
  type ChatSessionRecord,
  type SessionConfigOption,
  type SessionInfo,
} from "../lib/tauri";
import { rowToMessages } from "../lib/transcript/reducer";
import { useInteractive, type ChecklistItem } from "./interactive";
import { mergeTranscript } from "./transcriptMerge";
import { registerLiveTranscriptIdProvider } from "./transcriptPins";
import { useSessions } from "./sessions";
import { retireAcceptedExecutionDirectories } from "./executionDirectoryCleanup";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "./targetGeneration";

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
export const mergeChatTranscript = mergeTranscript;

export interface ChatState {
  activeSessionId: string | null;
  /** Every Chat id whose Worker this store has already started or resumed.
   *
   *  THE SELECTED CHAT AND AN ATTACHED CHAT ARE DIFFERENT FACTS, and conflating
   *  them is the A → B → A defect. Leaving a chat does not close its Worker —
   *  this surface has no close verb and the rail has no close button — so after
   *  selecting B the active id is B and re-selecting A passes the
   *  `activeSessionId === sessionId` check in `resumeSession` and would call
   *  `chat_resume_session` a second time. The engine's `attach` has no
   *  already-attached check: it spawns, `send_start`s and `insert`s over the map
   *  entry, so a SECOND Worker lands on A's id and the displaced handle is
   *  dropped without `send_close`, whose exit is then read as a crash and fires
   *  `session-stalled` on the session the person is looking at. The coding
   *  surface gets this guard for free from "is the id already open?", which tests
   *  membership in `useSessions`' three lists — and a Chat id is in NONE of them
   *  by design (ADR 0135 D5), so the membership answer cannot stand in here and
   *  the tenant has to hold its own registry.
   *
   *  An APPEND-ONLY array (never mutated in place, so `getInitialState()` — and
   *  with it `resetStores()` — still describes an empty registry). It is never
   *  emptied by navigation: "New chat" clears `activeSessionId` and must NOT
   *  forget these ids, or walking back into a chat becomes the one path that
   *  double-attaches a Worker onto a session nobody closed. */
  attachedSessionIds: readonly string[];
  /** The Chat tenant's own workspace directory — `<app_data_dir>/chat-workspace/`.
   *
   *  ONE VALUE FOR THE WHOLE TENANT, and that is a consequence of the design
   *  rather than a shortcut: every Chat Session shares one canonical `cwd` (ADR
   *  0135 D1 — there is no per-chat folder), so the directory a transcript's
   *  relative paths resolve against is a tenant fact, not a per-session one. It
   *  is therefore captured once from the first `SessionInfo.cwd` this store ever
   *  receives and reused for every chat, including one whose transcript has since
   *  been released.
   *
   *  WHY IT IS STORED AT ALL: `App.tsx` mounts one `SpaceCwdProvider` around the
   *  whole content ternary, and its value is the SELECTED CODING session's folder.
   *  The reused transcript components (`OpenAnchor`, `ToolCallCard`) read that
   *  context to resolve a relative path, so without an override a relative link in
   *  a Chat transcript opens a same-named file in whatever coding project was last
   *  touched — the wrong file, in a folder this Session was never given. Chat
   *  overrides the provider with this value. `null` until the first session
   *  resolves, and `null` is the SAFE value: `crate::open` refuses a relative path
   *  with no cwd (`relative-without-cwd`) rather than guessing.
   *
   *  What it does NOT do is confine. `crate::open`'s join is `PathBuf::join`,
   *  explicitly "NOT canonicalised and NOT checked against the _Boundary_ — the
   *  _Boundary_ confines the **Agent**, never the user's own click"
   *  (`src-tauri/src/open.rs`). External open was never boundary-governed, so
   *  this is a CORRECTNESS fix: it makes the click open the file the transcript
   *  meant instead of a same-named file in someone's coding project. Do not
   *  describe it as a sandbox anywhere — there is nothing here that a `..` in a
   *  relative path would have to obey. */
  workspaceDir: string | null;
  sessions: ChatSessionRecord[];
  resumedHistory: Record<string, Message[]>;
  activeConfigOptions: SessionConfigOption[] | null;
  /** Whether Chat Mode is currently showing its Scratchpad view instead of a listed chat. */
  scratchpadOpen: boolean;
  /** Active Chat Scratchpad session (persistent across restarts, hidden from Chats list). */
  scratchpadSession: SessionInfo | null;
  scratchpadConfigOptions: SessionConfigOption[] | null;
  scratchpadLoadingHistory: boolean;
  scratchpadPromoting: boolean;
  scratchpadClearing: boolean;
  loading: boolean;
  error: string | null;

  loadSessions: () => Promise<void>;
  startSession: () => Promise<string | null>;
  resumeSession: (sessionId: string) => Promise<void>;
  setScratchpadOpen: (open: boolean) => void;
  ensureScratchpadSession: () => Promise<SessionInfo | null>;
  sendScratchpadPrompt: (text: string, images?: ImageRef[]) => Promise<void>;
  setScratchpadConfigOption: (optionId: string, value: string) => Promise<void>;
  cancelScratchpadTurn: () => Promise<void>;
  clearScratchpad: () => Promise<void>;
  promoteScratchpad: () => Promise<string | null>;
  /** Step the surface back to its no-session state — this is what "New chat" does.
   *
   *  BUMPING `resumeToken` IS THE POINT of this verb, and it is why the field
   *  cannot be cleared with a bare `useChat.setState({ activeSessionId: null })`
   *  from a component. A resume clicked a moment ago is still in flight, and its
   *  failure arm restores `previousSessionId` for as long as it still believes it
   *  owns the selection; clearing only the state field leaves that belief intact,
   *  so the failed resume re-selects the very chat the person just dismissed and
   *  their next message goes to the old conversation. Taking a newer token is what
   *  retires those in-flight rollbacks — so this is a load-bearing verb, not a
   *  one-line wrapper around a `string | null`. It deliberately does NOT touch
   *  `attachedSessionIds`: leaving a chat does not close its Worker, and a later
   *  click back into it must still be refused. */
  clearActiveSession: () => void;
  sendPrompt: (text: string, images?: ImageRef[]) => Promise<void>;
  /** Update a config option (e.g. model / thinking level) for the active Chat session, starting one lazily if none is active. */
  setConfigOption: (optionId: string, value: string) => Promise<void>;
  /** Interrupt the ACTIVE chat's in-flight turn (`cancel_session`).
   *
   *  The Chat surface has no Escape handler — that key belongs to `ChatStream`,
   *  which Chat mode deliberately does not mount — so without this verb a long
   *  answer could only be interrupted by quitting the app. The id comes from the
   *  store rather than the caller, so a component cannot cancel a session the
   *  tenant does not own. */
  cancelTurn: () => Promise<void>;
  /** Stop a Chat session: cancel an active turn, or close an idle live Worker. */
  stopSession: (sessionId: string) => Promise<void>;
  /** Archive a Chat session (reversible) and close its live Worker if running. */
  archiveSession: (sessionId: string) => Promise<void>;
  /** Restore an archived Chat session to the main Chats list. */
  unarchiveSession: (sessionId: string) => Promise<void>;
  /** Permanently delete a Chat session and its transcript. */
  deleteSession: (sessionId: string) => Promise<void>;
  clearError: () => void;
}

let startInFlight: {
  generation: number;
  promise: Promise<string | null>;
} | null = null;
let resumeToken = 0;
let resumesInFlight = 0;
const failedResumeIds = new Set<string>();
const configOptionsBySession = new Map<string, SessionConfigOption[]>();
let scratchpadEnsureInFlight: {
  generation: number;
  promise: Promise<SessionInfo | null>;
} | null = null;

/** Clear module-level async registries on target switch so pre-switch promises
 *  and resume locks cannot affect the newly selected target. */
export function resetChatAsyncState(): void {
  startInFlight = null;
  resumeToken += 1;
  resumesInFlight = 0;
  failedResumeIds.clear();
  configOptionsBySession.clear();
  scratchpadEnsureInFlight = null;
}

export const useChat = create<ChatState>((set, get) => {
  const setLoading = (value: boolean) => set({ loading: value });
  const setError = (error: string | null) => set({ error });

  const acquireResume = (generation: number) => {
    resumesInFlight += 1;
    setLoading(true);
    let released = false;
    return () => {
      if (released) return;
      released = true;
      if (!isCurrentTargetGeneration(generation)) return;
      resumesInFlight = Math.max(0, resumesInFlight - 1);
      if (resumesInFlight === 0) setLoading(false);
    };
  };

  /** Record that a chat now has a live Worker behind it. Idempotent, and it
   *  returns the SAME array when the id is already listed (no re-render for a
   *  no-op write). */
  const markAttached = (sessionId: string) =>
    set((state) =>
      state.attachedSessionIds.includes(sessionId)
        ? {}
        : { attachedSessionIds: [...state.attachedSessionIds, sessionId] },
    );

  /** Record the tenant's workspace directory from a `SessionInfo`.
   *
   *  Called on BOTH tenant entry points, because either can be the first one this
   *  mount runs: `startSession` for a new chat, `resumeSession` for one reached
   *  from the rail. Guarded so a no-op write costs no re-render — every Chat
   *  Session shares this one directory, so after the first call the value is
   *  always already right. */
  const rememberWorkspace = (cwd: string | undefined | null) => {
    if (!cwd) return;
    set((state) => (state.workspaceDir === cwd ? {} : { workspaceDir: cwd }));
  };

  /** Hydrate the Chat session's per-id config, context usage, and cumulative
   *  cost into the shared id-keyed maps so `SidePane` (`SessionConfigBlock`,
   *  `SessionCostLine`) renders the same live controls as Spaces mode without
   *  adding Chat ids to `useSessions`'s three session lists (ADR 0135). */
  const hydrateSessionInfo = (info: SessionInfo) => {
    if (info.configOptions) {
      configOptionsBySession.set(info.sessionId, info.configOptions);
      if (get().activeSessionId === info.sessionId) {
        set({ activeConfigOptions: info.configOptions });
      }
      useSessions.getState().applyConfigOptions(info.sessionId, info.configOptions);
    }
    if (info.contextUsage) {
      useSessions.setState((st) => ({
        contextUsage: {
          ...st.contextUsage,
          [info.sessionId]: info.contextUsage,
        },
      }));
    }
    if (info.costUsd != null) {
      useInteractive.getState().seedCostFromRow(info.sessionId, info.costUsd);
    }
  };

  return {
    activeSessionId: null,
    attachedSessionIds: [],
    workspaceDir: null,
    sessions: [],
    resumedHistory: {},
    activeConfigOptions: null,
    scratchpadOpen: false,
    scratchpadSession: null,
    scratchpadConfigOptions: null,
    scratchpadLoadingHistory: false,
    scratchpadPromoting: false,
    scratchpadClearing: false,
    loading: false,
    error: null,

    loadSessions: async () => {
      const generation = currentTargetGeneration();
      try {
        const sessions = await chatListSessions();
        if (!isCurrentTargetGeneration(generation)) return;
        set({ sessions, error: null });
      } catch (err) {
        if (!isCurrentTargetGeneration(generation)) return;
        setError(describeIpcError(err));
      }
    },

    startSession: async () => {
      const generation = currentTargetGeneration();
      if (startInFlight && startInFlight.generation === generation) {
        return startInFlight.promise;
      }

      const start = (async () => {
        setError(null);
        setLoading(true);
        try {
          const info = await chatStartSession();
          if (!isCurrentTargetGeneration(generation)) return null;
          resumeToken += 1;
          set({ activeSessionId: info.sessionId });
          markAttached(info.sessionId);
          rememberWorkspace(info.cwd);
          hydrateSessionInfo(info);
          const sessions = await chatListSessions().catch(
            () => get().sessions,
          );
          if (!isCurrentTargetGeneration(generation)) return info.sessionId;
          set({ sessions });
          return info.sessionId;
        } catch (err) {
          if (isCurrentTargetGeneration(generation)) {
            setError(describeIpcError(err));
          }
          return null;
        } finally {
          if (isCurrentTargetGeneration(generation)) {
            setLoading(false);
          }
        }
      })();

      const entry = { generation, promise: start };
      startInFlight = entry;
      try {
        return await start;
      } finally {
        if (startInFlight === entry) startInFlight = null;
      }
    },

    resumeSession: async (sessionId) => {
      if (get().scratchpadOpen) {
        set({ scratchpadOpen: false });
      }
      if (get().activeSessionId === sessionId) return;
      const generation = currentTargetGeneration();
      const token = ++resumeToken;
      const previousSessionId = get().activeSessionId;
      if (get().attachedSessionIds.includes(sessionId)) {
        if (useSessions.getState().stalled[sessionId] === undefined) {
          const liveGone =
            useSessions.getState().messages[sessionId] === undefined;
          const pageGone = get().resumedHistory[sessionId] === undefined;
          const hadContent =
            useSessions.getState().stopReasons[sessionId] !== undefined;
          if (liveGone && pageGone && hadContent) {
            set({
              activeSessionId: sessionId,
              activeConfigOptions: configOptionsBySession.get(sessionId) ?? null,
            });
            const releaseReRead = acquireResume(generation);
            try {
              const page = await loadHistory(sessionId);
              if (!isCurrentTargetGeneration(generation)) return;
              const hydrated = page.rows.flatMap((row) => rowToMessages(row));
              set((state) => ({
                resumedHistory: {
                  ...state.resumedHistory,
                  [sessionId]: hydrated,
                },
              }));
              return;
            } catch {
              if (!isCurrentTargetGeneration(generation)) return;
            } finally {
              releaseReRead();
            }
          }
          set({
            activeSessionId: sessionId,
            activeConfigOptions: configOptionsBySession.get(sessionId) ?? null,
          });
          return;
        }
      }
      setError(null);
      set({
        activeSessionId: sessionId,
        activeConfigOptions: configOptionsBySession.get(sessionId) ?? null,
      });
      const releaseResume = acquireResume(generation);
      try {
        const info = await chatResumeSession(sessionId);
        if (!isCurrentTargetGeneration(generation)) return;
        rememberWorkspace(info.cwd);
        hydrateSessionInfo(info);
        const page = await loadHistory(sessionId);
        if (!isCurrentTargetGeneration(generation)) return;
        if (
          Array.isArray(page.todos) &&
          page.todos.length > 0 &&
          !(sessionId in useInteractive.getState().todos)
        ) {
          useInteractive
            .getState()
            .applyTodoUpdate(sessionId, { todos: page.todos as ChecklistItem[] });
        }
        const hydrated = page.rows.flatMap((row) => rowToMessages(row));
        set((state) => ({
          resumedHistory: {
            ...state.resumedHistory,
            [sessionId]: hydrated,
          },
        }));
        markAttached(sessionId);
        failedResumeIds.delete(sessionId);
        if (useSessions.getState().stalled[sessionId] !== undefined) {
          useSessions.getState().clearStalled(sessionId);
        }
      } catch (err) {
        if (!isCurrentTargetGeneration(generation)) return;
        setError(describeIpcError(err));
        failedResumeIds.add(sessionId);
        if (token === resumeToken) {
          set({
            activeSessionId:
              previousSessionId && !failedResumeIds.has(previousSessionId)
                ? previousSessionId
                : null,
          });
        }
      } finally {
        releaseResume();
      }
    },

    sendPrompt: async (text, images) => {
      const trimmed = text.trim();
      const hasImages = Boolean(images && images.length > 0);
      if (!trimmed && !hasImages) return;
      const generation = currentTargetGeneration();
      setError(null);

      let sessionId = get().activeSessionId;
      if (!sessionId) {
        sessionId = await get().startSession();
        if (!sessionId || !isCurrentTargetGeneration(generation)) return;
      }

      const sessions = useSessions.getState();
      const imageRefs = hasImages ? images : undefined;
      if (imageRefs) {
        sessions.addUserMessage(sessionId, trimmed, imageRefs);
      } else {
        sessions.addUserMessage(sessionId, trimmed);
      }
      sessions.beginTurn(sessionId);

      const call = imageRefs
        ? sendPrompt(sessionId, trimmed, imageRefs)
        : sendPrompt(sessionId, trimmed);
      void call
        .then((stopReason) => {
          if (!isCurrentTargetGeneration(generation)) return;
          useSessions.getState().turnCompleted(sessionId, stopReason);
          void get().loadSessions();
        })
        .catch((err: unknown) => {
          if (!isCurrentTargetGeneration(generation)) return;
          useSessions.getState().turnCompleted(sessionId, "end_turn");
          setError(describeIpcError(err));
        });
    },

    setConfigOption: async (optionId, value) => {
      const generation = currentTargetGeneration();
      let sessionId = get().activeSessionId;
      if (!sessionId) {
        sessionId = await get().startSession();
        if (!sessionId || !isCurrentTargetGeneration(generation)) return;
      }
      const options = await setSessionConfigOption(sessionId, optionId, value);
      if (!isCurrentTargetGeneration(generation)) return;
      configOptionsBySession.set(sessionId, options);
      if (get().activeSessionId === sessionId) {
        set({ activeConfigOptions: options });
      }
      useSessions.getState().applyConfigOptions(sessionId, options);
    },

    cancelTurn: async () => {
      const generation = currentTargetGeneration();
      const sessionId = get().activeSessionId;
      if (!sessionId) return;
      try {
        await cancelSession(sessionId);
      } catch (err) {
        if (isCurrentTargetGeneration(generation)) {
          setError(describeIpcError(err));
        }
      }
    },

    stopSession: async (sessionId) => {
      const generation = currentTargetGeneration();
      if (useSessions.getState().inTurn[sessionId]) {
        await cancelSession(sessionId);
        return;
      }
      await closeSession(sessionId);
      if (!isCurrentTargetGeneration(generation)) return;
      set((state) => {
        const nextAttached = state.attachedSessionIds.filter(
          (id) => id !== sessionId,
        );
        if (state.activeSessionId === sessionId) {
          resumeToken += 1;
          return {
            attachedSessionIds: nextAttached,
            activeSessionId: null,
            activeConfigOptions: null,
          };
        }
        return { attachedSessionIds: nextAttached };
      });
      if (useSessions.getState().stalled[sessionId] !== undefined) {
        useSessions.getState().clearStalled(sessionId);
      }
    },

    archiveSession: async (sessionId) => {
      const generation = currentTargetGeneration();
      const before = get();
      const entry = before.sessions.find((s) => s.sessionId === sessionId);
      if (!entry || entry.archived) return;
      const wasAttached = before.attachedSessionIds.includes(sessionId);
      await setSessionArchived(sessionId, true);
      if (!isCurrentTargetGeneration(generation)) return;
      set((state) => {
        const sessions = state.sessions.map((s) =>
          s.sessionId === sessionId ? { ...s, archived: true } : s,
        );
        const attachedSessionIds = state.attachedSessionIds.filter(
          (id) => id !== sessionId,
        );
        if (state.activeSessionId === sessionId) {
          resumeToken += 1;
          const hasRemainingActive = sessions.some((s) => !s.archived);
          return {
            sessions,
            attachedSessionIds,
            activeSessionId: null,
            activeConfigOptions: null,
            ...(hasRemainingActive ? {} : { scratchpadOpen: true }),
          };
        }
        return { sessions, attachedSessionIds };
      });
      if (wasAttached) {
        await closeSession(sessionId).catch((err) => {
          console.error(
            `failed to close the archived chat session ${sessionId}:`,
            err,
          );
        });
      }
    },

    unarchiveSession: async (sessionId) => {
      const generation = currentTargetGeneration();
      const entry = get().sessions.find((s) => s.sessionId === sessionId);
      if (!entry || !entry.archived) return;
      await setSessionArchived(sessionId, false);
      if (!isCurrentTargetGeneration(generation)) return;
      set((state) => ({
        sessions: state.sessions.map((s) =>
          s.sessionId === sessionId ? { ...s, archived: false } : s,
        ),
      }));
    },

    deleteSession: async (sessionId) => {
      const generation = currentTargetGeneration();
      const wasAttached = get().attachedSessionIds.includes(sessionId);
      if (wasAttached) {
        await closeSession(sessionId).catch((err) => {
          console.error(
            `failed to close chat session ${sessionId} before delete:`,
            err,
          );
        });
        if (!isCurrentTargetGeneration(generation)) return;
      }
      await deleteSessionCommand(sessionId);
      if (!isCurrentTargetGeneration(generation)) return;
      retireAcceptedExecutionDirectories([sessionId]);
      useInteractive.getState().applyTodoClear(sessionId);
      configOptionsBySession.delete(sessionId);
      failedResumeIds.delete(sessionId);
      set((state) => {
        const { [sessionId]: _removed, ...restHistory } = state.resumedHistory;
        const sessions = state.sessions.filter(
          (s) => s.sessionId !== sessionId,
        );
        const attachedSessionIds = state.attachedSessionIds.filter(
          (id) => id !== sessionId,
        );
        if (state.activeSessionId === sessionId) {
          resumeToken += 1;
          return {
            sessions,
            attachedSessionIds,
            resumedHistory: restHistory,
            activeSessionId: null,
            activeConfigOptions: null,
          };
        }
        return {
          sessions,
          attachedSessionIds,
          resumedHistory: restHistory,
        };
      });
    },

    setScratchpadOpen: (open) => {
      set({ scratchpadOpen: open });
    },

    ensureScratchpadSession: async () => {
      const generation = currentTargetGeneration();
      const existing = get().scratchpadSession;
      if (
        existing &&
        useSessions.getState().stalled[existing.sessionId] === undefined
      ) {
        return existing;
      }
      if (
        scratchpadEnsureInFlight &&
        scratchpadEnsureInFlight.generation === generation
      ) {
        return scratchpadEnsureInFlight.promise;
      }

      const task = (async (): Promise<SessionInfo | null> => {
        setError(null);
        set({ scratchpadLoadingHistory: true });
        try {
          const info = await chatEnsureScratchpadSession();
          if (!isCurrentTargetGeneration(generation)) return null;
          rememberWorkspace(info.cwd);
          if (info.configOptions) {
            configOptionsBySession.set(info.sessionId, info.configOptions);
            useSessions.getState().applyConfigOptions(info.sessionId, info.configOptions);
          }
          if (info.contextUsage) {
            useSessions.setState((st) => ({
              contextUsage: {
                ...st.contextUsage,
                [info.sessionId]: info.contextUsage,
              },
            }));
          }
          if (info.costUsd != null) {
            useInteractive.getState().seedCostFromRow(info.sessionId, info.costUsd);
          }
          set({
            scratchpadSession: info,
            scratchpadConfigOptions: info.configOptions ?? null,
          });
          if (useSessions.getState().stalled[info.sessionId] !== undefined) {
            useSessions.getState().clearStalled(info.sessionId);
          }
          const page = await loadHistory(info.sessionId);
          if (!isCurrentTargetGeneration(generation)) return null;
          if (
            Array.isArray(page.todos) &&
            page.todos.length > 0 &&
            !(info.sessionId in useInteractive.getState().todos)
          ) {
            useInteractive
              .getState()
              .applyTodoUpdate(info.sessionId, { todos: page.todos as ChecklistItem[] });
          }
          const hydrated = page.rows.flatMap((row) => rowToMessages(row));
          set((state) => ({
            resumedHistory: {
              ...state.resumedHistory,
              [info.sessionId]: hydrated,
            },
          }));
          return info;
        } catch (err) {
          if (isCurrentTargetGeneration(generation)) {
            setError(describeIpcError(err));
          }
          return null;
        } finally {
          if (isCurrentTargetGeneration(generation)) {
            set({ scratchpadLoadingHistory: false });
          }
        }
      })();

      const entry = { generation, promise: task };
      scratchpadEnsureInFlight = entry;
      try {
        return await task;
      } finally {
        if (scratchpadEnsureInFlight === entry) scratchpadEnsureInFlight = null;
      }
    },

    sendScratchpadPrompt: async (text, images) => {
      const trimmed = text.trim();
      const hasImages = Boolean(images && images.length > 0);
      if (!trimmed && !hasImages) return;
      const generation = currentTargetGeneration();
      setError(null);

      let info = get().scratchpadSession;
      if (info && useSessions.getState().stalled[info.sessionId] !== undefined) {
        info = null;
      }
      if (!info) {
        info = await get().ensureScratchpadSession();
        if (!info || !isCurrentTargetGeneration(generation)) return;
      }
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
        ? sendPrompt(sessionId, trimmed, imageRefs)
        : sendPrompt(sessionId, trimmed);
      void call
        .then((stopReason) => {
          if (!isCurrentTargetGeneration(generation)) return;
          useSessions.getState().turnCompleted(sessionId, stopReason);
        })
        .catch((err: unknown) => {
          if (!isCurrentTargetGeneration(generation)) return;
          useSessions.getState().turnCompleted(sessionId, "end_turn");
          setError(describeIpcError(err));
        });
    },

    setScratchpadConfigOption: async (optionId, value) => {
      const generation = currentTargetGeneration();
      let info = get().scratchpadSession;
      if (info && useSessions.getState().stalled[info.sessionId] !== undefined) {
        info = null;
      }
      if (!info) {
        info = await get().ensureScratchpadSession();
        if (!info || !isCurrentTargetGeneration(generation)) return;
      }
      const options = await setSessionConfigOption(info.sessionId, optionId, value);
      if (!isCurrentTargetGeneration(generation)) return;
      configOptionsBySession.set(info.sessionId, options);
      set({ scratchpadConfigOptions: options });
      useSessions.getState().applyConfigOptions(info.sessionId, options);
    },

    cancelScratchpadTurn: async () => {
      const generation = currentTargetGeneration();
      const sessionId = get().scratchpadSession?.sessionId;
      if (!sessionId) return;
      try {
        await cancelSession(sessionId);
      } catch (err) {
        if (isCurrentTargetGeneration(generation)) {
          setError(describeIpcError(err));
        }
      }
    },

    clearScratchpad: async () => {
      const generation = currentTargetGeneration();
      const info = get().scratchpadSession;
      if (!info) { setError(null); return; }
      set({ scratchpadClearing: true, error: null });
      try {
        await scratchpadClearSession(info.sessionId);
        if (!isCurrentTargetGeneration(generation)) return;
        useInteractive.getState().applyTodoClear(info.sessionId);
        configOptionsBySession.delete(info.sessionId);
        set((state) => {
          const { [info.sessionId]: _removed, ...resumedHistory } = state.resumedHistory;
          return { scratchpadSession: null, scratchpadConfigOptions: null, resumedHistory };
        });
        useSessions.setState((st) => {
          const { [info.sessionId]: _m, ...messages } = st.messages;
          const { [info.sessionId]: _t, ...inTurn } = st.inTurn;
          return { messages, inTurn };
        });
      } catch (err) {
        if (isCurrentTargetGeneration(generation)) setError(describeIpcError(err));
      } finally {
        if (isCurrentTargetGeneration(generation)) set({ scratchpadClearing: false });
      }
    },

    promoteScratchpad: async () => {
      const generation = currentTargetGeneration();
      set({ scratchpadPromoting: true, error: null });
      try {
        const info = get().scratchpadSession ?? (await get().ensureScratchpadSession());
        if (!info || !isCurrentTargetGeneration(generation)) return null;
        await chatPromoteScratchpadSession(info.sessionId);
        if (!isCurrentTargetGeneration(generation)) return null;
        resumeToken += 1;
        markAttached(info.sessionId);
        set((state) => ({
          activeSessionId: info.sessionId,
          activeConfigOptions:
            state.scratchpadConfigOptions ?? configOptionsBySession.get(info.sessionId) ?? null,
          scratchpadOpen: false,
          scratchpadSession: null,
          scratchpadConfigOptions: null,
        }));
        const sessions = await chatListSessions().catch(() => get().sessions);
        if (!isCurrentTargetGeneration(generation)) return info.sessionId;
        set({ sessions });
        return info.sessionId;
      } catch (err) {
        if (isCurrentTargetGeneration(generation)) setError(describeIpcError(err));
        return null;
      } finally {
        if (isCurrentTargetGeneration(generation)) set({ scratchpadPromoting: false });
      }
    },

    clearActiveSession: () => {
      resumeToken += 1;
      set({
        activeSessionId: null,
        activeConfigOptions: null,
        scratchpadOpen: false,
      });
    },

    clearError: () => setError(null),
  };
});

// Pin live Chat sessions (attached listed chats, active selection, and Chat
// Scratchpad) against `releaseUnseenTranscripts` so switching Spaces or opening
// a coding session never evicts their live `useSessions.messages[id]` slice.
registerLiveTranscriptIdProvider(() => {
  const { attachedSessionIds, activeSessionId, scratchpadSession } =
    useChat.getState();
  const ids = [...attachedSessionIds];
  if (activeSessionId) ids.push(activeSessionId);
  if (scratchpadSession) ids.push(scratchpadSession.sessionId);
  return ids;
});
