import { create } from "zustand";
import {
  cancelSession,
  loadHistory,
  listSessions,
  scratchpadClearSession,
  scratchpadPromoteSession,
  scratchpadEnsureSession,
  sendPrompt as ipcSendPrompt,
  setSessionConfigOption,
  type SessionInfo,
} from "../lib/tauri";
import type { ImageRef } from "../lib/chatAttachments";
import { describeIpcError } from "../lib/ipcError";
import { mergeDedupeKey } from "../lib/transcript/identity";
import { rowToMessages } from "../lib/transcript/reducer";
import type { Message } from "../lib/sessionTypes";
import { mergeTranscript } from "./transcriptMerge";
import { registerLiveTranscriptIdProvider } from "./transcriptPins";
import { useSessions } from "./sessions";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "./targetGeneration";

/** The Scratchpad's own name for the tenant-wide transcript merge (ADR 0138).
 *
 *  EVERY tenant re-exports `mergeTranscript` from `store/transcriptMerge.ts`
 *  under its own name and its COMPONENT imports the alias —
 *  `chat.ts` → `mergeChatTranscript`,
 *  `taskAssistant.ts` → `mergeTaskAssistantTranscript` — and neither
 *  `ChatWorkspace.tsx` nor `TaskAssistantSidecar.tsx` calls the underlying
 *  spelling itself. Mirrored here exactly: the helper is kind-agnostic over
 *  `Message` (keyed on `tool-call` by `id`, on `agent-text`/`agent-thought` by
 *  `messageId`, with a dedupe-key fallback and an `at` monotonicity guard), so a
 *  Scratchpad transcript fits it unchanged. The edge is acyclic —
 *  `transcriptMerge.ts` imports nothing from this file. */
export const mergeScratchpadTranscript = mergeTranscript;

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
  /** The Space paths whose stored transcript has ALREADY been re-read this app
   *  run — the entry effect's "done once per entry" marker, read by
   *  `ScratchpadWorkspace`'s mount effect.
   *
   *  Keyed on the SPACE PATH and not on a session id because the path is the
   *  ONLY key the component has at entry: `sessionsBySpace[spacePath]` is what
   *  the effect is trying to establish, so on a cold mount there is no session id
   *  to mark yet. Keying on the id instead would re-read on every mount of a
   *  warm pane, which is the redundant work this marker exists to avoid.
   *
   *  It is stamped by the SAME `ensureSession` that does the reading, in both of
   *  its arms, so the marker cannot drift from the transcript: a path is
   *  "already re-read" exactly when this store has either read its rows or
   *  established that it has none. A `clearSpace` or a `promoteSpace` DELETES the
   *  entry, because afterwards the Space is genuinely un-attached again and a
   *  later entry must be able to re-read (or, for a fresh start, read nothing). */
  resumedForSpace: Record<string, string>;
  /** The SESSION whose re-attach `loadHistory` is in flight, or `null` when no
   *  read is running. `loadResumedHistory` SETTER-BACKS it and clears it in a
   *  `finally` that only fires while it still names that session.
   *
   *  It is per-session on purpose. It used to be one app-wide boolean on the
   *  argument that "the Scratchpad has at most ONE live session per Space", which
   *  is true of `sessionsBySpace` and irrelevant here: `MessageList`'s
   *  `isLoadingHistory` branch is GLOBAL — it suppresses `EmptyStateFilm` for
   *  whichever transcript is on screen (`MessageList.tsx`'s `units.length === 0`
   *  arm) — so an app-wide flag made a Scratchpad read steal the empty-state film
   *  of whatever CODING session the user had open, and let a `clearSpace` on
   *  another Space un-spin a read still in flight. Now that the re-attach fires on
   *  every entry, that is no longer a corner: it is every entry. `taskAssistant.ts`
   *  already keys its equivalent (`loadingBySpace`); this keys on the id, because
   *  a Space can outlive the session it pointed at (Clear) while the read is open.
   *
   *  `null` rather than "absent key" so a read that ends has ONE representable
   *  end state, and a `clearSpace` racing it has something to compare against. */
  loadingHistoryFor: string | null;
  promoting: boolean;
  clearing: boolean;
  error: string | null;

  /** Return the active Scratchpad session for `spacePath`, starting one lazily if absent.
   *
   *  THIS IS THE RE-ATTACH ENTRY POINT and the component calls it on MOUNT: a
   *  Space click has to be able to show the transcript that is already in SQLite,
   *  and until `ScratchpadWorkspace` called this nothing ever did — the mechanism
   *  shipped dead for want of a trigger. */
  ensureSession: (spacePath: string) => Promise<SessionInfo | null>;
  /** Re-read a resumed session's stored transcript into `resumedHistory`,
   *  reconciled against the live window. Resolves to the rows kept.
   *
   *  `opts.held` parks the read before it resolves. It exists so a test can hold a
   *  read OPEN and observe the flag window another read's `finally` would
   *  otherwise close — the only way to pin "a second read does not clear the first
   *  read's flag" from outside the store. Production callers never pass it. */
  loadResumedHistory: (
    sessionId: string,
    opts?: { held?: Promise<void> },
  ) => Promise<Message[]>;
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
  /** Complete the store promotion/navigation after the native `save_session`
   *  host tool already promoted the Scratchpad exactly once. The frontend does
   *  NOT call `scratchpadPromoteSession` again — the native manager did it. */
  promoteSpaceFromEvent: (
    sessionId: string,
    spacePath: string,
    options?: { navigate?: boolean },
  ) => Promise<string | null>;
  /** Clear any transient error banner. */
  clearError: () => void;
}

