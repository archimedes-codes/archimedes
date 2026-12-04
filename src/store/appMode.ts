import { create } from "zustand";

export type AppMode = "spaces" | "mail";

export interface AppModeState {
  mode: AppMode;
  /**
   * True once a mode has been navigated to DELIBERATELY — a segment click in the
   * switcher, a linked-mail deep link, or an attention-alert click. This is the
   * `setMode` action's own record, so a new caller cannot forget to set it.
   *
   * WHY THE VALUE IS NOT ENOUGH. `mode` starts at `"spaces"`, so "the user
   * clicked Spaces" and "nobody has clicked anything" are the SAME value. A
   * Mail-primary person who clicks Spaces during the settings round trip has
   * made an explicit choice, and the launch effect would then switch them to
   * Mail — silently undoing the thing they just did. Greptile found exactly this
   * on the first version of this feature, where the guard read
   * `mode !== "spaces"` and so could only ever see a click on MAIL.
   */
  modeChosen: boolean;
  mailSidecarOpen: boolean;
  pendingSettingsSection: string | null;
  returnToWorkspaceNonce: number;
  setMode: (mode: AppMode) => void;
  /** The launch effect's entry point: moves the mode WITHOUT recording a choice.
   *  A stored preference is not something the person just did. */
  applyLaunchMode: (mode: AppMode) => void;
  setMailSidecarOpen: (open: boolean) => void;
  toggleMailSidecar: () => void;
  requestSettingsSection: (section: string) => void;
  clearPendingSettingsSection: () => void;
  requestReturnToWorkspace: () => void;
}

/**
 * The mode a launch should open in, from the two settings that govern Mail.
 *
 * PURE, and deliberately so: `App` is at the top of the 600–800 code-line band
 * AGENTS.md sets, and this rule is the part worth unit-testing, so it lives here
 * where a test can call it directly instead of mounting the app shell.
 *
 * A disabled Mail WINS over a `primaryMode` of `"mail"`. That combination is
 * reachable — pick Mail as primary, then turn Mail off — and the app must never
 * open into a mode whose button does not exist, because the person would have no
 * way back to Spaces from the switcher.
 *
 * `undefined` for either input is the settings-still-loading case (the store
 * holds `settings: null` until `get_settings` resolves); it resolves to Spaces,
 * which is what every launch did before this setting existed.
 */
export function modeForLaunch(
  primaryMode: AppMode | undefined,
  mailEnabled: boolean | undefined,
): AppMode {
  if (mailEnabled === false) return "spaces";
  return primaryMode === "mail" ? "mail" : "spaces";
}

/**
 * The mode to be in after a setting change, given the mode currently held.
 *
 * Returns the mode unchanged unless the person is sitting in Mail with Mail
 * switched off, in which case they move to their primary mode. This is the
 * second half of "the toggle is the one gate": without it, `mode` stays `"mail"`
 * in the store, the segment is gone from the switcher, and closing Settings
 * renders the Mail pane with no way to leave it.
 */
export function modeAfterSettingsChange(
  current: AppMode,
  primaryMode: AppMode | undefined,
  mailEnabled: boolean | undefined,
): AppMode {
  if (current !== "mail" || mailEnabled !== false) return current;
  return modeForLaunch(primaryMode, mailEnabled);
}

export const useAppMode = create<AppModeState>((set) => ({
  mode: "spaces",
  modeChosen: false,
  mailSidecarOpen: false,
  pendingSettingsSection: null,
  returnToWorkspaceNonce: 0,
  setMode: (mode) => set({ mode, modeChosen: true }),
  applyLaunchMode: (mode) => set({ mode }),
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
