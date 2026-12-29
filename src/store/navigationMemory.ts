import { create } from "zustand";
import type { AppView } from "../lib/appView";
import type { SessionInfo } from "../lib/tauri";
import type { Message } from "../lib/sessionTypes";
import { mostRecentByRecency, type RecencyEvidence } from "../lib/sessionRecency";

export type SpaceNonSettingsView = Exclude<AppView, "settings">;

export interface SpacePlace {
  view: SpaceNonSettingsView;
  sessionId: string | null;
}

export interface SpaceSwitchRequest {
  spacePath: string;
  nonce: number;
}

export interface NavigationMemoryState {
  bySpace: Record<string, SpacePlace>;
  viewBeforeSettings: SpaceNonSettingsView;
  spaceSwitchRequest: SpaceSwitchRequest | null;
  openScratchpadNonce: number;

  rememberSpaceView: (spacePath: string, view: SpaceNonSettingsView) => void;
  rememberSpaceSession: (spacePath: string, sessionId: string | null) => void;
  recordSpaceSwitch: (
    fromSpacePath: string | null,
    fromSessionId: string | null,
    toSpacePath: string,
  ) => void;
  setViewBeforeSettings: (view: SpaceNonSettingsView) => void;
  requestOpenScratchpad: (spacePath?: string | null) => void;
  forgetSpace: (spacePath: string) => void;
  forgetSession: (sessionId: string) => void;
}

export const useNavigationMemory = create<NavigationMemoryState>((set) => ({
  bySpace: {},
  viewBeforeSettings: "workspace",
  spaceSwitchRequest: null,
  openScratchpadNonce: 0,

  rememberSpaceView: (spacePath, view) =>
    set((state) => {
      const prev = state.bySpace[spacePath];
      if (prev && prev.view === view) return state;
      return {
        bySpace: {
          ...state.bySpace,
          [spacePath]: { view, sessionId: prev?.sessionId ?? null },
        },
      };
    }),

  rememberSpaceSession: (spacePath, sessionId) =>
    set((state) => {
      const prev = state.bySpace[spacePath];
      if (prev && prev.sessionId === sessionId) return state;
      return {
        bySpace: {
          ...state.bySpace,
          [spacePath]: { view: prev?.view ?? "workspace", sessionId },
        },
      };
    }),

  recordSpaceSwitch: (fromSpacePath, fromSessionId, toSpacePath) =>
    set((state) => {
      const nextBySpace = { ...state.bySpace };
      if (fromSpacePath && fromSpacePath !== toSpacePath) {
        const prev = nextBySpace[fromSpacePath];
        nextBySpace[fromSpacePath] = {
          view: prev?.view ?? "workspace",
          sessionId: fromSessionId,
        };
      }
      return {
        bySpace: nextBySpace,
        spaceSwitchRequest: {
          spacePath: toSpacePath,
          nonce: (state.spaceSwitchRequest?.nonce ?? 0) + 1,
        },
      };
    }),

  setViewBeforeSettings: (view) =>
    set((state) =>
      state.viewBeforeSettings === view ? state : { viewBeforeSettings: view },
    ),

  requestOpenScratchpad: (spacePath) =>
    set((state) => {
      const nextBySpace = spacePath
        ? {
            ...state.bySpace,
            [spacePath]: { view: "scratchpad" as const, sessionId: null },
          }
        : state.bySpace;
      return {
        bySpace: nextBySpace,
        openScratchpadNonce: state.openScratchpadNonce + 1,
      };
    }),

  forgetSpace: (spacePath) =>
    set((state) => {
      if (!(spacePath in state.bySpace)) return state;
      const next = { ...state.bySpace };
      delete next[spacePath];
      return { bySpace: next };
    }),

  forgetSession: (sessionId) =>
    set((state) => {
      let changed = false;
      const next: Record<string, SpacePlace> = {};
      for (const [space, place] of Object.entries(state.bySpace)) {
        if (place.sessionId === sessionId) {
          changed = true;
          next[space] = { ...place, sessionId: null };
        } else {
          next[space] = place;
        }
      }
      return changed ? { bySpace: next } : state;
    }),
}));

export interface SpaceSessionPools {
  sessions: SessionInfo[];
  historySessions: SessionInfo[];
  archivedSessions: SessionInfo[];
  sessionRecency: Record<string, number>;
  messages: Record<string, Message[]>;
  activeSpacePath: string | null;
  activeSessionId: string | null;
}

