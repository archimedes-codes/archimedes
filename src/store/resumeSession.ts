import type { StoreApi } from "zustand";
import type { Message } from "../lib/sessionTypes";
import type { SessionInfo } from "../lib/tauri";
import { mergeDedupeKey } from "../lib/transcript/identity";
import {
  dispositionFromRows,
  rowToMessages,
} from "../lib/transcript/reducer";
import type { SessionsState } from "./sessions";
import { useInteractive, type ChecklistItem } from "./interactive";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
  loadHistoryForTarget,
  resumeSessionForTarget,
} from "./resumeIpc";

const INITIAL_HISTORY_PAGE = 400;

type SessionsStore = Pick<StoreApi<SessionsState>, "setState" | "getState">;

/**
 * Resume a stored session against the target that was active when the call
 * started. The generation is checked again immediately before the synchronous
 * store write: an IPC helper cannot protect the caller's later continuation.
 */
export async function resumeSessionForStore(
  store: SessionsStore,
  sessionId: string,
): Promise<SessionInfo> {
  const state = store.getState();
  // Search ALL THREE lists: an archived session must be resumable from
  // the Archived section (otherwise this throws `unknown session`).
  const session = [
    ...state.sessions,
    ...state.historySessions,
    ...state.archivedSessions,
  ].find((candidate) => candidate.sessionId === sessionId);
  if (!session) throw new Error(`unknown session: ${sessionId}`);

  const generation = currentTargetGeneration();
  const info = await resumeSessionForTarget(
    sessionId,
    session.cwd,
    generation,
    (info) => {
      // STICKY: `archivedSessions` is deliberately NOT touched — a resumed
      // archived session stays in it while live (the Archived view filters
      // out live ids).
      store.setState((current) => {
        if (!isCurrentTargetGeneration(generation)) return current;
        return {
          sessions: [
            ...current.sessions.filter((item) => item.sessionId !== sessionId),
            info,
          ],
          historySessions: current.historySessions.filter(
            (item) => item.sessionId !== sessionId,
          ),
          activeSessionId: current.activeSessionId ?? sessionId,
          stalled: { ...current.stalled, [sessionId]: undefined },
          configOptions: info.configOptions
            ? { ...current.configOptions, [sessionId]: info.configOptions }
            : current.configOptions,
        };
      });
    },
  );

  // Seed the cost accumulator from the row. `!= null`, not a truthiness test:
  // a stored zero is a figure and must not be confused with an absent cost.
  if (isCurrentTargetGeneration(generation) && info.costUsd != null) {
    useInteractive.getState().seedCostFromRow(sessionId, info.costUsd);
  }

  // ACP `session/load` does not re-stream the transcript — reload it from
  // the persisted history so the pane shows the conversation on resume.
  if (isCurrentTargetGeneration(generation)) {
    void reloadResumedHistory(store, sessionId, generation);
  }
  return info;
}

