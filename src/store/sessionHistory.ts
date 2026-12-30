import type { StoreApi } from "zustand";
import type { Message } from "../lib/sessionTypes";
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
} from "./resumeIpc";

export const INITIAL_HISTORY_PAGE = 400;
export const OLDER_HISTORY_PAGE = 300;

/** Live sessions hydrated at boot/connect whose persisted transcript has not
 *  yet been loaded. Cleared once `loadInitialSessionHistory` runs or on target reset. */
const pendingLiveHistoryIds = new Set<string>();

export function markLiveSessionNeedsHistory(sessionId: string): void {
  pendingLiveHistoryIds.add(sessionId);
}

export function liveSessionNeedsHistory(sessionId: string): boolean {
  return pendingLiveHistoryIds.has(sessionId);
}

export function clearPendingLiveHistory(): void {
  pendingLiveHistoryIds.clear();
}

type SessionsStore = Pick<StoreApi<SessionsState>, "setState" | "getState">;

function stableMessageIdentity(m: Message): string | null {
  switch (m.kind) {
    case "agent-text":
    case "agent-thought":
      return m.messageId ? `${m.kind}|${m.messageId}` : null;
    case "tool-call":
      return m.id ? `tool-call|${m.id}` : null;
    case "user":
    case "diff":
      return null;
  }
}

/**
 * Merge a freshly loaded history page with live SSE messages that arrived
 * while the session was already running.
 * - Matches `agent-text`, `agent-thought`, and `tool-call` by stable identity
 *   so an extended live reply or updated tool status replaces the older
 *   persisted snapshot in-place instead of duplicating.
 * - Matches `user` messages by content key PLUS timestamp (`loaded.at >=
 *   live.at - 1000`) so a newly sent identical prompt is never hidden by an
 *   older message with the same text.
 */
function mergeLoadedWithLive(loaded: Message[], existing: Message[]): Message[] {
  if (existing.length === 0) return loaded;

  const liveByStableId = new Map<string, Message>();
  for (const m of existing) {
    const id = stableMessageIdentity(m);
    if (id) liveByStableId.set(id, m);
  }

  const matchedStableIds = new Set<string>();
  const mergedBase = loaded.map((m) => {
    const id = stableMessageIdentity(m);
    if (!id) return m;
    const live = liveByStableId.get(id);
    if (!live) return m;
    matchedStableIds.add(id);
    if (
      (m.kind === "agent-text" || m.kind === "agent-thought") &&
      (live.kind === "agent-text" || live.kind === "agent-thought")
    ) {
      return live.text.length >= m.text.length ? live : m;
    }
    return live;
  });

  const loadedNonUserKeys = new Set<string>();
  const loadedUserMaxAt = new Map<string, number>();
  for (const m of mergedBase) {
    const key = mergeDedupeKey(m);
    if (m.kind === "user") {
      const prev = loadedUserMaxAt.get(key) ?? -Infinity;
      if (m.at > prev) loadedUserMaxAt.set(key, m.at);
    } else {
      loadedNonUserKeys.add(key);
    }
  }

  const liveTail = existing.filter((m) => {
    const id = stableMessageIdentity(m);
    if (id && matchedStableIds.has(id)) return false;
    const key = mergeDedupeKey(m);
    if (m.kind === "user") {
      const maxLoadedAt = loadedUserMaxAt.get(key);
      return maxLoadedAt === undefined || maxLoadedAt < m.at - 1000;
    }
    return !loadedNonUserKeys.has(key);
  });

  return liveTail.length > 0 ? [...mergedBase, ...liveTail] : mergedBase;
}

/**
 * Load the initial tail window for a stored session opened via `openSession`.
 * Guarded by target generation via `loadHistoryForTarget` so a pre-switch read
 * never populates todos, stop reasons, messages, or history cursors on a new
 * target.
 */
