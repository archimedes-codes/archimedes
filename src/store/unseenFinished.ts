import { create } from "zustand";

export interface UnseenFinishedState {
  /** Space paths whose session finished while the user was not viewing that Space. */
  spacesByPath: Record<string, boolean>;
  markSpacesFinished: (spacePaths: readonly string[]) => void;
  clearSpaceFinished: (spacePath: string) => void;
}

/**
 * Tracks unseen "session finished" notifications for Spaces so a Space that
 * finishes while `SpaceTabs` is unmounted (e.g. while the user is in Chat,
 * Mail, or Settings) keeps its blue dot until the user switches to that Space.
 */
export const useUnseenFinished = create<UnseenFinishedState>((set) => ({
  spacesByPath: {},
  markSpacesFinished: (spacePaths) => {
    if (spacePaths.length === 0) return;
    set((state) => {
      let changed = false;
      const next = { ...state.spacesByPath };
      for (const path of spacePaths) {
        if (!next[path]) {
          next[path] = true;
          changed = true;
        }
      }
      return changed ? { spacesByPath: next } : state;
    });
  },
  clearSpaceFinished: (spacePath) => {
    set((state) => {
      if (!state.spacesByPath[spacePath]) return state;
      const { [spacePath]: _cleared, ...rest } = state.spacesByPath;
      return { spacesByPath: rest };
    });
  },
}));