/** Reload the transcript without letting an old target's page overwrite a new one. */
export async function reloadResumedHistory(
  store: SessionsStore,
  sessionId: string,
  generation: number,
): Promise<void> {
  try {
    // Invalidate in-flight older-page loads at the start of resume without
    // bumping `generation` (Virtuoso remount key). Keep `loadingMore: true`
    // while the resume reload is pending so subsequent loads refuse to start.
    store.setState((current) => {
      const previous = current.history[sessionId];
      const previousEpoch = previous?.epoch ?? 0;
      return {
        history: {
          ...current.history,
          [sessionId]: previous
            ? { ...previous, epoch: previousEpoch + 1, loadingMore: true }
            : {
                oldestRowId: null,
                hasMore: false,
                loadingMore: true,
                generation: 0,
                epoch: 1,
              },
        },
      };
    });

    // The reload is fire-and-forget (NOT awaited by the caller): a `send()` on
    // the resumed session can add a user message while this read is in flight.
    // Merge instead of replacing the live tail.
    const prior = store.getState().messages[sessionId] ?? [];
    const page = await loadHistoryForTarget(
      sessionId,
      { limit: INITIAL_HISTORY_PAGE },
      generation,
    );
    if (
      page === null ||
      !isCurrentTargetGeneration(generation) ||
      store.getState().activeSessionId !== sessionId
    ) {
      // A target switch resets the stores; never clear a new target's loading
      // flag from this old continuation. The existing active-session guard
      // still clears the flag for an ordinary navigation in the same target.
      if (isCurrentTargetGeneration(generation)) {
        clearLoadingMore(store, sessionId);
      }
      return;
    }

    // Seed the disposition FIRST, then write the transcript — the same
    // ordering `openSession` uses.
    const disposition = dispositionFromRows(page.rows);
    if (disposition) {
      store.setState((current) => ({
        stopReasons: { ...current.stopReasons, [sessionId]: disposition },
      }));
    }

    const reloaded = page.rows.flatMap(rowToMessages);
    const current = store.getState().messages[sessionId] ?? [];
    const added = messagesAddedSince(prior, current);
    const fresh = freshMessages(added, reloaded);

    if (
      Array.isArray(page.todos) &&
      page.todos.length > 0 &&
      !(sessionId in useInteractive.getState().todos)
    ) {
      useInteractive
        .getState()
        .applyTodoUpdate(sessionId, { todos: page.todos as ChecklistItem[] });
    }

    store.setState((state) => {
      const previous = state.history[sessionId];
      return {
        messages: { ...state.messages, [sessionId]: [...reloaded, ...fresh] },
        history: {
          ...state.history,
          [sessionId]: {
            oldestRowId: page.rows[0]?.id ?? null,
            hasMore: page.hasMore,
            loadingMore: false,
            generation: (previous?.generation ?? 0) + 1,
            epoch: previous?.epoch ?? 0,
          },
        },
      };
    });
  } catch (error) {
    console.error(`failed to load history for ${sessionId}`, error);
    if (isCurrentTargetGeneration(generation)) {
      clearLoadingMore(store, sessionId);
    }
  }
}

function clearLoadingMore(store: SessionsStore, sessionId: string): void {
  store.setState((state) => {
    const entry = state.history[sessionId];
    if (!entry) return state;
    return {
      history: {
        ...state.history,
        [sessionId]: { ...entry, loadingMore: false },
      },
    };
  });
}

/** Keep messages sent while the history read was in flight, without duplicates. */
function messagesAddedSince(prior: Message[], current: Message[]): Message[] {
  if (current === prior) return [];

  const priorCounts = new Map<string, number>();
  for (const message of prior) {
    const key = `${mergeDedupeKey(message)}|${message.at}`;
    priorCounts.set(key, (priorCounts.get(key) ?? 0) + 1);
  }

  const seen = new Map<string, number>();
  return current.filter((message) => {
    const key = `${mergeDedupeKey(message)}|${message.at}`;
    const occurrence = (seen.get(key) ?? 0) + 1;
    seen.set(key, occurrence);
    return occurrence > (priorCounts.get(key) ?? 0);
  });
}

function freshMessages(added: Message[], reloaded: Message[]): Message[] {
  const reloadedKeys = new Set<string>();
  const reloadedUserAt = new Map<string, number>();
  for (const message of reloaded) {
    const key = mergeDedupeKey(message);
    if (message.kind === "user") {
      // Several reloaded rows can share a content key (the prompt was
      // re-sent earlier): the LATEST one is the only one that could
      // be the just-committed message.
      reloadedUserAt.set(key, Math.max(reloadedUserAt.get(key) ?? 0, message.at));
    } else {
      reloadedKeys.add(key);
    }
  }

  return added.filter((message) => {
    const key = mergeDedupeKey(message);
    if (message.kind === "user") {
      const reloadedAt = reloadedUserAt.get(key);
      return reloadedAt === undefined || reloadedAt < message.at;
    }
    return !reloadedKeys.has(key);
  });
}