let inFlightStarts = new Map<
  string,
  { generation: number; promise: Promise<SessionInfo | null> }
>();

/** Replace the in-flight start map on target switch so stale starts cannot dedupe or delete post-reset entries. */
export function resetScratchpadAsyncState(): void {
  inFlightStarts = new Map();
}

/**
 * The shared post-promotion store transition. Both `promoteSpace` (the Save
 * Session button, which calls `scratchpadPromoteSession` first) and
 * `promoteSpaceFromEvent` (the `session-saved` event, where the native manager
 * already promoted) run this SAME logic: remove the Scratchpad marker from the
 * store, merge the transcript, navigate to the promoted session, and recover
 * any title generated while hidden. This is the "reuse existing frontend
 * promotion logic rather than duplicating it" requirement.
 */
async function completePromotion(
  existing: SessionInfo,
  spacePath: string,
  generation: number,
  navigate = true,
): Promise<string | null> {
  const prevResumed = useScratchpad.getState().resumedHistory[existing.sessionId];
  useScratchpad.setState((state) => {
    const next = { ...state.sessionsBySpace };
    delete next[spacePath];
    const nextHistory = { ...state.resumedHistory };
    delete nextHistory[existing.sessionId];
    const nextResumed = { ...state.resumedForSpace };
    delete nextResumed[spacePath];
    return {
      sessionsBySpace: next,
      resumedHistory: nextHistory,
      resumedForSpace: nextResumed,
      loadingHistoryFor:
        state.loadingHistoryFor === existing.sessionId
          ? null
          : state.loadingHistoryFor,
      promoting: false,
    };
  });
  useSessions.setState((state) => {
    const live = state.messages[existing.sessionId];
    const mergedMessages =
      prevResumed && prevResumed.length > 0
        ? mergeScratchpadTranscript(prevResumed, live ?? [])
        : live;
    return {
      sessions: [
        existing,
        ...state.sessions.filter((s) => s.sessionId !== existing.sessionId),
      ],
      ...(navigate &&
        (state.activeSpacePath === null || state.activeSpacePath === spacePath)
        ? { activeSessionId: existing.sessionId }
        : {}),
      ...(mergedMessages !== undefined
        ? {
            messages: {
              ...state.messages,
              [existing.sessionId]: mergedMessages,
            },
          }
        : {}),
    };
  });
  // A title generated while the Scratchpad was hidden may have been ignored by
  // `titleSession` because the id was not in a session list yet. Recover it
  // after promotion without making navigation wait for the optional read.
  const promotedRow = existing;
  void (async () => {
    try {
      if (!isCurrentTargetGeneration(generation)) return;
      const rows = await listSessions(true);
      if (!isCurrentTargetGeneration(generation)) return;
      const stored = rows.find((row) => row.sessionId === promotedRow.sessionId);
      if (!stored?.title) return;
      const current = useSessions
        .getState()
        .sessions.find((row) => row.sessionId === promotedRow.sessionId);
      if (current === promotedRow) {
        useSessions.getState().titleSession(promotedRow.sessionId, stored.title);
      }
    } catch {
      // The refresh is best-effort; promotion and navigation have already
      // succeeded, so a failed read must not undo either one.
    }
  })();
  return existing.sessionId;
}

