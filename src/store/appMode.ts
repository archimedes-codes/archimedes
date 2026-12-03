import { create } from "zustand";

export type AppMode = "spaces" | "mail";

export interface AppModeState {
  mode: AppMode;
  mailSidecarOpen: boolean;
  pendingSettingsSection: string | null;
  returnToWorkspaceNonce: number;
  setMode: (mode: AppMode) => void;
  setMailSidecarOpen: (open: boolean) => void;
  toggleMailSidecar: () => void;
  requestSettingsSection: (section: string) => void;
  clearPendingSettingsSection: () => void;
  requestReturnToWorkspace: () => void;
}

export const useAppMode = create<AppModeState>((set) => ({
  mode: "spaces",
  mailSidecarOpen: false,
  pendingSettingsSection: null,
  returnToWorkspaceNonce: 0,
  setMode: (mode) => set({ mode }),
  setMailSidecarOpen: (open) => set({ mailSidecarOpen: open }),
  toggleMailSidecar: () =>
    set((state) => ({ mailSidecarOpen: !state.mailSidecarOpen })),
  requestSettingsSection: (section) =>
    set({ pendingSettingsSection: section }),
  clearPendingSettingsSection: () => set({ pendingSettingsSection: null }),
  requestReturnToWorkspace: () =>
    set((state) => ({
      returnToWorkspaceNonce: state.returnToWorkspaceNonce + 1,
    })),
}));