export async function loadInitialSessionHistory(
  store: SessionsStore,
  sessionId: string,
): Promise<void> {
  const generation = currentTargetGeneration();
  try {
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
      return;
    }
    pendingLiveHistoryIds.delete(sessionId);
    if (
      Array.isArray(page.todos) &&
      page.todos.length > 0 &&
      !(sessionId in useInteractive.getState().todos)
    ) {
      useInteractive
        .getState()
        .applyTodoUpdate(sessionId, { todos: page.todos as ChecklistItem[] });
    }
    const disposition = dispositionFromRows(page.rows);
    if (disposition && !store.getState().inTurn[sessionId]) {
      store.setState((state) => ({
        stopReasons: { ...state.stopReasons, [sessionId]: disposition },
      }));
    }
    const loaded = page.rows.flatMap(rowToMessages);
    const prevHist = store.getState().history[sessionId];
    const prevGen = prevHist?.generation ?? 0;
    const prevEpoch = prevHist?.epoch ?? 0;
    store.setState((state) => {
      const isLive = state.sessions.some((s) => s.sessionId === sessionId);
      const existing = isLive ? (state.messages[sessionId] ?? []) : [];
      const merged = mergeLoadedWithLive(loaded, existing);
      return {
        messages: { ...state.messages, [sessionId]: merged },
        history: {
          ...state.history,
          [sessionId]: {
            oldestRowId: page.rows[0]?.id ?? null,
            hasMore: page.hasMore,
            loadingMore: false,
            generation: prevGen + 1,
            epoch: prevEpoch,
          },
        },
      };
    });
  } catch (err) {
    console.error(`failed to load history for ${sessionId}`, err);
  }
}

/**
 * Load an older history page and prepend it into the session's transcript.
 * Guarded by target generation, window generation/epoch, and cursor `beforeId`
 * so neither a target switch nor a transcript eviction/resume can splice rows
 * or clear `loadingMore` on the wrong window.
 */
export async function loadOlderSessionHistory(
  store: SessionsStore,
  sessionId: string,
): Promise<void> {
  const sessionHistory = store.getState().history[sessionId];
  if (
    !sessionHistory ||
    !sessionHistory.hasMore ||
    sessionHistory.loadingMore ||
    sessionHistory.oldestRowId === null
  ) {
    return;
  }
  const targetGeneration = currentTargetGeneration();
  const gen = sessionHistory.generation;
  const ep = sessionHistory.epoch;
  const beforeId = sessionHistory.oldestRowId;
  store.setState((state) => ({
    history: {
      ...state.history,
      [sessionId]: { ...state.history[sessionId]!, loadingMore: true },
    },
  }));
  try {
    const page = await loadHistoryForTarget(
      sessionId,
      { limit: OLDER_HISTORY_PAGE, beforeId },
      targetGeneration,
    );
    if (page === null || !isCurrentTargetGeneration(targetGeneration)) return;
    store.setState((state) => {
      const current = state.history[sessionId];
      if (
        !current ||
        current.generation !== gen ||
        current.epoch !== ep ||
        current.oldestRowId !== beforeId
      ) {
        return state;
      }
      const currentMessages = state.messages[sessionId] ?? [];
      const prepended = page.rows.flatMap(rowToMessages);
      return {
        messages: {
          ...state.messages,
          [sessionId]: [...prepended, ...currentMessages],
        },
        history: {
          ...state.history,
          [sessionId]: {
            oldestRowId: page.rows[0]?.id ?? sessionHistory.oldestRowId,
            hasMore: page.hasMore,
            loadingMore: false,
            generation: gen,
            epoch: ep,
          },
        },
      };
    });
  } catch (err) {
    console.error(`failed to load older history for ${sessionId}`, err);
    if (!isCurrentTargetGeneration(targetGeneration)) return;
    store.setState((state) => {
      const current = state.history[sessionId];
      if (
        !current ||
        current.generation !== gen ||
        current.epoch !== ep ||
        current.oldestRowId !== beforeId
      ) {
        return state;
      }
      return {
        history: {
          ...state.history,
          [sessionId]: { ...current, loadingMore: false },
        },
      };
    });
  }
}