export const useScratchpad = create<ScratchpadStore>((set, get) => {
  const readResumedHistory = async (
    sessionId: string,
    opts?: { held?: Promise<void> },
    generation = currentTargetGeneration(),
  ): Promise<{ ok: boolean; messages: Message[] }> => {
    const wasTrackedBefore = Object.values(get().sessionsBySpace).some(
      (s) => s.sessionId === sessionId,
    );
    set((state) =>
      state.loadingHistoryFor === null
        ? { loadingHistoryFor: sessionId }
        : {},
    );
    try {
      if (opts?.held) await opts.held;
      const page = await loadHistory(sessionId);
      if (!isCurrentTargetGeneration(generation)) {
        return { ok: false, messages: [] };
      }
      const hydrated = page.rows.flatMap((row) => rowToMessages(row));
      const live = useSessions.getState().messages[sessionId] ?? [];
      set((state) => {
        if (
          wasTrackedBefore &&
          !Object.values(state.sessionsBySpace).some(
            (s) => s.sessionId === sessionId,
          )
        ) {
          return {};
        }
        const liveKeys = new Set<string>();
        const liveUserAt = new Map<string, number>();
        for (const m of live) {
          const key = mergeDedupeKey(m);
          if (m.kind === "user") {
            liveUserAt.set(key, Math.max(liveUserAt.get(key) ?? 0, m.at));
          } else {
            liveKeys.add(key);
          }
        }
        const kept = hydrated.filter((m) => {
          const key = mergeDedupeKey(m);
          if (m.kind === "user") {
            const liveAt = liveUserAt.get(key);
            return liveAt === undefined || liveAt < m.at;
          }
          return !liveKeys.has(key);
        });
        return {
          resumedHistory: { ...state.resumedHistory, [sessionId]: kept },
        };
      });
      return { ok: true, messages: get().resumedHistory[sessionId] ?? [] };
    } catch (err) {
      if (isCurrentTargetGeneration(generation)) {
        set({ error: describeIpcError(err) });
      }
      return { ok: false, messages: [] };
    } finally {
      if (isCurrentTargetGeneration(generation)) {
        set((state) =>
          state.loadingHistoryFor === sessionId
            ? { loadingHistoryFor: null }
            : {},
        );
      }
    }
  };

  return {
    sessionsBySpace: {},
    startingBySpace: {},
    resumedHistory: {},
    resumedForSpace: {},
    loadingHistoryFor: null,
    promoting: false,
    clearing: false,
    error: null,

    loadResumedHistory: async (sessionId, opts) => {
      const { messages } = await readResumedHistory(sessionId, opts);
      return messages;
    },

    ensureSession: async (spacePath) => {
      const generation = currentTargetGeneration();
      const existing = get().sessionsBySpace[spacePath];
      const existingStalled = Boolean(
        existing &&
          useSessions.getState().stalled[existing.sessionId] !== undefined,
      );
      if (existing && !existingStalled) {
        if (get().resumedForSpace[spacePath] === existing.sessionId) {
          return existing;
        }
        const { ok } = await readResumedHistory(
          existing.sessionId,
          undefined,
          generation,
        );
        if (
          !isCurrentTargetGeneration(generation) ||
          get().sessionsBySpace[spacePath]?.sessionId !== existing.sessionId
        ) {
          return null;
        }
        if (ok) {
          set((state) => ({
            resumedForSpace: {
              ...state.resumedForSpace,
              [spacePath]: existing.sessionId,
            },
          }));
        }
        return existing;
      }
      const startsMap = inFlightStarts;
      const pending = startsMap.get(spacePath);
      if (pending && pending.generation === generation) return pending.promise;

      const start = (async () => {
        set((state) => ({
          startingBySpace: { ...state.startingBySpace, [spacePath]: true },
          error: null,
        }));
        try {
          const info = await scratchpadEnsureSession(spacePath);
          if (!isCurrentTargetGeneration(generation)) return null;
          if (useSessions.getState().stalled[info.sessionId] !== undefined) {
            useSessions.getState().clearStalled(info.sessionId);
          }
          set((state) => {
            const nextStarting = { ...state.startingBySpace };
            delete nextStarting[spacePath];
            return {
              sessionsBySpace: { ...state.sessionsBySpace, [spacePath]: info },
              startingBySpace: nextStarting,
              loadingHistoryFor:
                state.loadingHistoryFor === null
                  ? info.sessionId
                  : state.loadingHistoryFor,
            };
          });
          const { ok } = await readResumedHistory(
            info.sessionId,
            undefined,
            generation,
          );
          if (
            !isCurrentTargetGeneration(generation) ||
            get().sessionsBySpace[spacePath]?.sessionId !== info.sessionId
          ) {
            return null;
          }
          if (ok) {
            set((state) => ({
              resumedForSpace: {
                ...state.resumedForSpace,
                [spacePath]: info.sessionId,
              },
            }));
          }
          return info;
        } catch (err) {
          if (isCurrentTargetGeneration(generation)) {
            set((state) => {
              const nextStarting = { ...state.startingBySpace };
              delete nextStarting[spacePath];
              return {
                startingBySpace: nextStarting,
                error: describeIpcError(err),
              };
            });
          }
          return null;
        }
      })();

      const entry = { generation, promise: start };
      startsMap.set(spacePath, entry);
      try {
        return await start.then((info) => {
          if (startsMap.get(spacePath) === entry) {
            startsMap.delete(spacePath);
          }
          return info;
        });
      } finally {
        if (startsMap.get(spacePath) === entry) {
          startsMap.delete(spacePath);
        }
      }
    },

    sendPrompt: async (spacePath, text, images) => {
      const trimmed = text.trim();
      const hasImages = Boolean(images && images.length > 0);
      if (!trimmed && !hasImages) return;
      const generation = currentTargetGeneration();
      set({ error: null });
      const info = await get().ensureSession(spacePath);
      if (!info || !isCurrentTargetGeneration(generation)) return;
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
          if (!isCurrentTargetGeneration(generation)) return;
          useSessions.getState().turnCompleted(sessionId, stopReason);
        })
        .catch((err) => {
          if (!isCurrentTargetGeneration(generation)) return;
          useSessions.getState().turnCompleted(sessionId, "error");
          set({ error: describeIpcError(err) });
        });
    },

    setConfigOption: async (spacePath, optionId, value) => {
      const generation = currentTargetGeneration();
      const info = await get().ensureSession(spacePath);
      if (!info || !isCurrentTargetGeneration(generation)) return;
      const options = await setSessionConfigOption(
        info.sessionId,
        optionId,
        value,
      );
      if (!isCurrentTargetGeneration(generation)) return;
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
      const generation = currentTargetGeneration();
      const existing = get().sessionsBySpace[spacePath];
      if (!existing) return;
      try {
        await cancelSession(existing.sessionId);
      } catch (err) {
        if (isCurrentTargetGeneration(generation)) {
          set({ error: describeIpcError(err) });
        }
      }
    },

    clearSpace: async (spacePath) => {
      const generation = currentTargetGeneration();
      const attached = get().sessionsBySpace[spacePath];
      let existing = attached;
      if (!existing) {
        const pending = inFlightStarts.get(spacePath);
        if (!pending || pending.generation !== generation) {
          set({ error: null });
          return;
        }
        // A cold Delete must not return before the ensure it raced has had a
        // chance to install its result. Await that result, then delete it; the
        // ensure's own post-history session check invalidates a late read if a
        // newer clear/navigation has already removed the session.
        set({ clearing: true, error: null });
        const started = await pending.promise;
        if (!isCurrentTargetGeneration(generation)) {
          set((state) => (state.clearing ? { clearing: false } : {}));
          return;
        }
        existing = started ?? get().sessionsBySpace[spacePath];
        if (!existing) {
          set({ clearing: false, error: null });
          return;
        }
      }
      set({ clearing: true, error: null });
      const target = existing;
      try {
        await scratchpadClearSession(target.sessionId);
        if (!isCurrentTargetGeneration(generation)) return;
        set((state) => {
          const next = { ...state.sessionsBySpace };
          delete next[spacePath];
          const nextHistory = { ...state.resumedHistory };
          delete nextHistory[target.sessionId];
          const nextResumed = { ...state.resumedForSpace };
          delete nextResumed[spacePath];
          return {
            sessionsBySpace: next,
            resumedHistory: nextHistory,
            resumedForSpace: nextResumed,
            loadingHistoryFor:
              state.loadingHistoryFor === target.sessionId
                ? null
                : state.loadingHistoryFor,
            clearing: false,
          };
        });
        useSessions.setState((state) => {
          const nextMessages = { ...state.messages };
          delete nextMessages[target.sessionId];
          const nextInTurn = { ...state.inTurn };
          delete nextInTurn[target.sessionId];
          return { messages: nextMessages, inTurn: nextInTurn };
        });
      } catch (err) {
        if (isCurrentTargetGeneration(generation)) {
          set({ clearing: false, error: describeIpcError(err) });
        }
      }
    },

    promoteSpace: async (spacePath) => {
      const generation = currentTargetGeneration();
      set({ promoting: true, error: null });
      try {
        const existing =
          get().sessionsBySpace[spacePath] ?? (await get().ensureSession(spacePath));
        if (!existing || !isCurrentTargetGeneration(generation)) {
          if (isCurrentTargetGeneration(generation)) set({ promoting: false });
          return null;
        }
        await scratchpadPromoteSession(existing.sessionId);
        if (!isCurrentTargetGeneration(generation)) return null;
        return await completePromotion(existing, spacePath, generation);
      } catch (err) {
        if (isCurrentTargetGeneration(generation)) {
          set({ promoting: false, error: describeIpcError(err) });
        }
        return null;
      }
    },

    promoteSpaceFromEvent: async (sessionId, spacePath, options) => {
      // The native `save_session` host tool ALREADY promoted this session
      // through SessionManager::promote_scratchpad_session exactly once and
      // emitted `session-saved`. The frontend performs the SAME store
      // promotion/navigation as the Save Session button, WITHOUT calling
      // `scratchpadPromoteSession` a second time. Event-driven background saves
      // may request `navigate: false`; direct store callers keep navigation by
      // default.
      const navigate = options?.navigate ?? true;
      const generation = currentTargetGeneration();
      set({ promoting: true, error: null });
      try {
        const existing = get().sessionsBySpace[spacePath];
        if (!existing || existing.sessionId !== sessionId) {
          // The scratchpad session is not tracked under this space path — the
          // promotion already happened natively, so just refresh the session
          // list and navigate.
          if (!isCurrentTargetGeneration(generation)) return null;
          const rows = await listSessions(true);
          if (!isCurrentTargetGeneration(generation)) return null;
          const stored = rows.find((row) => row.sessionId === sessionId);
          if (stored) {
            useSessions.setState((state) => ({
              sessions: [
                stored,
                ...state.sessions.filter((s) => s.sessionId !== sessionId),
              ],
              ...(navigate &&
                (state.activeSpacePath === null || state.activeSpacePath === spacePath)
                ? { activeSessionId: sessionId }
                : {}),
            }));
          }
          set({ promoting: false });
          return sessionId;
        }
        if (!isCurrentTargetGeneration(generation)) return null;
        return await completePromotion(existing, spacePath, generation, navigate);
      } catch (err) {
        if (isCurrentTargetGeneration(generation)) {
          set({ promoting: false, error: describeIpcError(err) });
        }
        return null;
      }
    },

    clearError: () => set({ error: null }),
  };
});

// Pin live Space Scratchpad sessions against `releaseUnseenTranscripts` so
// switching Spaces or opening a coding session never evicts their live messages.
registerLiveTranscriptIdProvider(() =>
  Object.values(useScratchpad.getState().sessionsBySpace).map(
    (s) => s.sessionId,
  ),
);