function mostRecentLiveInSpaceExcluding(
  sessions: SessionInfo[],
  spacePath: string,
  excludedIds?: Set<string>,
): string | null {
  for (let i = sessions.length - 1; i >= 0; i--) {
    const s = sessions[i]!;
    if (s.cwd === spacePath && !excludedIds?.has(s.sessionId)) {
      return s.sessionId;
    }
  }
  return null;
}

/**
 * Pick the session `selectSpace(path)` should land on:
 * - When returning from another Space, prefer the Space's remembered non-archived
 *   session (if it still exists in `sessions` or `historySessions`).
 * - Otherwise preserve the standard landing order: live → most recent stored →
 *   most recent archived (ADR 0075).
 */
export function pickSpaceLandingSession(
  state: SpaceSessionPools,
  path: string,
): string | null {
  const archivedIds = new Set(state.archivedSessions.map((s) => s.sessionId));
  if (state.activeSpacePath !== path) {
    const remembered = useNavigationMemory.getState().bySpace[path]?.sessionId;
    if (remembered && !archivedIds.has(remembered)) {
      const stillInSpace =
        state.sessions.some((s) => s.sessionId === remembered && s.cwd === path) ||
        state.historySessions.some(
          (s) => s.sessionId === remembered && s.cwd === path,
        );
      if (stillInSpace) return remembered;
    }
  }

  const live = mostRecentLiveInSpaceExcluding(state.sessions, path, archivedIds);
  const evidence: RecencyEvidence = {
    recency: state.sessionRecency,
    messages: state.messages,
  };
  const stored = mostRecentByRecency(
    state.historySessions
      .filter((s) => s.cwd === path && !archivedIds.has(s.sessionId))
      .map((s) => s.sessionId),
    evidence,
  );
  const archived = mostRecentByRecency(
    state.archivedSessions
      .filter((s) => s.cwd === path)
      .map((s) => s.sessionId),
    evidence,
  );
  return live ?? stored ?? archived;
}

/**
 * Compute the store transition when `archiveSession(sessionId)` archives a row.
 *
 * If the archived row was the active session:
 * - switches `activeSessionId` to the most recent remaining non-archived session
 *   in the same Space (if any), so the Archived section never pops open;
 * - if it was the LAST non-archived session in that Space, clears
 *   `activeSessionId` to `null` and signals New Session (`scratchpad`) when that
 *   Space is active.
 */
export function computeArchiveStateUpdate(
  state: SpaceSessionPools,
  sessionId: string,
  entry: SessionInfo,
): {
  patch: Partial<Pick<SpaceSessionPools, "historySessions" | "archivedSessions" | "activeSessionId">> | null;
  nextOpenSessionId: string | null;
  openedScratchpad: boolean;
} {
  const inHistory = state.historySessions.some((s) => s.sessionId === sessionId);
  const isLive = state.sessions.some((s) => s.sessionId === sessionId);
  if (!inHistory && !isLive) {
    return { patch: null, nextOpenSessionId: null, openedScratchpad: false };
  }

  const nextHistory = inHistory
    ? state.historySessions.filter((s) => s.sessionId !== sessionId)
    : state.historySessions;
  const nextArchived = [
    ...state.archivedSessions.filter((s) => s.sessionId !== sessionId),
    entry,
  ];

  const patch: Partial<
    Pick<SpaceSessionPools, "historySessions" | "archivedSessions" | "activeSessionId">
  > = {
    historySessions: nextHistory,
    archivedSessions: nextArchived,
  };

  if (state.activeSessionId !== sessionId) {
    return { patch, nextOpenSessionId: null, openedScratchpad: false };
  }

  const archivedIds = new Set(nextArchived.map((s) => s.sessionId));
  const nextLive = mostRecentLiveInSpaceExcluding(
    state.sessions,
    entry.cwd,
    archivedIds,
  );
  const evidence: RecencyEvidence = {
    recency: state.sessionRecency,
    messages: state.messages,
  };
  const nextStored = mostRecentByRecency(
    nextHistory
      .filter((s) => s.cwd === entry.cwd && !archivedIds.has(s.sessionId))
      .map((s) => s.sessionId),
    evidence,
  );
  const nextActiveId = nextLive ?? nextStored;
  patch.activeSessionId = nextActiveId;

  return {
    patch,
    nextOpenSessionId: nextActiveId,
    openedScratchpad:
      nextActiveId === null && state.activeSpacePath === entry.cwd,
  };
}
