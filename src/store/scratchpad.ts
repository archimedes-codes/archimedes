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
import { mergeDedupeKey } from "../lib/transcript/identity";
import { rowToMessages } from "../lib/transcript/reducer";
import type { Message } from "../lib/sessionTypes";
import { mergeTranscript } from "./transcriptMerge";
import { useSessions } from "./sessions";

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
  /** Clear any transient error banner. */
  clearError: () => void;
}

export const useScratchpad = create<ScratchpadStore>((set, get) => {
  const inFlightStarts = new Map<string, Promise<SessionInfo | null>>();

  return {
    sessionsBySpace: {},
    startingBySpace: {},
    resumedHistory: {},
    resumedForSpace: {},
    loadingHistoryFor: null,
    promoting: false,
    clearing: false,
    error: null,

    /** Re-read one session's stored transcript.
     *
     *  `loadingHistoryFor` gets a real setter and a `try/finally` because a flag
     *  that is only ever SET to `true` ships permanently set after the first
     *  rejection — and the component threads it into `MessageList`'s
     *  `isLoadingHistory`, where a stuck flag renders a spinner in place of a
     *  transcript forever. The `finally` compares before it clears: the flag names
     *  a SESSION, and a second session's read finishing must not un-spin the first
     *  one (an app-wide boolean could not express that difference, which is why
     *  it did the wrong thing on every entry).
     *
     *  A rejection lands in `error`, leaves the flag clear and leaves the pane
     *  blank rather than spinning — the same posture as a failed start. */
    loadResumedHistory: async (sessionId, opts) => {
      // CLAIM THE FLAG ONLY IF NOBODY HOLDS IT. A bare `set` here would STEAL it:
      // session A's read is still in flight and owns the flag, session B's read
      // starts, overwrites the flag with B, and when A's `finally` compares it no
      // longer matches — so A clears nothing and B's own `finally` clears the flag
      // while B is the only reader left. The flag then names nobody while a read is
      // still running, which is the app-wide boolean's failure reached from the
      // other side. First claimant wins; the `finally` releases exactly one
      // ownership and leaves a later holder standing.
      set((state) =>
        state.loadingHistoryFor === null
          ? { loadingHistoryFor: sessionId }
          : {},
      );
      try {
        // THE TEST SEAM, and it is deliberately INSIDE the `try` so a rejected hold
        // takes the same path a rejected read takes (flag released, `error` set).
        if (opts?.held) await opts.held;
        const page = await loadHistory(sessionId);
        const hydrated = page.rows.flatMap((row) => rowToMessages(row));
        // THE COMMITTED-BEFORE-READ RECONCILIATION, mirroring
        // `useSessions.openSession`'s pass with the two sides swapped: there the
        // reloaded rows are written and the LIVE additions are filtered, here the
        // reloaded rows are the ones being written, so they filter THEMSELVES.
        // Same rule, one pass, deliberately not a third reconciliation.
        //
        // WHY A RE-ATTACH CAN SEE A MESSAGE THE LIVE WINDOW ALREADY HAS:
        // `sendPrompt` awaits `ensureSession`, so a re-attach landing mid-send reads
        // history while `messages[sessionId]` already holds this turn's local
        // `user` echo. `mergeTranscript` cannot absorb that — a `user` message
        // falls into its dedupe-key bucket behind an `at` guard of the form
        // `msg.at <= maxHistoryAtByKey`, which KEEPS a live row newer than every
        // stored row. That is correct on the coding surface, where a live row newer
        // than the snapshot means "arrived during the load window"; here it means
        // the live echo is the newer copy of a message that is ALREADY stored, so
        // both copies render. Measured against the real helper, one stored row and
        // one live row of the same text: stored newer → 1 message, stored older →
        // 2. This helper is shared by three tenants whose live windows ARE
        // reconciled upstream, so it is not the thing to change — the reader is.
        //
        // The live window is read OUTSIDE the updater on purpose — `useSessions` is
        // another store, and a cross-store read inside a `set` callback makes the
        // updater depend on when zustand runs it (`sessions.ts` states the same
        // rule for its own cross-store reads).
        const live = useSessions.getState().messages[sessionId] ?? [];
        set((state) => {
          const liveKeys = new Set<string>();
          const liveUserAt = new Map<string, number>();
          for (const m of live) {
            const key = mergeDedupeKey(m);
            if (m.kind === "user") {
              // Several live rows can share a content key (the prompt was sent
              // twice): the NEWEST is the one a commit could match.
              liveUserAt.set(key, Math.max(liveUserAt.get(key) ?? 0, m.at));
            } else {
              liveKeys.add(key);
            }
          }
          const kept = hydrated.filter((m) => {
            const key = mergeDedupeKey(m);
            if (m.kind === "user") {
              // Drop when the LIVE window already holds this message at an
              // EQUAL-OR-NEWER timestamp — `openSession`'s rule, and the safe
              // direction there too ("Equal timestamps dedup"). An OLDER live row
              // is a genuinely earlier message, so it stays.
              //
              // NOTE THE OPERATOR, because it is the one that inverts the whole
              // pass and reads plausibly backwards: `filter` KEEPS what the
              // predicate returns true for, so "the live copy is newer-or-equal"
              // has to be expressed as `liveAt < m.at` — the live copy is only
              // STRICTLY older than the stored row when the stored row is the one
              // worth keeping. Written `liveAt > m.at` the pass keeps everything
              // and does nothing at all. Measured: with that operator the
              // component case below renders the turn twice.
              const liveAt = liveUserAt.get(key);
              return liveAt === undefined || liveAt < m.at;
            }
            // A reloaded agent / tool / diff row has a stable identity on both
            // sides and no timestamp to arbitrate with: the live window wins, so
            // the stored copy is dropped rather than merged in twice.
            return !liveKeys.has(key);
          });
          return {
            resumedHistory: { ...state.resumedHistory, [sessionId]: kept },
          };
        });
        return get().resumedHistory[sessionId] ?? [];
      } catch (err) {
        set({ error: describeIpcError(err) });
        return [];
      } finally {
        set((state) =>
          state.loadingHistoryFor === sessionId
            ? { loadingHistoryFor: null }
            : {},
        );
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
        //
        // This early return is ALSO what the entry effect rides on: it is
        // synchronous and it does not touch `inFlightStarts`, so a send that
        // races the mount effect still finds the same session and never spawns a
        // second Worker.
        await get().loadResumedHistory(existing.sessionId);
        set((state) => ({
          resumedForSpace: { ...state.resumedForSpace, [spacePath]: existing.sessionId },
        }));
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
              // THE FRESH-START ARM STAMPS THE MARKER TOO. The component's effect
              // runs once per Space path, and this is the arm that establishes the
              // session it was waiting for — so without the stamp a remount of a
              // warm pane would re-enter `ensureSession`, land HERE again (the
              // synchronous early return above is the only thing that used to
              // short-circuit it), and re-read a transcript that was never stored.
              // The value is this call's own id: it is the id the transcript was
              // re-read for, which is what the marker claims.
              resumedForSpace: {
                ...state.resumedForSpace,
                [spacePath]: info.sessionId,
              },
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
      // THE DEDUPE'S RETURN, and the `.then` on it is NOT decoration.
      //
      // `sendPrompt` awaits `ensureSession`, so a send that races a cold start
      // queues its continuation on THIS promise — and this function's own
      // `await start` queues first. Without the `.then` the `finally` below would
      // run BEFORE `sendPrompt`'s continuation re-enters `ensureSession`, the map
      // entry would already be gone, the dedupe would MISS and the send would start
      // a SECOND session for the Space that the Rust cap then evicts from under the
      // first. Chaining onto `start` puts the second caller's continuation behind
      // the `finally`'s, so it still finds the pending entry.
      //
      // Measured, not reasoned: with this line removed, sending during a cold
      // entry called the start verb twice for one Space.
      try {
        return await start.then((info) => {
          if (inFlightStarts.get(spacePath) === start) {
            inFlightStarts.delete(spacePath);
          }
          return info;
        });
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
          // a destroyed transcript, and a stale `loadingHistoryFor` would render a
          // later blank pane as a spinner. This is the one place a destructive
          // verb can be silently undone by a persistence feature.
          const nextHistory = { ...state.resumedHistory };
          delete nextHistory[existing.sessionId];
          // …and the ENTRY MARKER goes with it. Without this the Space stays
          // "already re-read" for the rest of the app run, so clicking back into
          // it after a Clear would neither re-attach nor start a fresh session —
          // the pane would sit blank with a dead composer until a send forced one.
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
          // there, so the scratchpad-side copy must not linger. The entry marker
          // goes too, for the same reason it does there — and here it matters
          // MORE, because promotion also moves the id into `useSessions.sessions`,
          // and the promoted session's own `openSession` is what reads it back.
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
