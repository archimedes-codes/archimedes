import { beforeEach, describe, expect, it } from "vitest";
import {
  modeAfterSettingsChange,
  modeForLaunch,
  useAppMode,
} from "./appMode";
import { resetStores } from "../test/resetStores";

beforeEach(() => {
  resetStores();
});

describe("useAppMode", () => {
  it("initialises with spaces mode, closed sidecar, null pendingSettingsSection, and 0 returnToWorkspaceNonce", () => {
    const state = useAppMode.getState();
    expect(state.mode).toBe("spaces");
    expect(state.mailSidecarOpen).toBe(false);
    expect(state.pendingSettingsSection).toBeNull();
    expect(state.returnToWorkspaceNonce).toBe(0);
  });

  it("switches mode via setMode", () => {
    useAppMode.getState().setMode("mail");
    expect(useAppMode.getState().mode).toBe("mail");
    useAppMode.getState().setMode("spaces");
    expect(useAppMode.getState().mode).toBe("spaces");
  });

  it("setMode records a choice; applyLaunchMode does not", () => {
    // The distinction the launch guard depends on. `mode` alone cannot tell
    // "the user clicked Spaces" from "nobody clicked anything" — both read
    // "spaces" — so the ACT of choosing is tracked separately.
    expect(useAppMode.getState().modeChosen).toBe(false);

    // The launch effect's path: moves the mode, records nothing, so a later
    // guard still sees "not chosen".
    useAppMode.getState().applyLaunchMode("mail");
    expect(useAppMode.getState().mode).toBe("mail");
    expect(useAppMode.getState().modeChosen).toBe(false);

    // A deliberate navigation: records the choice.
    useAppMode.getState().setMode("spaces");
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(useAppMode.getState().modeChosen).toBe(true);

    // And it STAYS true — a choice made once must not decay back to "unchosen"
    // by simply navigating again.
    useAppMode.getState().setMode("mail");
    expect(useAppMode.getState().modeChosen).toBe(true);
  });

  it("sets and toggles mailSidecarOpen", () => {
    useAppMode.getState().setMailSidecarOpen(true);
    expect(useAppMode.getState().mailSidecarOpen).toBe(true);
    useAppMode.getState().toggleMailSidecar();
    expect(useAppMode.getState().mailSidecarOpen).toBe(false);
    useAppMode.getState().toggleMailSidecar();
    expect(useAppMode.getState().mailSidecarOpen).toBe(true);
  });

  it("sets and clears pendingSettingsSection", () => {
    useAppMode.getState().requestSettingsSection("email");
    expect(useAppMode.getState().pendingSettingsSection).toBe("email");
    useAppMode.getState().clearPendingSettingsSection();
    expect(useAppMode.getState().pendingSettingsSection).toBeNull();
  });

  it("increments returnToWorkspaceNonce on each requestReturnToWorkspace call", () => {
    useAppMode.getState().requestReturnToWorkspace();
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(1);
    useAppMode.getState().requestReturnToWorkspace();
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(2);
  });

  it("is restored by resetStores()", () => {
    useAppMode.getState().setMode("mail");
    useAppMode.getState().setMailSidecarOpen(true);
    useAppMode.getState().requestSettingsSection("email");
    useAppMode.getState().requestReturnToWorkspace();

    resetStores();

    expect(useAppMode.getState()).toEqual(useAppMode.getInitialState());
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(useAppMode.getState().mailSidecarOpen).toBe(false);
    expect(useAppMode.getState().pendingSettingsSection).toBeNull();
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(0);
  });
});

describe("modeForLaunch — which mode a launch opens in", () => {
  it("opens in Mail when Mail is primary and enabled", () => {
    expect(modeForLaunch("mail", true)).toBe("mail");
  });

  it("opens in Spaces when Spaces is primary, and Mail is enabled", () => {
    expect(modeForLaunch("spaces", true)).toBe("spaces");
  });

  it("opens in Spaces when Mail is DISABLED even though Mail is primary", () => {
    // The reachable bad state: pick Mail as primary, then turn Mail off. Opening
    // in Mail would land the person in a mode with NO segment in the switcher,
    // i.e. no way back to Spaces from the rail. The toggle outranks the order.
    expect(modeForLaunch("mail", false)).toBe("spaces");
  });

  it("opens in Spaces while settings are still loading (both undefined)", () => {
    // `settings === null` before `get_settings` resolves. Spaces is what every
    // launch did before this setting existed, so the loading state must not
    // flash a different mode.
    expect(modeForLaunch(undefined, undefined)).toBe("spaces");
    expect(modeForLaunch("mail", undefined)).toBe("mail");
    // An unknown `primaryMode` from a hand-edited settings.json is read VERBATIM
    // by the backend (no clamping layer), so the use site treats anything that
    // is not exactly "mail" as Spaces rather than trusting the type.
    expect(modeForLaunch("anything-else" as never, true)).toBe("spaces");
  });
});

describe("modeAfterSettingsChange — leaving Mail when Mail is switched off", () => {
  it("holds the mode when Mail is still enabled", () => {
    expect(modeAfterSettingsChange("mail", "mail", true)).toBe("mail");
    expect(modeAfterSettingsChange("spaces", "mail", true)).toBe("spaces");
  });

  it("moves out of Mail when Mail becomes disabled", () => {
    // The store would otherwise keep reading "mail" while the segment is gone,
    // so closing Settings would render the Mail pane with no way to leave it.
    expect(modeAfterSettingsChange("mail", "spaces", false)).toBe("spaces");
    expect(modeAfterSettingsChange("mail", "mail", false)).toBe("spaces");
  });

  it("is a no-op in Spaces, so it cannot disturb an unrelated settings save", () => {
    expect(modeAfterSettingsChange("spaces", "spaces", false)).toBe("spaces");
    expect(modeAfterSettingsChange("spaces", "mail", undefined)).toBe("spaces");
  });
});
