import { create } from "zustand";
import type { SettingsSection } from "@/components/settings/settingsSections";

export interface SettingsFocusTarget {
  section: SettingsSection;
  /** Matches `settingId` / `data-setting-id` on a row or panel for scroll + highlight. */
  controlId?: string;
  /** Selects a specific item in a management view (agent, skill, connection, source, MCP). */
  itemId?: string;
  /** Auto-expands a collapsed disclosure inside the destination view. */
  reveal?: string;
  /** Monotonic stamp so repeating the same jump retriggers highlight. */
  token: number;
}

interface SettingsNavigationState {
  searchQuery: string;
  focusTarget: SettingsFocusTarget | null;
  platform: string | null;
  setSearchQuery: (query: string) => void;
  setPlatform: (platform: string | null) => void;
  jumpTo: (target: Omit<SettingsFocusTarget, "token">) => void;
  clearFocusTarget: () => void;
}

let nextJumpToken = 1;

export const useSettingsNavigation = create<SettingsNavigationState>((set) => ({
  searchQuery: "",
  focusTarget: null,
  platform: null,
  setSearchQuery: (searchQuery) => set({ searchQuery }),
  setPlatform: (platform) => set({ platform }),
  jumpTo: (target) =>
    set({
      focusTarget: {
        ...target,
        token: nextJumpToken++,
      },
    }),
  clearFocusTarget: () => set({ focusTarget: null }),
}));
