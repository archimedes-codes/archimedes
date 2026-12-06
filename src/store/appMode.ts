import { create } from "zustand";

export type AppMode = "spaces" | "mail" | "chat";

export const DEFAULT_MODE_ORDER: readonly AppMode[] = ["spaces", "chat", "mail"];

/** Resolve the full 3-mode ordering from an explicit `modeOrder` (when set) or
 *  `primaryMode` partitioned to the front of `DEFAULT_MODE_ORDER` (when unset).
 *  Deduplicates valid entries and appends any missing modes so a partial or
 *  hand-edited `settings.json` can never lose a mode. */
export function effectiveModeOrder(
  modeOrder: readonly string[] | null | undefined,
  primaryMode: AppMode | undefined,
): AppMode[] {
  if (modeOrder && modeOrder.length > 0) {
    const out: AppMode[] = [];
    for (const entry of modeOrder) {
      if (
        (entry === "spaces" || entry === "mail" || entry === "chat") &&
        !out.includes(entry)
      ) {
        out.push(entry);
      }
    }
    for (const fallback of DEFAULT_MODE_ORDER) {
      if (!out.includes(fallback)) out.push(fallback);
    }
    return out;
  }
  const primary =
    primaryMode === "mail" || primaryMode === "chat" ? primaryMode : "spaces";
  return [primary, ...DEFAULT_MODE_ORDER.filter((m) => m !== primary)];
}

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
 * The mode a launch should open in, from the settings that govern the two
 * optional workspace modes.
 *
 * PURE, and deliberately so: `App` is at the top of the 600–800 code-line band
 * AGENTS.md sets, and this rule is the part worth unit-testing, so it lives here
 * where a test can call it directly instead of mounting the app shell.
 *
 * A DISABLED MODE WINS over a `primaryMode` naming it — for BOTH optional modes.
 * Both combinations are reachable (pick Mail, or Chat, as primary, then turn that
 * mode off) and the app must never open into a mode whose button does not exist,
 * because the person would have no way back to Spaces from the switcher. This is
 * the rule `mailModeEnabled` shipped with, generalised rather than special-cased:
 * `"spaces"` is therefore the fallback for every disabled-primary combination,
 * since it is the one mode no setting can switch off.
 *
 * An `undefined` flag is NOT a disabled flag: `modeForLaunch` is only reached with
 * a real document (`App`'s launch effect returns early while `settings === null`),
 * and the pre-existing pin `modeForLaunch("mail", undefined) === "mail"` says so —
 * a loading `undefined` must not be read as an answer the person never gave. What
 * `undefined` for `primaryMode` means is "no preference recorded", and that is
 * Spaces, which is what every launch did before this setting existed.
 *
 * An unknown `primaryMode` (a hand-edited `settings.json` is a real producer and
 * there is no clamping layer) falls through to Spaces: anything OUTSIDE the three
 * known values is Spaces, judged here at the use site.
 */
export function modeForLaunch(
  primaryMode: AppMode | undefined,
  mailEnabled: boolean | undefined,
  chatEnabled: boolean | undefined,
  modeOrder?: readonly string[] | null,
): AppMode {
  if (modeOrder && modeOrder.length > 0) {
    for (const candidate of effectiveModeOrder(modeOrder, primaryMode)) {
      if (candidate === "spaces") return "spaces";
      if (candidate === "mail" && mailEnabled !== false) return "mail";
      if (candidate === "chat" && chatEnabled !== false) return "chat";
    }
    return "spaces";
  }
  if (primaryMode === "mail" && mailEnabled !== false) return "mail";
  if (primaryMode === "chat" && chatEnabled !== false) return "chat";
  return "spaces";
}

/**
 * The mode to be in after a setting change, given the mode currently held.
 *
 * Returns the mode unchanged unless the person is sitting in a mode whose feature
 * has just been switched off, in which case they move to `modeForLaunch`'s answer.
 * BOTH optional modes, not just Mail: the rule this replaces read
 * `current !== "mail"`, which was correct while `AppMode` had two members and
 * became a hole the moment it had three — a person parked in Chat with Chat
 * switched off would keep a `mode` the switcher no longer offers. This is the
 * second half of "the toggle is the one gate": without it, `mode` stays at a
 * disabled mode in the store, its segment is gone from the switcher, and closing
 * Settings renders that pane with no way to leave it.
 */
export function modeAfterSettingsChange(
  current: AppMode,
  primaryMode: AppMode | undefined,
  mailEnabled: boolean | undefined,
  chatEnabled: boolean | undefined,
  modeOrder?: readonly string[] | null,
): AppMode {
  const switchedOff =
    (current === "mail" && mailEnabled === false) ||
    (current === "chat" && chatEnabled === false);
  if (!switchedOff) return current;
  return modeForLaunch(primaryMode, mailEnabled, chatEnabled, modeOrder);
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
